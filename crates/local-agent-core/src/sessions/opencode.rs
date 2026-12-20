//! OpenCode SQLite history. Read transactions include uncheckpointed WAL data;
//! Credentials, snapshots and external tool-output files are never opened.
//! Explicit session-linked errors are supplemented from the bounded current diagnostic log.
use super::{
    IndexedFile, NativeError, NativeResult, opencode_mcp, parser, safe_path,
    source_plugins::RouteProjects,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

#[path = "opencode_v2.rs"]
pub(super) mod v2;

const MAX_RECORD: usize = 8 * 1024 * 1024;
const MAX_SESSION: u64 = 64 * 1024 * 1024;
const MAX_ROWS: usize = 100_000;
const MAX_SESSIONS: usize = 5000;

// The compact index normally drops output, errors and metadata. For completed
// write tools retain only a failure flag from the original result.
const WRITE_TOOLS: &str = "('write','write_file','create_file','edit','edit_file','notebook_edit','NotebookEdit','apply_patch','patch')";

fn check_write_state(data: &mut Value, raw: Option<&str>) {
    if let Some(raw) = raw
        && serde_json::from_str::<Value>(raw)
            .ok()
            .is_none_or(|state| crate::projects::writes::explicit_failure(&state))
    {
        data["state"]["success"] = false.into();
    }
}

#[derive(Clone, Copy)]
enum Format {
    Legacy,
    V2 { part_rows: bool },
}

pub(super) fn path(home: &Path) -> PathBuf {
    home.join(".local/share/opencode/opencode.db")
}
fn unavailable() -> NativeError {
    NativeError::new(
        "unavailable",
        "OpenCode 会话数据库无法读取、正忙或结构不受支持；请检查来源后重试",
    )
}
#[cfg(test)]
pub(super) fn open(home: &Path) -> NativeResult<Connection> {
    let connection = open_database(home)?;
    if !has_legacy_tables(&connection)? {
        return Err(unavailable());
    }
    Ok(connection)
}

pub(super) fn open_database(home: &Path) -> NativeResult<Connection> {
    let path = path(home);
    if !safe_path(home, &path) {
        return Err(NativeError::new(
            "unauthorized",
            "OpenCode 数据库不存在、超出授权范围或包含符号链接",
        ));
    }
    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", path.display()));
        if sidecar.symlink_metadata().is_ok() && !safe_path(home, &sidecar) {
            return Err(NativeError::new(
                "unauthorized",
                "OpenCode 数据库附属文件包含符号链接",
            ));
        }
    }
    let meta = path.symlink_metadata().map_err(|_| unavailable())?;
    if !meta.is_file() || meta.len() > 2 * 1024 * 1024 * 1024 {
        return Err(NativeError::new(
            "unsupported",
            "OpenCode 数据库不是普通文件或超过 2 GiB 读取限制",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return Err(NativeError::new(
                "unsupported",
                "不读取硬链接 OpenCode 数据库",
            ));
        }
    }
    // macOS temporary homes may start at /var -> /private/var. Resolve the
    // already-checked authorized root before SQLite's NOFOLLOW open.
    let canonical = path.canonicalize().map_err(|_| unavailable())?;
    if !canonical.starts_with(home.canonicalize().map_err(|_| unavailable())?) {
        return Err(NativeError::new(
            "unauthorized",
            "OpenCode 数据库超出授权来源",
        ));
    }
    let connection = Connection::open_with_flags(
        canonical,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| unavailable())?;
    connection
        .busy_timeout(Duration::from_millis(500))
        .map_err(|_| unavailable())?;
    connection
        .execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; BEGIN DEFERRED;")
        .map_err(|_| unavailable())?;
    Ok(connection)
}

pub(super) fn has_table(connection: &Connection, table: &str) -> NativeResult<bool> {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?1 AND type='table')",
            [table],
            |row| row.get(0),
        )
        .map_err(|_| unavailable())
}

