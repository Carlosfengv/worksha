//! Hermes persists each local profile in its own SQLite session database.
//! Only index fields are read during scans. A conversation is read on demand.
mod history;
pub(super) mod skills;
mod writes;
pub(super) use writes::{Progress, collect};
#[cfg(test)]
mod tests;

use super::{
    Capability, Conversation, IndexedFile, NativeError, NativeResult, SessionSummary, Usage,
    parser::{ProjectCache, safe_text},
    source_plugins::{ReadOnlySessionSource, SourceContext, SourceScan, capability},
};
use crate::plugin::{BuiltinPlugin, PluginDescriptor, PluginError, PluginResources};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OpenFlags, Row, params};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const AGENT: &str = "hermes";
const DATABASE: &str = "state.db";
pub(super) const MISSING_DATABASE: &str = "未找到 Hermes Agent 会话库，后台会继续检查已授权目录";
const MAX_DATABASE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_SESSIONS: usize = 5000;
const MAX_PROFILES: usize = 64;

pub(super) struct HermesSource;

impl BuiltinPlugin for HermesSource {
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "io.localagent.builtin.source.hermes",
            version: "1.0.0",
            requires: vec![],
            provides: vec![capability(AGENT)],
        }
    }

    fn prepare(&self) -> Result<PluginResources, PluginError> {
        Ok(PluginResources::default())
    }
}

impl ReadOnlySessionSource for HermesSource {
    fn agent(&self) -> &'static str {
        AGENT
    }

    fn locations(&self, home: &Path) -> Vec<PathBuf> {
        let root = home.join(".hermes");
        vec![root.join(DATABASE), root.join("profiles/*").join(DATABASE)]
    }

    fn capabilities(&self) -> Vec<Capability> {
        vec![
            Capability {
                name: "会话与工具记录",
                status: "supported",
                reason: "定期读取本机 Hermes SQLite 会话目录；按需读取对话及其中的工具记录",
            },
            Capability {
                name: "累计 Token 与项目",
                status: "partial",
                reason: "使用 Hermes 已保存的会话级用量及工作目录；缺失字段保留未知",
            },
        ]
    }

    fn scan(
        &self,
        context: &SourceContext<'_>,
        previous: &HashMap<PathBuf, IndexedFile>,
    ) -> NativeResult<SourceScan> {
        context.check()?;
        let (paths, incomplete) = databases(context.home)?;
        if paths.is_empty() && !incomplete {
            return Err(NativeError::new("unavailable", MISSING_DATABASE));
        }
        let total = paths.len();
        let mut skipped = usize::from(incomplete);
        let mut files = HashMap::new();
        let mut projects = ProjectCache::default();
        let started = Instant::now();
        for (index, path) in paths.iter().enumerate() {
            context.progress(total, index)?;
            let remaining = MAX_SESSIONS - files.len();
            if remaining == 0 || started.elapsed() >= Duration::from_secs(3) {
                skipped += total - index;
                break;
            }
            let records = Reader::open(context.home, path).and_then(|reader| {
                let mut records = reader.sessions(remaining + 1)?;
                let mut truncated = false;
                if records.len() > remaining {
                    records.truncate(remaining);
                    truncated = true;
                }
                reader.check(context.home)?;
                Ok((records, truncated, reader.identity))
            });
            let Ok((records, truncated, identity)) = records else {
                skipped += 1;
                continue;
            };
            if truncated {
                skipped += 1;
            }
            for record in records {
                context.check()?;
                if record.id.trim().is_empty()
                    || record.id.len() > 256
                    || record.id.chars().any(char::is_control)
                {
                    skipped += 1;
                    continue;
                }
                let mut indexed = record.indexed(path, context.home, identity, &mut projects)?;
                let key = path.with_file_name(&indexed.summary.id);
                if let Some(old) = previous.get(&key)
                    && old.database_revision == indexed.database_revision
                {
                    indexed.model_usage = old.model_usage.clone();
                } else if let Some(cache) = context.storage {
                    match cache.lookup(
                        AGENT,
                        &key,
                        path,
                        indexed.stamp,
                        &indexed.subagents,
                        indexed.database_revision.as_deref(),
                    ) {
                        super::storage::Lookup::Hit(saved)
                            if saved.summary.id == indexed.summary.id =>
                        {
                            indexed = *saved
                        }
                        super::storage::Lookup::Evicted => {
                            skipped += 1;
                            continue;
                        }
                        _ => (),
                    }
                }
                files.insert(key, indexed);
            }
        }
        context.check()?;
        let mut scan = SourceScan::database(
            files,
            total,
            skipped,
            (skipped > 0).then(|| "部分 Hermes 会话库暂不可读或超过读取范围。".into()),
            previous,
        );
        // The reported working directory supports browsing, with no Hermes routing binding.
        scan.verified_route_projects = Some(Default::default());
        Ok(scan)
    }

    fn conversation(
        &self,
        context: &SourceContext<'_>,
        indexed: &IndexedFile,
        cursor: Option<&str>,
        anchor: Option<&str>,
    ) -> NativeResult<Conversation> {
        context.check()?;
        history::conversation(context, indexed, cursor, anchor)
    }
}

