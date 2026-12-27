//! Resolve images only from in-window native outputs and a separately chosen
//! directory. Neither the model's Markdown nor the Wasm guest can name a file.
use super::{
    AppState, Checked, JournalStatus, Result, RunLease, Scope, Selection, directory,
    journal_project, models, parse_rfc3339_utc,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Local, Utc};
use image::{ImageFormat, ImageReader, Limits, codecs::jpeg::JpegEncoder};
use local_agent_core::{
    plugin::platform::{DirectoryPurpose, JournalImage, JournalInsights},
    sessions::OutputKind,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CString,
    fs::File,
    io::{Cursor, Read},
    ops::Range,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Component, Path},
};

const MAX_INPUT: u64 = 8 * 1024 * 1024;
const MAX_IMAGES: usize = 4;

// macOS may leave an open() pending while waiting for a folder access
// decision. A preview is optional. Do not block generation or start more
// workers for a directory that is already waiting on the OS.
fn bounded<T: Send + 'static>(
    key: &str,
    timeout: std::time::Duration,
    read: impl FnOnce(std::time::Instant) -> Option<T> + Send + 'static,
) -> Option<T> {
    use std::sync::{Mutex, mpsc};
    use std::time::Instant;
    static PENDING: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
    struct Slot(String, Instant);
    impl Drop for Slot {
        fn drop(&mut self) {
            if let Ok(mut pending) = PENDING.lock()
                && let Some(i) = pending
                    .iter()
                    .position(|(path, at)| *path == self.0 && *at == self.1)
            {
                pending.swap_remove(i);
            }
        }
    }
    let deadline = Instant::now() + timeout;
    let slot = {
        let mut pending = PENDING.lock().ok()?;
        // Normal concurrent reads (e.g. status and document) must not make
        // a granted folder look revoked. Skip a folder only when it stalled.
        if pending.len() >= 12
            || pending
                .iter()
                .any(|(path, at)| path == key && *at <= Instant::now())
        {
            return None;
        }
        pending.push((key.to_owned(), deadline));
        Slot(key.to_owned(), deadline)
    };
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("journal-image-read".into())
        .spawn(move || {
            let result = read(deadline);
            drop(slot);
            let _ = tx.send(result);
        })
        .ok()?;
    rx.recv_timeout(timeout).ok().flatten()
}

const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1200);

pub(super) fn verified(grant: &directory::Grant) -> Option<File> {
    let dir = grant.clone();
    bounded(&grant.path, READ_TIMEOUT, move |_| dir.open().ok())
}

fn available(grant: &directory::Grant) -> bool {
    verified(grant).is_some()
}