pub(super) fn has_legacy_tables(connection: &Connection) -> NativeResult<bool> {
    for table in ["session", "message", "part"] {
        if !has_table(connection, table)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) struct Record {
    pub id: String,
    pub parent: String,
    pub created: i64,
    pub data: Value,
}
pub(super) struct History {
    pub info: Value,
    pub first_user_title: Option<String>,
    pub messages: Vec<Record>,
    pub parts: Vec<Record>,
    pub bytes: u64,
    pub fingerprint: String,
    pub warnings: Vec<String>,
    // Missing MCP configuration and bounded diagnostics do not make otherwise
    // complete transcript rows unreadable. Keep their coverage notes separate.
    pub coverage_warnings: Vec<String>,
    pub mcp: opencode_mcp::Context,
    pub diagnostics: Vec<super::opencode_log::Diagnostic>,
}
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn sessions(connection: &Connection, exclude_migrated: bool) -> NativeResult<Vec<Value>> {
    let predicate = if exclude_migrated {
        "WHERE NOT EXISTS (SELECT 1 FROM session_v2 WHERE session_v2.id=session.id)"
    } else {
        ""
    };
    let mut statement = connection
        .prepare(&format!(
            "SELECT id,title,directory,version,time_created,time_updated FROM session {predicate}
         ORDER BY time_updated DESC,id LIMIT 5001"
        ))
        .map_err(|_| unavailable())?;
    statement
        .query_map([], |row| {
            Ok(json!({
                "id":row.get::<_,String>(0)?,"title":row.get::<_,String>(1)?,
                "directory":row.get::<_,String>(2)?,"version":row.get::<_,String>(3)?,
                "created":row.get::<_,i64>(4)?,"updated":row.get::<_,i64>(5)?
            }))
        })
        .map_err(|_| unavailable())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| unavailable())
}

pub(super) fn native_title(info: &Value) -> Option<&str> {
    let title = info["title"].as_str()?.trim();
    let generated = title
        .strip_prefix("New session - ")
        .or_else(|| title.strip_prefix("Child session - "))
        .is_some_and(|timestamp| {
            timestamp.len() == 24
                && timestamp.ends_with('Z')
                && chrono::DateTime::parse_from_rfc3339(timestamp).is_ok()
        });
    (!title.is_empty() && !generated).then_some(title)
}

fn first_user_title(connection: &Connection, id: &str) -> NativeResult<Option<String>> {
    let mut query = connection
        .prepare_cached(
            "SELECT substr(json_extract(p.data,'$.text'),1,16384)
         FROM part p JOIN message m ON m.id=p.message_id AND m.session_id=p.session_id
         WHERE p.session_id=?1
           AND CASE WHEN length(CAST(m.data AS BLOB))<=?2 AND json_valid(m.data)
               THEN json_extract(m.data,'$.role')='user'
                AND coalesce(json_extract(m.data,'$.summary'),0)!=1 ELSE 0 END
           AND CASE WHEN length(CAST(p.data AS BLOB))<=?2 AND json_valid(p.data)
               THEN json_extract(p.data,'$.type')='text'
                AND json_type(p.data,'$.text')='text'
                AND coalesce(json_extract(p.data,'$.synthetic'),0)!=1
                AND coalesce(json_extract(p.data,'$.ignored'),0)!=1 ELSE 0 END
         ORDER BY m.time_created,m.id,p.time_created,p.id LIMIT 64",
        )
        .map_err(|_| unavailable())?;
    let mut rows = query
        .query(rusqlite::params![id, MAX_RECORD as i64])
        .map_err(|_| unavailable())?;
    while let Some(row) = rows.next().map_err(|_| unavailable())? {
        let text: String = row.get(0).map_err(|_| unavailable())?;
        if let Some(preview) = super::activity_input::preview(&Value::String(text)) {
            return Ok(Some(preview));
        }
    }
    Ok(None)
}

