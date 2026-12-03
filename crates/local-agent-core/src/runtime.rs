//! Private discovery records shared by the desktop owner and its local service.
use crate::providers::{ConfigError, files};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Path, PathBuf},
};

pub const PROTOCOL: u32 = 1;
pub const IAM_PROTOCOL_HEADER: &str = "x-local-agent-iam-protocol";
pub const IAM_PROTOCOL: &str = "1";
pub const DESKTOP_ID: &str = "app.localagent.desktop";
pub const LEGACY_DESKTOP_ID: &str = "app.localagent.test.dd10794";
pub const DESKTOP_UPGRADE_MARKER: &str = "local-agent-managed-upgrade";
const DESKTOP_STORE_RECORD: &str = "adopted-desktop-store.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Identity {
    pub protocol: u32,
    pub version: String,
    pub instance_id: String,
    pub pid: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub persistent: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceRecord {
    pub identity: Identity,
    pub port: u16,
    pub token: String,
}

pub fn directory(data: &Path) -> PathBuf {
    data.join("runtime")
}

pub fn desktop_data_dir(identifier: &str) -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("LOCAL_AGENT_DATA_DIR") {
        let path = PathBuf::from(path);
        files::checked_path(&path).map_err(|e| e.message)?;
        return Ok(path);
    }
    let root = dirs::data_dir().ok_or("无法确定应用数据目录")?;
    if identifier == DESKTOP_ID {
        return canonical_desktop_store(&root);
    }
    Ok(root.join(identifier))
}

/// Distribution packages seal this marker into both the app and its sidecar.
/// Local builds and other native clients retain the normal readonly startup path.
pub fn packaged_desktop_upgrade() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|executable| {
            executable
                .parent()?
                .parent()
                .map(|contents| contents.join("Resources").join(DESKTOP_UPGRADE_MARKER))
        })
        .is_some_and(|path| {
            std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() == 2)
                && std::fs::read(path).is_ok_and(|value| value == b"1\n")
        })
}

pub fn prepare_desktop_upgrade() -> Result<(), String> {
    if std::env::var_os("LOCAL_AGENT_DATA_DIR").is_some() {
        return Ok(());
    }
    let root = dirs::data_dir().ok_or("无法确定应用数据目录")?;
    let home = dirs::home_dir().ok_or("无法确定 OpenCode 用户目录")?;
    adopt_legacy_desktop_store(&root, &home).map_err(|error| error.message)
}

fn canonical_desktop_store(root: &Path) -> Result<PathBuf, String> {
    let canonical = root.join(DESKTOP_ID);
    let record = files::read(&canonical.join(DESKTOP_STORE_RECORD)).map_err(|e| e.message)?;
    let Some(bytes) = record.bytes else {
        return Ok(canonical);
    };
    let legacy = root.join(LEGACY_DESKTOP_ID);
    let current_id = legacy_store_id(&legacy).map_err(|e| e.message)?;
    if record.stamp.mode != 0o600
        || canonical.join("local-agent.sqlite3").exists()
        || current_id.as_deref().map(str::as_bytes) != Some(bytes.as_slice())
    {
        return Err("升级保留的数据目录无法核对，原记录已保留".into());
    }
    Ok(legacy)
}

fn legacy_database(data: &Path) -> Result<Option<rusqlite::Connection>, ConfigError> {
    let db = data.join("local-agent.sqlite3");
    files::checked_path(&db)?;
    if !db.is_file() {
        return Ok(None);
    }
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::symlink_metadata(&db).map_err(|_| invalid_upgrade())?;
    if metadata.uid() != crate::providers::current_uid() || metadata.nlink() != 1 {
        return Err(invalid_upgrade());
    }
    rusqlite::Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map(Some)
    .map_err(|_| invalid_upgrade())
}

pub fn legacy_store_id(data: &Path) -> Result<Option<String>, ConfigError> {
    let Some(connection) = legacy_database(data)? else {
        return Ok(None);
    };
    let id: String = connection
        .query_row(
            "SELECT store_id FROM model_service_operation_scope WHERE id=1",
            [],
            |row| row.get(0),
        )
        .map_err(|_| invalid_upgrade())?;
    if !uuid::Uuid::parse_str(&id)
        .is_ok_and(|value| value.get_version_num() == 4 && value.to_string() == id)
    {
        return Err(invalid_upgrade());
    }
    Ok(Some(id))
}

pub fn legacy_opencode_binding(
    data: &Path,
    id: &str,
) -> Result<Option<crate::routing::Binding>, ConfigError> {
    let Some(connection) = legacy_database(data)? else {
        return Ok(None);
    };
    Ok(crate::routing::binding(&connection, id)?.filter(|binding| binding.agent_id == "opencode"))
}

fn invalid_upgrade() -> ConfigError {
    ConfigError::new(
        "invalid_upgrade_store",
        "无法核对旧版本的数据身份，原数据已保留",
    )
}

