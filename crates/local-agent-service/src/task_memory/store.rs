use super::*;
use local_agent_core::StoreConnection;
use rusqlite::{OptionalExtension, params};

pub(super) const MAX_TASKS: usize = 2048;

// A project-wide pause follows the task through edits. Keep it separate from
// the content version, explicit sharing and per-service ratings. A new stamp
// on either transition prevents a stale tab from undoing a later decision.
#[derive(Clone, Default, PartialEq, Serialize)]
pub(super) struct AutomaticUse {
    pub paused: bool,
    stamp: Option<String>,
}

// The cache has no authority over task lifetime. Invalidate it in the
// same transaction for every write path, including organizer replacements.
pub(super) const VECTOR_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS task_memory_feedback(
        task_id TEXT NOT NULL, revision INTEGER NOT NULL, version TEXT NOT NULL,
        session TEXT NOT NULL, identity TEXT NOT NULL, helpful INTEGER NOT NULL CHECK(helpful IN (0,1)),
        token TEXT NOT NULL, rated_at TEXT NOT NULL,
        PRIMARY KEY(task_id,version)
    ) WITHOUT ROWID;
    CREATE TRIGGER IF NOT EXISTS task_memory_feedback_remove AFTER DELETE ON task_memory_v1
        BEGIN DELETE FROM task_memory_feedback WHERE task_id=OLD.id; END;
    CREATE TRIGGER IF NOT EXISTS task_memory_feedback_edit AFTER UPDATE ON task_memory_v1
        BEGIN DELETE FROM task_memory_feedback WHERE task_id=OLD.id; END;
    CREATE TABLE IF NOT EXISTS task_memory_aliases(
        task_id TEXT PRIMARY KEY NOT NULL, revision INTEGER NOT NULL, words TEXT NOT NULL
    ) WITHOUT ROWID;
    CREATE TRIGGER IF NOT EXISTS task_memory_alias_remove AFTER DELETE ON task_memory_v1
        BEGIN DELETE FROM task_memory_aliases WHERE task_id=OLD.id; END;
    CREATE TRIGGER IF NOT EXISTS task_memory_alias_edit AFTER UPDATE ON task_memory_v1
        BEGIN DELETE FROM task_memory_aliases WHERE task_id=OLD.id; END;
    CREATE TABLE IF NOT EXISTS task_memory_vectors(
        task_id TEXT PRIMARY KEY NOT NULL,
        signature BLOB NOT NULL,
        payload BLOB NOT NULL
    ) WITHOUT ROWID;
    CREATE TRIGGER IF NOT EXISTS task_memory_vector_remove AFTER DELETE ON task_memory_v1
        BEGIN DELETE FROM task_memory_vectors WHERE task_id=OLD.id; END;
    CREATE TRIGGER IF NOT EXISTS task_memory_vector_edit AFTER UPDATE ON task_memory_v1
        BEGIN DELETE FROM task_memory_vectors WHERE task_id=OLD.id; END;";

pub(super) const REMOVE_TEMPORARY: &str = "
    DELETE FROM task_memory_vectors WHERE task_id IN (
        SELECT t.id FROM task_memory_v1 t, json_each(t.document,'$.origins') o
        WHERE o.value=?1
    )";

// Created only after explicit plugin activation. Keep the schema private to the host.
pub(super) fn open(state: &AppState) -> Result<StoreConnection<'_>> {
    let db = state.store.connection().map_err(|_| unavailable())?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_memory_v1(
            id TEXT PRIMARY KEY NOT NULL, revision INTEGER NOT NULL,
            updated_at TEXT NOT NULL, document TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS task_memory_rules(
            project TEXT PRIMARY KEY NOT NULL, document TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS task_memory_continuity(
            project TEXT PRIMARY KEY NOT NULL, rule_id TEXT NOT NULL, stamp TEXT NOT NULL,
            plugins TEXT NOT NULL CHECK(json_valid(plugins))
        ) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS task_memory_automatic_use(
            task_id TEXT PRIMARY KEY NOT NULL, paused INTEGER NOT NULL CHECK(paused IN (0,1)),
            stamp TEXT NOT NULL
        ) WITHOUT ROWID;
        CREATE TRIGGER IF NOT EXISTS task_memory_automatic_use_remove AFTER DELETE ON task_memory_v1
            BEGIN DELETE FROM task_memory_automatic_use WHERE task_id=OLD.id; END;
        CREATE TABLE IF NOT EXISTS task_memory_temporary(identity TEXT PRIMARY KEY NOT NULL);
        CREATE TABLE IF NOT EXISTS task_memory_excluded(key TEXT PRIMARY KEY NOT NULL);",
    )
    .map_err(|_| unavailable())?;
    db.execute_batch(commands::pending::SCHEMA)
        .map_err(|_| unavailable())?;
    db.execute_batch(VECTOR_SCHEMA).map_err(|_| unavailable())?;
    Ok(db)
}

