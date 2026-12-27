//! Optional, disposable index of authorized native sessions.
use super::{
    source_plugins::{ReadOnlySessionSource, SourceContext, SourceScan},
    *,
};
use crate::providers::files;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use uuid::Uuid;

mod index;
pub(in crate::sessions) mod snapshot;
#[cfg(test)]
mod tests;
mod warehouse;
pub(super) use index::{Lookup, key as path_key, search_text};
pub use warehouse::Batch;

const MIB: u64 = 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Destination {
    pub url: String,
    pub database: String,
    pub user: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    pub directory: Option<PathBuf>,
    pub max_sessions: u32,
    pub max_mib: u32,
    pub retention_days: Option<u32>,
    pub search: bool,
    pub bodies: bool,
    pub local_warehouse: bool,
    pub clickhouse: Option<Destination>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            directory: None,
            max_sessions: 50_000,
            max_mib: 900,
            retention_days: None,
            search: true,
            bodies: false,
            local_warehouse: false,
            clickhouse: None,
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=1_000_000).contains(&self.max_sessions)
            || !(16..=102_400).contains(&self.max_mib)
            || self
                .retention_days
                .is_some_and(|n| !(1..=36500).contains(&n))
            || (!self.enabled && (self.bodies || self.local_warehouse || self.clickhouse.is_some()))
            || (self.bodies && !self.search)
        {
            return Err("请核对存储容量、会话数量、保留时间和索引选项".into());
        }
        if let Some(remote) = &self.clickhouse {
            remote.validate()?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Config {
    id: String,
    revision: u64,
    settings: Settings,
    secret: Option<String>,
}
impl Config {
    fn read(root: &Path) -> Result<(Option<Self>, files::Stamp), String> {
        let file = files::read_protected(&config_path(root)).map_err(|e| e.message)?;
        let config = file
            .bytes
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|_| "本机会话存储配置损坏".to_owned())
            })
            .transpose()?;
        Ok((config, file.stamp))
    }

    fn credential_account(&self) -> Option<String> {
        Some(
            self.settings
                .clickhouse
                .as_ref()?
                .credential_account(self.secret.as_deref()?),
        )
    }
}
impl Default for Config {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            revision: 0,
            settings: Settings::default(),
            secret: None,
        }
    }
}

pub(super) struct Cache {
    root: PathBuf,
    inner: Mutex<State>,
}
struct State {
    config: Config,
    db: Option<Connection>,
    error: Option<String>,
    last_scan: Option<String>,
    last_sync: Option<String>,
    sync_error: Option<String>,
    restored: u64,
    dirty: bool,
    verified: HashSet<String>,
    failed: HashSet<String>,
    last_trim: Option<i64>,
}

fn config_path(root: &Path) -> PathBuf {
    root.join("native-storage-v1.json")
}
fn path_for(root: &Path, c: &Config) -> PathBuf {
    c.settings
        .directory
        .as_deref()
        .unwrap_or(root)
        .join(format!("Worksha-{}", c.id))
        .join("sessions.sqlite3")
}

fn database(root: &Path, c: &Config) -> Result<Option<Connection>, String> {
    if !c.settings.enabled {
        return Ok(None);
    }
    c.settings.validate()?;
    if Uuid::parse_str(&c.id).is_err()
        || c.secret
            .as_ref()
            .is_some_and(|s| Uuid::parse_str(s).is_err())
    {
        return Err("本机会话存储标识无效".into());
    }
    let file = path_for(root, c);
    let dir = file.parent().ok_or("会话目录无效")?;
    if !dir.parent().is_some_and(Path::is_dir) {
        return Err("所选存储位置不可用，请检查磁盘是否已连接".into());
    }
    files::private_dir(dir).map_err(|e| e.message)?;
    for name in [
        "sessions.sqlite3",
        "sessions.sqlite3-shm",
        "sessions.sqlite3-wal",
        "sessions.sqlite3-journal",
    ] {
        let p = dir.join(name);
        files::checked_path(&p).map_err(|e| e.message)?;
        if let Ok(m) = p.symlink_metadata()
            && (!m.is_file()
                || m.nlink() != 1
                || m.uid() != unsafe { libc::geteuid() }
                || m.mode() & 0o077 != 0)
        {
            return Err("会话存储需要当前用户独占的普通文件".into());
        }
    }
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&file)
        .map_err(|_| "会话缓存不可写")?;
    let mut db = Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| "会话缓存无法打开")?;
    db.busy_timeout(std::time::Duration::from_millis(300))
        .map_err(|_| "会话缓存忙")?;
    db.execute_batch("PRAGMA auto_vacuum=FULL; PRAGMA journal_mode=WAL; PRAGMA trusted_schema=OFF;
        PRAGMA wal_autocheckpoint=128; PRAGMA journal_size_limit=0; PRAGMA secure_delete=ON;
        CREATE TABLE IF NOT EXISTS entries(
          id INTEGER PRIMARY KEY, agent TEXT NOT NULL,key TEXT UNIQUE NOT NULL, generation TEXT NOT NULL,
          updated INTEGER NOT NULL, size INTEGER NOT NULL, payload BLOB, checksum BLOB, session TEXT,
          millis INTEGER NOT NULL DEFAULT 0);
        CREATE INDEX IF NOT EXISTS by_agent ON entries(agent);
        CREATE VIRTUAL TABLE IF NOT EXISTS search USING fts5(text,tokenize='trigram',detail=none);
        INSERT INTO search(search,rank) VALUES('secure-delete',1);
        CREATE TABLE IF NOT EXISTS bodies(id INTEGER PRIMARY KEY,messages TEXT NOT NULL);
        CREATE TEMP TABLE seen(key TEXT PRIMARY KEY);
        ").map_err(|e|format!("会话索引初始化失败 {e}"))?;
    index::init_recency(&mut db).map_err(|_| "无法更新会话时间索引")?;
    warehouse::init(&db).map_err(|_| "用量数仓初始化失败")?;
    // Reserve space for SQLite journals, the pre-existing model cache and its WAL.
    limit(&db, u64::from(c.settings.max_mib) * MIB * 7 / 10)?;
    Ok(Some(db))
}

