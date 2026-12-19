use super::{Checked, Database, Manager, Result, fail, package};
use local_agent_core::{plugin::external::*, providers::vault::Vault};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SourceGrant {
    pub path: PathBuf,
    pub device: u64,
    pub inode: u64,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ConnectionGrant {
    pub provider_id: String,
    pub endpoint: String,
    pub credential_ref: Option<String>,
    pub revision: u64,
    pub allow_private_network: bool,
}
pub(super) enum Authorization {
    Source(SourceGrant),
    Connection(ConnectionGrant),
    Report,
}
#[derive(Clone)]
pub(crate) struct Selection {
    pub report: bool,
    pub digest: String,
    pub previous: Option<String>,
    pub enabled: bool,
    pub status: String,
    pub error: Option<String>,
    pub epoch: u64,
    pub revision: u64,
    pub source: Option<SourceGrant>,
    pub connection: Option<ConnectionGrant>,
}
#[derive(Clone)]
pub(crate) struct Installed {
    pub manifest: Manifest,
    pub digest: String,
    pub signing_key: Option<String>,
    pub path: PathBuf,
}
fn directory(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if path.exists() {
        let m = std::fs::symlink_metadata(path).checked("unavailable")?;
        if m.file_type().is_symlink() || !m.is_dir() {
            return Err(fail("permission_denied"));
        }
    } else {
        std::fs::create_dir(path).checked("unavailable")?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .checked("unavailable")?;
    }
    Ok(())
}
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut f = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .checked("unavailable")?;
    f.write_all(bytes).checked("unavailable")?;
    f.sync_all().checked("unavailable")
}
/// Fixed host schemas only. Unknown or incomplete repositories are preserved;
/// initial DDL and its format marker commit atomically, including on SQLITE_FULL.
#[cfg(test)]
pub(super) fn initialize_database(
    db: &Connection,
    version_table: &str,
    version_column: &str,
    tables: &[&str],
    ddl: &str,
) -> Result<()> {
    let validate = |db: &Connection| -> Result<()> {
        let mut query = db
            .prepare(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            )
            .checked("unavailable")?;
        let names = query
            .query_map([], |r| r.get::<_, String>(0))
            .checked("unavailable")?
            .collect::<rusqlite::Result<std::collections::BTreeSet<_>>>()
            .checked("invalid_record")?;
        if !names.contains(version_table) {
            return if names.is_empty() {
                Ok(())
            } else {
                Err(fail("invalid_record"))
            };
        }
        let mut query = db
            .prepare(&format!(
                "SELECT {version_column} FROM {version_table} LIMIT 2"
            ))
            .checked("invalid_record")?;
        let versions = query
            .query_map([], |r| r.get::<_, i64>(0))
            .checked("invalid_record")?
            .collect::<rusqlite::Result<Vec<_>>>()
            .checked("invalid_record")?;
        if versions.len() != 1 {
            return Err(fail("invalid_record"));
        }
        if versions[0] != 1 {
            return Err(fail("incompatible_api"));
        }
        if tables.iter().any(|name| !names.contains(*name)) {
            return Err(fail("invalid_record"));
        }
        Ok(())
    };
    // Check before any PRAGMA or recovery writes, then again under the write lock.
    validate(db)?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")
        .checked("unavailable")?;
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
        .checked("unavailable")?;
    validate(&tx)?;
    tx.execute_batch(ddl).checked("unavailable")?;
    validate(&tx)?;
    tx.commit().checked("unavailable")
}
pub(super) const CONTROL_DATABASE: &str = "local-agent.sqlite3";

pub(super) fn has_archived_database(data: &Path, name: &str) -> bool {
    std::fs::symlink_metadata(data.join(name)).is_ok()
}

pub(super) struct ControlDatabase {
    path: PathBuf,
    writer: Option<local_agent_core::StoreWriter>,
    #[cfg(test)]
    fixture: std::sync::OnceLock<Box<parking_lot::ReentrantMutex<Connection>>>,
}

pub(super) enum ControlConnection<'a> {
    Shared {
        db: local_agent_core::StoreConnection<'a>,
        previous_timeout: std::time::Duration,
    },
    #[cfg(test)]
    Fixture(parking_lot::ReentrantMutexGuard<'a, Connection>),
}

impl std::ops::Deref for ControlConnection<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        match self {
            Self::Shared { db, .. } => db,
            #[cfg(test)]
            Self::Fixture(db) => db,
        }
    }
}

impl Drop for ControlConnection<'_> {
    fn drop(&mut self) {
        match self {
            Self::Shared {
                db,
                previous_timeout,
            } => {
                // The checkout still owns the writer while restoring the
                // timeout for the next control-plane operation.
                let _ = db.busy_timeout(*previous_timeout);
            }
            #[cfg(test)]
            Self::Fixture(_) => (),
        }
    }
}

impl ControlDatabase {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            writer: None,
            #[cfg(test)]
            fixture: Default::default(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn set_writer(&mut self, writer: Option<local_agent_core::StoreWriter>) {
        self.writer = writer;
    }

    pub fn is_shared_writer(&self) -> bool {
        self.writer.is_some()
    }

    /// Non-blocking connection checkout for best-effort diagnostics on async paths.
    /// Never blocks the caller when the shared SQLite writer lock is contended.
    pub fn try_lock_nonblocking(&self) -> Option<ControlConnection<'_>> {
        if let Some(writer) = &self.writer {
            let db = writer.try_connection().ok()?;
            let path = checked_control_path(&self.path).ok()?;
            if db.path() != path.to_str() {
                return None;
            }
            let previous_ms = db
                .pragma_query_value(None, "busy_timeout", |row| row.get::<_, u32>(0))
                .ok()?;
            db.busy_timeout(std::time::Duration::from_millis(0)).ok()?;
            return Some(ControlConnection::Shared {
                db,
                previous_timeout: std::time::Duration::from_millis(u64::from(previous_ms)),
            });
        }
        #[cfg(test)]
        {
            let lock = self.fixture.get()?;
            Some(ControlConnection::Fixture(lock.try_lock()?))
        }
        #[cfg(not(test))]
        None
    }

    pub fn lock(&self) -> Result<ControlConnection<'_>> {
        if let Some(writer) = &self.writer {
            let db = writer.connection().checked("unavailable")?;
            let path = checked_control_path(&self.path)?;
            if db.path() != path.to_str() {
                return Err(fail("invalid_record"));
            }
            let previous_ms = db
                .pragma_query_value(None, "busy_timeout", |row| row.get::<_, u32>(0))
                .checked("unavailable")?;
            db.busy_timeout(std::time::Duration::from_millis(250))
                .checked("unavailable")?;
            return Ok(ControlConnection::Shared {
                db,
                previous_timeout: std::time::Duration::from_millis(u64::from(previous_ms)),
            });
        }
        #[cfg(test)]
        {
            if self.fixture.get().is_none() {
                let db = open_control_plane(&self.path, false)?;
                let _ = self
                    .fixture
                    .set(Box::new(parking_lot::ReentrantMutex::new(db)));
            }
            Ok(ControlConnection::Fixture(
                self.fixture.get().ok_or(fail("unavailable"))?.lock(),
            ))
        }
        #[cfg(not(test))]
        Err(fail("unavailable"))
    }
}