// Check each row's native update marker and size, including older rows edited in
// place. Unchanged sessions keep only the existing in-memory metadata index.
fn revision(connection: &Connection, info: &Value, format: Format) -> NativeResult<(String, u64)> {
    let mut hash = Sha256::new();
    hash.update(info.to_string());
    let mut bytes = info.to_string().len() as u64;
    let queries: &[&str] = match format {
        Format::Legacy => &[
            "SELECT id,time_created,time_updated,length(CAST(data AS BLOB)) FROM message WHERE session_id=?1 ORDER BY id LIMIT 100001",
            "SELECT id,time_created,time_updated,length(CAST(data AS BLOB)) FROM part WHERE session_id=?1 ORDER BY id LIMIT 100001",
        ],
        Format::V2 { part_rows: true } => &v2::REVISION,
        Format::V2 { part_rows: false } => &v2::REVISION[..1],
    };
    for &sql in queries {
        hash.update(sql);
        let mut statement = connection.prepare_cached(sql).map_err(|_| unavailable())?;
        let mut rows = statement
            .query([info["id"].as_str().unwrap_or("")])
            .map_err(|_| unavailable())?;
        let mut count = 0;
        while let Some(row) = rows.next().map_err(|_| unavailable())? {
            count += 1;
            if count > MAX_ROWS {
                return Err(NativeError::new(
                    "unsupported",
                    "OpenCode 会话记录数超过读取限制",
                ));
            }
            let size = row
                .get::<_, i64>(3)
                .ok()
                .and_then(|n| u64::try_from(n).ok())
                .ok_or_else(unavailable)?;
            bytes = bytes.saturating_add(size);
            hash.update(
                serde_json::to_vec(&(
                    row.get::<_, String>(0).map_err(|_| unavailable())?,
                    row.get::<_, i64>(1).map_err(|_| unavailable())?,
                    row.get::<_, i64>(2).map_err(|_| unavailable())?,
                    size,
                ))
                .map_err(|_| unavailable())?,
            );
        }
    }
    if bytes > MAX_SESSION {
        return Err(NativeError::new(
            "unsupported",
            "OpenCode 单会话内容超过 64 MiB 读取限制",
        ));
    }
    Ok((format!("{:x}", hash.finalize()), bytes))
}
fn history(
    connection: &Connection,
    info: Value,
    bodies: bool,
    size: (Format, u64),
    mcp: opencode_mcp::Context,
    diagnostics: Vec<super::opencode_log::Diagnostic>,
    log_warnings: &[String],
) -> NativeResult<History> {
    let (format, bytes) = size;
    let first_user_title = if native_title(&info).is_none() {
        let id = info["id"].as_str().unwrap_or("");
        match format {
            Format::Legacy => first_user_title(connection, id)?,
            Format::V2 { .. } => v2::first_user_title(connection, id)?,
        }
    } else {
        None
    };
    let mut result = History {
        info,
        first_user_title,
        messages: vec![],
        parts: vec![],
        bytes,
        fingerprint: String::new(),
        warnings: vec![],
        coverage_warnings: mcp.warnings.clone(),
        mcp,
        diagnostics,
    };
    result.coverage_warnings.extend_from_slice(log_warnings);
    let mut hash = Sha256::new();
    hash.update(result.info.to_string());
    if let Some(title) = &result.first_user_title {
        hash.update(title);
    }
    hash.update(&result.mcp.fingerprint);
    hash.update(super::opencode_log::fingerprint(&result.diagnostics));
    hash.update(serde_json::to_vec(&result.coverage_warnings).map_err(|_| unavailable())?);
    if let Format::V2 { part_rows } = format {
        v2::populate(connection, &mut result, bodies, part_rows, &mut hash)?;
        result.fingerprint = format!("{:x}", hash.finalize());
        result.warnings.sort();
        result.warnings.dedup();
        return Ok(result);
    }
    for table in ["message", "part"] {
        hash.update(table);
        let data = if bodies {
            "data"
        } else if table == "message" {
            "CASE WHEN json_valid(data) THEN json_remove(data,'$.error.data.responseHeaders','$.error.data.responseBody','$.error.data.metadata','$.summary') ELSE NULL END"
        } else {
            "CASE WHEN json_valid(data) THEN json_set(json_remove(data,'$.text','$.state.output','$.state.error','$.state.metadata'),'$._replyChars', CASE WHEN json_extract(data,'$.type')='text' THEN length(trim(json_extract(data,'$.text'))) END) ELSE NULL END"
        };
        let parent = if table == "part" {
            "message_id"
        } else {
            "session_id"
        };
        let write_state = if !bodies && table == "part" {
            format!("CASE WHEN json_valid(data) THEN CASE WHEN json_extract(data,'$.tool') IN {WRITE_TOOLS}
                AND json_extract(data,'$.state.status')='completed' THEN json_remove(json_extract(data,'$.state'),'$.input') END END")
        } else {
            "NULL".into()
        };
        let sql = format!(
            "SELECT id,{parent},time_created,{data},length(CAST(data AS BLOB)),{write_state} FROM {table} WHERE session_id=?1 ORDER BY time_created,id LIMIT 100001"
        );
        let mut statement = connection.prepare(&sql).map_err(|_| unavailable())?;
        let mut rows = statement
            .query([result.info["id"].as_str().unwrap_or("")])
            .map_err(|_| unavailable())?;
        let mut count = 0;
        while let Some(row) = rows.next().map_err(|_| unavailable())? {
            count += 1;
            if count > MAX_ROWS {
                return Err(NativeError::new(
                    "unsupported",
                    "OpenCode 会话记录数超过读取限制",
                ));
            }
            let size = row
                .get::<_, i64>(4)
                .ok()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(unavailable)?;
            // SQL is bounded before collecting text; retain a partial result on
            // a damaged/oversized record instead of losing every other message.
            if size > MAX_RECORD {
                result
                    .warnings
                    .push("跳过超出 8 MiB 限制的原生记录。".into());
                continue;
            }
            let id: String = row.get(0).map_err(|_| unavailable())?;
            let parent: String = row.get(1).map_err(|_| unavailable())?;
            let created: i64 = row.get(2).map_err(|_| unavailable())?;
            let raw: Option<String> = row.get(3).map_err(|_| unavailable())?;
            hash.update(
                serde_json::to_vec(&(&id, &parent, created, &raw)).map_err(|_| unavailable())?,
            );
            let Some(mut data) = raw
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .filter(Value::is_object)
            else {
                result
                    .warnings
                    .push("跳过无法解析的 OpenCode 消息或片段。".into());
                continue;
            };
            if !valid_id(&id) {
                result.warnings.push("跳过身份格式不受支持的记录。".into());
                continue;
            }
            let state: Option<String> = row.get(5).map_err(|_| unavailable())?;
            check_write_state(&mut data, state.as_deref());
            let record = Record {
                id,
                parent,
                created,
                data,
            };
            if table == "message" {
                result.messages.push(record);
            } else {
                result.parts.push(record);
            }
        }
    }
    result.fingerprint = format!("{:x}", hash.finalize());
    result.warnings.sort();
    result.warnings.dedup();
    Ok(result)
}

#[derive(Default)]
pub(super) struct Scan {
    pub files: HashMap<PathBuf, IndexedFile>,
    pub total: usize,
    pub skipped: usize,
    legacy_incomplete: bool,
}
impl Scan {
    fn skip(&mut self, format: Format) {
        self.skipped += 1;
        self.legacy_incomplete |= matches!(format, Format::Legacy);
    }
}
pub(super) struct OpenCodeSource;
impl crate::plugin::BuiltinPlugin for OpenCodeSource {
    fn descriptor(&self) -> crate::plugin::PluginDescriptor {
        super::source_plugins::descriptor("opencode", "io.localagent.builtin.source.opencode")
    }
    fn prepare(&self) -> Result<crate::plugin::PluginResources, crate::plugin::PluginError> {
        Ok(crate::plugin::PluginResources::default())
    }
}
impl super::source_plugins::ReadOnlySessionSource for OpenCodeSource {
    fn agent(&self) -> &'static str {
        "opencode"
    }
    fn has_database_activity(&self) -> bool {
        true
    }
    fn mcp_config(
        &self,
        context: &super::source_plugins::SourceContext<'_>,
        phase: super::mcp::ConfigPhase,
        scope: &mut super::mcp::ConfigScope<'_>,
        inventory: &mut super::mcp::Inventory,
    ) -> NativeResult<()> {
        if phase == super::mcp::ConfigPhase::Projects {
            context.check()?;
            super::mcp::config_sources::opencode_projects(context, scope, inventory);
        }
        Ok(())
    }
    fn memory(
        &self,
        context: &super::source_plugins::SourceContext<'_>,
        agent: &str,
        selected: Option<&str>,
        projects: &std::collections::BTreeSet<String>,
    ) -> NativeResult<super::MemorySnapshot> {
        super::memory::read(context, agent, "opencode", selected, projects)
    }
    fn activities(
        &self,
        context: &super::source_plugins::SourceContext<'_>,
        _files: &[IndexedFile],
        now: chrono::DateTime<chrono::Utc>,
    ) -> NativeResult<Option<(Vec<super::live::NativeActivity>, bool)>> {
        context.check()?;
        super::opencode_live::messages(context.home, now).map(Some)
    }
    fn scan(
        &self,
        context: &super::source_plugins::SourceContext<'_>,
        previous: &HashMap<PathBuf, IndexedFile>,
    ) -> NativeResult<super::source_plugins::SourceScan> {
        let by_id = previous
            .values()
            .map(|f| (f.summary.native_id.clone(), f.clone()))
            .collect();
        context.check()?;
        let connection = open_database(context.home)?;
        let has_v2 = has_table(&connection, "session_v2")?;
        let has_legacy = has_legacy_tables(&connection)?;
        if !has_legacy && !has_v2 {
            return Err(unavailable());
        }
        let current = v2::format(&connection)?;
        let mut infos = if has_legacy {
            sessions(&connection, current.is_some())?
                .into_iter()
                .map(|info| (Format::Legacy, info))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let v2_projects = has_v2.then(|| v2_routing_projects(&connection, &|| context.check()));
        let mut v2_error =
            (has_v2 && current.is_none()).then(|| "OpenCode 2.x 的会话历史表暂不可读取。".into());
        if let Some(format) = current {
            match v2::infos(&connection, None) {
                Ok(current) => {
                    infos.extend(current.into_iter().map(|info| (format, info)));
                    infos.sort_by(|(_, a), (_, b)| {
                        b["updated"]
                            .as_i64()
                            .cmp(&a["updated"].as_i64())
                            .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
                    });
                }
                Err(error) => v2_error = Some(error.message),
            }
        }
        let result = scan_checked(
            context.home,
            &connection,
            &by_id,
            infos,
            context.storage,
            &|| context.check(),
        )?;
        let mut scan = super::source_plugins::SourceScan::database(
            result.files,
            result.total,
            result.skipped,
            (result.skipped > 0)
                .then(|| "部分 OpenCode 会话记录未完整读取，已保留可读内容。".into()),
            previous,
        );
        scan.scanned = scan.count;
        scan.versions = scan
            .files
            .values()
            .filter_map(|f| f.summary.agent_version.clone())
            .collect();
        scan.versions.sort();
        scan.versions.dedup();
        if let Some(projects) = v2_projects {
            match projects {
                Ok(projects) if !projects.by_session.is_empty() || !has_legacy => {
                    let mut verified = if result.legacy_incomplete {
                        RouteProjects::default()
                    } else {
                        RouteProjects::indexed(scan.files.values().filter_map(|file| {
                            (!projects.by_session.contains_key(&file.summary.native_id))
                                .then_some(&file.summary)
                        }))
                    };
                    // A migrated session uses its current 2.x directory, including an unknown one.
                    verified.by_session.extend(projects.by_session);
                    verified.choices.extend(projects.choices);
                    scan.verified_route_projects = Some(verified);
                }
                Ok(_) => {}
                Err(error) => {
                    // An unreadable 2.x index cannot authorize an older copy of a migrated session.
                    scan.verified_route_projects = Some(RouteProjects::default());
                    scan.error.get_or_insert(error.message);
                }
            }
        }
        scan.error = scan.error.or(v2_error);
        Ok(scan)
    }
    fn conversation(
        &self,
        context: &super::source_plugins::SourceContext<'_>,
        indexed: &IndexedFile,
        cursor: Option<&str>,
        anchor: Option<&str>,
    ) -> NativeResult<super::Conversation> {
        context.check()?;
        conversation(context.home, &indexed.summary.native_id, cursor, anchor)
    }
}

fn v2_routing_projects(
    connection: &Connection,
    check: &dyn Fn() -> NativeResult<()>,
) -> NativeResult<RouteProjects> {
    let mut statement = connection
        .prepare(
            "SELECT CASE WHEN length(CAST(id AS BLOB))<=256 THEN id END,
                    CASE WHEN length(CAST(directory AS BLOB))<=2048 THEN directory END
             FROM session_v2 LIMIT ?1",
        )
        .map_err(|_| unavailable())?;
    let rows = statement
        .query_map([(MAX_SESSIONS + 1) as i64], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
            ))
        })
        .map_err(|_| unavailable())?;
    let mut projects = RouteProjects::default();
    let mut paths = parser::ProjectCache::default();
    for (index, row) in rows.enumerate() {
        check()?;
        if index >= MAX_SESSIONS {
            return Err(NativeError::new(
                "unsupported",
                "OpenCode 2.x 项目索引超过读取限制",
            ));
        }
        let (id, directory) = row.map_err(|_| unavailable())?;
        let Some(id) = id.filter(|id| valid_id(id)) else {
            continue;
        };
        let project = directory
            .as_deref()
            .filter(|path| !path.chars().any(char::is_control))
            .and_then(|path| paths.identity(path));
        let project_id = project.as_ref().map(|project| project.id.clone());
        if let Some(project) = project {
            projects
                .choices
                .entry(project.id.clone())
                .or_insert_with(|| project.into());
        }
        if projects.by_session.insert(id, project_id).is_some() {
            return Err(unavailable());
        }
    }
    Ok(projects)
}

