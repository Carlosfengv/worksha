use super::{
    capture::{Capture, CaptureControl, Lease},
    payload::Http,
    settings,
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    time::Duration,
};

const BODY_SECONDS: i64 = 24 * 60 * 60;
const CLEANUP_INTERVAL: Duration = Duration::from_secs(30);

pub(super) const CLIENT_REQUEST: i64 = 0;
pub(super) const CLIENT_RESPONSE: i64 = 1;
pub(super) const UPSTREAM_REQUEST: i64 = 2;
pub(super) const UPSTREAM_RESPONSE: i64 = 3;

#[derive(Clone)]
pub(super) struct Target {
    pub id: String,
    pub request_id: String,
    pub client_id: String,
    pub connection: Option<String>,
    pub side: i64,
}

#[derive(Clone)]
pub(super) struct BodySample {
    pub state: &'static str,
    pub json: Option<String>,
    pub lease: Option<Arc<Lease>>,
}

impl BodySample {
    pub fn new(state: &'static str, json: Option<String>, lease: Option<Arc<Lease>>) -> Self {
        Self { state, json, lease }
    }

    fn allowed(self) -> Self {
        if self.lease.as_ref().is_some_and(|lease| !lease.active()) {
            return Self::new("disabled", None, None);
        }
        self
    }
}

enum Write {
    Http(Target, Http, BodySample),
    Body(Target, BodySample),
}