// Walk relative to the already verified directory handle, refusing symlinks
// (including intermediate symlinks), hidden files, devices and hard links.
fn read_output(
    grant: &directory::Grant,
    path: &Path,
    window: &Range<DateTime<Utc>>,
    shown: DateTime<Utc>,
    deadline: std::time::Instant,
) -> Option<Vec<u8>> {
    let mut relative = path.strip_prefix(&grant.path).ok()?.components().peekable();
    let mut file = grant.open().ok()?;
    while let Some(component) = relative.next() {
        let Component::Normal(name) = component else {
            return None;
        };
        if std::time::Instant::now() >= deadline || name.as_bytes().starts_with(b".") {
            return None;
        }
        let name = CString::new(name.as_bytes()).ok()?;
        let mut flags = libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_RDONLY | libc::O_NONBLOCK;
        if relative.peek().is_some() {
            flags |= libc::O_DIRECTORY;
        }
        let fd = unsafe { libc::openat(file.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return None;
        }
        file = unsafe { File::from_raw_fd(fd) };
    }
    let meta = file.metadata().ok()?;
    let modified = DateTime::<Utc>::from(meta.modified().ok()?);
    if std::time::Instant::now() >= deadline
        || !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != unsafe { libc::geteuid() }
        || !(1..=MAX_INPUT).contains(&meta.len())
        || !window.contains(&modified)
        || modified > shown + chrono::Duration::seconds(1)
    {
        return None;
    }
    let mut bytes = Vec::new();
    (&file).take(MAX_INPUT + 1).read_to_end(&mut bytes).ok()?;
    let after = file.metadata().ok()?;
    if bytes.len() as u64 != meta.len()
        || after.len() != meta.len()
        || after.modified().ok()? != meta.modified().ok()?
        || after.nlink() != 1
    {
        return None;
    }
    Some(bytes)
}

fn preview(bytes: &[u8]) -> Option<String> {
    let format = image::guess_format(bytes).ok()?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return None;
    }
    let reader = || ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader().into_dimensions().ok()?;
    if width.max(height) > 8192 || !(1..=16_000_000).contains(&width.saturating_mul(height)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(96 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    let mut decoder = reader();
    decoder.limits(limits);
    let decoded = decoder.decode().ok()?;
    let small = if width.max(height) > 1200 {
        decoded.thumbnail(1200, 1200)
    } else {
        decoded
    };
    let mut raster =
        image::RgbImage::from_pixel(small.width(), small.height(), image::Rgb([255; 3]));
    for (target, pixel) in raster.pixels_mut().zip(small.to_rgba8().pixels()) {
        let alpha = u16::from(pixel[3]);
        for (channel, &value) in target.0.iter_mut().zip(&pixel.0) {
            *channel = (255 - (255 - u16::from(value)) * alpha / 255) as u8;
        }
    }
    encode(&raster)
}

fn encode(raster: &image::RgbImage) -> Option<String> {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 84)
        .encode_image(raster)
        .ok()?;
    (jpeg.len() <= 768 * 1024).then(|| STANDARD.encode(jpeg))
}

fn render(path: &Path, bytes: &[u8], kind: OutputKind) -> Option<(&'static str, String)> {
    Some(match kind {
        OutputKind::Model if path.extension()?.eq_ignore_ascii_case("3mf") => {
            ("3mf", preview(&models::thumbnail(bytes)?)?)
        }
        OutputKind::Model => ("stl", encode(&models::stl(bytes)?)?),
        OutputKind::Screenshot => ("screenshot", preview(bytes)?),
        OutputKind::Preview => ("preview", preview(bytes)?),
        OutputKind::Design => ("design", preview(bytes)?),
        OutputKind::Generated => ("generated", preview(bytes)?),
        OutputKind::Progress => ("progress", preview(bytes)?),
        _ => ("image", preview(bytes)?),
    })
}

// Prefer the newest deliberate preview over incidental assets. A comparison
// sheet should not mask a later screenshot of the finished result.
#[derive(Default)]
struct Pictures {
    directories: Vec<directory::Grant>,
    items: Vec<JournalImage>,
    status: Option<&'static str>,
}

fn collect(
    state: &AppState,
    scope: &Scope,
    grants: &[directory::Grant],
    models_allowed: bool,
    window: Range<DateTime<Utc>>,
    insights: &JournalInsights,
    retained: Vec<JournalImage>,
) -> Pictures {
    let mut pictures = Pictures {
        items: retained,
        ..Pictures::default()
    };
    if window.is_empty() || insights.projects.is_empty() || pictures.items.len() >= MAX_IMAGES {
        return pictures;
    }
    let Ok(sessions) = state
        .sessions
        .journal_window(&scope.native, window.clone(), 40)
    else {
        return pictures;
    };
    let mut roots = BTreeMap::<String, BTreeSet<String>>::new();
    let mut candidates = Vec::new();
    for item in sessions {
        let Some(name) = journal_project(&item.summary, scope) else {
            continue;
        };
        if !insights.projects.iter().any(|p| p.name == name) {
            continue;
        }
        let Some(id) = item.summary.project_id else {
            continue;
        };
        roots.entry(name.clone()).or_default().insert(id);
        if pictures.items.iter().any(|p| p.project == name) {
            continue;
        }
        for image in item.output_images {
            if !scope.visible_path(&image.path)
                || (!models_allowed && image.kind == OutputKind::Model)
            {
                continue;
            }
            let delivery = !matches!(
                image.kind,
                OutputKind::Write | OutputKind::Progress | OutputKind::Model
            );
            // Supplementary grants are for delivered pictures only. Never enumerate
            // directories or infer a delivery from an arbitrary write or tool input.
            if let Some((_, grant)) = grants
                .iter()
                .enumerate()
                .find(|(index, g)| (*index == 0 || delivery) && image.path.starts_with(&g.path))
            {
                candidates.push((name.clone(), image, grant));
            } else if delivery {
                pictures.status = Some("outside");
            }
        }
    }
    candidates.sort_by_key(|(_, image, _)| {
        std::cmp::Reverse((image.kind.min(OutputKind::Preview), image.at))
    });
    let mut seen = BTreeSet::new();
    let mut shown = BTreeMap::new();
    let mut projects = BTreeSet::new();
    let (first, others): (Vec<_>, Vec<_>) = candidates
        .into_iter()
        .partition(|(name, _, _)| projects.insert(name.clone()));
    let mut attempts = 0;
    let time_format = if window.start.with_timezone(&Local).date_naive()
        == window.end.with_timezone(&Local).date_naive()
    {
        "%H:%M"
    } else {
        "%m-%d %H:%M"
    };
    for (name, image, grant) in first.into_iter().chain(others) {
        if roots[&name].len() != 1
            || shown.get(&name).is_some_and(|kinds: &BTreeSet<_>| {
                kinds.len() >= 2
                    || kinds.contains(&image.kind)
                    || matches!(
                        image.kind,
                        OutputKind::Write | OutputKind::Progress | OutputKind::Image
                    )
            })
            || seen.contains(&image.path)
        {
            continue;
        }
        if attempts >= 12 {
            break;
        }
        attempts += 1;
        let dir = grant.clone();
        let path = image.path.clone();
        let range = window.clone();
        let bytes = bounded(&grant.path, READ_TIMEOUT, move |deadline| {
            read_output(&dir, &path, &range, image.at, deadline)
        });
        let Some((kind, jpeg)) = bytes.and_then(|bytes| render(&image.path, &bytes, image.kind))
        else {
            pictures.status.get_or_insert("unavailable");
            continue;
        };
        seen.insert(image.path);
        if pictures.items.iter().any(|p| p.jpeg == jpeg) {
            continue;
        }
        shown.entry(name.clone()).or_default().insert(image.kind);
        if !pictures.directories.contains(grant) {
            pictures.directories.push(grant.clone());
        }
        pictures.items.push(JournalImage {
            project: name,
            jpeg,
            kind: Some(kind.into()),
            time_label: Some(
                image
                    .at
                    .with_timezone(&Local)
                    .format(time_format)
                    .to_string(),
            ),
        });
        if pictures.items.len() == MAX_IMAGES {
            break;
        }
    }
    if !pictures.items.is_empty() {
        pictures.status = None;
    }
    pictures
}

pub(in crate::plugin_host::external::platform) fn enabled(
    db: &Connection,
    plugin: &str,
    selection: &Selection,
) -> bool {
    db.query_row("SELECT save_snapshots FROM ext_journal_image_directories WHERE plugin_id=?1 AND digest=?2 AND host_revision=?3",
        params![plugin,selection.digest,selection.revision.to_string()],|r| r.get(0)).unwrap_or(false)
}

// Take the snapshot before waiting for a model. Later writes cannot replace a
// picture belonging to the completed window. Nothing is persisted on failure.
pub(super) struct Snapshot {
    directories: Vec<directory::Grant>,
    pictures: Vec<u8>,
}

// A replay may already have an authorized preview of the exact artifact as
// it existed at delivery time. Never borrow from a neighbouring note or
// another plugin, or reintroduce projects absent from the current window.
fn replay_pictures(
    db: &Connection,
    plugin: &str,
    source: &str,
    access: &str,
    insights: &JournalInsights,
) -> Option<Vec<JournalImage>> {
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT pictures FROM ext_journal_snapshots WHERE plugin_id=?1 AND note_id=?2 AND access_hash=?3",
            params![plugin, source, access],
            |row| row.get(0),
        )
        .ok()?;
    let mut pictures: Vec<JournalImage> = serde_json::from_slice(&bytes).ok()?;
    pictures.retain(|image| insights.projects.iter().any(|p| p.name == image.project));
    pictures.truncate(MAX_IMAGES);
    Some(pictures)
}

