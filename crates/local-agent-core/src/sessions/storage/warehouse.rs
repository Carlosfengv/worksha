//! The local warehouse and delivery checkpoints share the same storage limit.
//! Only these whitelisted numeric projections may cross the device boundary.
use super::*;

impl Destination {
    // Bind each vault entry to the complete destination. Editing the on-disk
    // URL, user, or database cannot redirect an existing credential.
    pub fn credential_account(&self, nonce: &str) -> String {
        let digest = Sha256::new()
            .chain_update(nonce)
            .chain_update(serde_json::to_vec(self).unwrap_or_default())
            .finalize();
        format!("native-warehouse-{digest:x}")
    }

    pub fn validate(&self) -> Result<(), String> {
        let url = url::Url::parse(&self.url).map_err(|_| "ClickHouse 地址无效")?;
        let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        if !(url.scheme() == "https" || url.scheme() == "http" && local)
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || self.url.len() > 512
            || self.database.is_empty()
            || self.database.len() > 64
            || !self
                .database
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || self.user.is_empty()
            || self.user.len() > 128
            || !self
                .user
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.@".contains(&b))
        {
            return Err(
                "ClickHouse 需要 HTTPS 根地址、本机回环 HTTP 地址或有效的数据库名及用户名".into(),
            );
        }
        Ok(())
    }
}

pub(super) fn init(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS usage_facts(
      session_key TEXT,agent TEXT,day TEXT,model TEXT,attempts INTEGER,tokens INTEGER,
      input INTEGER,output INTEGER,cached INTEGER,reasoning INTEGER,updated INTEGER);
      CREATE INDEX IF NOT EXISTS fact_source ON usage_facts(session_key);
      CREATE INDEX IF NOT EXISTS fact_day ON usage_facts(day,agent,model);
      CREATE VIEW IF NOT EXISTS daily_usage AS SELECT day,agent,model,COUNT(DISTINCT session_key) sessions,
        sum(attempts) calls,sum(tokens) tokens,sum(input) input_tokens,sum(output) output_tokens,
        sum(cached) cached_input_tokens,sum(reasoning) reasoning_tokens
        FROM usage_facts GROUP BY day,agent,model;
      CREATE TABLE IF NOT EXISTS warehouse_ready(agent TEXT PRIMARY KEY);
      CREATE TABLE IF NOT EXISTS queue(
        session_key TEXT PRIMARY KEY,agent TEXT,version INTEGER,hash TEXT,payload TEXT,updated INTEGER);
      CREATE INDEX IF NOT EXISTS pending ON queue(version) WHERE payload IS NOT NULL;")
}

// A settings save and the first scan can be separated by a restart. Only a
// completed scan may attest that unchanged generations reached the warehouse.
pub(super) fn needs_backfill(db: &Connection, settings: &Settings, agent: &str) -> bool {
    (settings.local_warehouse || settings.clickhouse.is_some())
        && !db
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM warehouse_ready WHERE agent=?1)")
            .and_then(|mut stmt| stmt.query_row([agent], |row| row.get::<_, bool>(0)))
            .unwrap_or(false)
}