pub(super) fn temporary(state: &AppState) -> Result<HashSet<String>> {
    let db = open(state)?;
    let mut stmt = db
        .prepare("SELECT identity FROM task_memory_temporary")
        .map_err(|_| unavailable())?;
    stmt.query_map([], |r| r.get(0))
        .map_err(|_| unavailable())?
        .collect::<rusqlite::Result<_>>()
        .map_err(|_| unavailable())
}

pub(super) fn mark_temporary(state: &AppState, source: &Source) -> Result<()> {
    let db = open(state)?;
    let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
    tx.execute(
        "INSERT OR IGNORE INTO task_memory_temporary(identity) VALUES(?)",
        [&source.identity],
    )
    .map_err(|_| unavailable())?;
    tx.execute(REMOVE_TEMPORARY, [&source.identity])
        .map_err(|_| unavailable())?;
    tx.execute(
        "DELETE FROM task_memory_feedback WHERE identity=?1 OR task_id IN (
         SELECT t.id FROM task_memory_v1 t, json_each(t.document,'$.origins') o WHERE o.value=?1
        )",
        [&source.identity],
    )
    .map_err(|_| unavailable())?;
    tx.execute(
        "DELETE FROM task_memory_aliases WHERE task_id IN (
            SELECT t.id FROM task_memory_v1 t, json_each(t.document,'$.origins') o WHERE o.value=?1
        )",
        [&source.identity],
    )
    .map_err(|_| unavailable())?;
    automatic::manual_change(state, &source.project_id)?;
    tx.commit().map_err(|_| unavailable())
}

pub(super) fn get(state: &AppState, id: &str, revision: u32) -> Result<Task> {
    get_from(&open(state)?, id, revision)
}

fn document(r: &rusqlite::Row<'_>) -> rusqlite::Result<(String, AutomaticUse)> {
    Ok((
        r.get(0)?,
        AutomaticUse {
            paused: r.get::<_, Option<bool>>(1)?.unwrap_or(false),
            stamp: r.get(2)?,
        },
    ))
}

fn decode((raw, auto_use): (String, AutomaticUse)) -> Result<Task> {
    let mut task: Task = serde_json::from_str(&raw).map_err(|_| unavailable())?;
    if task
        .outline
        .as_ref()
        .is_none_or(|o| o.missing_progress(&task))
    {
        task.outline = Some(handoff::Outline::build(&task));
    }
    task.auto_use = auto_use;
    Ok(task)
}

pub(super) fn get_from(db: &StoreConnection<'_>, id: &str, revision: u32) -> Result<Task> {
    let raw = db
        .query_row(
            "SELECT document, u.paused, u.stamp FROM task_memory_v1 t
             LEFT JOIN task_memory_automatic_use u ON u.task_id=t.id WHERE t.id=? AND t.revision=?",
            params![id, revision],
            document,
        )
        .optional()
        .map_err(|_| unavailable())?
        .ok_or_else(changed)?;
    let task = decode(raw)?;
    if task.id != id || task.revision != revision {
        return Err(changed());
    }
    Ok(task)
}

pub(super) fn tasks(state: &AppState) -> Result<Vec<Task>> {
    tasks_from(state, None)
}

