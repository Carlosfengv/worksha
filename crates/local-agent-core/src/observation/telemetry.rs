//! Session diagnostics have their own SQLite writer and authorization generation.
use crate::providers::files;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use subtle::ConstantTimeEq;

const DATABASE: &str = "diagnostics.sqlite3";
const AVAILABILITY: &str = "遥测存储暂不可用";
const TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const MAX_ROWS: i64 = 50_000;
const EVENT_LIMIT: i64 = 30;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetryAgent {
    #[default]
    Codex,
    Claude,
}

impl TelemetryAgent {
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }

    pub fn directory(self, root: &Path) -> PathBuf {
        root.join(match self {
            Self::Codex => "native-telemetry",
            Self::Claude => "claude-telemetry",
        })
    }
}

pub fn valid_session_id(agent: &str, id: &str) -> bool {
    match agent {
        "codex" | "claude" => uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id),
        "opencode" => {
            id.starts_with("ses")
                && (4..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
        }
        _ => false,
    }
}

#[derive(Clone, Default, Eq, PartialEq)]
pub struct Grant {
    pub revision: i64,
    pub port: Option<u16>,
    digest: Option<[u8; 32]>,
}
impl Grant {
    pub fn enabled(&self) -> bool {
        self.digest.is_some()
    }

    pub fn accepts(&self, token: &str) -> bool {
        valid_token(token)
            && self
                .digest
                .is_some_and(|expected| bool::from(expected.ct_eq(&token_digest(token))))
    }
}