pub(super) fn limit(db: &Connection, bytes: u64) -> Result<(), String> {
    let page: i64 = db
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .map_err(|_| "无法读取存储页大小")?;
    db.pragma_update(None, "max_page_count", bytes as i64 / page)
        .map_err(|_| "无法设置存储上限".to_owned())
}

fn footprint(path: &Path) -> u64 {
    ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| {
            let mut p = path.as_os_str().to_owned();
            p.push(suffix);
            fs::metadata(p).ok().map(|m| m.len())
        })
        .sum()
}

impl Cache {
    pub(super) fn max_mib(&self) -> u32 {
        self.inner.lock().map_or(900, |s| s.config.settings.max_mib)
    }
    pub(super) fn finish_scan(&self) {
        if let Ok(mut state) = self.inner.lock()
            && state.error.is_none()
        {
            state.dirty = false
        }
    }
    pub(super) fn open(directory: &Path) -> Self {
        let root = directory
            .canonicalize()
            .unwrap_or_else(|_| directory.into());
        let (config, mut error) = match Config::read(&root) {
            Ok((v, _)) => (v.unwrap_or_default(), None),
            Err(e) => (Config::default(), Some(e)),
        };
        let db = match database(&root, &config) {
            Ok(d) => d,
            Err(e) => {
                error = Some(e);
                None
            }
        };
        Self {
            root,
            inner: Mutex::new(State {
                config,
                db,
                error,
                last_scan: None,
                last_sync: None,
                sync_error: None,
                restored: 0,
                dirty: false,
                verified: HashSet::new(),
                failed: HashSet::new(),
                last_trim: None,
            }),
        }
    }

    pub(super) fn forget(&self, agent: &str) {
        let Ok(mut state) = self.inner.lock() else {
            return;
        };
        state.verified.remove(agent);
        state.failed.remove(agent);
        if let Some(db) = &mut state.db
            && index::purge(db, Some(agent)).is_err()
        {
            state.error = Some("来源已关闭，缓存清理失败，请检查存储位置".into())
        }
    }
}

