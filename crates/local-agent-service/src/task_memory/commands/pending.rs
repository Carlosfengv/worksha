//! Only identifiers and hashes survive a restart. A pending row is never
//! permission to use a model, or evidence that its source text still exists.
use super::*;
use rusqlite::{Connection, params};

pub(in crate::task_memory) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS task_memory_pending(
        key TEXT PRIMARY KEY, identity TEXT NOT NULL, project TEXT NOT NULL,
        agent TEXT NOT NULL, signature TEXT NOT NULL, at INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS task_memory_pending_source ON task_memory_pending(identity);
    CREATE INDEX IF NOT EXISTS task_memory_pending_signature ON task_memory_pending(signature);
    CREATE TABLE IF NOT EXISTS task_memory_closed_decisions(
        signature TEXT PRIMARY KEY, through INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE TRIGGER IF NOT EXISTS task_memory_pending_processed AFTER INSERT ON task_memory_excluded
        BEGIN DELETE FROM task_memory_pending WHERE key=NEW.key; END;
    CREATE TRIGGER IF NOT EXISTS task_memory_pending_private AFTER INSERT ON task_memory_temporary
        BEGIN DELETE FROM task_memory_pending WHERE identity=NEW.identity; END;";

fn signature(project: &str, value: &str, at: Option<&str>) -> String {
    let fingerprint = maintenance::decision_key(value, at);
    format!(
        "{:x}",
        Sha256::digest(json!([project, fingerprint]).to_string())
    )
}

// A forgotten or superseded decision must not be recreated from another
// occurrence, even in a session that has never been opened. Future requests
// to remember the same value are independent.
fn close(db: &Connection, signature: &str, through: i64) -> Result<()> {
    db.execute(
        "INSERT INTO task_memory_closed_decisions(signature,through) VALUES(?1,?2)
         ON CONFLICT(signature) DO UPDATE SET through=max(through,excluded.through)",
        params![signature, through],
    )
    .map_err(|_| unavailable())?;
    db.execute(
        "DELETE FROM task_memory_pending WHERE signature=?1 AND at<=?2",
        params![signature, through],
    )
    .map_err(|_| unavailable())?;
    Ok(())
}

pub(in crate::task_memory) fn retire(db: &Connection, task: &Task) -> Result<()> {
    let now = chrono::Utc::now().timestamp_millis();
    for entry in task
        .entries
        .iter()
        .filter(|e| e.author == "用户" && e.kind == Kind::Decision)
    {
        let raw = command_text(&entry.text, "opencode");
        let value = match parse(raw) {
            Some(Intent::Remember(text)) => text,
            _ => raw,
        };
        close(
            db,
            &signature(&task.project_id, value, entry.at.as_deref()),
            now,
        )?;
    }
    Ok(())
}

pub(super) fn completed(
    db: &Connection,
    source: &Source,
    row: &Candidate,
    value: &str,
) -> Result<()> {
    let through = chrono::Utc::now()
        .timestamp_millis()
        .max(timestamp(row).ok_or_else(changed)?);
    close(
        db,
        &signature(&source.project_id, value, row.at.as_deref()),
        through,
    )
}

pub(in crate::task_memory) fn retain(
    db: &Connection,
    config: &Config,
    enabled: bool,
) -> Result<()> {
    db.execute(
        "DELETE FROM task_memory_pending WHERE project=?1 AND
        (?2=0 OR agent NOT IN (SELECT value FROM json_each(?3)))",
        params![
            config.project_id,
            enabled && config.chat_commands,
            json!(config.agents).to_string()
        ],
    )
    .map_err(|_| unavailable())?;
    Ok(())
}

// Called only under the publication lock after checking a live grant. Never
// infer new pending operations from timestamps while automation is paused.
pub(in crate::task_memory) fn observe(
    db: &Connection,
    ctx: &Context<'_>,
    rule: &Rule,
    rows: &[Candidate],
) -> Result<()> {
    let Some(since) = rule.since else {
        return Ok(());
    };
    for row in rows {
        let Some(source) = ctx.sources.get(&row.session_id) else {
            continue;
        };
        let Some(at) = timestamp(row).filter(|at| *at > since) else {
            continue;
        };
        let Some(text) = recoverable(source, rule, row) else {
            continue;
        };
        let sig = signature(&source.project_id, text, row.at.as_deref());
        if contains(db, source, row)? || processed(db, &row.key)? {
            continue;
        }
        db.execute(
            "INSERT OR IGNORE INTO task_memory_pending(key,identity,project,agent,signature,at)
             SELECT ?1,?2,?3,?4,?5,?6
             WHERE NOT EXISTS (SELECT 1 FROM task_memory_closed_decisions WHERE signature=?5 AND through>=?6)
               AND NOT EXISTS (SELECT 1 FROM task_memory_v1 t, json_each(t.document,'$.entries') e
                               WHERE json_extract(e.value,'$.key')=?1)",
            params![row.key,source.identity,source.project_id,source.agent,sig,at],
        ).map_err(|_| unavailable())?;
    }
    Ok(())
}

pub(in crate::task_memory) fn sources(ctx: &Context<'_>) -> Result<Vec<Value>> {
    let db = store::open(ctx.state)?;
    let mut query = db
        .prepare("SELECT DISTINCT identity FROM task_memory_pending")
        .map_err(|_| unavailable())?;
    let ids = query
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| unavailable())?
        .collect::<rusqlite::Result<HashSet<_>>>()
        .map_err(|_| unavailable())?;
    let mut sources: Vec<_> = ctx
        .sources
        .values()
        .filter(|s| !s.temporary && ids.contains(&s.identity))
        .collect();
    sources.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
    Ok(sources
        .into_iter()
        .map(|s| json!({"id":s.id,"agent":s.agent,"projectId":s.project_id,"title":s.title}))
        .collect())
}

pub(super) fn token(ctx: &Context<'_>, rule: &Rule, row: &Candidate) -> String {
    // Candidate keys already bind source identity, event, turn, timestamp and text.
    format!(
        "{:x}",
        Sha256::digest(json!([ctx.scope, rule.id, row.key]).to_string())
    )
}

pub(super) fn contains(db: &Connection, source: &Source, row: &Candidate) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_memory_pending WHERE key=?1 AND identity=?2)",
        params![row.key, source.identity],
        |r| r.get(0),
    )
    .map_err(|_| unavailable())
}

