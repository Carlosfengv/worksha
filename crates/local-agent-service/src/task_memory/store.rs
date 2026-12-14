use super::*;
use local_agent_core::StoreConnection;
use rusqlite::{OptionalExtension, params};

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
        CREATE TABLE IF NOT EXISTS task_memory_excluded(key TEXT PRIMARY KEY NOT NULL);",
    )
    .map_err(|_| unavailable())?;
    Ok(db)
}

pub(super) fn get(state: &AppState, id: &str, revision: u32) -> Result<Task> {
    let raw: String = open(state)?
        .query_row(
            "SELECT document FROM task_memory_v1 WHERE id=? AND revision=?",
            params![id, revision],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| unavailable())?
        .ok_or_else(changed)?;
    let task: Task = serde_json::from_str(&raw).map_err(|_| unavailable())?;
    if task.id != id || task.revision != revision {
        return Err(changed());
    }
    Ok(task)
}

pub(super) fn tasks(state: &AppState) -> Result<Vec<Task>> {
    let docs = {
        let db = open(state)?;
        let mut statement = db
            .prepare("SELECT document FROM task_memory_v1 ORDER BY updated_at DESC, id")
            .map_err(|_| unavailable())?;
        statement
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|_| unavailable())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| unavailable())?
    };
    docs.iter()
        .map(|raw| serde_json::from_str(raw).map_err(|_| unavailable()))
        .collect()
}

pub(super) fn save(state: &AppState, task: &Task) -> Result<()> {
    let raw = serde_json::to_string(task).map_err(|_| unavailable())?;
    let db = open(state)?;
    let sql = if task.revision == 1 {
        "INSERT INTO task_memory_v1(id, revision, updated_at, document)
         SELECT ?1, ?2, ?3, ?4 WHERE (SELECT count(*) FROM task_memory_v1) < 500
         ON CONFLICT(id) DO NOTHING"
    } else {
        "UPDATE task_memory_v1 SET revision=?2, updated_at=?3, document=?4
         WHERE id=?1 AND revision=?2-1"
    };
    let n = db
        .execute(sql, params![task.id, task.revision, task.updated_at, raw])
        .map_err(|_| unavailable())?;
    if n != 1 {
        return Err(if task.revision == 1 {
            error("任务已存在或已达到 500 项上限，请刷新列表核对。".into())
        } else {
            changed()
        });
    }
    Ok(())
}

pub(super) fn forget(state: &AppState, id: &str, revision: u32) -> Result<()> {
    let task = get(state, id, revision)?;
    let db = open(state)?;
    let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
    automatic::manual_change(state, &task.project_id)?;
    for entry in task.entries {
        tx.execute(
            "INSERT OR IGNORE INTO task_memory_excluded(key) VALUES(?)",
            [entry.key],
        )
        .map_err(|_| unavailable())?;
    }
    let count = tx
        .execute(
            "DELETE FROM task_memory_v1 WHERE id=?1 AND revision=?2",
            params![id, revision],
        )
        .map_err(|_| unavailable())?;
    if count == 1 {
        tx.commit().map_err(|_| unavailable())
    } else {
        Err(changed())
    }
}