fn databases(home: &Path) -> NativeResult<(Vec<PathBuf>, bool)> {
    let root = home.join(".hermes");
    let mut paths = Vec::new();
    let mut incomplete = false;
    let mut add = |file: PathBuf| match fs::symlink_metadata(&file) {
        Ok(_) => paths.push(file),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => incomplete = true,
    };
    match root.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((paths, false)),
        _ => return Err(unavailable()),
    }
    add(root.join(DATABASE));
    let profiles = root.join("profiles");
    if profiles.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        let mut entries = fs::read_dir(profiles).map_err(|_| unavailable())?;
        let mut profiles = Vec::new();
        for entry in entries.by_ref().take(MAX_PROFILES) {
            let entry = entry.map_err(|_| unavailable())?;
            if entry.file_type().map_err(|_| unavailable())?.is_dir() {
                profiles.push(entry.path().join(DATABASE));
            }
        }
        profiles.sort_unstable();
        for path in profiles {
            add(path);
        }
        incomplete |= entries.next().is_some();
    } else if !matches!(profiles.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
    {
        incomplete = true;
    }
    Ok((paths, incomplete))
}

fn unavailable() -> NativeError {
    NativeError::new("unavailable", "Hermes 会话库暂不可读取或结构不受支持")
}

fn file_stamp(home: &Path, path: &Path) -> NativeResult<(u64, u128, u64, u64, u128)> {
    let meta = path.symlink_metadata().map_err(|_| unavailable())?;
    if !meta.is_file() || meta.len() > MAX_DATABASE_BYTES || !super::safe_path(home, path) {
        return Err(unavailable());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(unavailable());
        }
    }
    super::stamp(path).ok_or_else(unavailable)
}

struct Reader {
    db: Connection,
    path: PathBuf,
    identity: (u64, u64),
    sessions: HashSet<String>,
    messages: HashSet<String>,
}

impl Reader {
    fn open(home: &Path, path: &Path) -> NativeResult<Self> {
        let (_, _, device, inode, _) = file_stamp(home, path)?;
        for name in ["state.db-wal", "state.db-shm", "state.db-journal"] {
            let sidecar = path.with_file_name(name);
            match sidecar.symlink_metadata() {
                Ok(_) => {
                    file_stamp(home, &sidecar)?;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err(unavailable()),
            }
        }
        let canonical = path.canonicalize().map_err(|_| unavailable())?;
        if !canonical.starts_with(home.canonicalize().map_err(|_| unavailable())?) {
            return Err(unavailable());
        }
        let db = Connection::open_with_flags(
            canonical,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(|_| unavailable())?;
        db.busy_timeout(Duration::from_millis(250))
            .map_err(|_| unavailable())?;
        let started = Instant::now();
        db.progress_handler(
            10_000,
            Some(move || started.elapsed() > Duration::from_secs(2)),
        )
        .map_err(|_| unavailable())?;
        db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; BEGIN DEFERRED;")
            .map_err(|_| unavailable())?;
        let sessions = columns(&db, "sessions", &["id", "started_at"])?;
        let messages = columns(
            &db,
            "messages",
            &["id", "session_id", "timestamp", "role", "content"],
        )?;
        Ok(Self {
            db,
            path: path.into(),
            identity: (device, inode),
            sessions,
            messages,
        })
    }

    fn check(&self, home: &Path) -> NativeResult<()> {
        let (_, _, device, inode, _) = file_stamp(home, &self.path)?;
        if self.identity != (device, inode) {
            return Err(NativeError::new(
                "stale_snapshot",
                "Hermes 会话库已替换，请重新读取",
            ));
        }
        Ok(())
    }

    fn visible(&self) -> &'static str {
        // Retain compacted history, but keep rows removed by rewind or edit hidden.
        match (
            self.messages.contains("active"),
            self.messages.contains("compacted"),
        ) {
            (true, true) => "(COALESCE(m.active, 1) = 1 OR m.compacted = 1)",
            (true, false) => "COALESCE(m.active, 1) = 1",
            (false, _) => "1",
        }
    }

    fn sessions(&self, limit: usize) -> NativeResult<Vec<SessionRow>> {
        let optional = ["title", "model", "cwd", "git_repo_root", "git_branch"]
            .map(|name| format!("substr({}, 1, 2049)", field(&self.sessions, "s", name)))
            .into_iter()
            .chain(
                [
                    "ended_at",
                    "input_tokens",
                    "output_tokens",
                    "message_count",
                    "tool_call_count",
                ]
                .map(|name| field(&self.sessions, "s", name)),
            )
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT substr(s.id, 1, 257), s.started_at, {optional},
             (SELECT MAX(m.timestamp) FROM messages AS m WHERE m.session_id=s.id AND {})
             FROM sessions AS s ORDER BY s.started_at DESC, s.id LIMIT ?1",
            self.visible(),
        );
        let mut query = self.db.prepare(&sql).map_err(|_| unavailable())?;
        query
            .query_map(params![limit as i64], SessionRow::read)
            .map_err(|_| unavailable())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| unavailable())
    }
}