pub(super) fn capture(
    state: &AppState,
    db: &Connection,
    lease: &RunLease,
    scope: &Scope,
    start: DateTime<Utc>,
    insights: &JournalInsights,
    replay_source: Option<&str>,
) -> Option<Snapshot> {
    if lease.approved.is_none() || !enabled(db, &lease.plugin, &lease.selection) {
        return None;
    }
    let directory = directory::load(
        db,
        &lease.plugin,
        &lease.selection,
        DirectoryPurpose::JournalImages,
    )
    .ok()??;
    let mut directories = vec![directory];
    directories.extend(directory::additional_images(db, &lease.plugin).ok()?);
    let retained = replay_source
        .and_then(|id| replay_pictures(db, &lease.plugin, id, &scope.journal_access, insights))
        .unwrap_or_default();
    let pictures = collect(
        state,
        scope,
        &directories,
        true,
        start..lease.end,
        insights,
        retained,
    );
    if pictures.items.is_empty() {
        return None;
    }
    // Keep the primary grant as the authorization anchor. Revalidate only
    // supplementary directories which actually contributed a picture.
    let mut used = pictures.directories;
    if !used.contains(&directories[0]) {
        used.push(directories.remove(0));
    }
    Some(Snapshot {
        directories: used,
        pictures: serde_json::to_vec(&pictures.items).ok()?,
    })
}

impl Snapshot {
    // Same transaction as the note. Revocation and note deletion cascade.
    pub(super) fn publish(&self, db: &Connection, lease: &RunLease) -> Result<()> {
        if self.directories.iter().any(|d| !available(d)) {
            return Ok(());
        }
        db.execute("INSERT INTO ext_journal_snapshots(plugin_id,note_id,access_hash,pictures) VALUES(?1,?2,?3,?4)",
            params![lease.plugin,lease.note_id,lease.authorization,self.pictures]).checked("unavailable")?;
        // Bound the cache per plugin. Older notes still have the live fallback.
        db.execute("DELETE FROM ext_journal_snapshots WHERE rowid IN (
            SELECT id FROM (SELECT rowid AS id, sum(length(pictures)) OVER (ORDER BY rowid DESC) AS used
                FROM ext_journal_snapshots WHERE plugin_id=?1) WHERE used > 134217728)",[&lease.plugin]).checked("unavailable")?;
        Ok(())
    }
}

