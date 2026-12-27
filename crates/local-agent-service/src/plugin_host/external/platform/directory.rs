use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Component, Path},
};

use local_agent_core::plugin::platform::*;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::super::volume;
use super::{Checked, DirectorySelection, PlatformStore, Result, Selection, fail, open_store};
use crate::AppState;

pub(super) fn open(path: &Path) -> Result<File> {
    if !path.is_absolute() || path.parent().is_none_or(|parent| parent.parent().is_none()) {
        return Err(fail("permission_denied"));
    }
    let canonical = path.canonicalize().checked("permission_denied")?;
    if canonical != path
        || [
            "/System",
            "/usr",
            "/bin",
            "/sbin",
            "/private/etc",
            "/dev",
            "/Library/Keychains",
        ]
        .iter()
        .any(|blocked| path.starts_with(blocked))
    {
        return Err(fail("permission_denied"));
    }
    let flags = libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_NONBLOCK | libc::O_CLOEXEC;
    let mut directory = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open("/")
        .checked("permission_denied")?;
    for part in path.components().skip(1) {
        let Component::Normal(part) = part else {
            return Err(fail("permission_denied"));
        };
        let name = CString::new(part.as_bytes()).checked("permission_denied")?;
        let child =
            unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags | libc::O_RDONLY) };
        if child < 0 {
            return Err(fail("permission_denied"));
        }
        directory = unsafe { File::from_raw_fd(child) };
    }
    let metadata = directory.metadata().checked("permission_denied")?;
    if metadata.uid() != unsafe { libc::geteuid() } {
        return Err(fail("permission_denied"));
    }
    let selected = std::fs::symlink_metadata(path).checked("permission_denied")?;
    if selected.dev() != metadata.dev() || selected.ino() != metadata.ino() || !selected.is_dir() {
        return Err(fail("permission_denied"));
    }
    Ok(directory)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Grant {
    pub path: String,
    device: i64,
    inode: i64,
    file_identity: Option<String>,
}

impl Grant {
    pub fn open(&self) -> Result<File> {
        let handle = open(Path::new(&self.path))?;
        let meta = handle.metadata().checked("permission_denied")?;
        let same_volume = match &self.file_identity {
            Some(id) => volume::identity(&handle).as_ref() == Some(id),
            None => meta.dev() as i64 == self.device,
        };
        if !same_volume || meta.ino() as i64 != self.inode {
            return Err(fail("grant_revoked"));
        }
        Ok(handle)
    }

    pub(super) fn needs_identity(&self) -> bool {
        cfg!(target_os = "macos") && self.file_identity.is_none()
    }

