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

// Walk relative to the already verified directory handle, refusing symlinks
// (including intermediate symlinks), hidden files, devices and hard links.
fn read_output(
    grant: &directory::Grant,
    path: &Path,
    window: &Range<DateTime<Utc>>,
    shown: DateTime<Utc>,
) -> Option<Vec<u8>> {
    let mut relative = path.strip_prefix(&grant.path).ok()?.components().peekable();
    let mut file = grant.open().ok()?;
    while let Some(component) = relative.next() {
        let Component::Normal(name) = component else {
            return None;
        };
        if name.as_bytes().starts_with(b".") {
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
    if !meta.is_file()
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
        _ => ("image", preview(bytes)?),
    })
}

// Use one verified output per project. A screenshot or a render takes
// precedence over a generic attachment, even if the latter was written later.
fn collect(
    state: &AppState,
    scope: &Scope,
    grant: &directory::Grant,
    models_allowed: bool,
    window: Range<DateTime<Utc>>,
    insights: &JournalInsights,
) -> Vec<JournalImage> {
    let mut pictures = Vec::new();
    if window.is_empty() || insights.projects.is_empty() {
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
        for image in item.output_images {
            if (models_allowed || image.kind != OutputKind::Model)
                && image.path.starts_with(&grant.path)
                && scope.visible_path(&image.path)
            {
                candidates.push((name.clone(), image));
            }
        }
    }
    candidates.sort_by_key(|(_, image)| std::cmp::Reverse((image.kind, image.at)));
    let mut seen = BTreeSet::new();
    let mut shown = BTreeSet::new();
    let mut attempts = 0;
    let time_format = if window.start.with_timezone(&Local).date_naive()
        == window.end.with_timezone(&Local).date_naive()
    {
        "%H:%M"
    } else {
        "%m-%d %H:%M"
    };
    for (name, image) in candidates {
        if roots[&name].len() != 1
            || shown.contains(&name)
            || !seen.insert((image.path.clone(), image.at))
        {
            continue;
        }
        if attempts >= 8 {
            break;
        }
        attempts += 1;
        let Some((kind, jpeg)) = read_output(grant, &image.path, &window, image.at)
            .and_then(|bytes| render(&image.path, &bytes, image.kind))
        else {
            continue;
        };
        shown.insert(name.clone());
        pictures.push(JournalImage {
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
        if pictures.len() == MAX_IMAGES {
            break;
        }
    }
    pictures
}

pub(super) fn enabled(db: &Connection, plugin: &str, selection: &Selection) -> bool {
    db.query_row("SELECT save_snapshots FROM ext_journal_image_directories WHERE plugin_id=?1 AND digest=?2 AND host_revision=?3",
        params![plugin,selection.digest,selection.revision.to_string()],|r| r.get(0)).unwrap_or(false)
}

// Take the snapshot before waiting for a model. Later writes cannot replace a
// picture belonging to the completed window. Nothing is persisted on failure.
pub(super) struct Snapshot {
    directory: directory::Grant,
    pictures: Vec<u8>,
}

pub(super) fn capture(
    state: &AppState,
    db: &Connection,
    lease: &RunLease,
    scope: &Scope,
    start: DateTime<Utc>,
    insights: &JournalInsights,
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
    let pictures = collect(state, scope, &directory, true, start..lease.end, insights);
    if pictures.is_empty() {
        return None;
    }
    Some(Snapshot {
        directory,
        pictures: serde_json::to_vec(&pictures).ok()?,
    })
}

impl Snapshot {
    // Same transaction as the note. Revocation and note deletion cascade.
    pub(super) fn publish(&self, db: &Connection, lease: &RunLease) -> Result<()> {
        if self.directory.open().is_err() {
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
) -> Option<String> {
    let access = status.image_access.as_ref()?;
    let detail = status.selected_note.as_mut()?;
    let insights = detail.insights.as_ref()?;
    let note = status.notes.iter().find(|n| n.note_id == detail.note_id)?;
    let window =
        parse_rfc3339_utc(Some(&note.window_start))?..parse_rfc3339_utc(Some(&note.window_end))?;
    let grant = directory::load(db, plugin, selection, DirectoryPurpose::JournalImages).ok()??;
    grant.open().ok()?;
    let scope = Scope::capture(state).ok()?;
    if &scope.journal_access != access {
        return None;
    }
    let stored = if status.snapshot_enabled {
        db.query_row("SELECT access_hash,pictures FROM ext_journal_snapshots WHERE plugin_id=?1 AND note_id=?2",
            params![plugin,detail.note_id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?))).optional().ok()?
    } else {
        None
    };
    detail.session_images = if let Some((original, bytes)) = stored {
        if &original != access {
            return None;
        }
        serde_json::from_slice(&bytes).ok()?
    } else {
        collect(
            state,
            &scope,
            &grant,
            status.snapshot_enabled,
            window,
            insights,
        )
    };
    (!detail.session_images.is_empty()).then_some(scope.signature)
}
