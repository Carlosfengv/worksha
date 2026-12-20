//! Disposable native usage statistics. Only a freshly authorized source scan
//! can attach a saved summary to a session. The database is never a catalog.
use super::{
    CallSummary, IndexedFile, NativeSessions, Usage,
    source_plugins::{SourceContext, SourceScan},
};
use crate::model_usage::{UsageQuery, UsageReport, UsageTotals};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    fs::OpenOptions,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::{Arc, Mutex},
};
mod query;
#[cfg(test)]
mod tests;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SessionUsage {
    cumulative: Usage,
    groups: Vec<Group>,
}

// The ordinal points into the current authorized file. No session ID or
// provider name needs to go into the database.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    model: Option<String>,
    product: Option<String>,
    provider_key: String,
    latest: usize,
    first_at: Option<DateTime<Utc>>,
    last_at: Option<DateTime<Utc>>,
    totals: UsageTotals,
}

fn model_calls(file: &IndexedFile) -> impl Iterator<Item = (usize, &CallSummary)> {
    file.calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == "model")
}

fn fingerprint(file: &IndexedFile) -> Option<Vec<u8>> {
    // Use the same immutable generation as the JSONL reader, including each
    // subagent. A warm restart need not re-encode a long history of calls.
    // Bump the cache version if parsing or attribution rules change.
    if matches!(file.agent.as_str(), "claude" | "codex") {
        let generation = serde_json::to_vec(&(
            file.stamp,
            &file.subagents,
            file.segments.as_ref(),
            &file.summary.id,
            &file.summary.usage,
            file.calls.len(),
            file.summary.model_calls,
        ))
        .ok()?;
        return Some(Sha256::digest(generation).to_vec());
    }
    // Database sources can update individual messages in place. Hash the
    // ordered model inputs, independently of the database file timestamp.
    let mut digest = Sha256::new();
    let mut buf = serde_json::to_vec(&(&file.summary.id, &file.summary.usage)).ok()?;
    digest.update(&buf);
    for (index, c) in model_calls(file) {
        buf.clear();
        serde_json::to_writer(
            &mut buf,
            &(
                index,
                &c.id,
                &c.agent_id,
                &c.agent_product_id,
                &c.model,
                &c.provider,
                &c.timestamp,
                &c.usage,
            ),
        )
        .ok()?;
        digest.update(&buf);
    }
    Some(digest.finalize().to_vec())
}

impl SessionUsage {
    pub(super) fn daily_totals(
        &self,
    ) -> impl Iterator<Item = (Option<chrono::NaiveDate>, Option<&str>, usize, &Usage)> {
        self.groups.iter().map(|group| {
            let (calls, usage) = group.totals.attempts_and_usage();
            (
                group.first_at.map(|t| t.date_naive()),
                group.model.as_deref(),
                calls,
                usage,
            )
        })
    }

    pub(super) fn matches_model(&self, matches: impl Fn(Option<&str>) -> bool) -> bool {
        self.groups
            .iter()
            .any(|group| matches(group.model.as_deref()))
    }

    fn build(file: &IndexedFile) -> Self {
        let mut groups = BTreeMap::new();
        let mut seen = HashSet::new();
        let unknown = Usage::default();
        let unpriced = crate::provider_cost::Cost::unknown("native_price_unconfirmed");
        for (index, call) in model_calls(file) {
            if !seen.insert(&call.id) {
                continue;
            }
            let at = call
                .timestamp
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.to_utc());
            let key = (
                &call.agent_product_id,
                &call.provider,
                &call.model,
                at.map(|t| t.date_naive()),
            );
            let group = groups.entry(key).or_insert_with(|| Group {
                model: call.model.clone(),
                product: call.agent_product_id.clone(),
                provider_key: crate::model_usage::provider_identity(
                    call.provider.as_deref(),
                    None,
                    None,
                ),
                latest: index,
                first_at: at,
                last_at: at,
                totals: UsageTotals::default(),
            });
            group.first_at = group.first_at.min(at);
            // Equal instants select the first call. Undated groups select the last.
            if at.is_none() || at > group.last_at {
                group.last_at = at;
                group.latest = index;
            }
            group
                .totals
                .add(call.usage.as_ref().unwrap_or(&unknown), &unpriced);
        }
        Self {
            cumulative: file.summary.usage.clone(),
            groups: {
                let mut groups: Vec<_> = groups.into_values().collect();
                groups.sort_unstable_by_key(|g| g.latest);
                groups
            },
        }
    }
}

struct CachedReport {
    filter: UsageQuery,
    revision: u64,
    created: DateTime<Utc>,
    expires: DateTime<Utc>,
    report: Arc<UsageReport>,
}

pub(super) struct Store {
    db: Mutex<Connection>,
    reports: Mutex<VecDeque<CachedReport>>,
    #[cfg(test)]
    hits: std::sync::atomic::AtomicUsize,
}

impl NativeSessions {
    /// A failed cache open must not disable read-only observation.
    pub fn with_usage_cache(mut self, directory: &Path) -> Self {
        self.usage_store = Store::open(directory);
        self.storage = Some(super::storage::Cache::open(directory));
        if let (Some(usage), Some(cache)) = (&self.usage_store, &self.storage) {
            usage.set_limit(cache.max_mib());
        }
        if let Some(cache) = &self.storage
            && let Ok(sources) = self.sources()
        {
            for source in sources.iter().filter(|s| !s.enabled) {
                cache.forget(&source.agent_id);
            }
        }
        if let Some(store) = &self.usage_store {
            if let Ok(state) = self.lock() {
                for source in &state.sources {
                    if !source.enabled {
                        store.forget(&source.agent_id);
                    }
                }
            }
        } else {
            eprintln!("原生用量缓存不可用，将从已授权的会话索引统计");
        }
        self
    }
}

