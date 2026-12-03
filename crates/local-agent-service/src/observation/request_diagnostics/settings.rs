use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

const MIB: i64 = 1024 * 1024;
const DEFAULT_MIB: u32 = 32;
const DEFAULT_REQUESTS: u32 = 1_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CaptureSettings {
    pub enabled: bool,
    pub max_mib: u32,
    pub max_requests: u32,
}

impl CaptureSettings {
    pub fn validate(self) -> Result<(), String> {
        if !(1..=256).contains(&self.max_mib) || !(1..=5_000).contains(&self.max_requests) {
            return Err("正文容量须为 1 至 256 MiB，请求数须为 1 至 5,000 条".into());
        }
        Ok(())
    }

    fn max_bytes(self) -> i64 {
        i64::from(self.max_mib) * MIB
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Saved {
    pub store_id: String,
    pub revision: i64,
    pub value: CaptureSettings,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Update {
    pub(super) store_id: String,
    pub(super) expected_revision: i64,
    pub(super) value: CaptureSettings,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Status {
    #[serde(flatten)]
    saved: Saved,
    used_bytes: i64,
    used_requests: u32,
}

pub(super) fn initialize(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS capture_settings (
             id INTEGER PRIMARY KEY CHECK (id=1), store_id TEXT NOT NULL,
             revision INTEGER NOT NULL, enabled INTEGER NOT NULL,
             max_mib INTEGER NOT NULL, max_requests INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS capture_exclusion (connection TEXT PRIMARY KEY) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS exchange_retained_body
             ON exchange(request_id, length(CAST(body AS BLOB)), expires_at)
             WHERE body IS NOT NULL;",
    )?;
    db.execute(
        "INSERT OR IGNORE INTO capture_settings(id,store_id,revision,enabled,max_mib,max_requests)
         VALUES (1,?1,0,1,?2,?3)",
        params![
            uuid::Uuid::new_v4().to_string(),
            DEFAULT_MIB,
            DEFAULT_REQUESTS
        ],
    )?;
    Ok(())
}

pub(super) fn read(db: &Connection) -> rusqlite::Result<Saved> {
    db.query_row(
        "SELECT store_id,revision,enabled,max_mib,max_requests FROM capture_settings WHERE id=1",
        [],
        |row| {
            Ok(Saved {
                store_id: row.get(0)?,
                revision: row.get(1)?,
                value: CaptureSettings {
                    enabled: row.get(2)?,
                    max_mib: row.get(3)?,
                    max_requests: row.get(4)?,
                },
            })
        },
    )
}

pub(super) fn write(db: &Connection, value: CaptureSettings) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE capture_settings SET revision=revision+1,enabled=?1,max_mib=?2,max_requests=?3 WHERE id=1",
        params![value.enabled, value.max_mib, value.max_requests],
    )?;
    Ok(())
}

fn usage(db: &Connection, now: i64) -> rusqlite::Result<(i64, u32)> {
    db.query_row(
        "SELECT coalesce(SUM(bytes),0), COUNT(*) FROM (
             SELECT SUM(length(CAST(body AS BLOB))) AS bytes
             FROM exchange WHERE body IS NOT NULL AND expires_at>?1 GROUP BY request_id
         )",
        [now],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

pub(super) fn status(db: &Connection, now: i64) -> rusqlite::Result<Status> {
    let saved = read(db)?;
    let (used_bytes, used_requests) = usage(db, now)?;
    Ok(Status {
        saved,
        used_bytes,
        used_requests,
    })
}

pub(super) fn expire(db: &Connection, now: i64) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE exchange SET body=NULL,body_state='expired' WHERE body IS NOT NULL AND expires_at<=?1",
        [now],
    )?;
    Ok(())
}

pub(super) fn enforce(db: &Connection, value: CaptureSettings, now: i64) -> rusqlite::Result<()> {
    let (bytes, requests) = usage(db, now)?;
    let max_bytes = value.max_bytes();
    if bytes <= max_bytes && requests <= value.max_requests {
        return Ok(());
    }
    expire(db, now)?;
    // Budget entire logical requests together, including every upstream attempt.
    // The first exchange keeps a late stream response from making an old request recent.
    db.execute(
        "WITH sizes AS (
             SELECT sample.request_id, SUM(length(CAST(sample.body AS BLOB))) AS bytes,
                 (SELECT MIN(first.rowid) FROM exchange AS first
                  WHERE first.request_id=sample.request_id) AS first_row
             FROM exchange AS sample WHERE sample.body IS NOT NULL
             GROUP BY sample.request_id
         ), ranked AS (
             SELECT request_id,
                 row_number() OVER newest AS position,
                 sum(bytes) OVER newest AS running_bytes
             FROM sizes WHERE bytes<=?1
             WINDOW newest AS (ORDER BY first_row DESC ROWS UNBOUNDED PRECEDING)
         )
         UPDATE exchange SET body=NULL,body_state='capacity',expires_at=NULL
         WHERE body IS NOT NULL AND request_id IN (
             SELECT request_id FROM ranked WHERE position>?2 OR running_bytes>?1
             UNION ALL SELECT request_id FROM sizes WHERE bytes>?1
         )",
        params![max_bytes, value.max_requests],
    )?;
    Ok(())
}