    // Enrich only a legacy grant verified by open(). Never recreate a removed grant.
    pub(super) fn remember_identity(
        &self,
        db: &Connection,
        plugin: &str,
        active: &Selection,
        file: &File,
        primary: bool,
    ) {
        if !self.needs_identity() {
            return;
        }
        let Some(identity) = volume::identity(file) else {
            return;
        };
        let table = if primary {
            "ext_journal_image_directories"
        } else {
            "ext_journal_image_folders"
        };
        let _ = db.execute(
            &format!("UPDATE {table} SET file_identity=?1 WHERE plugin_id=?2 AND dir_path=?3 AND device=?4 AND inode=?5
                AND file_identity IS NULL AND EXISTS (SELECT 1 FROM ext_journal_image_directories
                    WHERE plugin_id=?2 AND digest=?6 AND host_revision=?7)"),
            params![identity,plugin,self.path,self.device,self.inode,active.digest,active.revision.to_string()]
        );
    }
}

pub(super) fn load(
    db: &Connection,
    plugin: &str,
    selection: &Selection,
    purpose: DirectoryPurpose,
) -> Result<Option<Grant>> {
    let identity = if matches!(purpose, DirectoryPurpose::JournalImages) {
        "file_identity"
    } else {
        "NULL"
    };
    db.query_row(&format!("SELECT dir_path,device,inode,{identity} FROM {} WHERE plugin_id=?1 AND digest=?2 AND host_revision=?3",table(purpose)),
        params![plugin,selection.digest,selection.revision.to_string()],
        |row|Ok(Grant{path:row.get(0)?,device:row.get(1)?,inode:row.get(2)?,file_identity:row.get(3)?}))
        .optional().checked("invalid_record")
}

// Callers first verify the parent journal grant against the active selection.
pub(super) fn additional_images(db: &Connection, plugin: &str) -> Result<Vec<Grant>> {
    let mut query = db.prepare("SELECT dir_path, device, inode,file_identity FROM ext_journal_image_folders WHERE plugin_id=?1 ORDER BY dir_path")
        .checked("unavailable")?;
    query
        .query_map([plugin], |r| {
            Ok(Grant {
                path: r.get(0)?,
                device: r.get(1)?,
                inode: r.get(2)?,
                file_identity: r.get(3)?,
            })
        })
        .checked("unavailable")?
        .collect::<rusqlite::Result<_>>()
        .checked("invalid_record")
}

fn table(purpose: DirectoryPurpose) -> &'static str {
    match purpose {
        DirectoryPurpose::SourceRead => "ext_source_directory_grants",
        DirectoryPurpose::LogSink => "ext_sink_grants",
        DirectoryPurpose::JournalOutput => "ext_journal_directories",
        DirectoryPurpose::JournalImages => "ext_journal_image_directories",
        DirectoryPurpose::DeliverableProject => "ext_deliverable_directories",
    }
}

pub(super) fn purposes(
    db: &Connection,
    plugin: &str,
    selection: &Selection,
) -> Result<Vec<DirectoryPurpose>> {
    let mut granted = Vec::new();
    for purpose in [
        DirectoryPurpose::SourceRead,
        DirectoryPurpose::LogSink,
        DirectoryPurpose::JournalOutput,
        DirectoryPurpose::JournalImages,
        DirectoryPurpose::DeliverableProject,
    ] {
        let extra = match purpose {
            DirectoryPurpose::SourceRead => "",
            DirectoryPurpose::LogSink => " AND enabled = 1",
            DirectoryPurpose::JournalOutput
            | DirectoryPurpose::JournalImages
            | DirectoryPurpose::DeliverableProject => "",
        };
        let present: bool = db
            .query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM {} WHERE plugin_id = ?1 AND digest = ?2 AND host_revision = ?3{})",
                    table(purpose),
                    extra
                ),
                params![plugin, selection.digest, selection.revision.to_string()],
                |row| row.get(0),
            )
            .checked("invalid_record")?;
        if present
            && (!matches!(
                purpose,
                DirectoryPurpose::JournalOutput
                    | DirectoryPurpose::JournalImages
                    | DirectoryPurpose::DeliverableProject
            ) || load(db, plugin, selection, purpose)?
                .is_some_and(|grant| grant.open().is_ok()))
        {
            granted.push(purpose);
        }
    }
    Ok(granted)
}

pub(super) fn revoke(db: &Connection, plugin: &str, purpose: DirectoryPurpose) -> Result<()> {
    db.execute(
        match purpose {
            DirectoryPurpose::SourceRead => {
                "DELETE FROM ext_source_directory_grants WHERE plugin_id = ?1"
            }
            DirectoryPurpose::LogSink => {
                "UPDATE ext_sink_grants SET enabled = 0 WHERE plugin_id = ?1"
            }
            DirectoryPurpose::DeliverableProject => {
                "DELETE FROM ext_deliverable_directories WHERE plugin_id=?1"
            }
            DirectoryPurpose::JournalImages => {
                "DELETE FROM ext_journal_image_directories WHERE plugin_id=?1"
            }
            DirectoryPurpose::JournalOutput => {
                return super::journal::reset_directory(db, plugin);
            }
        },
        [plugin],
    )
    .checked("unavailable")?;
    Ok(())
}