pub(super) fn offers(
    ctx: &Context<'_>,
    source: &Source,
    rule: &Rule,
    rows: &[Candidate],
    active: bool,
    complete: bool,
) -> Result<Vec<Value>> {
    let db = store::open(ctx.state)?;
    if active {
        observe(&db, ctx, rule, rows)?;
    }
    let mut query = db
        .prepare("SELECT key FROM task_memory_pending WHERE identity=?1")
        .map_err(|_| unavailable())?;
    let mut markers = query
        .query_map([&source.identity], |row| row.get::<_, String>(0))
        .map_err(|_| unavailable())?
        .collect::<rusqlite::Result<HashSet<_>>>()
        .map_err(|_| unavailable())?;
    if markers.is_empty() {
        return Ok(vec![]);
    }
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for row in rows.iter().rev() {
        if !markers.contains(&row.key) {
            continue;
        }
        let Some(text) = recoverable(source, rule, row) else {
            if !complete {
                db.execute("DELETE FROM task_memory_pending WHERE key=?1", [&row.key])
                    .map_err(|_| unavailable())?;
            }
            continue;
        };
        markers.remove(&row.key);
        if !seen.insert(maintenance::decision_key(text, row.at.as_deref())) {
            continue;
        }
        let retrying = active
            && ctx
                .state
                .readonly
                .memory_automation
                .recovery
                .scheduled(rule, &row.key);
        items.push(json!({"text":text,"at":row.at,"token":token(ctx,rule,row),"eventId":row.event_id,"retrying":retrying}));
    }
    // Never infer deletion from missing pages or a truncated native read.
    if complete {
        let last = rows.iter().filter_map(timestamp).max().unwrap_or_default();
        for key in markers {
            db.execute(
                "DELETE FROM task_memory_pending WHERE key=?1 AND at<=?2",
                params![key, last],
            )
            .map_err(|_| unavailable())?;
        }
    }
    Ok(items)
}