pub fn token_digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn valid_token(token: &str) -> bool {
    token
        .strip_prefix("worksha-otlp-")
        .is_some_and(|secret| secret.len() == 64 && secret.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    HttpAttempt,
    ApiResponse,
    ApiError,
    WebsocketRequest,
    WebsocketFailed,
    StreamCompleted,
    StreamFailed,
    ToolDecision,
    ToolResult,
    ExecutionStarted,
    ExecutionSucceeded,
    ExecutionFailed,
    ExecutionInterrupted,
    StepStarted,
    FirstToken,
    ToolStarted,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Event {
    pub id: String,
    pub session_id: String,
    pub kind: EventKind,
    pub event_ms: Option<i64>,
    pub client_version: Option<String>,
    pub status_code: Option<u16>,
    pub attempt: Option<u32>,
    pub duration_ms: Option<u64>,
    pub ttft_ms: Option<u64>,
    pub success: Option<bool>,
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub tool: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    #[serde(flatten)]
    pub event: Event,
    pub received_ms: i64,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub records: u32,
    pub last_received_ms: Option<i64>,
}

pub struct Store(Connection);

fn unavailable<T>(_: T) -> &'static str {
    AVAILABILITY
}

impl Store {
    pub fn existing(directory: &Path) -> Result<Option<Self>, &'static str> {
        let path = directory.join(DATABASE);
        match fs::symlink_metadata(&path) {
            Ok(_) => Self::open_existing(&path).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(AVAILABILITY),
        }
    }

    pub fn existing_readonly(directory: &Path) -> Result<Option<Self>, &'static str> {
        let path = directory.join(DATABASE);
        match fs::symlink_metadata(&path) {
            Ok(_) => Self::open_existing_readonly(&path).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(AVAILABILITY),
        }
    }

    pub fn prepare(directory: &Path) -> Result<Self, &'static str> {
        files::checked_path(directory).map_err(unavailable)?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(directory) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(AVAILABILITY),
        }
        let path = directory.join(DATABASE);
        if !path.exists() {
            files::atomic_write_new_private(&path, b"").map_err(unavailable)?;
        }
        let db = Self::connection(&path)?;
        match Self::version(&db)? {
            0 => db
                .execute_batch(
                    "PRAGMA journal_mode=WAL;
                    BEGIN IMMEDIATE;
                    CREATE TABLE grant_state (
                        singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                        revision INTEGER NOT NULL CHECK(revision>=0),
                        port INTEGER,
                        digest BLOB
                    );
                    INSERT INTO grant_state(singleton,revision) VALUES(1,0);
                    CREATE TABLE log_events (
                        generation INTEGER NOT NULL,
                        id TEXT NOT NULL,
                        session_id TEXT NOT NULL,
                        received_ms INTEGER NOT NULL,
                        event_ms INTEGER,
                        value TEXT NOT NULL,
                        PRIMARY KEY(generation,id)
                    );
                    CREATE INDEX events_session ON log_events(generation,session_id,event_ms DESC,id);
                    CREATE INDEX events_retention ON log_events(received_ms);
                    CREATE TABLE log_batches (
                        generation INTEGER NOT NULL,
                        digest BLOB NOT NULL,
                        received_ms INTEGER NOT NULL,
                        rejected INTEGER NOT NULL,
                        PRIMARY KEY(generation,digest)
                    );
                    CREATE INDEX batches_retention ON log_batches(received_ms);
                    PRAGMA user_version=1;
                    COMMIT;",
                )
                .map_err(unavailable)?,
            1 => {}
            _ => return Err(AVAILABILITY),
        }
        Ok(Self(db))
    }

    fn open_existing(path: &Path) -> Result<Self, &'static str> {
        let db = Self::connection(path)?;
        if Self::version(&db)? != 1 {
            return Err(AVAILABILITY);
        }
        Ok(Self(db))
    }

    fn open_existing_readonly(path: &Path) -> Result<Self, &'static str> {
        let db = Self::connection_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        if Self::version(&db)? != 1 {
            return Err(AVAILABILITY);
        }
        Ok(Self(db))
    }

    fn version(db: &Connection) -> Result<i64, &'static str> {
        db.pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(unavailable)
    }

    fn connection(path: &Path) -> Result<Connection, &'static str> {
        Self::connection_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
    }

    fn connection_with_flags(path: &Path, flags: OpenFlags) -> Result<Connection, &'static str> {
        files::checked_path(path).map_err(unavailable)?;
        let db = Connection::open_with_flags(path, flags).map_err(unavailable)?;
        db.busy_timeout(Duration::from_millis(250))
            .map_err(unavailable)?;
        db.execute_batch("PRAGMA trusted_schema=OFF;")
            .map_err(unavailable)?;
        Ok(db)
    }

    pub fn grant(&self) -> Result<Grant, &'static str> {
        grant(&self.0)
    }

    pub fn expire(&mut self, now: i64) -> Result<(), &'static str> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        delete_expired(&tx, now).map_err(unavailable)?;
        tx.commit().map_err(unavailable)
    }

    /// A configured endpoint and its credential digest become active together.
    /// A revoke advances the revision even if writes with an older grant are queued.
    pub fn change(
        &mut self,
        expected: i64,
        enabled: Option<(u16, [u8; 32])>,
    ) -> Result<Grant, ChangeError> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| ChangeError::Unavailable)?;
        let current = grant(&tx).map_err(|_| ChangeError::Unavailable)?;
        if current.revision != expected || current.enabled() == enabled.is_some() {
            return Err(ChangeError::Changed);
        }
        let port = enabled.map(|(port, _)| port).or(current.port);
        let digest = enabled.map(|(_, digest)| digest);
        let revision = expected.checked_add(1).ok_or(ChangeError::Unavailable)?;
        tx.execute(
            "UPDATE grant_state SET revision=?1,port=?2,digest=?3 WHERE singleton=1",
            params![revision, port, digest.as_ref().map(|v| v.as_slice())],
        )
        .map_err(|_| ChangeError::Unavailable)?;
        tx.commit().map_err(|_| ChangeError::Unavailable)?;
        Ok(Grant {
            revision,
            port,
            digest,
        })
    }

    pub fn ingest(
        &mut self,
        expected: &Grant,
        batch: &[u8; 32],
        events: &[Event],
        rejected: u32,
        now: i64,
    ) -> Result<u32, ChangeError> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| ChangeError::Unavailable)?;
        let current = grant(&tx).map_err(|_| ChangeError::Unavailable)?;
        if !current.enabled() || current != *expected {
            return Err(ChangeError::Changed);
        }
        let generation = expected.revision;
        let result = (|| {
            let previous = tx
                .query_row(
                    "SELECT rejected FROM log_batches WHERE generation=?1 AND digest=?2",
                    params![generation, batch.as_slice()],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(previous) = previous {
                return Ok(previous);
            }
            {
                let mut insert = tx.prepare_cached(
                    "INSERT INTO log_events(generation,id,session_id,received_ms,event_ms,value)
                     VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(generation,id) DO NOTHING",
                )?;
                for event in events {
                    let value = serde_json::to_string(event)
                        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
                    insert.execute(params![
                        generation,
                        event.id,
                        event.session_id,
                        now,
                        event.event_ms,
                        value
                    ])?;
                }
            }
            if !events.is_empty() {
                tx.execute(
                    "INSERT INTO log_batches VALUES(?1,?2,?3,?4)",
                    params![generation, batch.as_slice(), now, rejected],
                )?;
                prune(&tx, now)?;
            }
            tx.commit()?;
            Ok::<_, rusqlite::Error>(rejected)
        })();
        result.map_err(|_| ChangeError::Unavailable)
    }

    pub fn summary(&self, grant: &Grant, now: i64) -> Result<Summary, &'static str> {
        if !grant.enabled() {
            return Ok(Summary::default());
        }
        self.0
            .query_row(
                "SELECT count(*),max(received_ms) FROM log_events
                 WHERE generation=?1 AND received_ms>=?2",
                params![grant.revision, now.saturating_sub(TTL_MS)],
                |row| {
                    Ok(Summary {
                        records: row.get(0)?,
                        last_received_ms: row.get(1)?,
                    })
                },
            )
            .map_err(unavailable)
    }

    pub fn samples(&self, grant: &Grant, id: &str, now: i64) -> Result<Vec<Sample>, &'static str> {
        self.samples_bounded(grant, id, now, EVENT_LIMIT)
    }

    pub fn samples_bounded(
        &self,
        grant: &Grant,
        id: &str,
        now: i64,
        limit: i64,
    ) -> Result<Vec<Sample>, &'static str> {
        if !grant.enabled() || limit <= 0 {
            return Ok(Vec::new());
        }
        let mut statement = self
            .0
            .prepare_cached(
                "SELECT value,received_ms FROM log_events
                 WHERE generation=?1 AND session_id=?2 AND received_ms>=?3
                 ORDER BY coalesce(event_ms,received_ms) DESC,id LIMIT ?4",
            )
            .map_err(unavailable)?;
        let rows = statement
            .query_map(
                params![grant.revision, id, now.saturating_sub(TTL_MS), limit],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )
            .map_err(unavailable)?;
        rows.map(|row| {
            let (value, received_ms) = row.map_err(unavailable)?;
            let event = serde_json::from_str(&value).map_err(unavailable)?;
            Ok(Sample { event, received_ms })
        })
        .collect()
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum ChangeError {
    Changed,
    Unavailable,
}