fn columns(db: &Connection, table: &str, required: &[&str]) -> NativeResult<HashSet<String>> {
    let ordinary: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema='main' AND name=?1 AND type='table')",
        [table], |row| row.get(0),
    ).map_err(|_| unavailable())?;
    let mut query = db
        .prepare("SELECT name FROM pragma_table_xinfo(?1) WHERE hidden=0")
        .map_err(|_| unavailable())?;
    let columns = query
        .query_map([table], |row| row.get::<_, String>(0))
        .map_err(|_| unavailable())?
        .collect::<rusqlite::Result<HashSet<_>>>()
        .map_err(|_| unavailable())?;
    if !ordinary || required.iter().any(|name| !columns.contains(*name)) {
        return Err(unavailable());
    }
    Ok(columns)
}

fn field(columns: &HashSet<String>, alias: &str, name: &'static str) -> String {
    // Callers pass only literal column names from the supported schema.
    if columns.contains(name) {
        format!("{alias}.{name}")
    } else {
        "NULL".into()
    }
}

struct SessionRow {
    id: String,
    started: Option<f64>,
    title: Option<String>,
    model: Option<String>,
    cwd: Option<String>,
    root: Option<String>,
    branch: Option<String>,
    ended: Option<f64>,
    input: Option<u64>,
    output: Option<u64>,
    message_count: usize,
    tool_count: usize,
    last_message: Option<f64>,
}