pub(super) struct Store {
    db: Arc<Mutex<Connection>>,
    capture: Mutex<CaptureControl>,
    writer: Option<SyncSender<Write>>,
    thread: Option<std::thread::JoinHandle<()>>,
    degraded: Arc<AtomicBool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Exchange {
    #[serde(flatten)]
    http: Http,
    body_state: String,
    body: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body_json: Option<String>,
    expires_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DiagnosticsDetail {
    client_request: Option<Exchange>,
    client_response: Option<Exchange>,
    upstream_request: Option<Exchange>,
    upstream_response: Option<Exchange>,
    capture: Capture,
    degraded: bool,
}

pub(super) fn unavailable() -> String {
    "请求诊断存储暂不可用".into()
}

impl Store {
    pub fn open(directory: &Path) -> Result<Self, String> {
        let file = directory.join("request-diagnostics.sqlite3");
        let mut db = Connection::open_with_flags(
            &file,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(|_| unavailable())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
                .map_err(|_| unavailable())?;
        }
        db.busy_timeout(Duration::from_secs(2))
            .map_err(|_| unavailable())?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA secure_delete=ON;
             CREATE TABLE IF NOT EXISTS exchange (
                 id TEXT NOT NULL, request_id TEXT NOT NULL, client_id TEXT NOT NULL,
                 connection TEXT, side INTEGER NOT NULL, http TEXT NOT NULL,
                 body_state TEXT NOT NULL, body TEXT, expires_at INTEGER,
                 PRIMARY KEY (id, side)
             );
             CREATE INDEX IF NOT EXISTS exchange_request ON exchange(request_id, side);
             UPDATE exchange SET body_state='partial' WHERE body_state='pending';",
        )
        .map_err(|_| unavailable())?;
        settings::initialize(&db).map_err(|_| unavailable())?;
        prune(&mut db).map_err(|_| unavailable())?;
        let saved = settings::read(&db).map_err(|_| unavailable())?;
        settings::enforce(&db, saved.value, Utc::now().timestamp()).map_err(|_| unavailable())?;
        let capture = CaptureControl::open(&db, saved.value.enabled).map_err(|_| unavailable())?;
        let db = Arc::new(Mutex::new(db));
        let (writer, receiver) = mpsc::sync_channel(128);
        let degraded = Arc::new(AtomicBool::new(false));
        let writer_db = db.clone();
        let writer_health = degraded.clone();
        let thread = std::thread::Builder::new()
            .name("request-diagnostics".into())
            .spawn(move || write_loop(writer_db, receiver, writer_health))
            .map_err(|_| unavailable())?;
        Ok(Self {
            db,
            capture: Mutex::new(capture),
            writer: Some(writer),
            thread: Some(thread),
            degraded,
        })
    }

    pub fn lease(&self, connection: &str) -> Option<Arc<Lease>> {
        self.capture.lock().ok()?.lease(connection)
    }

    pub fn record(&self, target: Target, http: Http, body: BodySample) {
        self.enqueue(Write::Http(target, http, body));
    }

    pub fn finish(&self, target: Target, body: BodySample) {
        self.enqueue(Write::Body(target, body));
    }

    fn enqueue(&self, update: Write) {
        if self
            .writer
            .as_ref()
            .is_none_or(|writer| writer.try_send(update).is_err())
        {
            self.degraded.store(true, Ordering::Release);
        }
    }

    pub fn detail(
        &self,
        id: &str,
        attempt: Option<&str>,
        include_body: bool,
    ) -> Result<DiagnosticsDetail, String> {
        let db = self.db.lock().map_err(|_| unavailable())?;
        let identity = identity(&db, id, attempt).map_err(|_| unavailable())?;
        let client_id = identity.as_ref().map(|(client, _)| client.as_str());
        let get = |key: Option<&str>, side| {
            key.map(|key| read_exchange(&db, key, side, include_body))
                .transpose()
                .map(Option::flatten)
                .map_err(|_| unavailable())
        };
        let connection = identity
            .as_ref()
            .and_then(|(_, connection)| connection.as_deref());
        let attempt = attempt.filter(|_| client_id.is_some());
        Ok(DiagnosticsDetail {
            client_request: get(client_id, CLIENT_REQUEST)?,
            client_response: get(client_id, CLIENT_RESPONSE)?,
            upstream_request: get(attempt, UPSTREAM_REQUEST)?,
            upstream_response: get(attempt, UPSTREAM_RESPONSE)?,
            capture: self
                .capture
                .lock()
                .map_err(|_| unavailable())?
                .status(connection),
            degraded: self.degraded.load(Ordering::Acquire),
        })
    }

    pub fn set_capture(
        &self,
        id: &str,
        attempt: Option<&str>,
        enabled: bool,
    ) -> Result<Capture, String> {
        // The writer uses the same DB lock, so queued bodies see revocation
        // before saving once the capture switch has committed.
        let db = self.db.lock().map_err(|_| unavailable())?;
        let connection = identity(&db, id, attempt)
            .map_err(|_| unavailable())?
            .and_then(|(_, connection)| connection)
            .ok_or("该记录缺少可确认的网关连接")?;
        self.capture
            .lock()
            .map_err(|_| unavailable())?
            .set(&db, connection, enabled)
    }

    pub fn settings(&self) -> Result<settings::Status, String> {
        let db = self.db.lock().map_err(|_| unavailable())?;
        settings::status(&db, Utc::now().timestamp()).map_err(|_| unavailable())
    }

    pub fn save_settings(&self, input: settings::Update) -> Result<settings::Status, String> {
        input.value.validate()?;
        let mut db = self.db.lock().map_err(|_| unavailable())?;
        let transaction = db.transaction().map_err(|_| unavailable())?;
        let previous = settings::read(&transaction).map_err(|_| unavailable())?;
        if previous.store_id != input.store_id {
            return Err("正文设置所属的本地存储已变化，请重新读取设置".into());
        }
        if previous.value != input.value {
            if previous.revision != input.expected_revision {
                return Err("正文设置已有新版本，请重新读取设置".into());
            }
            settings::write(&transaction, input.value).map_err(|_| unavailable())?;
        }
        let now = Utc::now().timestamp();
        settings::enforce(&transaction, input.value, now).map_err(|_| unavailable())?;
        let result = settings::status(&transaction, now).map_err(|_| unavailable())?;
        let mut capture = self.capture.lock().map_err(|_| unavailable())?;
        transaction.commit().map_err(|_| unavailable())?;
        capture.set_default(input.value.enabled);
        Ok(result)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.writer.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn identity(
    db: &Connection,
    id: &str,
    attempt: Option<&str>,
) -> rusqlite::Result<Option<(String, Option<String>)>> {
    let decode = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?));
    match attempt {
        Some(attempt) => db.query_row(
            "SELECT client_id, connection FROM exchange WHERE request_id=?1 AND id=?2 AND side=?3",
            params![id, attempt, UPSTREAM_REQUEST], decode,
        ).optional(),
        None => db.query_row(
            "SELECT client_id, connection FROM exchange WHERE request_id=?1 AND side=?2 ORDER BY rowid DESC LIMIT 1",
            params![id, CLIENT_REQUEST], decode,
        ).optional(),
    }
}

fn read_exchange(
    db: &Connection,
    key: &str,
    side: i64,
    include_body: bool,
) -> rusqlite::Result<Option<Exchange>> {
    let now = Utc::now().timestamp();
    db.query_row(
        "SELECT http, body_state, CASE WHEN ?3 AND expires_at>?4 THEN body END, expires_at
         FROM exchange WHERE id=?1 AND side=?2",
        params![key, side, include_body, now],
        |row| {
            let http = decode_json(row.get::<_, String>(0)?, 0)?;
            let expires: Option<i64> = row.get(3)?;
            let body_state = if expires.is_some_and(|expires| expires <= now) {
                "expired".into()
            } else {
                row.get(1)?
            };
            let body = row
                .get::<_, Option<String>>(2)?
                .map(|body| decode_json(body, 2))
                .transpose()?;
            // Keep the displayed JSON out of WebView's numeric conversion.
            let body_json = body.as_ref().map(|body| format!("{body:#}"));
            Ok(Exchange {
                http,
                body_state,
                body,
                body_json,
                expires_at: expires.and_then(timestamp),
            })
        },
    )
    .optional()
}

pub(super) fn timestamp(seconds: i64) -> Option<String> {
    DateTime::from_timestamp(seconds, 0).map(|time| time.to_rfc3339())
}

fn decode_json<T: serde::de::DeserializeOwned>(text: String, index: usize) -> rusqlite::Result<T> {
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn write_loop(db: Arc<Mutex<Connection>>, receiver: Receiver<Write>, degraded: Arc<AtomicBool>) {
    let mut last_cleanup = std::time::Instant::now();
    loop {
        let batch = match receiver.recv_timeout(CLEANUP_INTERVAL) {
            Ok(first) => std::iter::once(first)
                .chain(receiver.try_iter().take(63))
                .collect::<Vec<_>>(),
            Err(RecvTimeoutError::Timeout) => Vec::new(),
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let Ok(mut connection) = db.lock() else { break };
        if !batch.is_empty() && write_batch(&mut connection, batch).is_err() {
            degraded.store(true, Ordering::Release);
        }
        if last_cleanup.elapsed() >= CLEANUP_INTERVAL {
            if prune(&mut connection).is_err() {
                degraded.store(true, Ordering::Release);
            }
            last_cleanup = std::time::Instant::now();
        }
    }
}

fn write_batch(db: &mut Connection, batch: Vec<Write>) -> rusqlite::Result<()> {
    let transaction = db.transaction()?;
    let now = Utc::now().timestamp();
    let mut has_body = false;
    for entry in batch {
        match entry {
            Write::Http(target, http, body) => {
                let body = body.allowed();
                has_body |= body.json.is_some();
                let expires = body.json.as_ref().map(|_| now + BODY_SECONDS);
                transaction.execute(
                    "INSERT INTO exchange(id,request_id,client_id,connection,side,http,body_state,body,expires_at)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
                     ON CONFLICT(id,side) DO UPDATE SET request_id=excluded.request_id",
                    params![target.id, target.request_id, target.client_id, target.connection, target.side,
                        serde_json::to_string(&http).map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?, body.state, body.json, expires],
                )?;
            }
            Write::Body(target, body) => {
                let body = body.allowed();
                has_body |= body.json.is_some();
                let expires = body.json.as_ref().map(|_| now + BODY_SECONDS);
                transaction.execute(
                    "UPDATE exchange SET body_state=?3,body=?4,expires_at=?5 WHERE id=?1 AND side=?2",
                    params![target.id, target.side, body.state, body.json, expires],
                )?;
            }
        }
    }
    // Keep header-only diagnostics bounded independently of the body budget.
    transaction.execute("DELETE FROM exchange WHERE rowid <= (SELECT rowid FROM exchange ORDER BY rowid DESC LIMIT 1 OFFSET 24000)", [])?;
    if has_body {
        let saved = settings::read(&transaction)?;
        settings::enforce(&transaction, saved.value, now)?;
    }
    transaction.commit()
}

fn prune(db: &mut Connection) -> rusqlite::Result<()> {
    settings::expire(db, Utc::now().timestamp())?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    Ok(())
}