fn adopt_legacy_desktop_store(root: &Path, home: &Path) -> Result<(), ConfigError> {
    let canonical = root.join(DESKTOP_ID);
    let marker = canonical.join(DESKTOP_STORE_RECORD);
    files::checked_path(&canonical.join("local-agent.sqlite3"))?;
    if canonical.join("local-agent.sqlite3").exists() || files::read(&marker)?.bytes.is_some() {
        return Ok(());
    }
    let legacy = root.join(LEGACY_DESKTOP_ID);
    let listener = files::read(&legacy.join("gateway/listener.json"))?;
    let Some(port) = listener
        .bytes
        .as_deref()
        .filter(|_| listener.stamp.mode == 0o600)
        .and_then(|bytes| serde_json::from_slice::<u16>(bytes).ok())
    else {
        return Ok(());
    };
    if !legacy.join("local-agent.sqlite3").is_file() {
        return Ok(());
    }
    let routes = crate::providers::configured_route_ids(home, port)?;
    if routes.is_empty() {
        return Ok(());
    }
    let _desktop = lock(&canonical, "desktop.lock")?;
    let _legacy_desktop = lock(&legacy, "desktop.lock")?;
    let _legacy_service = ServiceGuard::acquire(&legacy)?;
    let _legacy_gateway = files::exclusive_lock(&legacy.join("gateway/listener.lock"))?;
    if canonical.join("local-agent.sqlite3").exists() || files::read(&marker)?.bytes.is_some() {
        return Ok(());
    }
    let db = legacy_database(&legacy)?.ok_or_else(invalid_upgrade)?;
    let known = routes.iter().any(|route| {
        files::read_protected(&legacy.join(format!("gateway/route-{route}.json"))).is_ok_and(
            |record| {
                record.stamp.mode == 0o600
                    && record
                        .bytes
                        .as_deref()
                        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
                        .is_some_and(|route| route["agent"] == "opencode")
            },
        ) || db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM gateway_bindings WHERE id=?1 AND agent='opencode')",
                [route],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false)
    });
    if known && let Some(id) = legacy_store_id(&legacy)? {
        // Keep the original path so encrypted backups, route and model IDs,
        // and any active provider scope remain usable after the app replacement.
        files::atomic_write_new_private(&marker, id.as_bytes())?;
    }
    Ok(())
}

pub fn lock(data: &Path, name: &str) -> Result<File, ConfigError> {
    let directory = directory(data);
    files::private_dir(&directory)?;
    files::exclusive_lock(&directory.join(name))
}

pub fn read_service(data: &Path) -> Result<Option<ServiceRecord>, String> {
    let file = files::read_protected(&directory(data).join("service.json"))
        .map_err(|error| error.message)?;
    let Some(bytes) = file.bytes else {
        return Ok(None);
    };
    if file.stamp.mode != 0o600 {
        return Err("本地服务连接文件权限异常，请检查应用数据目录".into());
    }
    let record: ServiceRecord = serde_json::from_slice(&bytes)
        .map_err(|_| "本地服务连接文件无法读取，请检查应用数据目录")?;
    if record.port == 0
        || record.identity.pid == 0
        || uuid::Uuid::parse_str(&record.identity.instance_id).is_err()
        || record.token.len() < 32
        || record.token.len() > 256
        || !record.token.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err("本地服务连接文件内容无效".into());
    }
    Ok(Some(record))
}

pub struct ServiceGuard {
    _lock: File,
    data: PathBuf,
    instance_id: String,
}

impl ServiceGuard {
    pub fn acquire(data: &Path) -> Result<Self, ConfigError> {
        Ok(Self {
            _lock: lock(data, "service.lock")?,
            data: data.to_path_buf(),
            instance_id: uuid::Uuid::new_v4().to_string(),
        })
    }

    pub fn publish(&self, port: u16, token: String, version: &str) -> Result<Identity, String> {
        self.publish_mode(port, token, version, false)
    }

    pub fn publish_mode(
        &self,
        port: u16,
        token: String,
        version: &str,
        persistent: bool,
    ) -> Result<Identity, String> {
        let identity = Identity {
            protocol: PROTOCOL,
            version: version.into(),
            instance_id: self.instance_id.clone(),
            pid: std::process::id(),
            persistent,
        };
        let record = ServiceRecord {
            identity: identity.clone(),
            port,
            token,
        };
        let bytes = serde_json::to_vec(&record).map_err(|_| "无法保存本地服务连接信息")?;
        files::atomic_write(&directory(&self.data).join("service.json"), &bytes, 0o600)
            .map_err(|error| error.message)?;
        Ok(identity)
    }
}