impl SessionRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let count = |index| -> rusqlite::Result<Option<u64>> {
            Ok(row
                .get::<_, Option<i64>>(index)?
                .and_then(|value| u64::try_from(value).ok()))
        };
        Ok(Self {
            id: row.get(0)?,
            started: read_timestamp(row, 1)?,
            title: row.get(2)?,
            model: row.get(3)?,
            cwd: row.get(4)?,
            root: row.get(5)?,
            branch: row.get(6)?,
            ended: read_timestamp(row, 7)?,
            input: count(8)?,
            output: count(9)?,
            message_count: count(10)?.unwrap_or(0) as usize,
            tool_count: count(11)?.unwrap_or(0) as usize,
            last_message: read_timestamp(row, 12)?,
        })
    }

    fn indexed(
        self,
        path: &Path,
        home: &Path,
        identity: (u64, u64),
        projects: &mut ProjectCache,
    ) -> NativeResult<IndexedFile> {
        let key = serde_json::to_vec(&(
            path.strip_prefix(home).map_err(|_| unavailable())?,
            &self.id,
        ))
        .map_err(|_| unavailable())?;
        let id = format!("{AGENT}:{:x}", Sha256::digest(key));
        let title = self
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| safe_text(s, 200).0);
        let project_path = self.root.or(self.cwd).filter(|s| {
            Path::new(s).is_absolute() && s.len() <= 2048 && !s.chars().any(char::is_control)
        });
        let project = project_path
            .as_deref()
            .and_then(|path| projects.identity(path));
        let (project_name, project_id, project_root) = project
            .map(|p| (Some(p.name), Some(p.id), Some(p.path)))
            .unwrap_or_default();
        let total_tokens = self
            .input
            .zip(self.output)
            .and_then(|(i, o)| i.checked_add(o));
        let usage_quality = if total_tokens.is_some() {
            "native_cumulative"
        } else {
            "unknown"
        };
        let summary = SessionSummary {
            memory_origin: Default::default(),
            id,
            native_id: self.id,
            agent_id: AGENT.into(),
            agent_product_id: Some(AGENT.into()),
            agent_products: vec![AGENT.into()],
            has_unknown_client: false,
            agent_version: None,
            title_source: if title.is_some() {
                "native_title"
            } else {
                "fallback"
            }
            .into(),
            title: title.unwrap_or_else(|| "未命名 Hermes 会话".into()),
            project_hidden: false,
            project_path,
            project_name,
            project_id,
            project_root,
            git_remote: None,
            git_branch: self.branch.map(|value| safe_text(&value, 200).0),
            primary_model: self.model.map(|value| safe_text(&value, 200).0),
            activity_status: None,
            gateway_observed: false,
            created_at: timestamp(self.started),
            updated_at: [self.started, self.ended, self.last_message]
                .into_iter()
                .filter_map(timestamp)
                .max(),
            status: "imported",
            message_count: self.message_count,
            turn_count: None,
            model_calls: 0,
            model_error_count: 0,
            latest_failure_id: None,
            tool_calls: self.tool_count,
            mcp_calls: 0,
            skill_calls: 0,
            usage: Usage {
                input_tokens: self.input,
                output_tokens: self.output,
                total_tokens,
                ..Usage::default()
            },
            usage_quality,
            cache_ratio: None,
            cache_samples: 0,
            disk_bytes: 0,
            disk_allocated_bytes: None,
            disk_scope: "unreported",
            source_path: path.to_string_lossy().into(),
            partial: false,
            external_source_id: None,
        };
        let revision = serde_json::to_vec(&(identity, &summary)).map_err(|_| unavailable())?;
        Ok(IndexedFile {
            model_usage: None,
            skill_index: Default::default(),
            subagents: Default::default(),
            title_stamp: None,
            database_revision: Some(format!("{:x}", Sha256::digest(revision))),
            segments: Default::default(),
            fact_calls: super::domain_facts::CallIndex::new(&[]),
            activity_messages: Default::default(),
            context: Default::default(),
            native_products: vec![AGENT.into()],
            native_unknown_non_calls: false,
            agent: AGENT.into(),
            path: path.into(),
            summary,
            stamp: (0, 0, identity.0, identity.1, 0),
            calls: Default::default(),
            writes: Vec::new(),
            output_images: Vec::new(),
            deliveries: Vec::new(),
            deliverable_writes: Vec::new(),
        })
    }
}

pub(super) fn read_timestamp(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<f64>> {
    use rusqlite::types::ValueRef;
    match row.get_ref(index)? {
        ValueRef::Null => Ok(None),
        ValueRef::Real(value) => Ok(normalize_epoch(value)),
        ValueRef::Integer(value) => Ok(normalize_epoch(value as f64)),
        ValueRef::Text(bytes) => {
            let Ok(raw) = std::str::from_utf8(bytes) else {
                return Ok(None);
            };
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if let Ok(number) = trimmed.parse::<f64>() {
                return Ok(normalize_epoch(number));
            }
            if let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) {
                return Ok(Some(parsed.timestamp_millis() as f64 / 1000.0));
            }
            if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S")
                .or_else(|_| chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f"))
                .or_else(|_| chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S"))
                .or_else(|_| chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S%.f"))
            {
                return Ok(Some(naive.and_utc().timestamp_millis() as f64 / 1000.0));
            }
            Ok(None)
        }
        ValueRef::Blob(_) => Ok(None),
    }
}

fn normalize_epoch(value: f64) -> Option<f64> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    // Accept both Unix seconds and Unix milliseconds.
    if (100_000_000_000.0..253_402_300_800_000.0).contains(&value) {
        Some(value / 1000.0)
    } else if value < 253_402_300_800.0 {
        Some(value)
    } else {
        None
    }
}

fn timestamp(seconds: Option<f64>) -> Option<String> {
    let seconds = seconds.filter(|t| (0.0..253_402_300_800.0).contains(t))?;
    DateTime::<Utc>::from_timestamp_millis((seconds * 1000.0).round() as i64)
        .map(|time| time.to_rfc3339_opts(SecondsFormat::Millis, true))
}