impl NativeSessions {
    fn cache(&self) -> Result<&Cache, String> {
        self.storage
            .as_ref()
            .ok_or_else(|| "当前后台没有原生存储目录".into())
    }
    pub fn storage_status(&self) -> Result<Value, String> {
        let cache = self.cache()?;
        let state = cache.inner.lock().map_err(|_| "会话缓存暂不可用")?;
        let config = &state.config;
        let path = path_for(&cache.root, config);
        let mut status = json!({"storeId":config.id,"revision":config.revision,"value":config.settings,"path":path,
            "credentialSaved":config.secret.is_some(),"error":state.error,"lastScan":state.last_scan,
            "lastSync":state.last_sync,"syncError":state.sync_error,"restored":state.restored,
            "bytes":footprint(&path)+footprint(&cache.root.join("native-usage.sqlite3")),
            "count":null,"evicted":null,"pending":null,"facts":null,"daily":[],
        });
        if let Some(db) = &state.db {
            let data = db
                .query_row(
                    "SELECT count(payload), count(*)-count(payload),
                    (SELECT count(*) FROM queue WHERE payload IS NOT NULL),
                    (SELECT count(*) FROM usage_facts) FROM entries",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                        ))
                    },
                )
                .map_err(|_| "无法读取索引统计")?;
            status["count"] = json!(data.0);
            status["evicted"] = json!(data.1);
            status["pending"] = json!(data.2);
            status["facts"] = json!(data.3);
            if config.settings.local_warehouse {
                status["daily"] = warehouse::daily(db).map_err(|_| "无法读取本地数仓")?;
            }
        }
        Ok(status)
    }

    pub fn save_storage(
        &self,
        id: &str,
        revision: u64,
        mut settings: Settings,
        secret: Option<String>,
        rebuild: bool,
    ) -> Result<Option<String>, String> {
        settings.validate()?;
        let cache = self.cache()?;
        let _scan = self.scan_lock.lock().map_err(|_| "会话扫描暂不可用")?;
        if let Some(path) = &settings.directory {
            if !path.is_absolute()
                || !path.is_dir()
                || path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err("请选择已存在的本地目录".into());
            }
            let p = path.canonicalize().map_err(|_| "存储位置不可用")?;
            if [".claude", ".codex", ".hermes", ".local/share/opencode"]
                .iter()
                .any(|name| p.starts_with(self.home.join(name)))
            {
                return Err("不能将缓存写入原生 Agent 目录".into());
            }
            settings.directory = Some(p);
        }
        let mut state = cache.inner.lock().map_err(|_| "会话缓存暂不可用")?;
        let old = state.config.clone();
        if old.id != id || old.revision != revision {
            return Err("存储设置已更新，请重新读取".into());
        }
        // A restored or externally edited file can disagree with the revision
        // still served by this process. Check before any purge or queue reset.
        let (persisted, stamp) = Config::read(&cache.root)?;
        if persisted.as_ref().map_or(old.revision != 0, |v| v != &old) {
            return Err("存储设置已更新，请重启 Worksha 后重新核对".into());
        }
        let keep = settings.clickhouse.is_some() && settings.clickhouse == old.settings.clickhouse;
        let secret = secret.or_else(|| if keep { old.secret.clone() } else { None });
        let config = Config {
            id: old.id.clone(),
            revision: revision.checked_add(1).ok_or("存储配置版本无效")?,
            settings,
            secret,
        };
        let moved = config.settings.directory != old.settings.directory;
        let reset = moved || rebuild || !config.settings.enabled;
        let reindex = old.settings.search != config.settings.search
            || old.settings.bodies != config.settings.bodies;
        let mut db = database(&cache.root, &config)?;
        if old.settings.enabled && state.db.is_none() && (moved || !config.settings.enabled) {
            return Err("原缓存不可用，请连接原磁盘后清理或更换位置".into());
        }
        if let Some(previous) = &mut state.db
            && reset
        {
            index::purge(previous, None).map_err(|_| "无法清理原会话缓存")?;
        }
        if let Some(db) = &mut db {
            if (config.settings.local_warehouse && !old.settings.local_warehouse)
                || (config.settings.clickhouse.is_some() && !keep)
            {
                db.execute("DELETE FROM warehouse_ready", [])
                    .map_err(|_| "无法更新数仓回填进度")?;
            }
            if reindex && !reset {
                index::clear_index(db).map_err(|_| "无法重建会话搜索索引")?;
            }
            if config.settings.max_sessions > old.settings.max_sessions
                || config.settings.max_mib > old.settings.max_mib
                || config.settings.retention_days != old.settings.retention_days
            {
                db.execute("DELETE FROM entries WHERE payload IS NULL", [])
                    .map_err(|_| "无法更新索引范围")?;
            }
            index::trim(db, &config.settings)
                .map_err(|_| "无法调整容量，请核对存储空间和待同步数据")?;
            limit(db, u64::from(config.settings.max_mib) * MIB * 7 / 10)?;
            if !config.settings.local_warehouse {
                db.execute("DELETE FROM usage_facts", [])
                    .map_err(|_| "数仓清理失败")?;
            }
            if !keep {
                db.execute("DELETE FROM queue", [])
                    .map_err(|_| "同步队列清理失败")?;
            }
        }
        files::replace(
            &config_path(&cache.root),
            &stamp,
            Some(&serde_json::to_vec(&config).map_err(|_| "存储配置格式无效")?),
            0o600,
        )
        .map_err(|e| e.message)?;
        let obsolete = old
            .credential_account()
            .filter(|s| Some(s) != config.credential_account().as_ref());
        if let Some(usage) = &self.usage_store {
            usage.set_limit(config.settings.max_mib);
        }
        state.config = config;
        state.db = db;
        state.restored = 0;
        state.dirty = true;
        state.verified.clear();
        state.failed.clear();
        state.last_trim = None;
        state.error = None;
        state.sync_error = None;
        state.last_scan = None;
        state.last_sync = None;
        drop(state);
        if let Ok(mut parser) = self.index_cache.lock() {
            *parser = Default::default();
        }
        Ok(obsolete)
    }
}