pub(super) fn daily(db: &Connection) -> rusqlite::Result<Value> {
    let rows = db
        .prepare(
            "SELECT day,sum(calls),sum(tokens) FROM daily_usage
         GROUP BY day ORDER BY day='unknown',day DESC LIMIT 7",
        )?
        .query_map([], |r| {
            Ok(json!({
                "day": r.get::<_, String>(0)?,
                "calls": r.get::<_, i64>(1)?,
                "tokens": r.get::<_, Option<i64>>(2)?
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Value::Array(rows))
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DailyGroup {
    day: String,
    model: Option<String>,
    calls: usize,
    usage: Usage,
}

fn model_name(m: Option<&str>) -> Option<&str> {
    m.filter(|name| {
        !name.is_empty()
            && name.len() <= 160
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._:/@+".contains(&c))
            && !name.starts_with(['/', '.'])
            && !name.to_ascii_lowercase().starts_with("sk-")
            && !name.contains("://")
    })
}
pub(super) fn record(db: &Connection, config: &Config, file: &IndexedFile) -> rusqlite::Result<()> {
    let settings = &config.settings;
    if !settings.local_warehouse && settings.clickhouse.is_none() {
        return Ok(());
    }
    let key = format!(
        "{:x}",
        Sha256::new()
            .chain_update(&config.id)
            .chain_update(&file.summary.id)
            .finalize()
    );
    let (updated, _) = index::modified(file);
    let mut rows = Vec::new();
    if let Some(usage) = file.model_usage.as_ref() {
        for (day, model, calls, usage) in usage.daily_totals() {
            rows.push(DailyGroup {
                day: day.map_or_else(|| "unknown".into(), |d| d.to_string()),
                model: model_name(model).map(str::to_owned),
                calls,
                usage: usage.clone(),
            });
        }
    }
    if rows.is_empty() && file.summary.usage.total_tokens.is_some() {
        let day = file
            .summary
            .updated_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map_or_else(|| "unknown".into(), |d| d.to_utc().date_naive().to_string());
        rows.push(DailyGroup {
            day,
            model: None,
            calls: 0,
            usage: file.summary.usage.clone(),
        });
    }
    if settings.local_warehouse {
        db.execute("DELETE FROM usage_facts WHERE session_key=?1", [&key])?;
        let mut insert = db
            .prepare_cached("INSERT INTO usage_facts VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)")?;
        let sql_count = |n: Option<u64>| n.and_then(|v| i64::try_from(v).ok());
        for row in &rows {
            insert.execute(params![
                key,
                file.agent,
                row.day,
                row.model,
                row.calls as i64,
                sql_count(row.usage.total_tokens),
                sql_count(row.usage.input_tokens),
                sql_count(row.usage.output_tokens),
                sql_count(row.usage.cached_input_tokens),
                sql_count(row.usage.reasoning_output_tokens),
                updated
            ])?;
        }
    }
    if settings.clickhouse.is_some() {
        let payload = serde_json::to_string(&rows).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let hash = format!("{:x}", Sha256::digest(&payload));
        db.execute("INSERT INTO queue VALUES(?1,?2,?3,?4,?5,?6)
          ON CONFLICT(session_key) DO UPDATE SET version=max(queue.version+1,excluded.version),
            hash=excluded.hash,payload=excluded.payload,updated=excluded.updated WHERE queue.hash<>excluded.hash",
            params![key,file.agent,Utc::now().timestamp_micros(),hash,payload,updated])?;
    }
    Ok(())
}

pub struct Batch {
    pub destination: Destination,
    pub secret: Option<String>,
    pub body: String,
    revision: u64,
    entries: Vec<(String, i64, String, u64)>,
}
impl NativeSessions {
    pub fn export_batch(&self) -> Result<Option<Batch>, String> {
        let cache = self.cache()?;
        if cache
            .inner
            .lock()
            .map_err(|_| "同步队列不可用")?
            .config
            .settings
            .clickhouse
            .is_none()
        {
            return Ok(None);
        }
        let active = self.active_sources().map_err(|e| e.message)?;
        let state = cache.inner.lock().map_err(|_| "同步队列不可用")?;
        let Some(destination) = state.config.settings.clickhouse.clone() else {
            return Ok(None);
        };
        destination.validate()?;
        let Some(db) = &state.db else { return Ok(None) };
        if state.last_scan.is_none() || state.dirty {
            return Ok(None);
        }
        let mut batch = Batch {
            destination,
            secret: state.config.credential_account(),
            body: String::new(),
            revision: state.config.revision,
            entries: vec![],
        };
        let mut stmt=db.prepare("SELECT session_key,version,agent,payload,hash FROM queue WHERE payload IS NOT NULL ORDER BY version").map_err(|_|"同步队列不可读")?;
        let mut rows = stmt.query([]).map_err(|_| "同步队列不可读")?;
        while let Some(row) = rows.next().map_err(|_| "同步队列不可读")? {
            let agent: String = row.get(2).map_err(|_| "来源无效")?;
            let Some(source) = active.iter().find(|s| {
                s.enabled
                    && s.agent_id == agent
                    && s.last_scan.is_some()
                    && state.verified.contains(&agent)
            }) else {
                continue;
            };
            let key: String = row.get(0).map_err(|_| "用量索引无效")?;
            let version: i64 = row.get(1).map_err(|_| "同步版本无效")?;
            let raw: String = row.get(3).map_err(|_| "同步记录不可读")?;
            let hash: String = row.get(4).map_err(|_| "同步摘要无效")?;
            let groups: Vec<DailyGroup> =
                serde_json::from_str(&raw).map_err(|_| "同步记录格式无效，请重建索引")?;
            if key.len() != 64
                || !key.bytes().all(|b| b.is_ascii_hexdigit())
                || hash != format!("{:x}", Sha256::digest(&raw))
                || groups.iter().any(|g| {
                    g.model.as_deref() != model_name(g.model.as_deref())
                        || (g.day != "unknown" && g.day.parse::<chrono::NaiveDate>().is_err())
                })
            {
                return Err("同步记录校验失败，请重建索引".into());
            }
            let value = json!({"scope":state.config.id,"session_key":key,"agent":agent,
                "version":version,"groups":serde_json::to_string(&groups).map_err(|_|"同步记录格式无效")?});
            batch.body.push_str(&value.to_string());
            batch.body.push('\n');
            batch
                .entries
                .push((key, version, agent, source.authorization_revision));
            if batch.entries.len() == 128 || batch.body.len() > 1024 * 1024 {
                break;
            }
        }
        Ok((!batch.entries.is_empty()).then_some(batch))
    }

    pub fn report_export_error(&self, reason: String) {
        if let Ok(cache) = self.cache()
            && let Ok(mut state) = cache.inner.lock()
            && state.config.settings.clickhouse.is_some()
        {
            state.sync_error = Some(reason);
        }
    }

    pub fn export_allowed(&self, batch: &Batch) -> bool {
        let Ok(active) = self.active_sources() else {
            return false;
        };
        batch.entries.iter().all(|(_, _, agent, grant)| {
            active
                .iter()
                .any(|s| s.enabled && &s.agent_id == agent && s.authorization_revision == *grant)
        }) && self
            .storage
            .as_ref()
            .and_then(|cache| cache.inner.lock().ok())
            .is_some_and(|s| s.config.revision == batch.revision)
    }

    pub fn finish_export(&self, batch: &Batch, problem: Option<String>) -> Result<(), String> {
        if !self.export_allowed(batch) {
            return Err("原生授权或同步目标已变化".into());
        }
        let mut state = self.cache()?.inner.lock().map_err(|_| "同步队列不可用")?;
        if state.config.revision != batch.revision {
            return Err("同步目标已变化".into());
        }
        if problem.is_none() {
            let db = state.db.as_mut().ok_or("缓存不可用")?;
            let tx = db.transaction().map_err(|_| "保存同步进度失败")?;
            for (key, v, _, _) in &batch.entries {
                tx.execute(
                    "UPDATE queue SET payload=NULL WHERE session_key=?1 AND version=?2",
                    params![key, v],
                )
                .map_err(|_| "保存同步进度失败")?;
            }
            tx.commit().map_err(|_| "保存同步进度失败")?;
            state.last_sync = Some(now());
        }
        state.sync_error = problem;
        Ok(())
    }
}