fn grant(db: &Connection) -> Result<Grant, &'static str> {
    db.query_row(
        "SELECT revision,port,digest FROM grant_state WHERE singleton=1",
        [],
        |row| {
            Ok(Grant {
                revision: row.get(0)?,
                port: row.get(1)?,
                digest: row.get(2)?,
            })
        },
    )
    .map_err(unavailable)
}

fn delete_expired(db: &Connection, now: i64) -> rusqlite::Result<()> {
    let cutoff = now.saturating_sub(TTL_MS);
    db.execute("DELETE FROM log_events WHERE received_ms<?1", [cutoff])?;
    db.execute("DELETE FROM log_batches WHERE received_ms<?1", [cutoff])?;
    Ok(())
}

fn prune(db: &Connection, now: i64) -> rusqlite::Result<()> {
    delete_expired(db, now)?;
    // Select only the excess by the retention index, keeping bounded batches
    // separate from gateway history and its writer lock.
    for (table, index) in [
        ("log_events", "events_retention"),
        ("log_batches", "batches_retention"),
    ] {
        db.execute(
            &format!(
                "DELETE FROM {table} WHERE rowid IN (
                SELECT rowid FROM {table} INDEXED BY {index} ORDER BY received_ms ASC,rowid ASC
                LIMIT (SELECT max(count(*)-?1,0) FROM {table})
            )"
            ),
            [MAX_ROWS],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiration_removes_idle_rows_and_receipts_with_the_receiver_disabled() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().canonicalize().unwrap().join("diagnostics");
        let mut store = Store::prepare(&directory).unwrap();
        let now = 1_800_000_000_000;
        let cutoff = now - TTL_MS;
        for (id, time) in [("expired", cutoff - 1), ("retained", cutoff)] {
            store
                .0
                .execute(
                    "INSERT INTO log_events VALUES (1,?1,'session',?2,NULL,'{}')",
                    params![id, time],
                )
                .unwrap();
            store
                .0
                .execute(
                    "INSERT INTO log_batches VALUES (1,?1,?2,0)",
                    params![id.as_bytes(), time],
                )
                .unwrap();
        }
        assert!(!store.grant().unwrap().enabled());
        store.expire(now).unwrap();

        let event: String = store
            .0
            .query_row("SELECT id FROM log_events", [], |row| row.get(0))
            .unwrap();
        let receipt: Vec<u8> = store
            .0
            .query_row("SELECT digest FROM log_batches", [], |row| row.get(0))
            .unwrap();
        assert_eq!(event, "retained");
        assert_eq!(receipt, b"retained");
        assert_eq!(
            store
                .0
                .query_row("SELECT count(*) FROM log_events", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .0
                .query_row("SELECT count(*) FROM log_batches", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
}