pub(super) fn grant(state: &AppState, selection: DirectorySelection) -> Result<serde_json::Value> {
    let request = selection.request;
    if request.append_images && !request.save_snapshots {
        return Err(fail("invalid_input"));
    }
    if request.save_snapshots && !matches!(request.purpose, DirectoryPurpose::JournalImages) {
        return Err(fail("invalid_input"));
    }
    let (active, definition) = state
        .plugins
        .active_platform(&request.plugin_id, &request.digest)?;
    if !match request.purpose {
        DirectoryPurpose::SourceRead => {
            matches!(definition.adapter, Some(AdapterDef::AgentAdapter { .. }))
        }
        DirectoryPurpose::LogSink => definition.log_sink.is_some(),
        DirectoryPurpose::JournalOutput => definition.journal.is_some(),
        DirectoryPurpose::JournalImages => {
            definition.journal.is_some()
                && definition.wasm.as_ref().is_some_and(|w| w.journal_document)
        }
        DirectoryPurpose::DeliverableProject => definition.deliverables.is_some(),
    } {
        return Err(fail("permission_denied"));
    }
    let directory = open(&selection.path)?;
    let meta = directory.metadata().checked("permission_denied")?;
    let mut store = open_store(state)?;
    let tx = store
        .0
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .checked("unavailable")?;
    let plugin = &request.plugin_id;
    if selection.expected_grant_revision != PlatformStore::revision(&tx, plugin, active.revision)? {
        return Err(fail("grant_revoked"));
    }
    let path = selection.path.to_str().ok_or(fail("invalid_input"))?;
    let identity = params![
        plugin,
        request.digest,
        active.revision.to_string(),
        path,
        meta.dev() as i64,
        meta.ino() as i64
    ];
    match request.purpose {
        DirectoryPurpose::SourceRead => {
            tx.execute(
                "INSERT INTO ext_source_directory_grants VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(plugin_id) DO UPDATE SET digest = excluded.digest,
                 host_revision = excluded.host_revision, dir_path = excluded.dir_path,
                 device = excluded.device, inode = excluded.inode",
                identity,
            )
            .checked("unavailable")?;
        }
        DirectoryPurpose::LogSink => {
            let changed: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM ext_sink_grants WHERE plugin_id=?1 AND (device<>?2 OR inode<>?3))", params![plugin,meta.dev() as i64,meta.ino() as i64],|r|r.get(0)).checked("unavailable")?;
            if changed {
                for table in ["ext_sink_pending", "ext_sink_progress", "ext_sink_cursors"] {
                    tx.execute(&format!("DELETE FROM {table} WHERE plugin_id=?1"), [plugin])
                        .checked("unavailable")?;
                }
                tx.execute(
                    "UPDATE ext_sink_grants SET written_bytes=0 WHERE plugin_id=?1",
                    [plugin],
                )
                .checked("unavailable")?;
            }
            let sink = definition.log_sink.ok_or(fail("invalid_input"))?;
            let format = serde_json::to_value(sink.format).checked("invalid_input")?;
            let rotate = serde_json::to_value(sink.rotate_policy).checked("invalid_input")?;
            tx.execute(
                "INSERT INTO ext_sink_grants (plugin_id, digest, host_revision, dir_path, device, inode, format, rotate_policy, filter_json, enabled, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, strftime('%Y-%m-%dT%H:%M:%fZ','now'))
                 ON CONFLICT(plugin_id) DO UPDATE SET digest = excluded.digest,
                 host_revision = excluded.host_revision, dir_path = excluded.dir_path,
                 device = excluded.device, inode = excluded.inode, format = excluded.format,
                 rotate_policy = excluded.rotate_policy, filter_json = excluded.filter_json,
                 enabled = 1, updated_at = excluded.updated_at",
                params![plugin, request.digest, active.revision.to_string(), path, meta.dev() as i64, meta.ino() as i64,
                    format.as_str(), rotate.as_str(), serde_json::to_string(&sink.filter).checked("invalid_input")?],
            ).checked("unavailable")?;
        }
        DirectoryPurpose::DeliverableProject => {
            tx.execute(
                "INSERT OR REPLACE INTO ext_deliverable_directories VALUES (?1,?2,?3,?4,?5,?6)",
                identity,
            )
            .checked("unavailable")?;
        }
        DirectoryPurpose::JournalImages if request.append_images => {
            let parent = load(&tx, plugin, &active, DirectoryPurpose::JournalImages)?
                .filter(|_| super::journal::images::enabled(&tx, plugin, &active))
                .ok_or(fail("permission_denied"))?;
            parent.open()?;
            let folders = additional_images(&tx, plugin)?;
            let renew = folders.iter().any(|f| {
                f.path == path && f.device != meta.dev() as i64 && f.inode == meta.ino() as i64
            });
            if !renew && folders.len() >= 7 {
                return Err(fail("resource_limit"));
            }
            if std::iter::once(&parent).chain(&folders).any(|existing| {
                !(renew && existing.path == path)
                    && (selection.path.starts_with(&existing.path)
                        || Path::new(&existing.path).starts_with(&selection.path))
            }) {
                return Err(fail("invalid_input"));
            }
            tx.execute(
                "INSERT INTO ext_journal_image_folders VALUES (?1,?2,?3,?4,?5)
                    ON CONFLICT(plugin_id,dir_path) DO UPDATE SET device=excluded.device,file_identity=excluded.file_identity",
                params![plugin, path, meta.dev() as i64, meta.ino() as i64, volume::identity(&directory)],
            )
            .checked("unavailable")?;
        }
        DirectoryPurpose::JournalImages => {
            // An explicit re-selection can repair a legacy grant after renumbering.
            // REPLACE would cascade to every saved preview and additional folder.
            let identity = volume::identity(&directory);
            tx.execute("DELETE FROM ext_journal_image_directories WHERE plugin_id=?1 AND NOT
                (digest=?2 AND host_revision=?3 AND dir_path=?4 AND (file_identity IS NULL OR file_identity IS ?5) AND inode=?6 AND save_snapshots=?7)",
                params![plugin, request.digest, active.revision.to_string(), path,
                    identity, meta.ino() as i64, request.save_snapshots]).checked("unavailable")?;
            tx.execute(
                "INSERT INTO ext_journal_image_directories VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
                    ON CONFLICT(plugin_id) DO UPDATE SET device=excluded.device,file_identity=excluded.file_identity",
                params![
                    plugin,
                    request.digest,
                    active.revision.to_string(),
                    path,
                    meta.dev() as i64,
                    meta.ino() as i64,
                    request.save_snapshots,identity
                ],
            )
            .checked("unavailable")?;
        }
        DirectoryPurpose::JournalOutput => {
            super::journal::reset_directory(&tx, plugin)?;
            tx.execute(
                "INSERT INTO ext_journal_directories VALUES (?1,?2,?3,?4,?5,?6)",
                identity,
            )
            .checked("unavailable")?;
        }
    }
    PlatformStore::bump_revision(&tx, plugin)?;
    let revision = PlatformStore::revision(&tx, plugin, active.revision)?;
    if matches!(request.purpose, DirectoryPurpose::LogSink) {
        tx.execute("UPDATE ext_sink_pending SET revision=?2 WHERE plugin_id=?1 AND digest=?3 AND device=?4 AND inode=?5",
            params![plugin,revision,request.digest,meta.dev() as i64,meta.ino() as i64]).checked("unavailable")?;
    }
    let _commit = state
        .plugins
        .platform_commit
        .lock()
        .checked("unavailable")?;
    state.plugins.ensure_platform_current(plugin, &active)?;
    tx.commit().checked("unavailable")?;
    state.plugins.notify_lease_change();
    Ok(serde_json::json!({"grantRevision": revision}))
}