impl Drop for ServiceGuard {
    fn drop(&mut self) {
        // Never remove another owner's publication (including a replaced record).
        if read_service(&self.data)
            .ok()
            .flatten()
            .is_some_and(|record| record.identity.instance_id == self.instance_id)
        {
            let _ = std::fs::remove_file(directory(&self.data).join("service.json"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn service_and_desktop_have_independent_exclusive_lifetimes() {
        let temp = temp();
        let data = temp.path().canonicalize().unwrap();
        let desktop = lock(&data, "desktop.lock").unwrap();
        assert_eq!(lock(&data, "desktop.lock").unwrap_err().code, "busy");
        let guard = ServiceGuard::acquire(&data).unwrap();
        assert_eq!(ServiceGuard::acquire(&data).err().unwrap().code, "busy");
        let identity = guard
            .publish(12345, uuid::Uuid::new_v4().to_string(), "test")
            .unwrap();
        assert_eq!(read_service(&data).unwrap().unwrap().identity, identity);
        drop(desktop);
        assert!(lock(&data, "desktop.lock").is_ok());
        drop(guard);
        assert!(read_service(&data).unwrap().is_none());
        assert!(ServiceGuard::acquire(&data).is_ok());
    }

    #[test]
    fn discovery_rejects_exposed_secrets_symlinks_and_invalid_records() {
        let temp = temp();
        let data = temp.path().canonicalize().unwrap();
        let guard = ServiceGuard::acquire(&data).unwrap();
        guard
            .publish(12345, uuid::Uuid::new_v4().to_string(), "test")
            .unwrap();
        let path = directory(&data).join("service.json");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_service(&data).is_err());
        std::fs::remove_file(&path).unwrap();
        let target = data.join("outside.json");
        std::fs::write(&target, "{}").unwrap();
        symlink(&target, &path).unwrap();
        assert!(read_service(&data).is_err());
        std::fs::remove_file(&path).unwrap();
        files::atomic_write(&path, b"{}", 0o600).unwrap();
        assert!(read_service(&data).is_err());
    }

    #[test]
    fn stale_owner_does_not_remove_a_replaced_publication() {
        let temp = temp();
        let data = temp.path().canonicalize().unwrap();
        let guard = ServiceGuard::acquire(&data).unwrap();
        guard
            .publish(12345, uuid::Uuid::new_v4().to_string(), "test")
            .unwrap();
        let mut record = read_service(&data).unwrap().unwrap();
        record.identity.instance_id = uuid::Uuid::new_v4().to_string();
        files::atomic_write(
            &directory(&data).join("service.json"),
            &serde_json::to_vec(&record).unwrap(),
            0o600,
        )
        .unwrap();
        drop(guard);
        assert_eq!(
            read_service(&data).unwrap().unwrap().identity,
            record.identity
        );
    }

    #[test]
    fn adopt_upgrade_preserves_legacy_data_path_and_rejects_busy_or_different_store() {
        let temp = temp();
        let home = temp.path().canonicalize().unwrap();
        let root = home.join("support");
        let legacy = root.join(LEGACY_DESKTOP_ID);
        let store = crate::Store::open(&legacy).unwrap();
        let route = uuid::Uuid::new_v4();
        files::atomic_write(&legacy.join("gateway/listener.json"), b"54321", 0o600).unwrap();
        files::atomic_write(
            &legacy.join(format!("gateway/route-{route}.json")),
            br#"{"agent":"opencode"}"#,
            0o600,
        )
        .unwrap();
        let canonical = root.join(DESKTOP_ID);
        adopt_legacy_desktop_store(&root, &home).unwrap();
        assert_eq!(canonical_desktop_store(&root).unwrap(), canonical);
        let doc = serde_json::json!({"provider":{"local_agent_0123456789abcdef": {
            "npm":"@ai-sdk/anthropic", "options":{"baseURL":format!("http://127.0.0.1:54321/gateway/{route}/v1"),"apiKey":"fixture"}
        }}});
        files::atomic_write(
            &home.join(".config/opencode/opencode.jsonc"),
            &serde_json::to_vec(&doc).unwrap(),
            0o600,
        )
        .unwrap();
        let corrupt = home.join(".config/opencode/config.json");
        files::atomic_write(&corrupt, b"{ unreadable configuration", 0o600).unwrap();
        let error = adopt_legacy_desktop_store(&root, &home).unwrap_err();
        assert_eq!(error.code, "invalid_config");
        assert!(error.message.contains("config.json"));
        assert!(!canonical.join(DESKTOP_STORE_RECORD).exists());
        assert!(!canonical.join("local-agent.sqlite3").exists());
        std::fs::remove_file(corrupt).unwrap();
        let lock = ServiceGuard::acquire(&legacy).unwrap();
        assert_eq!(
            adopt_legacy_desktop_store(&root, &home).unwrap_err().code,
            "busy"
        );
        drop(lock);
        adopt_legacy_desktop_store(&root, &home).unwrap();
        adopt_legacy_desktop_store(&root, &home).unwrap();
        assert_eq!(canonical_desktop_store(&root).unwrap(), legacy);
        assert_eq!(
            std::fs::read_to_string(canonical.join(DESKTOP_STORE_RECORD)).unwrap(),
            store.database_id().unwrap()
        );
        assert!(!canonical.join("local-agent.sqlite3").exists());
        let _other = crate::Store::open(&canonical).unwrap();
        assert!(canonical_desktop_store(&root).is_err());
    }
}