fn checked_control_path(path: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let path = path
        .parent()
        .ok_or(fail("invalid_record"))?
        .canonicalize()
        .checked("unavailable")?
        .join(path.file_name().ok_or(fail("invalid_record"))?);
    let metadata = std::fs::symlink_metadata(&path).checked("unavailable")?;
    if !metadata.is_file() || metadata.nlink() != 1 || metadata.uid() != unsafe { libc::geteuid() }
    {
        return Err(fail("invalid_record"));
    }
    Ok(path)
}

pub(super) fn open_control_plane(path: &Path, readonly: bool) -> Result<Connection> {
    #[cfg(test)]
    if !readonly && !path.exists() {
        local_agent_core::Store::open(path.parent().ok_or(fail("invalid_record"))?)
            .checked("unavailable")?;
    }
    let path = checked_control_path(path)?;
    #[cfg(not(test))]
    if !readonly {
        return Err(fail("unavailable"));
    }
    let flags = if readonly {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let db = Connection::open_with_flags(path, flags | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW)
        .checked("unavailable")?;
    db.busy_timeout(std::time::Duration::from_millis(250))
        .checked("unavailable")?;
    let version: u32 = db
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .checked("invalid_record")?;
    if !matches!(
        version,
        local_agent_core::Store::SCHEMA_VERSION | local_agent_core::iam::PROTECTED_SCHEMA_VERSION
    ) {
        return Err(fail("incompatible_api"));
    }
    db.pragma_update(None, "foreign_keys", true)
        .checked("unavailable")?;
    Ok(db)
}

impl Manager {
    #[cfg(test)]
    pub(crate) fn for_service(data: &Path, vault: Arc<dyn Vault>) -> Self {
        Self::open_for_service(data, vault, None)
    }
    pub(crate) fn with_control_writer(
        data: &Path,
        vault: Arc<dyn Vault>,
        writer: local_agent_core::StoreWriter,
    ) -> Self {
        Self::open_for_service(data, vault, Some(writer))
    }
    fn open_for_service(
        data: &Path,
        vault: Arc<dyn Vault>,
        writer: Option<local_agent_core::StoreWriter>,
    ) -> Self {
        match Self::open_inner(data, vault.clone(), writer.clone()) {
            Ok(manager) => manager,
            Err(error) => {
                eprintln!(
                    "外部插件数据不可用（{}）；保留原文件，内置功能继续可用。",
                    error.code
                );
                let workers = super::transport::WorkerLimiter::new(4);
                let leases = super::transport::LeaseWatch::new().with_workers(&workers);
                let policy = super::policy::Host::new(data)
                    .with_writer(writer.clone())
                    .with_leases(leases.clone());
                let policy_presence = policy.presence.clone();
                Self {
                    objects: Mutex::new(
                        super::object_contributions::Host::new(data).with_writer(writer.clone()),
                    ),
                    policy: Mutex::new(policy),
                    policy_presence,
                    installation: Mutex::new(()),
                    platform_commit: Mutex::new(()),
                    full: Mutex::new(super::full::Host::new(data).with_writer(writer.clone())),
                    full_publisher_revisions: Mutex::new(BTreeMap::new()),
                    domain: Mutex::new(
                        super::domain_store::Host::new(data.join(CONTROL_DATABASE))
                            .with_writer(writer.clone()),
                    ),
                    diagnostics: super::diagnostics::Diagnostics::default(),
                    root: data.join("plugins"),
                    db: Database::Unavailable(error),
                    development: std::env::var("LOCAL_AGENT_PLUGIN_DEVELOPMENT").as_deref()
                        == Ok("1"),
                    cache: Default::default(),
                    gates: Mutex::new(BTreeMap::new()),
                    connectors: Mutex::new(BTreeMap::new()),
                    source_watches: Mutex::new(BTreeMap::new()),
                    bundled_dsh: None,
                    connection_reviews: Default::default(),
                    activation: Arc::new(tokio::sync::Mutex::new(())),
                    workers,
                    leases,
                    catalog_instance: uuid::Uuid::new_v4().to_string(),
                    vault,
                    stopping: AtomicBool::new(false),
                    advanced: Mutex::new(
                        super::advanced::Store::open(data)
                            .expect("extension store initialization performs no I/O")
                            .with_writer(writer),
                    ),
                }
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn open(data: &Path, vault: Arc<dyn Vault>) -> Result<Self> {
        Self::open_inner(data, vault, None)
    }
    fn open_inner(
        data: &Path,
        vault: Arc<dyn Vault>,
        writer: Option<local_agent_core::StoreWriter>,
    ) -> Result<Self> {
        let root = data.join("plugins");
        directory(&root)?;
        for name in ["packages", "staging"] {
            directory(&root.join(name))?;
        }
        let mut database = ControlDatabase::new(data.join(CONTROL_DATABASE));
        database.set_writer(writer.clone());
        let db = database.lock()?;
        db.execute(
            "DELETE FROM ext_host_operations WHERE phase NOT IN ('inspected','publishing')
          AND rowid < (SELECT coalesce(max(rowid),0)-256 FROM ext_host_operations)",
            [],
        )
        .checked("unavailable")?;
        // A published-but-uncommitted package is never selected, trusted or activated.
        db.execute(
            "UPDATE ext_host_operations SET phase='interrupted' WHERE phase='publishing'",
            [],
        )
        .checked("unavailable")?;
        // Review references expire across restarts; no partially published package is trusted.
        db.execute(
            "UPDATE ext_host_operations SET phase='expired' WHERE phase='inspected'",
            [],
        )
        .checked("unavailable")?;
        // Files from the previous repository are not owned by the new catalog.
        let archived = has_archived_database(data, "plugin-host.sqlite3");
        for entry in std::fs::read_dir(root.join("staging")).checked("unavailable")? {
            if archived {
                break;
            }
            let entry = entry.checked("unavailable")?;
            if uuid::Uuid::parse_str(&entry.file_name().to_string_lossy()).is_ok()
                && entry.file_type().checked("unavailable")?.is_dir()
            {
                let package = entry.path().join("package.laplug");
                if package.exists() {
                    std::fs::remove_file(package).checked("unavailable")?;
                }
                std::fs::remove_dir(entry.path()).checked("unavailable")?;
            }
        }
        for author in std::fs::read_dir(root.join("packages")).checked("unavailable")? {
            if archived {
                break;
            }
            let author = author.checked("unavailable")?;
            if !author.file_type().checked("unavailable")?.is_dir() {
                continue;
            }
            for version in std::fs::read_dir(author.path()).checked("unavailable")? {
                let version = version.checked("unavailable")?;
                if !version.file_type().checked("unavailable")?.is_dir() {
                    continue;
                }
                for digest in std::fs::read_dir(version.path()).checked("unavailable")? {
                    let digest = digest.checked("unavailable")?;
                    if !digest.file_type().checked("unavailable")?.is_dir() {
                        continue;
                    }
                    let name = digest.file_name().to_string_lossy().into_owned();
                    let exists: bool = db
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM ext_host_packages WHERE digest=?1 AND removed=0)",
                            [&name],
                            |r| r.get(0),
                        )
                        .checked("unavailable")?;
                    if !exists && package::unhex::<32>(&name).is_ok() {
                        let path = digest.path().join("package.laplug");
                        if path.exists() {
                            std::fs::remove_file(path).checked("unavailable")?;
                        }
                        std::fs::remove_dir(digest.path()).checked("unavailable")?;
                    }
                }
            }
        }
        drop(db);
        let workers = super::transport::WorkerLimiter::new(4);
        let leases = super::transport::LeaseWatch::new().with_workers(&workers);
        let policy = super::policy::Host::new(data)
            .with_writer(writer.clone())
            .with_leases(leases.clone());
        let policy_presence = policy.presence.clone();
        let host = Self {
            objects: Mutex::new(
                super::object_contributions::Host::new(data).with_writer(writer.clone()),
            ),
            policy: Mutex::new(policy),
            policy_presence,
            installation: Mutex::new(()),
            platform_commit: Mutex::new(()),
            full: Mutex::new(super::full::Host::new(data).with_writer(writer.clone())),
            full_publisher_revisions: Mutex::new(BTreeMap::new()),
            domain: Mutex::new(
                super::domain_store::Host::new(data.join(CONTROL_DATABASE))
                    .with_writer(writer.clone()),
            ),
            diagnostics: super::diagnostics::Diagnostics::default(),
            root,
            db: Database::Ready(database),
            development: std::env::var("LOCAL_AGENT_PLUGIN_DEVELOPMENT").as_deref() == Ok("1"),
            cache: Default::default(),
            gates: Mutex::new(BTreeMap::new()),
            connectors: Mutex::new(BTreeMap::new()),
            source_watches: Mutex::new(BTreeMap::new()),
            bundled_dsh: None,
            connection_reviews: Default::default(),
            activation: Arc::new(tokio::sync::Mutex::new(())),
            workers,
            leases,
            catalog_instance: uuid::Uuid::new_v4().to_string(),
            vault,
            stopping: AtomicBool::new(false),
            advanced: Mutex::new(super::advanced::Store::open(data)?.with_writer(writer)),
        };
        // Validate persisted selections without spawning guests or accessing their sources.
        let selected = host.list()?;
        for item in selected.iter().filter(|s| s.enabled) {
            if host.verified(&item.manifest.id, &item.digest).is_err() {
                host.mark_failed(&item.manifest.id, "signature_invalid")?;
            }
        }
        Ok(host)
    }
    pub(crate) fn development(&self) -> bool {
        self.development
    }
    pub(crate) fn inspect_upload(&self, path: &Path) -> Result<serde_json::Value> {
        self.ensure_running()?;
        let bytes = package::read_file(path, package::MAX_ARCHIVE)?;
        let inspected = package::inspect(&bytes, self.development)?;
        let (kind, review) = if inspected.manifest.source.is_some() {
            ("source", serde_json::to_value(self.full_inspect(path)?))
        } else if inspected.manifest.kind.is_some() {
            ("policy", serde_json::to_value(self.policy_inspect(path)?))
        } else {
            ("plugin", serde_json::to_value(self.inspect(path)?))
        };
        let review = review.checked("invalid_input")?;
        // Dispatch is host-owned. A file replaced during inspection cannot turn
        // a reviewed package into a different kind, identity, or signing key.
        if review["digest"] != inspected.digest {
            return Err(fail("stale_snapshot"));
        }
        Ok(serde_json::json!({"kind":kind,"review":review}))
    }
    pub(crate) fn inspect(&self, path: &Path) -> Result<PackageReview> {
        self.ensure_running()?;
        let full_root = self
            .full
            .try_lock()
            .checked("busy")?
            .cache_root()
            .to_owned();
        let bytes = package::read_file(path, package::MAX_ARCHIVE)?;
        let p = package::inspect(&bytes, self.development)?;
        // History sources and routing policies have separate authorization state.
        // They use the common package format, but must enter their capability host.
        if p.manifest.source.is_some() || p.manifest.kind.is_some() {
            return Err(fail("unsupported"));
        }
        let db = self.db.lock().checked("unavailable")?;
        let count: i64 = db
            .query_row(
                "SELECT count(*) FROM ext_host_operations WHERE phase='inspected'",
                [],
                |r| r.get(0),
            )
            .checked("unavailable")?;
        if count >= 8 {
            let old: String = db
                .query_row(
                    "SELECT id FROM ext_host_operations WHERE phase='inspected' ORDER BY rowid LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .checked("unavailable")?;
            uuid::Uuid::parse_str(&old).checked("invalid_input")?;
            let stage = self.root.join("staging").join(&old);
            if stage.join("package.laplug").exists() {
                std::fs::remove_file(stage.join("package.laplug")).checked("unavailable")?;
                std::fs::remove_dir(stage).checked("unavailable")?;
            }
            db.execute(
                "UPDATE ext_host_operations SET phase='expired' WHERE id=?1",
                [old],
            )
            .checked("unavailable")?;
        }
        let trusted: Option<String> = db
            .query_row(
                "SELECT public_key FROM ext_host_publishers WHERE id=?1",
                [&p.manifest.publisher],
                |r| r.get(0),
            )
            .optional()
            .checked("unavailable")?;
        if trusted.is_some() && trusted != p.signing_key {
            return Err(fail("publisher_changed"));
        }
        let reference = uuid::Uuid::new_v4().to_string();
        // The legacy database lock serializes staging writes for this format.
        super::installation::check_staging(
            [&self.root, &full_root],
            super::installation::HostKind::General,
            bytes.len() as u64,
        )?;
        let stage = self.root.join("staging").join(&reference);
        directory(&stage)?;
        write_private(&stage.join("package.laplug"), &bytes)?;
        let review = PackageReview {
            package_ref: reference.clone(),
            digest: p.digest.clone(),
            manifest: p.manifest,
            signing_key: p.signing_key.clone(),
            trusted_publisher: trusted.is_some(),
            development: p.signing_key.is_none(),
            compressed_bytes: bytes.len() as u64,
            expanded_bytes: p.expanded,
        };
        db.execute(
            "INSERT INTO ext_host_operations(id,digest,phase,review) VALUES(?1,?2,'inspected',?3)",
            params![
                reference,
                p.digest,
                serde_json::to_string(&review).checked("invalid_input")?
            ],
        )
        .checked("unavailable")?;
        Ok(review)
    }
    pub(crate) fn install(&self, request: &InstallRequest) -> Result<Status> {
        self.ensure_running()?;
        let _installation = self.installation.try_lock().checked("busy")?;
        // Capture the optional inventory before holding the legacy database mutex.
        let (mut full_inventory, full_root) = {
            let full = self.full.try_lock().checked("busy")?;
            (full.installation_inventory()?, full.cache_root().to_owned())
        };
        full_inventory.extend(self.policy_inventory()?);
        uuid::Uuid::parse_str(&request.package_ref).checked("invalid_input")?;
        let db = self.db.lock().checked("unavailable")?;
        let (digest, phase, review): (String, String, String) = db
            .query_row(
                "SELECT digest,phase,review FROM ext_host_operations WHERE id=?1",
                [&request.package_ref],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .checked("not_found")?;
        if digest != request.digest {
            return Err(fail("signature_invalid"));
        }
        let review: PackageReview = serde_json::from_str(&review).checked("invalid_input")?;
        if phase == "committed" {
            drop(db);
            return self.status(&review.manifest.id, &digest);
        }
        if phase != "inspected" {
            return Err(fail("stale_snapshot"));
        }
        let stage = self.root.join("staging").join(&request.package_ref);
        let bytes = package::read_file(&stage.join("package.laplug"), package::MAX_ARCHIVE)?;
        let package = package::inspect(&bytes, self.development)?;
        if package.digest != request.digest {
            return Err(fail("signature_invalid"));
        }
        let trusted: Option<String> = db
            .query_row(
                "SELECT public_key FROM ext_host_publishers WHERE id=?1",
                [&package.manifest.publisher],
                |r| r.get(0),
            )
            .optional()
            .checked("unavailable")?;
        if trusted.is_some() && trusted != package.signing_key {
            return Err(fail("publisher_changed"));
        }
        if package.signing_key.is_some() && trusted.is_none() && !request.approve_publisher {
            return Err(fail("publisher_untrusted"));
        }
        let retired = super::installation::check(
            &db,
            full_inventory,
            &super::installation::Entry {
                host_kind: super::installation::HostKind::General,
                id: package.manifest.id.clone(),
                version: package.manifest.version.clone(),
                digest: package.digest.clone(),
                publisher: package.manifest.publisher.clone(),
                key: package.signing_key.clone(),
                bytes: bytes.len() as u64,
            },
        )?;
        let target_file = self
            .root
            .join("packages")
            .join(&package.manifest.id)
            .join(&package.manifest.version)
            .join(&package.digest)
            .join("package.laplug");
        super::installation::check_archives(
            [&self.root, &full_root],
            &target_file,
            bytes.len() as u64,
        )?;
        let parent = self.root.join("packages").join(&package.manifest.id);
        directory(&parent)?;
        let parent = parent.join(&package.manifest.version);
        directory(&parent)?;
        let target = parent.join(&package.digest);
        db.execute(
            "UPDATE ext_host_operations SET phase='publishing' WHERE id=?1",
            [&request.package_ref],
        )
        .checked("unavailable")?;
        if target.exists() && target.join("package.laplug").exists() {
            if package::hash(&package::read_file(
                &target.join("package.laplug"),
                package::MAX_ARCHIVE,
            )?) != package.digest
            {
                return Err(fail("signature_invalid"));
            }
            std::fs::remove_file(stage.join("package.laplug")).checked("unavailable")?;
            std::fs::remove_dir(&stage).checked("unavailable")?;
        } else {
            if target.exists() {
                std::fs::remove_dir(&target).checked("unavailable")?;
            }
            std::fs::rename(&stage, &target).checked("unavailable")?;
            std::fs::File::open(&parent)
                .checked("unavailable")?
                .sync_all()
                .checked("unavailable")?;
        }
        let tx = db.unchecked_transaction().checked("unavailable")?;
        if let Some(key) = &package.signing_key {
            tx.execute(
                "INSERT OR IGNORE INTO ext_host_publishers(id,public_key) VALUES(?1,?2)",
                params![package.manifest.publisher, key],
            )
            .checked("unavailable")?;
        }
        if let Some(old) = &retired {
            old.retire(&tx)?;
        }
        tx.execute("INSERT INTO ext_host_packages(digest,plugin_id,version,manifest,public_key,bytes) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(digest) DO UPDATE SET removed=0",params![package.digest,package.manifest.id,package.manifest.version,serde_json::to_string(&package.manifest).checked("invalid_input")?,package.signing_key,bytes.len() as i64]).checked("unavailable")?;
        tx.execute("INSERT OR IGNORE INTO ext_host_selections(plugin_id,digest,status) VALUES(?1,?2,'awaiting_permission')",params![package.manifest.id,package.digest]).checked("unavailable")?;
        let previous_settings: Option<String> = tx.query_row("SELECT p.settings FROM ext_host_private_settings p JOIN ext_host_selections s ON s.digest=p.digest WHERE s.plugin_id=?1",[&package.manifest.id],|r|r.get(0)).optional().checked("unavailable")?;
        let previous_settings: BTreeMap<String, String> = previous_settings
            .map(|v| serde_json::from_str(&v))
            .transpose()
            .checked("invalid_input")?
            .unwrap_or_default();
        let defaults: BTreeMap<_, _> = package
            .manifest
            .settings
            .iter()
            .map(|s| {
                (
                    s.key.clone(),
                    previous_settings
                        .get(&s.key)
                        .filter(|v| s.options.contains(v))
                        .unwrap_or(&s.default)
                        .clone(),
                )
            })
            .collect();
        tx.execute(
            "INSERT OR IGNORE INTO ext_host_private_settings(digest,settings) VALUES(?1,?2)",
            params![
                package.digest,
                serde_json::to_string(&defaults).checked("invalid_input")?
            ],
        )
        .checked("unavailable")?;
        tx.execute(
            "UPDATE ext_host_operations SET phase='committed' WHERE id=?1",
            [&request.package_ref],
        )
        .checked("unavailable")?;
        tx.execute(
            "INSERT INTO ext_host_audit(plugin_id,digest,action) VALUES(?1,?2,'installed')",
            params![package.manifest.id, package.digest],
        )
        .checked("unavailable")?;
        tx.commit().checked("unavailable")?;
        drop(db);
        if let Some(old) = retired {
            old.discard_archive(&self.root);
        }
        self.status(&package.manifest.id, &package.digest)
    }
    pub(crate) fn installed(&self, id: &str, digest: &str) -> Result<Installed> {
        if !package::valid_id(id) || package::unhex::<32>(digest).is_err() {
            return Err(fail("invalid_input"));
        }
        let db = self.db.lock().checked("unavailable")?;
        let (manifest,key):(String,Option<String>)=db.query_row("SELECT manifest,public_key FROM ext_host_packages WHERE plugin_id=?1 AND digest=?2 AND removed=0",params![id,digest],|r|Ok((r.get(0)?,r.get(1)?))).checked("not_found")?;
        let manifest: Manifest = serde_json::from_str(&manifest).checked("invalid_input")?;
        let path = self
            .root
            .join("packages")
            .join(id)
            .join(&manifest.version)
            .join(digest)
            .join("package.laplug");
        Ok(Installed {
            manifest,
            digest: digest.into(),
            signing_key: key,
            path,
        })
    }
    pub(crate) fn verified(&self, id: &str, digest: &str) -> Result<Installed> {
        self.verified_package(id, digest)
            .map(|(installed, _)| installed)
    }
    pub(super) fn verified_package(
        &self,
        id: &str,
        digest: &str,
    ) -> Result<(Installed, package::Package)> {
        if super::full::legacy_conflict(&self.root, id)? {
            return Err(fail("capability_conflict"));
        }
        let installed = self.installed(id, digest)?;
        let bytes = package::read_file(&installed.path, package::MAX_ARCHIVE)?;
        let package = package::inspect(&bytes, self.development)?;
        if package.digest != digest || package.manifest.id != id {
            return Err(fail("signature_invalid"));
        }
        if let Some(key) = &package.signing_key {
            let trusted: Option<String> = self
                .db
                .lock()
                .checked("unavailable")?
                .query_row(
                    "SELECT public_key FROM ext_host_publishers WHERE id=?1",
                    [&package.manifest.publisher],
                    |r| r.get(0),
                )
                .optional()
                .checked("unavailable")?;
            if trusted.as_ref() != Some(key) {
                return Err(fail("publisher_untrusted"));
            }
        }
        Ok((installed, package))
    }
    pub(crate) fn selection(&self, id: &str) -> Result<Selection> {
        let db = self.db.lock().checked("unavailable")?;
        Self::read_selection(&db, id)
    }
    fn read_selection(db: &Connection, id: &str) -> Result<Selection> {
        db.query_row("SELECT digest,previous,enabled,status,error,epoch,revision,source,connection,report FROM ext_host_selections WHERE plugin_id=?1",[id],|r|{
            let source:Option<String>=r.get(7)?;let connection:Option<String>=r.get(8)?;
            Ok(Selection{report:r.get(9)?,digest:r.get(0)?,previous:r.get(1)?,enabled:r.get(2)?,status:r.get(3)?,error:r.get(4)?,epoch:r.get::<_,i64>(5)? as u64,revision:r.get::<_,i64>(6)? as u64,source:source.and_then(|s|serde_json::from_str(&s).ok()),connection:connection.and_then(|s|serde_json::from_str(&s).ok())})
        }).checked("not_found")
    }
    pub(crate) fn status(&self, id: &str, digest: &str) -> Result<Status> {
        let p = self.installed(id, digest)?;
        let s = self.selection(id)?;
        let selected = s.digest == digest;
        let settings: String = self
            .db
            .lock()
            .checked("unavailable")?
            .query_row(
                "SELECT settings FROM ext_host_private_settings WHERE digest=?1",
                [digest],
                |r| r.get(0),
            )
            .checked("unavailable")?;
        Ok(Status {
            report_authorized: selected && s.report,
            manifest: p.manifest,
            digest: p.digest,
            signing_key: p.signing_key,
            enabled: selected && s.enabled,
            runtime_status: if selected {
                s.status
            } else {
                "installed".into()
            },
            error_code: if selected { s.error } else { None },
            activation_epoch: s.epoch.to_string(),
            grant_revision: s.revision.to_string(),
            source_authorized: selected && s.source.is_some(),
            connection_authorized: selected && s.connection.is_some(),
            source_label: if selected {
                s.source.map(|g| g.path.display().to_string())
            } else {
                None
            },
            connection_label: if selected {
                s.connection.map(|g| g.endpoint)
            } else {
                None
            },
            previous_digest: s.previous,
            settings: serde_json::from_str(&settings).checked("invalid_input")?,
        })
    }
    pub(crate) fn list(&self) -> Result<Vec<Status>> {
        let rows: Vec<(String, String)> = {
            let db = self.db.lock().checked("unavailable")?;
            // Unselected rollback candidates are still part of the installed inventory.
            // The selection join alone would hide corruption and report a clean list.
            let corrupt:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM ext_host_packages WHERE removed=0 AND NOT json_valid(manifest))",[],|row|row.get(0)).checked("unavailable")?;
            if corrupt {
                return Err(fail("unavailable"));
            }
            let mut stmt=db.prepare("SELECT s.plugin_id,s.digest FROM ext_host_selections s JOIN ext_host_packages p ON s.plugin_id=p.plugin_id AND s.digest=p.digest WHERE p.removed=0 ORDER BY s.plugin_id").checked("unavailable")?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .checked("unavailable")?
                .collect::<std::result::Result<_, _>>()
                .checked("unavailable")?
        };
        rows.iter()
            .map(|(id, digest)| self.status(id, digest))
            .collect()
    }
    pub(crate) fn mark_failed(&self, id: &str, code: &'static str) -> Result<()> {
        let db = self.db.lock().checked("unavailable")?;
        db.execute(
            "UPDATE ext_host_selections SET status='failed',error=?2,epoch=epoch+1 WHERE plugin_id=?1",
            params![id, code],
        )
        .checked("unavailable")?;
        self.cache.lock().checked("unavailable")?.remove(id);
        drop(db);
        self.notify_lease_change();
        self.cancel_connector(id)?;
        Ok(())
    }
    pub(super) fn dependencies(&self, candidate: &Installed) -> Result<()> {
        let target = &candidate.manifest;
        let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let packages = self.list()?;
        let active: std::collections::BTreeSet<_> = packages
            .iter()
            .filter(|p| p.enabled && p.runtime_status == "active")
            .map(|p| p.manifest.id.clone())
            .collect();
        let mut selected: BTreeMap<_, _> = packages
            .into_iter()
            .map(|s| (s.manifest.id.clone(), (s.manifest, s.digest)))
            .collect();
        selected.insert(
            target.id.clone(),
            (target.clone(), candidate.digest.clone()),
        );
        // Expand only reachable dependencies. A corrupt unrelated optional package
        // must not prevent another plugin from being activated.
        let mut pending = vec![target.id.clone()];
        while let Some(id) = pending.pop() {
            if graph.contains_key(&id) {
                continue;
            }
            let Some((manifest, digest)) = selected.get(&id) else {
                continue;
            };
            let mut requires = manifest.requires.clone();
            if super::contributions::opted_in(manifest) {
                let p = self.installed(&id, digest)?;
                if let Some(c) = self.contributions_for(&p)? {
                    for d in c.optional_dependencies {
                        if (active.contains(&d.plugin_id) || d.plugin_id == target.id)
                            && selected.get(&d.plugin_id).is_some_and(|(m, digest)| {
                                semver::VersionReq::parse(&d.version).is_ok_and(|r| {
                                    semver::Version::parse(&m.version).is_ok_and(|v| r.matches(&v))
                                }) && self.verified(&d.plugin_id, digest).is_ok()
                            })
                        {
                            requires.push(format!("plugin:{}", d.plugin_id));
                        }
                    }
                }
            }
            pending.extend(
                requires
                    .iter()
                    .filter_map(|d| d.strip_prefix("plugin:").map(str::to_owned)),
            );
            graph.insert(id, requires);
        }
        fn visit(
            id: &str,
            graph: &BTreeMap<String, Vec<String>>,
            visiting: &mut Vec<String>,
            done: &mut Vec<String>,
        ) -> Result<()> {
            if visiting.iter().any(|s| s == id) {
                return Err(fail("dependency_cycle"));
            }
            if done.iter().any(|s| s == id) {
                return Ok(());
            }
            let deps = graph.get(id).ok_or(fail("dependency_missing"))?;
            visiting.push(id.into());
            for dep in deps {
                if let Some(dep) = dep.strip_prefix("plugin:") {
                    visit(dep, graph, visiting, done)?;
                }
            }
            visiting.pop();
            done.push(id.into());
            Ok(())
        }
        let mut done = Vec::new();
        visit(&target.id, &graph, &mut Vec::new(), &mut done)?;
        // Optional edges participate in cycle detection, but their absence never blocks.
        let mut pending = target.requires.clone();
        let mut required = std::collections::BTreeSet::new();
        while let Some(dep) = pending.pop() {
            if let Some(id) = dep.strip_prefix("plugin:") {
                if !required.insert(id.to_owned()) {
                    continue;
                }
                if !active.contains(id) {
                    return Err(fail("dependency_missing"));
                }
                pending.extend(
                    selected
                        .get(id)
                        .ok_or(fail("dependency_missing"))?
                        .0
                        .requires
                        .clone(),
                );
            }
        }
        Ok(())
    }
    pub(crate) async fn change(self: &Arc<Self>, request: StateRequest) -> Result<Status> {
        let manager = self.clone();
        let checked = request.clone();
        let installed = super::run_sync(move || {
            manager.ensure_running()?;
            manager.installed(&checked.plugin_id, &checked.digest)
        })
        .await?;
        if !matches!(request.action, StateAction::Enable | StateAction::Rollback) {
            let manager = self.clone();
            return super::run_sync(move || manager.change_synchronous(request, installed)).await;
        }
        let manager = self.clone();
        let id = request.plugin_id.clone();
        let gate = super::run_sync(move || manager.gate(&id)).await?;
        let gate_guard = gate.try_lock_owned().checked("resource_limit")?;
        let manager = self.clone();
        let id = request.plugin_id.clone();
        let selected = super::run_sync(move || manager.selection(&id)).await?;
        if matches!(request.action, StateAction::Enable)
            && selected.enabled
            && selected.digest == request.digest
            && selected.status == "active"
        {
            let manager = self.clone();
            return super::run_sync(move || manager.status(&request.plugin_id, &request.digest))
                .await;
        }
        let activation_guard = self
            .activation
            .clone()
            .try_lock_owned()
            .checked("resource_limit")?;
        let digest = if matches!(request.action, StateAction::Rollback) {
            selected.previous.clone().ok_or(fail("not_found"))?
        } else {
            request.digest.clone()
        };
        let manager = self.clone();
        let id = request.plugin_id.clone();
        let candidate_digest = digest.clone();
        let candidate = super::run_sync(move || {
            let candidate = manager.verified(&id, &candidate_digest)?;
            manager.dependencies(&candidate)?;
            Ok(candidate)
        })
        .await?;
        self.prepare_worker(&candidate, &selected).await?;
        let manager = self.clone();
        super::run_sync(move || {
            let _guards = (gate_guard, activation_guard);
            manager.commit_activation(request, candidate, selected, digest)
        })
        .await
    }
    fn commit_activation(
        &self,
        request: StateRequest,
        candidate: Installed,
        selected: Selection,
        digest: String,
    ) -> Result<Status> {
        // Use the same lock order as platform management. Stage the existing
        // grants first, but make them visible only after the new selection commits.
        let mut store = if matches!(request.action, StateAction::Enable) {
            self.journal_upgrade_store(&selected, &candidate)?
        } else {
            None
        };
        let grants = store
            .as_mut()
            .map(|store| {
                store
                    .0
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            })
            .transpose()
            .checked("unavailable")?;
        let _platform = self.platform_commit.lock().checked("unavailable")?;
        self.ensure_running()?;
        let db = self.db.lock().checked("unavailable")?;
        let tx = db.unchecked_transaction().checked("unavailable")?;
        let present: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM ext_host_packages WHERE digest=?1 AND removed=0)",
                [&digest],
                |r| r.get(0),
            )
            .checked("unavailable")?;
        if !present {
            return Err(fail("grant_revoked"));
        }
        if let Some(key) = &candidate.signing_key {
            let trusted: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM ext_host_publishers WHERE id=?1 AND public_key=?2)",
                    params![candidate.manifest.publisher, key],
                    |r| r.get(0),
                )
                .checked("unavailable")?;
            if !trusted {
                return Err(fail("publisher_untrusted"));
            }
        }
        // Recheck dependency selections under the commit lock: a revoke may
        // have arrived while the preflight process was being drained.
        let mut pending = candidate.manifest.requires.clone();
        let mut visited = std::collections::BTreeSet::new();
        while let Some(dependency) = pending.pop() {
            if let Some(id) = dependency.strip_prefix("plugin:") {
                if !visited.insert(id.to_owned()) {
                    continue;
                }
                let manifest:Option<String>=tx.query_row("SELECT p.manifest FROM ext_host_selections s JOIN ext_host_packages p ON p.digest=s.digest WHERE s.plugin_id=?1 AND s.enabled=1 AND s.status='active' AND p.removed=0",[id],|r|r.get(0)).optional().checked("unavailable")?;
                let manifest: Manifest =
                    serde_json::from_str(&manifest.ok_or(fail("dependency_missing"))?)
                        .checked("invalid_input")?;
                pending.extend(manifest.requires);
            }
        }
        let previous = if selected.digest != digest {
            tx.query_row("SELECT digest FROM ext_host_packages WHERE plugin_id=?1 AND digest=?2 AND removed=0",
                params![request.plugin_id, selected.digest],|row| row.get::<_,String>(0))
                .optional().checked("unavailable")?
        } else {
            selected.previous
        };
        let changed=tx.execute("UPDATE ext_host_selections SET digest=?2,previous=?3,enabled=1,status='active',error=NULL,epoch=epoch+1,revision=revision+1,source=NULL,connection=NULL,report=0 WHERE plugin_id=?1 AND digest=?4 AND epoch=?5 AND revision=?6",params![request.plugin_id,digest,previous,selected.digest,i64::try_from(selected.epoch).checked("resource_limit")?,i64::try_from(selected.revision).checked("resource_limit")?]).checked("unavailable")?;
        if changed != 1 {
            return Err(fail("grant_revoked"));
        }
        if let Some(grants) = &grants {
            // Do not renew revoked grants. The recipient/source hash, excerpt
            // choices, directory identity and any uncertain receipts survive
            // unchanged and are still checked on every read and send.
            for table in [
                "ext_journal_consents",
                "ext_journal_directories",
                "ext_journal_image_directories",
            ] {
                if table == "ext_journal_image_directories"
                    && candidate.manifest.runtime
                        == local_agent_core::plugin::external::Runtime::Declarative
                {
                    continue;
                }
                grants
                    .execute(
                        &format!(
                            "UPDATE {table} SET digest=?4,host_revision=?5
                              WHERE plugin_id=?1 AND digest=?2 AND host_revision=?3"
                        ),
                        params![
                            request.plugin_id,
                            selected.digest,
                            selected.revision.to_string(),
                            digest,
                            (selected.revision + 1).to_string()
                        ],
                    )
                    .checked("unavailable")?;
            }
        }
        tx.execute(
            "INSERT INTO ext_host_audit(plugin_id,digest,action) VALUES(?1,?2,'activated')",
            params![request.plugin_id, digest],
        )
        .checked("unavailable")?;
        tx.commit().checked("unavailable")?;
        drop(db);
        let grants_result = grants
            .map(|tx| tx.commit())
            .transpose()
            .checked("unavailable");
        self.cache
            .lock()
            .checked("unavailable")?
            .remove(&request.plugin_id);
        self.notify_lease_change();
        self.cancel_connector(&request.plugin_id)?;
        grants_result?;
        self.status(&request.plugin_id, &digest)
    }
    pub(super) fn change_synchronous(
        &self,
        request: StateRequest,
        installed: Installed,
    ) -> Result<Status> {
        self.ensure_running()?;
        match request.action {
            StateAction::RevokeGrants => {
                self.revoke(&request.plugin_id, &request.digest, false)?;
            }
            StateAction::Disable | StateAction::Remove | StateAction::RevokePublisher => {
                if matches!(request.action, StateAction::Remove)
                    && self.has_catalog_binding(&request.plugin_id)?
                {
                    return Err(fail("catalog_binding_active"));
                }
                if matches!(request.action, StateAction::Remove)
                    && installed.manifest.is_extension()
                    && self
                        .advanced
                        .lock()
                        .checked("unavailable")?
                        .has_protocol_binding(&request.plugin_id, &request.digest)?
                {
                    return Err(fail("protocol_binding_active"));
                }
                let current = self.selection(&request.plugin_id)?;
                if current.digest != request.digest
                    && !matches!(request.action, StateAction::RevokePublisher)
                {
                    if !matches!(request.action, StateAction::Remove) {
                        return Err(fail("grant_revoked"));
                    }
                    self.db
                        .lock()
                        .checked("unavailable")?
                        .execute(
                            "UPDATE ext_host_packages SET removed=1 WHERE digest=?1",
                            [&request.digest],
                        )
                        .checked("unavailable")?;
                    self.db.lock().checked("unavailable")?.execute("UPDATE ext_host_selections SET previous=NULL WHERE plugin_id=?1 AND previous=?2",params![request.plugin_id,request.digest]).checked("unavailable")?;
                    if installed.path.exists() {
                        std::fs::remove_file(&installed.path).checked("unavailable")?;
                    }
                    return Ok(self.removed_status(installed, current));
                }
                let publisher = installed.manifest.publisher.clone();
                let mut affected = vec![request.plugin_id.clone()];
                if matches!(request.action, StateAction::RevokePublisher) {
                    // Invalidating source runtime leases is memory-only and cannot
                    // make this legacy revocation depend on a damaged source database.
                    self.revoke_shared_publisher(&publisher)?;
                    affected.extend(
                        self.list()?
                            .into_iter()
                            .filter(|s| s.manifest.publisher == publisher)
                            .map(|s| s.manifest.id),
                    );
                }
                loop {
                    let mut extra = Vec::new();
                    for item in self.list()?.into_iter().filter(|s| s.enabled) {
                        if !affected.contains(&item.manifest.id)
                            && item.manifest.requires.iter().any(|r| {
                                r.strip_prefix("plugin:")
                                    .is_some_and(|id| affected.iter().any(|a| a == id))
                            })
                        {
                            extra.push(item.manifest.id);
                        }
                    }
                    if extra.is_empty() {
                        break;
                    }
                    affected.extend(extra);
                }
                for id in affected {
                    let selected = self.selection(&id)?;
                    self.revoke(&id, &selected.digest, true)?;
                }
                if matches!(request.action, StateAction::Remove) {
                    let selected = self.selection(&request.plugin_id)?;
                    if selected.enabled {
                        return Err(fail("invalid_input"));
                    }
                    // Only package code is removed; core data and audit records are retained.
                    self.db
                        .lock()
                        .checked("unavailable")?
                        .execute(
                            "UPDATE ext_host_packages SET removed=1 WHERE digest=?1",
                            [&request.digest],
                        )
                        .checked("unavailable")?;
                    if installed.path.exists() {
                        std::fs::remove_file(&installed.path).checked("unavailable")?;
                    }
                    return Ok(Status {
                        runtime_status: "removed".into(),
                        ..self.removed_status(installed, selected)
                    });
                }
            }
            StateAction::Enable | StateAction::Rollback => return Err(fail("unsupported")),
        }
        self.status(&request.plugin_id, &request.digest)
    }
    fn removed_status(&self, p: Installed, s: Selection) -> Status {
        Status {
            report_authorized: false,
            manifest: p.manifest,
            digest: p.digest,
            signing_key: p.signing_key,
            enabled: false,
            runtime_status: "removed".into(),
            error_code: None,
            activation_epoch: s.epoch.to_string(),
            grant_revision: s.revision.to_string(),
            source_authorized: false,
            connection_authorized: false,
            source_label: None,
            connection_label: None,
            previous_digest: s.previous,
            settings: BTreeMap::new(),
        }
    }
    pub(crate) fn revoke(&self, id: &str, digest: &str, disable: bool) -> Result<()> {
        let _platform = self.platform_commit.lock().checked("unavailable")?;
        let db = self.db.lock().checked("unavailable")?;
        let s = Self::read_selection(&db, id)?;
        if s.digest != digest {
            return Err(fail("grant_revoked"));
        }
        db.execute("UPDATE ext_host_selections SET source=NULL,connection=NULL,report=0,revision=revision+1,epoch=epoch+1,enabled=CASE WHEN ?2 THEN 0 ELSE enabled END,status=CASE WHEN ?2 THEN 'disabled' ELSE status END WHERE plugin_id=?1",params![id,disable]).checked("unavailable")?;
        self.cache.lock().checked("unavailable")?.remove(id);
        drop(db);
        self.notify_lease_change();
        self.cancel_connector(id)?;
        self.db
            .lock()
            .checked("unavailable")?
            .execute(
                "INSERT INTO ext_host_audit(plugin_id,digest,action) VALUES(?1,?2,?3)",
                params![
                    id,
                    digest,
                    if disable {
                        "disabled"
                    } else {
                        "grants-revoked"
                    }
                ],
            )
            .checked("unavailable")?;
        Ok(())
    }
    pub(crate) fn grant_source(&self, id: &str, digest: &str, path: &Path) -> Result<Status> {
        use std::os::unix::fs::MetadataExt;
        let installed = self.verified(id, digest)?;
        let s = self.selection(id)?;
        if !s.enabled
            || s.digest != digest
            || !installed
                .manifest
                .permissions
                .iter()
                .any(|p| matches!(p, Permission::SourceContentRead { .. }))
        {
            return Err(fail("permission_denied"));
        }
        if path.extension().is_none_or(|s| s != "jsonl") {
            return Err(fail("unsupported"));
        }
        let before = std::fs::symlink_metadata(path).checked("permission_denied")?;
        if before.file_type().is_symlink()
            || before.nlink() != 1
            || !before.is_file()
            || before.len() > MAX_SOURCE
        {
            return Err(fail("permission_denied"));
        }
        let path = path.canonicalize().checked("permission_denied")?;
        let grant = SourceGrant {
            path,
            device: before.dev(),
            inode: before.ino(),
        };
        self.commit_authorization(id, &s, Authorization::Source(grant))?;
        self.status(id, digest)
    }
    pub(crate) fn grant_connection(
        &self,
        id: &str,
        digest: &str,
        provider: &local_agent_core::Provider,
        allow_private_network: bool,
    ) -> Result<Status> {
        let p = self.verified(id, digest)?;
        let s = self.selection(id)?;
        if !s.enabled
            || s.digest != digest
            || !p
                .manifest
                .permissions
                .iter()
                .any(|p| matches!(p, Permission::ConnectionRequest { .. }))
        {
            return Err(fail("permission_denied"));
        }
        local_agent_core::providers::validate_endpoint(&provider.endpoint)
            .checked("invalid_input")?;
        let grant = ConnectionGrant {
            provider_id: provider.id.clone(),
            endpoint: provider.endpoint.clone(),
            credential_ref: provider.credential_ref.clone(),
            revision: provider.revision,
            allow_private_network,
        };
        self.commit_authorization(id, &s, Authorization::Connection(grant))?;
        self.status(id, digest)
    }
    pub(crate) fn save_private_settings(
        &self,
        id: &str,
        digest: &str,
        values: &BTreeMap<String, String>,
    ) -> Result<Status> {
        let gate = self.gate(id)?;
        let _guard = gate.try_lock().checked("resource_limit")?;
        let installed = self.installed(id, digest)?;
        if values.len() != installed.manifest.settings.len()
            || installed
                .manifest
                .settings
                .iter()
                .any(|s| values.get(&s.key).is_none_or(|v| !s.options.contains(v)))
        {
            return Err(fail("invalid_input"));
        }
        {
            let db = self.db.lock().checked("unavailable")?;
            let tx = db.unchecked_transaction().checked("unavailable")?;
            let changed = tx
                .execute(
                    "UPDATE ext_host_private_settings SET settings=?2 WHERE digest=?1 AND settings!=?2",
                    params![
                        digest,
                        serde_json::to_string(values).checked("invalid_input")?
                    ],
                )
                .checked("unavailable")?;
            if changed > 0 {
                tx.execute(
                    "UPDATE ext_host_selections SET revision=revision+1 WHERE plugin_id=?1 AND digest=?2",
                    params![id, digest],
                )
                .checked("unavailable")?;
            }
            tx.commit().checked("unavailable")?;
            if changed > 0 {
                self.cache.lock().checked("unavailable")?.remove(id);
                self.notify_lease_change();
            }
        }
        self.status(id, digest)
    }
    pub(crate) fn authorize_report(&self, id: &str, digest: &str) -> Result<Status> {
        let p = self.verified(id, digest)?;
        let s = self.selection(id)?;
        if s.digest != digest
            || !s.enabled
            || !p
                .manifest
                .permissions
                .iter()
                .any(|p| matches!(p,Permission::DomainQuery{query} if query=="gateway.summary" || query=="domain.summary"))
        {
            return Err(fail("permission_denied"));
        }
        self.commit_authorization(id, &s, Authorization::Report)?;
        self.status(id, digest)
    }
    pub(super) fn commit_authorization(
        &self,
        id: &str,
        before: &Selection,
        grant: Authorization,
    ) -> Result<()> {
        self.ensure_running()?;
        if !before.enabled {
            return Err(fail("grant_revoked"));
        }
        let (fields, value) = match grant {
            Authorization::Source(grant) => (
                "source=?1,connection=NULL",
                rusqlite::types::Value::Text(
                    serde_json::to_string(&grant).checked("invalid_input")?,
                ),
            ),
            Authorization::Connection(grant) => (
                "connection=?1,source=NULL",
                rusqlite::types::Value::Text(
                    serde_json::to_string(&grant).checked("invalid_input")?,
                ),
            ),
            Authorization::Report => ("report=?1", rusqlite::types::Value::Integer(1)),
        };
        // The clause is chosen solely from the fixed cases above. Recheck the
        // exact validated lease under the same lock as the authorization write.
        let db = self.db.lock().checked("unavailable")?;
        let changed = db.execute(
            &format!("UPDATE ext_host_selections SET {fields},revision=revision+1 WHERE plugin_id=?2 AND digest=?3 AND epoch=?4 AND revision=?5 AND enabled=1"),
            params![value, id, before.digest, i64::try_from(before.epoch).checked("resource_limit")?, i64::try_from(before.revision).checked("resource_limit")?],
        ).checked("unavailable")?;
        if changed != 1 {
            return Err(fail("grant_revoked"));
        }
        self.cache.lock().checked("unavailable")?.remove(id);
        drop(db);
        self.notify_lease_change();
        self.cancel_connector(id)?;
        Ok(())
    }
    pub(crate) fn publish_report(
        &self,
        before: &Status,
        view_ids: &[String],
        report: GatewayReport,
    ) -> Result<()> {
        self.ensure_running()?;
        let db = self.db.lock()?;
        let now = Self::read_selection(&db, &before.manifest.id)?;
        if !now.enabled
            || !now.report
            || before.digest != now.digest
            || before.activation_epoch != now.epoch.to_string()
            || before.grant_revision != now.revision.to_string()
        {
            return Err(fail("grant_revoked"));
        }
        let mut cache = self.cache.lock().checked("unavailable")?;
        let views = cache.reports.entry(before.manifest.id.clone()).or_default();
        for view_id in view_ids {
            views.insert(
                view_id.clone(),
                super::Cached {
                    observed_at: chrono::Utc::now().to_rfc3339(),
                    report: Some(report.clone()),
                    collected_at: std::time::Instant::now(),
                    digest: before.digest.clone(),
                    epoch: before.activation_epoch.clone(),
                    revision: before.grant_revision.clone(),
                    snapshot: uuid::Uuid::new_v4().to_string(),
                    sessions: vec![],
                    source_revision: None,
                    quota: None,
                },
            );
        }
        Ok(())
    }
    pub(crate) fn preset_provider_id(
        &self,
        id: &str,
        digest: &str,
        preset: &str,
    ) -> Result<String> {
        let db = self.db.lock().checked("unavailable")?;
        db.execute("INSERT OR IGNORE INTO ext_host_provider_presets(plugin_id,digest,preset,provider_id) VALUES(?1,?2,?3,?4)",params![id,digest,preset,format!("custom-{}",uuid::Uuid::new_v4())]).checked("unavailable")?;
        db.query_row("SELECT provider_id FROM ext_host_provider_presets WHERE plugin_id=?1 AND digest=?2 AND preset=?3",params![id,digest,preset],|r|r.get(0)).checked("unavailable")
    }
}