fn scan_checked(
    home: &Path,
    connection: &Connection,
    previous: &HashMap<String, IndexedFile>,
    infos: Vec<(Format, Value)>,
    storage: Option<&super::storage::Cache>,
    check: &dyn Fn() -> NativeResult<()>,
) -> NativeResult<Scan> {
    check()?;
    let mut result = Scan {
        total: infos.len(),
        legacy_incomplete: infos
            .iter()
            .skip(MAX_SESSIONS)
            .any(|(format, _)| matches!(format, Format::Legacy)),
        ..Default::default()
    };
    if infos.len() > MAX_SESSIONS {
        result.skipped += 1;
    }
    let mut contexts = HashMap::new();
    let mut projects = parser::ProjectCache::default();
    let logs = super::opencode_log::load(home);
    for (format, info) in infos.into_iter().take(MAX_SESSIONS) {
        check()?;
        let id = info["id"].as_str().unwrap_or("").to_string();
        if !valid_id(&id) {
            result.skip(format);
            continue;
        }
        let directory = info["directory"].as_str().unwrap_or("");
        let mcp = contexts
            .entry(directory.to_owned())
            .or_insert_with(|| opencode_mcp::load(home, directory))
            .clone();
        let Ok((database_revision, bytes)) = revision(connection, &info, format) else {
            result.skip(format);
            continue;
        };
        let diagnostics = logs.sessions.get(&id).cloned().unwrap_or_default();
        let revision = format!(
            "{database_revision}:{}:{}:{:?}",
            mcp.fingerprint,
            super::opencode_log::fingerprint(&diagnostics),
            logs.warnings
        );
        let index_path = path(home).with_file_name(format!("opencode-session-{id}"));
        let indexed = if let Some(old) = previous
            .get(&id)
            .filter(|old| old.database_revision.as_deref() == Some(&revision))
        {
            old.clone()
        } else {
            if let Some(cache) = storage {
                match cache.lookup(
                    "opencode",
                    &index_path,
                    &path(home),
                    (bytes, 0, 0, 0, 0),
                    &Default::default(),
                    Some(&revision),
                ) {
                    super::storage::Lookup::Hit(old) if old.summary.native_id == id => {
                        result.files.insert(index_path, *old);
                        continue;
                    }
                    super::storage::Lookup::Evicted => {
                        result.skip(format);
                        continue;
                    }
                    _ => (),
                }
            }
            let Ok(mut parsed) = history(
                connection,
                info,
                false,
                (format, bytes),
                mcp,
                diagnostics,
                &logs.warnings,
            )
            .and_then(|h| parser::opencode_index(&path(home), h, &mut projects)) else {
                result.skip(format);
                continue;
            };
            if let Some(old) = previous
                .get(&id)
                .filter(|old| old.summary.project_path == parsed.summary.project_path)
            {
                parsed.summary.project_id = old.summary.project_id.clone();
                parsed.summary.project_root = old.summary.project_root.clone();
                for write in &mut parsed.writes {
                    if let Some(project) = &parsed.summary.project_id {
                        write.project_id = project.clone();
                    }
                }
                for write in &mut parsed.deliverable_writes {
                    if let Some(project) = &parsed.summary.project_id {
                        write.project_id = project.clone();
                    }
                }
            }
            IndexedFile {
                model_usage: None,
                subagents: Default::default(),
                fact_calls: super::domain_facts::CallIndex::new(&parsed.calls),
                activity_messages: Default::default(),
                context: parsed.context.usage_summary(),
                native_products: parsed.summary.agent_products.clone(),
                native_unknown_non_calls: parsed.unknown_non_calls,
                agent: "opencode".into(),
                path: path(home),
                stamp: (bytes, 0, 0, 0, 0),
                title_stamp: None,
                database_revision: Some(revision),
                segments: Default::default(),
                summary: parsed.summary,
                calls: std::sync::Arc::new(parsed.calls),
                writes: parsed.writes,
                output_images: parsed.output_images,
                skill_index: parsed.skill_index.into(),
                deliveries: parsed.deliveries,
                deliverable_writes: parsed.deliverable_writes,
            }
        };
        if indexed.summary.partial {
            result.skip(format);
        }
        result.files.insert(index_path, indexed);
    }
    Ok(result)
}