impl Store {
    pub(super) fn set_limit(&self, max_mib: u32) {
        if let Ok(db) = self.db.lock() {
            let max_bytes = u64::from(max_mib) * 1024 * 1024 / 6;
            let size = db
                .query_row(
                    "SELECT page_size*page_count FROM pragma_page_size(),pragma_page_count()",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or_default();
            if size > max_bytes as i64 {
                // This is a rebuildable statistics cache, never a source of truth.
                let _ = db.execute_batch(
                    "DELETE FROM session_usage_v1; VACUUM; PRAGMA wal_checkpoint(TRUNCATE);",
                );
            }
            let _ = super::storage::limit(&db, max_bytes);
        }
    }

    fn open(directory: &Path) -> Option<Self> {
        let path = directory.canonicalize().ok()?.join("native-usage.sqlite3");
        crate::providers::files::checked_path(&path).ok()?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.mode() & 0o077 != 0
            || meta.uid() != unsafe { libc::geteuid() }
        {
            return None;
        }
        drop(file);
        let db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .ok()?;
        db.busy_timeout(std::time::Duration::from_millis(100))
            .ok()?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA journal_size_limit=0; PRAGMA wal_autocheckpoint=128;
            PRAGMA trusted_schema=OFF;
            CREATE TABLE IF NOT EXISTS session_usage_v1(
                agent TEXT NOT NULL, file_key BLOB NOT NULL, fingerprint BLOB NOT NULL,
                summary TEXT NOT NULL, checksum BLOB NOT NULL, PRIMARY KEY(agent,file_key)
            ) WITHOUT ROWID;
            CREATE TEMP TABLE present(file_key BLOB PRIMARY KEY) WITHOUT ROWID;",
        )
        .ok()?;
        Some(Self {
            db: Mutex::new(db),
            reports: Mutex::default(),
            #[cfg(test)]
            hits: Default::default(),
        })
    }

    pub(super) fn forget(&self, agent: &str) {
        if let Ok(mut reports) = self.reports.lock() {
            reports.clear();
        }
        if let Ok(db) = self.db.lock()
            && db
                .execute("DELETE FROM session_usage_v1 WHERE agent=?1", [agent])
                .is_err()
        {
            eprintln!("原生用量缓存清理失败，已停止提供该来源的统计");
        }
    }

    fn read(
        &self,
        agent: &str,
        key: &[u8],
        input: &[u8],
        file: &IndexedFile,
    ) -> Option<SessionUsage> {
        let db = self.db.lock().ok()?;
        let (raw, checksum): (String, Vec<u8>) = db
            .prepare_cached(
                "SELECT summary,checksum FROM session_usage_v1
             WHERE agent=?1 AND file_key=?2 AND fingerprint=?3 AND octet_length(summary)<=4194304",
            )
            .ok()?
            .query_row(params![agent, key, input], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .ok()??;
        if Sha256::new()
            .chain_update(input)
            .chain_update(&raw)
            .finalize()[..]
            != checksum
        {
            return None;
        }
        let data: SessionUsage = serde_json::from_str(&raw).ok()?;
        for group in &data.groups {
            let call = file.calls.get(group.latest)?;
            if call.kind != "model"
                || call.model != group.model
                || call.agent_product_id != group.product
            {
                return None;
            }
        }
        #[cfg(test)]
        self.hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(data)
    }

    pub(super) fn index(&self, agent: &str, context: &SourceContext<'_>, scan: &mut SourceScan) {
        if scan.revision_delta == 0
            && !scan.files.is_empty()
            && scan.files.values().all(|f| f.model_usage.is_some())
        {
            return;
        }
        let mut keys = Vec::with_capacity(scan.files.len());
        let mut pending = vec![];
        for (path, file) in &mut scan.files {
            if context.check().is_err() {
                return;
            }
            let key = Sha256::digest(path.as_os_str().as_encoded_bytes());
            keys.push(key);
            if file.model_usage.is_some() {
                continue;
            }
            if file.summary.partial {
                file.model_usage = Some(Arc::new(SessionUsage::build(file)));
                continue;
            }
            let Some(input) = fingerprint(file) else {
                continue;
            };
            let data = self.read(agent, &key, &input, file).unwrap_or_else(|| {
                let data = SessionUsage::build(file);
                if let Ok(raw) = serde_json::to_string(&data)
                    && raw.len() <= 4 * 1024 * 1024
                {
                    let checksum = Sha256::new()
                        .chain_update(&input)
                        .chain_update(&raw)
                        .finalize();
                    pending.push((key, input, raw, checksum));
                }
                data
            });
            file.model_usage = Some(Arc::new(data));
        }
        let complete = scan.error.is_none() && scan.skipped == 0;
        let save = || -> rusqlite::Result<()> {
            let mut db = self.db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
            let tx = db.transaction()?;
            for (key, input, raw, checksum) in pending {
                tx.prepare_cached(
                    "INSERT OR REPLACE INTO session_usage_v1 VALUES(?1,?2,?3,?4,?5)",
                )?
                .execute(params![agent, &key[..], input, raw, &checksum[..]])?;
            }
            if complete {
                tx.execute("DELETE FROM present", [])?;
                for key in keys {
                    tx.prepare_cached("INSERT INTO present VALUES(?1)")?
                        .execute([&key[..]])?;
                }
                tx.execute(
                    "DELETE FROM session_usage_v1 WHERE agent=?1 AND file_key NOT IN present",
                    [agent],
                )?;
            }
            if context.check().is_err() {
                return Ok(());
            }
            tx.commit()
        };
        if save().is_err() {
            eprintln!("原生用量缓存未写入，当前统计仍来自已授权的会话索引");
        }
    }
}