// Read retained previews only for the original visible scope. Old notes can
// still use verified, unchanged live files without modifying saved Markdown.
pub(in crate::plugin_host::external::platform) fn attach(
    state: &AppState,
    db: &Connection,
    plugin: &str,
    selection: &Selection,
    status: &mut JournalStatus,
    scope: &Scope,
) -> Option<()> {
    let access = status.session_access.as_ref()?;
    let detail = status.selected_note.as_mut()?;
    let insights = detail.insights.as_ref()?;
    let note = status.notes.iter().find(|n| n.note_id == detail.note_id)?;
    let window =
        parse_rfc3339_utc(Some(&note.window_start))?..parse_rfc3339_utc(Some(&note.window_end))?;
    let grant = directory::load(db, plugin, selection, DirectoryPurpose::JournalImages).ok()??;
    if &scope.journal_access != access {
        return None;
    }
    let stored = if status.snapshot_enabled {
        db.query_row("SELECT access_hash,pictures FROM ext_journal_snapshots WHERE plugin_id=?1 AND note_id=?2",
            params![plugin,detail.note_id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?))).optional().ok()?
    } else {
        None
    };
    let retained = if let Some((original, bytes)) = stored {
        if &original != access {
            return None;
        }
        serde_json::from_slice(&bytes).ok()?
    } else {
        vec![]
    };
    // A temporarily detached volume must not hide already saved pictures.
    // A real revoke deletes the grant and cached rows together. No new
    // file may be read here without validating the live directory again.
    if status.image_access.as_ref() != Some(access) || !available(&grant) {
        detail.session_images = retained;
        return Some(());
    }
    let mut directories = vec![grant];
    if status.snapshot_enabled {
        directories.extend(directory::additional_images(db, plugin).ok()?);
    }
    let pictures = collect(
        state,
        scope,
        &directories,
        status.snapshot_enabled,
        window,
        insights,
        retained,
    );
    detail.session_images = pictures.items;
    detail.image_status = pictures.status;
    Some(())
}

#[test]
fn stalled_image_directories_do_not_hold_up_other_projects_or_return_late_bytes() {
    use std::{sync::mpsc, time::Duration};
    let (release, wait) = mpsc::channel();
    let (late, finished) = mpsc::channel();
    let key = "stalled-directory";
    let result = bounded(key, Duration::from_millis(30), move |_| {
        wait.recv().ok()?;
        late.send(()).ok()?;
        Some("expired")
    });
    assert!(result.is_none());
    assert_eq!(
        bounded(key, Duration::from_secs(1), |_| Some("duplicate")),
        None
    );
    assert_eq!(
        bounded("other-directory", Duration::from_secs(1), |_| Some("ok")),
        Some("ok")
    );
    release.send(()).unwrap();
    finished.recv_timeout(Duration::from_secs(2)).unwrap();
    for _ in 0..100 {
        if bounded(key, Duration::from_secs(1), |_| Some("new")) == Some("new") {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("finished workers must release the directory");
}

#[test]
fn replay_keeps_only_the_source_notes_own_authorized_projects() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE ext_journal_snapshots(plugin_id TEXT,note_id TEXT,access_hash TEXT,pictures BLOB);").unwrap();
    let images = serde_json::json!([
        {"project":"Album","jpeg":"retained","timeLabel":"13:45"},
        {"project":"Hidden","jpeg":"excluded"}
    ]);
    db.execute(
        "INSERT INTO ext_journal_snapshots VALUES ('plugin','source','visible',?1)",
        [serde_json::to_vec(&images).unwrap()],
    )
    .unwrap();
    let insights = JournalInsights {
        projects: vec![local_agent_core::plugin::platform::JournalProjectCount {
            name: "Album".into(),
            sessions: 1,
        }],
        ..JournalInsights::default()
    };
    let existing = replay_pictures(&db, "plugin", "source", "visible", &insights).unwrap();
    assert_eq!(existing.len(), 1);
    assert_eq!(existing[0].jpeg, "retained");
    assert_eq!(existing[0].time_label.as_deref(), Some("13:45"));
    for (plugin, note, access) in [
        ("other", "source", "visible"),
        ("plugin", "other", "visible"),
        ("plugin", "source", "revoked"),
    ] {
        assert!(replay_pictures(&db, plugin, note, access, &insights).is_none());
    }
    db.execute("DELETE FROM ext_journal_snapshots", []).unwrap();
    assert!(replay_pictures(&db, "plugin", "source", "visible", &insights).is_none());
}