#[cfg(test)]
pub(super) fn scan(home: &Path, previous: &HashMap<String, IndexedFile>) -> NativeResult<Scan> {
    let connection = open(home)?;
    let infos = sessions(&connection, false)?
        .into_iter()
        .map(|info| (Format::Legacy, info))
        .collect();
    scan_checked(home, &connection, previous, infos, None, &|| Ok(()))
}

pub(super) fn conversation(
    home: &Path,
    id: &str,
    page_cursor: Option<&str>,
    anchor: Option<&str>,
) -> NativeResult<super::Conversation> {
    let connection = open_database(home)?;
    let current = if let Some(format) = v2::format(&connection)?
        && v2::contains(&connection, id)?
    {
        v2::infos(&connection, Some(id))?
            .pop()
            .map(|info| (format, info))
    } else {
        None
    };
    let (format, info) = if let Some(current) = current {
        current
    } else if has_legacy_tables(&connection)?
        && let Some(info) = sessions(&connection, false)?
            .into_iter()
            .find(|v| v["id"].as_str() == Some(id))
    {
        (Format::Legacy, info)
    } else {
        return Err(NativeError::new(
            "not_found",
            "OpenCode 会话已删除或不在读取范围内",
        ));
    };
    let (_, bytes) = revision(&connection, &info, format)?;
    let mcp = opencode_mcp::load(home, info["directory"].as_str().unwrap_or(""));
    let mut logs = super::opencode_log::load(home);
    let history = history(
        &connection,
        info,
        true,
        (format, bytes),
        mcp,
        logs.sessions.remove(id).unwrap_or_default(),
        &logs.warnings,
    )?;
    let fingerprint = format!("opencode-{}", history.fingerprint);
    let offset = super::cursor(page_cursor, &fingerprint)?;
    let mut parsed = parser::opencode(
        &path(home),
        history,
        Some(parser::Window { offset, anchor }),
    )?;
    let partial = parsed.summary.partial;
    // SQLite rows can change in place. Reject a changed cursor instead of
    // joining pages from two different native conversation snapshots.
    parsed.warnings.push("只读 OpenCode 历史记录；对话或 MCP 配置更新后需刷新再继续分页。MCP 当前配置关联不代表当时配置或当前已连接；运行时、远程和系统托管配置未读取，无法确认的来源保留未知。".into());
    parsed.warnings.push("模型异常补充当前 opencode.log 末尾的明确 Session 记录；同会话同类错误合并展示，轮次 / 最终结果未知，日志条数不代表请求 / 重试次数。日志未留存的错误可能缺失。".into());
    Ok(super::Conversation {
        context: parsed.context,
        session: parsed.summary,
        items: parsed.events,
        total: parsed.total,
        next_cursor: (parsed.end < parsed.total).then(|| format!("{fingerprint}:{}", parsed.end)),
        as_of: super::now(),
        coverage: if partial { "partial" } else { "native_history" },
        warnings: parsed.warnings,
    })
}