pub(super) fn tasks_from(state: &AppState, source: Option<&str>) -> Result<Vec<Task>> {
    let docs = {
        let db = open(state)?;
        let mut statement = db
            .prepare("SELECT document, u.paused, u.stamp FROM task_memory_v1 t
                LEFT JOIN task_memory_automatic_use u ON u.task_id=t.id
                WHERE ?1 IS NULL OR EXISTS (SELECT 1 FROM json_each(document, '$.origins') WHERE key=?1)
                ORDER BY updated_at DESC, id")
            .map_err(|_| unavailable())?;
        statement
            .query_map([source], document)
            .map_err(|_| unavailable())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| unavailable())?
    };
    docs.into_iter().map(decode).collect()
}

pub(super) fn set_automatic_use(
    ctx: &Context<'_>,
    id: &str,
    revision: u32,
    stamp: Option<String>,
    paused: bool,
) -> ApiResult {
    if !paused {
        ctx.evidence(&ctx.checked(id, revision)?)?;
    }
    ctx.publish(|| {
        let task = ctx.checked(id, revision)?;
        if task.auto_use.stamp != stamp
            || task.auto_use.paused == paused
            || task.review == Some(decisions::Review::Withdrawn)
            || !task.has_current_user()
        {
            return Err(changed());
        }
        let next = AutomaticUse {
            paused,
            stamp: Some(Uuid::new_v4().to_string()),
        };
        let db = open(ctx.state)?;
        let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
        tx.execute(
            "INSERT OR REPLACE INTO task_memory_automatic_use(task_id,paused,stamp) VALUES (?,?,?)",
            params![id, paused, next.stamp],
        )
        .map_err(|_| unavailable())?;
        automatic::manual_change(ctx.state, &task.project_id)?;
        tx.commit().map_err(|_| unavailable())?;
        json_value(json!(next))
    })
}

// Rebuild on every write, including edits, in the same row and transaction.
// Older databases remain readable and gain the projection on the next save.
pub(super) fn encode(task: &Task) -> Result<String> {
    #[derive(Serialize)]
    struct Stored<'a> {
        #[serde(flatten)]
        task: &'a Task,
        outline: handoff::Outline,
    }
    serde_json::to_string(&Stored {
        task,
        outline: handoff::Outline::build(task),
    })
    .map_err(|_| unavailable())
}

pub(super) fn save(state: &AppState, task: &Task) -> Result<()> {
    let raw = encode(task)?;
    let db = open(state)?;
    let n = if task.revision == 1 {
        db.execute(
            "INSERT INTO task_memory_v1(id, revision, updated_at, document)
         SELECT ?1, ?2, ?3, ?4 WHERE (SELECT count(*) FROM task_memory_v1) < ?5
         ON CONFLICT(id) DO NOTHING",
            params![
                task.id,
                task.revision,
                task.updated_at,
                raw,
                MAX_TASKS as i64
            ],
        )
    } else {
        db.execute(
            "UPDATE task_memory_v1 SET revision=?2, updated_at=?3, document=?4
         WHERE id=?1 AND revision=?2-1",
            params![task.id, task.revision, task.updated_at, raw],
        )
    }
    .map_err(|_| unavailable())?;
    if n != 1 {
        return Err(if task.revision == 1 {
            error(format!(
                "任务已存在或已达到 {MAX_TASKS} 项上限，请刷新列表核对。"
            ))
        } else {
            changed()
        });
    }
    Ok(())
}

pub(super) fn exclude(tx: &rusqlite::Transaction<'_>, key: &str) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO task_memory_excluded(key) VALUES(?)",
        [key],
    )
    .map_err(|_| unavailable())?;
    Ok(())
}

pub(super) fn forget(state: &AppState, id: &str, revision: u32) -> Result<()> {
    let task = get(state, id, revision)?;
    let db = open(state)?;
    let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
    automatic::manual_change(state, &task.project_id)?;
    remove(&tx, &task)?;
    tx.commit().map_err(|_| unavailable())
}

pub(super) fn remove(tx: &rusqlite::Transaction<'_>, task: &Task) -> Result<()> {
    commands::pending::retire(tx, task)?;
    for entry in &task.entries {
        exclude(tx, &entry.key)?;
    }
    let count = tx
        .execute(
            "DELETE FROM task_memory_v1 WHERE id=?1 AND revision=?2",
            params![task.id, task.revision],
        )
        .map_err(|_| unavailable())?;
    if count == 1 { Ok(()) } else { Err(changed()) }
}
