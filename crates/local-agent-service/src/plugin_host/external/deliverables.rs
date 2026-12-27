//! Cross-agent deliverables collector: classifies confirmed agent outputs into
//! Git repository deliverables, non-Git code workspaces, and standalone files.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::CString,
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use chrono::{DateTime, FixedOffset, SecondsFormat, Utc};
use local_agent_core::{
    domain::facts::FactCandidate,
    plugin::platform::{
        DeliverableAgentOption, DeliverableAttribution, DeliverableChoice,
        DeliverableClassification, DeliverableDiskState, DeliverableFileCategory,
        DeliverableFileItem, DeliverableInventory, DeliverablePurpose, DeliverableScenario,
        DeliverablesDef, DeliverablesSnapshot, DeliverablesStats, DeliverablesSummary,
        DirectoryPurpose, Fields, GitCommitDeliverable, GitRepoDeliverable, SourceWriteReport,
        WorkspaceDeliverable, WorkspaceSessionBatch,
    },
    projects::{self, writes::FileWrite},
    sessions::SessionSummary,
};
use sha2::{Digest, Sha256};

use crate::AppState;

use super::{Checked, PlatformStore, Result, Selection, directory, fail};
use crate::domain::consumer::Scope;

#[path = "deliverables/catalog.rs"]
mod catalog;
#[path = "deliverables/git_detail.rs"]
pub(super) mod git_detail;
#[path = "deliverables/purpose.rs"]
mod purpose;

const CACHE_TTL: Duration = Duration::from_secs(15);
const MAX_ANCESTOR_DEPTH: usize = 16;
const MAX_GIT_REPOS: usize = 48;
const MAX_GIT_COMMITS: usize = 30;
const MAX_COMMIT_FILES: usize = 64;
const MAX_FILES_RETURNED: usize = 500;
const MAX_WORKSPACES: usize = 64;

const WORKSPACE_MARKERS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "setup.py",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "CMakeLists.txt",
    "Makefile",
    "pubspec.yaml",
    "composer.json",
    "Gemfile",
    "mix.exs",
    "Package.swift",
    "deno.json",
    "bun.lock",
    "bun.lockb",
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct CacheKey {
    digest: String,
    epoch: u64,
    revision: String,
    signature: String,
    filter: QueryFilter,
    directory: Option<directory::Grant>,
}

pub(in crate::plugin_host::external) struct CachedSnapshot {
    key: CacheKey,
    token: String,
    built_at: Instant,
    snapshot: DeliverablesSnapshot,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct QueryFilter {
    arrangement: Option<catalog::Arrangement>,
    purpose: Option<String>,
    choices: BTreeMap<String, DeliverableChoice>,
    pub days: Option<u16>,
    pub window: Option<local_agent_core::time_window::TimeWindow>,
    pub agent: Option<String>,
    pub scenario: Option<String>,
    pub category: Option<String>,
    pub query: Option<String>,
    pub only_existing: bool,
}

pub(super) fn parse_filter(raw: &Fields) -> Result<QueryFilter> {
    let mut out = QueryFilter::default();
    for (key, value) in raw {
        match key.as_str() {
            "purpose" => {
                let purpose = value.as_str().ok_or(fail("invalid_input"))?;
                if !matches!(
                    purpose,
                    "all" | "main" | "delivery" | "process" | "project" | "history" | "pending"
                ) {
                    return Err(fail("invalid_input"));
                }
                out.purpose = Some(purpose.into());
            }
            "arrangement" => {
                out.arrangement = Some(match value.as_str() {
                    Some("outcome") => catalog::Arrangement::Outcome,
                    Some("directory") => catalog::Arrangement::Directory,
                    Some("file") => catalog::Arrangement::File,
                    _ => return Err(fail("invalid_input")),
                });
            }
            "window" => {
                out.window =
                    Some(serde_json::from_value(value.clone()).map_err(|_| fail("invalid_input"))?);
            }
            "days" => {
                let parsed = value
                    .as_u64()
                    .or_else(|| value.as_str().and_then(|s| s.trim().parse::<u64>().ok()));
                let Some(days) = parsed.and_then(|d| u16::try_from(d).ok()) else {
                    return Err(fail("invalid_input"));
                };
                if ![0, 1, 7, 30].contains(&days) {
                    return Err(fail("invalid_input"));
                }
                out.days = Some(days);
            }
            "agent" => {
                let Some(s) = value.as_str() else {
                    return Err(fail("invalid_input"));
                };
                let trimmed = s.trim();
                if trimmed.len() > 200 || trimmed.chars().any(char::is_control) {
                    return Err(fail("invalid_input"));
                }
                if !trimmed.is_empty() && trimmed != "all" {
                    out.agent = Some(trimmed.to_owned());
                }
            }
            "scenario" => {
                let Some(s) = value.as_str() else {
                    return Err(fail("invalid_input"));
                };
                if !["all", "git-repo", "code-workspace", "file"].contains(&s) {
                    return Err(fail("invalid_input"));
                }
                if s != "all" {
                    out.scenario = Some(s.to_owned());
                }
            }
            "category" => {
                let Some(s) = value.as_str() else {
                    return Err(fail("invalid_input"));
                };
                if ![
                    "all",
                    "code",
                    "document",
                    "data",
                    "media",
                    "config",
                    "archive",
                    "other",
                    "presentation",
                    "audio-video",
                    "project",
                ]
                .contains(&s)
                {
                    return Err(fail("invalid_input"));
                }
                if s != "all" {
                    out.category = Some(s.to_owned());
                }
            }
            "query" => {
                let Some(s) = value.as_str() else {
                    return Err(fail("invalid_input"));
                };
                let trimmed = s.trim();
                if trimmed.chars().count() > 300 || trimmed.chars().any(char::is_control) {
                    return Err(fail("invalid_input"));
                }
                if !trimmed.is_empty() {
                    out.query = Some(trimmed.to_owned());
                }
            }
            "onlyExisting" => {
                let Some(flag) = value.as_bool() else {
                    return Err(fail("invalid_input"));
                };
                out.only_existing = flag;
            }
            _ => return Err(fail("invalid_input")),
        }
    }
    if (out.window.is_some() && out.days.is_some())
        || (out.arrangement.is_none() && out.purpose.is_some())
        || (out.arrangement.is_some() && out.scenario.is_some())
        || (out.arrangement.is_none()
            && matches!(
                out.category.as_deref(),
                Some("presentation" | "audio-video" | "project")
            ))
    {
        return Err(fail("invalid_input"));
    }
    Ok(out)
}

pub(super) fn as_summary(snapshot: &DeliverablesSnapshot) -> DeliverablesSummary {
    DeliverablesSummary {
        as_of: snapshot.as_of.clone(),
        coverage: snapshot.coverage.clone(),
        stats: snapshot.stats.clone(),
    }
}

pub(super) fn summary(
    state: &AppState,
    db: &rusqlite::Connection,
    plugin: &str,
    selection: &Selection,
    revision: &str,
) -> Result<Option<DeliverablesSummary>> {
    let cached = {
        let cache = state.plugins.cache.lock().checked("unavailable")?;
        cache
            .deliverables
            .get(plugin)
            .filter(|c| {
                c.built_at.elapsed() < CACHE_TTL
                    && c.key.epoch == selection.epoch
                    && c.key.digest == selection.digest
                    && c.key.revision == revision
                    && c.key.filter == QueryFilter::default()
            })
            .map(|c| {
                (
                    c.key.signature.clone(),
                    c.key.directory.clone(),
                    as_summary(&c.snapshot),
                )
            })
    };
    let Some((signature, directory, summary)) = cached else {
        return Ok(None);
    };
    if directory.as_ref().is_some_and(|g| g.open().is_err())
        || Scope::capture(state)?.signature != signature
    {
        return Ok(None);
    }
    Reader::new(state, db, plugin, selection, revision).ensure()?;
    Ok(Some(summary))
}

pub(super) struct Reader<'a> {
    state: &'a AppState,
    db: &'a rusqlite::Connection,
    plugin: &'a str,
    selection: &'a Selection,
    revision: &'a str,
}
impl<'a> Reader<'a> {
    pub(super) fn new(
        state: &'a AppState,
        db: &'a rusqlite::Connection,
        plugin: &'a str,
        selection: &'a Selection,
        revision: &'a str,
    ) -> Self {
        Self {
            state,
            db,
            plugin,
            selection,
            revision,
        }
    }

    fn ensure(&self) -> Result<()> {
        self.state
            .plugins
            .ensure_platform_current(self.plugin, self.selection)?;
        if PlatformStore::revision(self.db, self.plugin, self.selection.revision)? != self.revision
        {
            return Err(fail("grant_revoked"));
        }
        Ok(())
    }

    pub(super) fn query(
        &self,
        def: &DeliverablesDef,
        filter: &QueryFilter,
        force: bool,
    ) -> Result<(DeliverablesSnapshot, String, String)> {
        self.ensure()?;
        if force {
            // Explicit scans refresh enabled native sources only. External sources
            // continue to use their independently authorized, published snapshots.
            self.state
                .sessions
                .refresh_for_read(&|| self.state.session_work.ensure_open().is_ok())
                .checked("unavailable")?;
            self.state
                .session_work
                .ensure_open()
                .checked("unavailable")?;
            self.ensure()?;
        }
        let scope = Scope::capture(self.state)?;
        let mut normalized = filter.clone();
        if normalized.days == Some(def.default_days) {
            normalized.days = None;
        }
        let directory = directory::load(
            self.db,
            self.plugin,
            self.selection,
            DirectoryPurpose::DeliverableProject,
        )?
        .filter(|g| g.open().is_ok());
        let key = CacheKey {
            directory,
            digest: self.selection.digest.clone(),
            epoch: self.selection.epoch,
            revision: self.revision.to_owned(),
            signature: scope.signature.clone(),
            filter: normalized,
        };
        if !force
            && let Some((hit, token)) = self
                .state
                .plugins
                .cache
                .lock()
                .checked("unavailable")?
                .deliverables
                .get(self.plugin)
                .filter(|c| c.key == key && c.built_at.elapsed() < CACHE_TTL)
                .map(|c| (c.snapshot.clone(), c.token.clone()))
        {
            return Ok((hit, scope.signature, token));
        }
        let check = || {
            self.ensure()?;
            if key.directory.as_ref().is_some_and(|g| g.open().is_err())
                || Scope::capture(self.state)?.signature != scope.signature
            {
                return Err(fail("grant_revoked"));
            }
            Ok(())
        };
        self.ensure()?;
        let project = key
            .directory
            .as_ref()
            .map(|grant| -> Result<_> {
                Ok(ProjectDir {
                    root: Path::new(&grant.path),
                    handle: grant.open()?,
                })
            })
            .transpose()?;
        let mut effective = filter.clone();
        if effective.arrangement.is_some() {
            effective.choices = purpose::load(self.db, self.plugin)?;
        }
        let snapshot = collect(
            self.state,
            def,
            &effective,
            &scope,
            project.as_ref(),
            &check,
        )?;
        let token = page_token(&key, &snapshot)?;
        let _commit = self
            .state
            .plugins
            .platform_commit
            .lock()
            .checked("unavailable")?;
        check()?;
        self.state
            .plugins
            .cache
            .lock()
            .checked("unavailable")?
            .deliverables
            .insert(
                self.plugin.to_owned(),
                CachedSnapshot {
                    key,
                    token: token.clone(),
                    built_at: Instant::now(),
                    snapshot: snapshot.clone(),
                },
            );
        Ok((snapshot, scope.signature, token))
    }
}

// A disk change can reorder or remove rows without changing the source revision.
// Bind offsets to the ordered projection while allowing an identical rebuild.
fn page_token(key: &CacheKey, snapshot: &DeliverablesSnapshot) -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(format!("{key:?}"));
    serde_json::to_writer(
        &mut digest,
        &(
            &snapshot.git_repos,
            &snapshot.workspaces,
            &snapshot.files,
            &snapshot.source_reports,
            &snapshot.nodes,
        ),
    )
    .checked("invalid_record")?;
    Ok(format!("{:x}", digest.finalize()))
}

#[derive(Clone, Debug)]
struct RawWriteEvent {
    previous_path: Option<String>,
    source_id: Option<String>,
    call_id: String,
    path: String,
    operation: String,
    added: Option<u64>,
    removed: Option<u64>,
    agent_id: String,
    agent_label: String,
    session_id: String,
    session_title: String,
    session_project_path: Option<String>,
    tool: String,
    occurred_at: Option<String>,
}

fn stable_hash(input: &str) -> String {
    format!("{:x}", Sha256::digest(input.as_bytes()))
}

fn parse_rfc3339_utc(value: Option<&str>) -> Option<DateTime<Utc>> {
    value
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

fn in_days_window(
    time: Option<&str>,
    days: u16,
    now: DateTime<Utc>,
    window: Option<local_agent_core::time_window::TimeWindow>,
) -> bool {
    if let Some(w) = window {
        return w.matches(time);
    }
    if days == 0 {
        return true;
    }
    let Some(dt) = parse_rfc3339_utc(time) else {
        return false;
    };
    let offset = FixedOffset::east_opt(8 * 3600).unwrap();
    let today = now.with_timezone(&offset).date_naive();
    let start = (today - chrono::Duration::days(i64::from(days) - 1))
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(offset)
        .unwrap()
        .with_timezone(&Utc);
    dt >= start && dt <= now + chrono::Duration::minutes(5)
}

fn agent_display_label(agent_id: &str, product_id: Option<&str>) -> String {
    if let Some(pid) = product_id {
        match pid {
            "claude-code" | "claude" | "claude-code-cli" => return "Claude Code".into(),
            "claude-desktop" => return "Claude Desktop".into(),
            "codex-cli" | "codex" => return "Codex CLI".into(),
            "codex-desktop" => return "Codex Desktop".into(),
            "opencode-cli" | "opencode" => return "OpenCode".into(),
            "opencode-desktop" => return "OpenCode Desktop".into(),
            "hermes" => return "Hermes Agent".into(),
            other if !other.trim().is_empty() => return other.to_owned(),
            _ => {}
        }
    }
    match agent_id {
        "claude" => "Claude Code".into(),
        "codex" => "Codex".into(),
        "opencode" => "OpenCode".into(),
        "hermes" => "Hermes Agent".into(),
        other => other.to_owned(),
    }
}

pub(crate) fn classify_file_category(path: &Path) -> DeliverableFileCategory {
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let lower_name = file_name.to_ascii_lowercase();
    if matches!(
        lower_name.as_str(),
        "dockerfile"
            | "makefile"
            | "cmakelists.txt"
            | "cargo.toml"
            | "cargo.lock"
            | "package.json"
            | "package-lock.json"
            | "pnpm-lock.yaml"
            | "tsconfig.json"
            | "pyproject.toml"
            | "go.mod"
            | "go.sum"
            | "gemfile"
            | "composer.json"
            | "pubspec.yaml"
            | ".gitignore"
            | ".env"
            | ".env.local"
            | ".env.example"
    ) || lower_name.starts_with("tsconfig.")
        || lower_name.starts_with("vite.config.")
        || lower_name.starts_with("eslint.config.")
        || lower_name.starts_with(".eslintrc")
    {
        return DeliverableFileCategory::Config;
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some(
            "md" | "mdx" | "txt" | "rst" | "adoc" | "pdf" | "doc" | "docx" | "rtf" | "odt" | "ppt"
            | "pptx" | "key" | "pages" | "tex" | "org" | "epub",
        ) => DeliverableFileCategory::Document,
        Some(
            "csv" | "tsv" | "xls" | "xlsx" | "numbers" | "parquet" | "jsonl" | "ndjson" | "sql"
            | "sqlite" | "sqlite3" | "db" | "avro" | "arrow" | "xml" | "json",
        ) => DeliverableFileCategory::Data,
        Some(
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "tiff" | "heic"
            | "mp4" | "mov" | "webm" | "mp3" | "wav" | "m4a" | "fig" | "sketch" | "excalidraw"
            | "mmd" | "drawio",
        ) => DeliverableFileCategory::Media,
        Some(
            "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "pyi" | "ipynb" | "go"
            | "java" | "kt" | "kts" | "swift" | "m" | "mm" | "c" | "cc" | "cpp" | "h" | "hpp"
            | "cs" | "rb" | "php" | "sh" | "bash" | "zsh" | "fish" | "ps1" | "lua" | "zig" | "ex"
            | "exs" | "erl" | "hs" | "ml" | "scala" | "dart" | "vue" | "svelte" | "astro" | "css"
            | "scss" | "less" | "html" | "htm" | "graphql" | "gql" | "proto" | "wit" | "sol" | "r"
            | "jl",
        ) => DeliverableFileCategory::Code,
        Some(
            "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "env" | "properties" | "lock"
            | "plist",
        ) => DeliverableFileCategory::Config,
        Some(
            "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "dmg" | "pkg" | "laplug" | "whl"
            | "jar",
        ) => DeliverableFileCategory::Archive,
        _ => DeliverableFileCategory::Other,
    }
}

fn is_non_code_deliverable(category: DeliverableFileCategory) -> bool {
    matches!(
        category,
        DeliverableFileCategory::Document
            | DeliverableFileCategory::Data
            | DeliverableFileCategory::Media
            | DeliverableFileCategory::Archive
    )
}

pub(crate) fn is_generic_user_dir(dir: &Path, home: Option<&Path>) -> bool {
    if dir == Path::new("/") {
        return true;
    }
    if [
        "/tmp",
        "/private/tmp",
        "/var/tmp",
        "/private/var/tmp",
        "/Users",
    ]
    .iter()
    .any(|root| dir == Path::new(root))
    {
        return true;
    }
    if let Some(home) = home {
        if dir == home {
            return true;
        }
        for name in [
            "Desktop",
            "Downloads",
            "Documents",
            "Pictures",
            "Movies",
            "Music",
        ] {
            if dir == home.join(name) {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ContainerHit {
    GitRepo(PathBuf),
    CodeWorkspace { root: PathBuf, marker: String },
    None,
}

// Never resolve source hints against the host filesystem before checking
// scope. Keep every directory component relative to the original grant.
struct ProjectDir<'a> {
    root: &'a Path,
    handle: File,
}
impl ProjectDir<'_> {
    fn open_dir(&self, path: &Path) -> io::Result<File> {
        let tail = path
            .strip_prefix(self.root)
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        let mut parent = self.handle.try_clone()?;
        for part in tail.components() {
            let std::path::Component::Normal(name) = part else {
                return Err(io::ErrorKind::PermissionDenied.into());
            };
            let name = CString::new(name.as_bytes())?;
            // SAFETY: parent is live and name is a single NUL-terminated component.
            let fd = unsafe {
                libc::openat(
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY
                        | libc::O_DIRECTORY
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC
                        | libc::O_NONBLOCK,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            parent = unsafe { File::from_raw_fd(fd) };
        }
        Ok(parent)
    }

    fn stat(&self, path: &Path) -> io::Result<libc::stat> {
        let tail = path
            .strip_prefix(self.root)
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        if tail.as_os_str().is_empty()
            || tail
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let parent = self.open_dir(path.parent().ok_or(io::ErrorKind::PermissionDenied)?)?;
        stat_child(
            &parent,
            path.file_name().ok_or(io::ErrorKind::PermissionDenied)?,
        )
    }

    fn git_dir(&self, path: &Path) -> std::result::Result<File, String> {
        let dir = self.open_dir(path).map_err(|_| "无法打开项目目录")?;
        if !stat_child(&dir, ".git".as_ref())
            .is_ok_and(|s| s.st_mode & libc::S_IFMT == libc::S_IFDIR)
        {
            return Err("仓库目录已变化".into());
        }
        Ok(dir)
    }

    fn git(
        &self,
        path: &Path,
        files: &[&str],
        history: bool,
    ) -> std::result::Result<Vec<u8>, String> {
        projects::git::deliverable_metadata(&self.git_dir(path)?, files, history)
    }
}

fn stat_child(parent: &File, name: &std::ffi::OsStr) -> io::Result<libc::stat> {
    let name = CString::new(name.as_bytes())?;
    let mut stat = std::mem::MaybeUninit::uninit();
    // SAFETY: the stat buffer is initialized only on success, without following the final component.
    if unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    let stat = unsafe { stat.assume_init() };
    if stat.st_mode & libc::S_IFMT == libc::S_IFLNK {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(stat)
}

fn permitted(path: &Path, root: Option<&ProjectDir<'_>>) -> bool {
    root.is_some_and(|r| match r.stat(path) {
        Ok(_) => true,
        Err(err) => err.kind() == io::ErrorKind::NotFound,
    })
}

fn detect_container(
    file_path: &Path,
    allowed: &ProjectDir<'_>,
    home: Option<&Path>,
    cache: &mut HashMap<PathBuf, ContainerHit>,
) -> ContainerHit {
    let Some(parent) = file_path.parent() else {
        return ContainerHit::None;
    };
    if let Some(hit) = cache.get(parent) {
        return hit.clone();
    }
    let mut current = parent;
    let mut workspace_candidate: Option<(PathBuf, String)> = None;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if !current.starts_with(allowed.root) || is_generic_user_dir(current, home) {
            break;
        }
        let dir = allowed.open_dir(current).ok();
        if dir.as_ref().is_some_and(|dir| {
            stat_child(dir, ".git".as_ref())
                .is_ok_and(|s| s.st_mode & libc::S_IFMT == libc::S_IFDIR)
        }) {
            let hit = ContainerHit::GitRepo(current.to_path_buf());
            cache.insert(parent.to_path_buf(), hit.clone());
            return hit;
        }
        if workspace_candidate.is_none() {
            for marker in WORKSPACE_MARKERS {
                if dir.as_ref().is_some_and(|dir| {
                    stat_child(dir, marker.as_ref())
                        .is_ok_and(|s| s.st_mode & libc::S_IFMT == libc::S_IFREG)
                }) {
                    workspace_candidate = Some((current.to_path_buf(), (*marker).to_owned()));
                    break;
                }
            }
        }
        let Some(next) = current.parent() else {
            break;
        };
        if next == current {
            break;
        }
        current = next;
    }
    let hit = match workspace_candidate {
        Some((root, marker)) => ContainerHit::CodeWorkspace { root, marker },
        None => ContainerHit::None,
    };
    cache.insert(parent.to_path_buf(), hit.clone());
    hit
}

fn probe_disk(
    path: &Path,
    root: Option<&ProjectDir<'_>>,
) -> (DeliverableDiskState, Option<u64>, Option<String>) {
    match root.map(|r| r.stat(path)) {
        Some(Ok(stat)) if stat.st_mode & libc::S_IFMT == libc::S_IFREG => {
            let modified = DateTime::from_timestamp(stat.st_mtime, stat.st_mtime_nsec as u32)
                .map(|d| d.to_rfc3339_opts(SecondsFormat::Millis, true));
            (
                DeliverableDiskState::Exists,
                u64::try_from(stat.st_size).ok(),
                modified,
            )
        }
        Some(Err(err)) if err.kind() == io::ErrorKind::NotFound => {
            (DeliverableDiskState::Missing, None, None)
        }
        _ => (DeliverableDiskState::Unknown, None, None),
    }
}

fn read_git_commits_numstat(
    output: &[u8],
    partial: &mut bool,
    visible: &HashMap<String, &AggregatedFile>,
    first_writes: &HashMap<&str, i64>,
) -> Vec<GitCommitDeliverable> {
    // Only skip record separators here. A commit may have an empty subject.
    let mut fields = output.split(|b| *b == 0).peekable();
    let mut commits = Vec::new();
    while let Some(raw) = fields.next() {
        if raw.is_empty() {
            continue;
        }
        let hash = String::from_utf8_lossy(raw);
        let Some(time) = fields
            .next()
            .and_then(|v| std::str::from_utf8(v).ok())
            .and_then(|v| parse_rfc3339_utc(Some(v)))
        else {
            *partial = true;
            break;
        };
        let Some(subject) = fields.next() else {
            *partial = true;
            break;
        };
        if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            *partial = true;
            break;
        }
        let mut files = vec![];
        let mut insertions = 0u64;
        let mut deletions = 0u64;
        while let Some(&raw) = fields.peek() {
            if !raw.contains(&b'\t') {
                break;
            }
            fields.next();
            let Ok(line) = std::str::from_utf8(raw) else {
                *partial = true;
                continue;
            };
            let mut cols = line.trim_start_matches('\n').splitn(3, '\t');
            let (Some(added), Some(removed), Some(path)) = (cols.next(), cols.next(), cols.next())
            else {
                *partial = true;
                continue;
            };
            let Some(agg) = visible.get(path) else {
                continue;
            };
            if first_writes
                .get(agg.path.as_str())
                .is_some_and(|t| *t > time.timestamp())
            {
                continue;
            }
            if files.len() >= MAX_COMMIT_FILES {
                *partial = true;
                continue;
            }
            insertions = insertions.saturating_add(added.parse().unwrap_or_default());
            deletions = deletions.saturating_add(removed.parse().unwrap_or_default());
            files.push(path.to_owned());
        }
        if files.is_empty() {
            continue;
        }
        if commits.len() == MAX_GIT_COMMITS {
            *partial = true;
            break;
        }
        commits.push(GitCommitDeliverable {
            short_hash: hash[..8].to_string(),
            hash: hash.into_owned(),
            occurred_at: time.to_rfc3339_opts(SecondsFormat::Millis, true),
            subject: if subject.is_empty() {
                "未填写提交说明".into()
            } else {
                String::from_utf8_lossy(subject).chars().take(240).collect()
            },
            files_changed: files.len() as u64,
            insertions,
            deletions,
            attribution: DeliverableAttribution::UnconfirmedGit,
            attributed_agents: vec![],
            session_ids: vec![],
            files,
        });
    }
    commits
}

fn collect(
    state: &AppState,
    def: &DeliverablesDef,
    filter: &QueryFilter,
    scope: &Scope,
    allowed: Option<&ProjectDir<'_>>,
    check: &dyn Fn() -> Result<()>,
) -> Result<DeliverablesSnapshot> {
    let days = if filter.window.is_some() {
        0
    } else {
        filter.days.unwrap_or(def.default_days)
    };
    #[cfg(test)]
    {
        state.plugins.cache.lock().unwrap().deliverable_collections += 1;
    }
    let Ok(native) = state
        .sessions
        .deliverable_writes(&scope.hidden, &scope.native, &|| check().is_ok())
    else {
        return Err(fail("unavailable"));
    };
    let mut native_sessions = native.sessions;
    native_sessions.retain(|s| {
        scope.native.contains(&s.agent_id)
            && !s
                .project_id
                .as_ref()
                .is_some_and(|p| scope.hidden.contains(p))
    });
    let mut native_writes = native.writes;
    native_writes.retain_mut(|w| {
        w.files.retain(|f| scope.visible_path(Path::new(&f.path)));
        !scope.hidden.contains(&w.project_id) && !w.files.is_empty()
    });
    let sources_partial = scope.partial
        || scope.sources().is_empty()
        || (!scope.native.is_empty() && native.coverage != "native_history");
    let mut raw_events = Vec::new();

    let session_map: HashMap<&str, &SessionSummary> =
        native_sessions.iter().map(|s| (s.id.as_str(), s)).collect();

    collect_native_write_events(&native_writes, &session_map, &mut raw_events);
    if filter.arrangement.is_some() {
        for (sid, delivery) in native.deliveries {
            let Some(session) = session_map.get(sid.as_str()) else {
                continue;
            };
            let local_agent_core::sessions::DeliveryTarget::File(path) = delivery.target else {
                continue;
            };
            if !scope.visible_path(&path) {
                continue;
            }
            let (operation, call_id) = match (delivery.reply, delivery.export_call) {
                (Some(id), _) => ("shared", id),
                (_, Some(id)) => ("exported", id),
                _ => continue,
            };
            let pid = session.agent_product_id.as_deref();
            raw_events.push(RawWriteEvent {
                previous_path: None,
                source_id: None,
                call_id,
                path: path.to_string_lossy().into_owned(),
                operation: operation.into(),
                added: None,
                removed: None,
                agent_id: pid.unwrap_or(&session.agent_id).to_owned(),
                agent_label: agent_display_label(&session.agent_id, pid),
                session_id: sid,
                session_title: session.title.clone(),
                session_project_path: session
                    .project_root
                    .clone()
                    .or_else(|| session.project_path.clone()),
                tool: operation.into(),
                occurred_at: Some(delivery.at.to_rfc3339_opts(SecondsFormat::Millis, true)),
            });
        }
        for event in &mut raw_events {
            event.previous_path = event
                .previous_path
                .take()
                .filter(|old| scope.visible_path(Path::new(old)));
        }
    }

    let now = Utc::now();
    let mut options: BTreeMap<String, (String, u64)> = BTreeMap::new();
    for e in &raw_events {
        if in_days_window(e.occurred_at.as_deref(), days, now, filter.window) {
            options
                .entry(e.agent_id.clone())
                .or_insert_with(|| (e.agent_label.clone(), 0))
                .1 += 1;
        }
    }
    let mut reports = Vec::new();
    let search = filter.query.as_ref().map(|q| q.to_lowercase());
    for (view, records) in scope.graphs()? {
        let mut projects = HashMap::new();
        let mut sessions = HashMap::new();
        for r in &records {
            match &r.value {
                FactCandidate::Project(p) => {
                    projects.insert(r.id.as_str(), p);
                }
                FactCandidate::Session(s) => {
                    sessions.insert(r.id.as_str(), s);
                }
                _ => {}
            }
        }
        for (index, record) in records.iter().enumerate() {
            if index % 128 == 0 {
                check()?;
            }
            let FactCandidate::Write(write) = &record.value else {
                continue;
            };
            if write.outcome != local_agent_core::domain::facts::Outcome::Success
                || !in_days_window(write.occurred_at.as_deref(), days, now, filter.window)
            {
                continue;
            }
            let Some(project) = projects.get(write.project_ref.as_str()) else {
                continue;
            };
            let Some(session) = sessions.get(write.session_ref.as_str()) else {
                continue;
            };
            let relative = Path::new(&write.relative_path);
            if relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                continue;
            }
            let path = project
                .path_hint
                .as_deref()
                .map(Path::new)
                .filter(|p| p.is_absolute())
                .map_or_else(|| relative.to_path_buf(), |p| p.join(relative));
            let agent_label = view.product_label(&session.product_ids, session.unknown_client);
            if !scope.visible_path(&path) {
                continue;
            }
            for product in &session.product_ids {
                options
                    .entry(product.clone())
                    .or_insert_with(|| {
                        (view.product_label(std::slice::from_ref(product), false), 0)
                    })
                    .1 += 1;
            }
            if session.product_ids.is_empty() {
                options
                    .entry(view.source().id.clone())
                    .or_insert_with(|| (agent_label.clone(), 0))
                    .1 += 1;
            }
            if let Some(tool) = view.write_tool(&record.id)
                && path.is_absolute()
            {
                // Multi-client sessions can match any listed client. Unmatched
                // events contribute to grouping only.
                let agent = match (filter.agent.as_ref(), session.product_ids.as_slice()) {
                    (Some(id), ids) if ids.contains(id) => id.clone(),
                    (Some(_), [id, ..]) | (None, [id]) => id.clone(),
                    _ => view.source().id.clone(),
                };
                raw_events.push(RawWriteEvent {
                    previous_path: None,
                    call_id: record.id.clone(),
                    source_id: Some(view.source().id.clone()),
                    path: path.to_string_lossy().into_owned(),
                    operation: "write".into(),
                    added: None,
                    removed: None,
                    agent_id: agent,
                    agent_label,
                    session_id: write.session_ref.clone(),
                    session_title: session.title.clone(),
                    session_project_path: project.path_hint.clone(),
                    tool: tool.to_owned(),
                    occurred_at: write.occurred_at.clone(),
                });
                continue;
            }
            if filter.scenario.as_ref().is_some_and(|s| s != "file")
                || filter.agent.as_ref().is_some_and(|a| {
                    !(session.product_ids.contains(a)
                        || session.product_ids.is_empty() && a == &view.source().id)
                })
                || filter
                    .category
                    .as_ref()
                    .is_some_and(|c| catalog::category(&path, filter).as_str() != c)
                || search.as_ref().is_some_and(|q| {
                    !path.to_string_lossy().to_lowercase().contains(q)
                        && !session.title.to_lowercase().contains(q)
                })
            {
                continue;
            }
            let disk_state = if permitted(&path, allowed) {
                probe_disk(&path, allowed).0
            } else {
                DeliverableDiskState::Unknown
            };
            if filter.only_existing && disk_state != DeliverableDiskState::Exists {
                continue;
            }
            reports.push(SourceWriteReport {
                source_id: view.source().id.clone(),
                session_id: write.session_ref.clone(),
                title: session.title.clone(),
                agent_label,
                path: path.to_string_lossy().into_owned(),
                occurred_at: write.occurred_at.clone(),
                disk_state,
            });
        }
    }
    reports.sort_by(|a, b| {
        b.occurred_at
            .cmp(&a.occurred_at)
            .then(a.path.cmp(&b.path))
            .then(a.session_id.cmp(&b.session_id))
    });
    let mut result = build_snapshot(
        &raw_events,
        allowed,
        Some(state.sessions.home()),
        def,
        filter,
        now,
        sources_partial,
        check,
    )?;
    result.available_agents = options
        .into_iter()
        .map(|(id, (label, count))| DeliverableAgentOption { id, label, count })
        .collect();
    result.source_reports = reports;
    if allowed.is_none() {
        result
            .issues
            .push("尚未授权项目目录，文件状态和 Git 记录未核验".into());
    }
    if !result.issues.is_empty() {
        result.coverage = "partial".into();
    }
    Ok(result)
}

// Page the already filtered projection, including nested files. Totals cover
// the entire projection, independent of how many rows fit in this response.
pub(super) fn page(
    snapshot: &mut DeliverablesSnapshot,
    token: &str,
    cursor: Option<&str>,
) -> Result<Option<String>> {
    if snapshot.nodes.is_some() {
        return catalog::page(snapshot, token, cursor);
    }
    let start = match cursor {
        None => 0,
        Some(value) => {
            let (key, offset) = value.split_once('.').ok_or(fail("invalid_input"))?;
            let offset = offset
                .parse::<usize>()
                .ok()
                .filter(|n| *n > 0 && n.is_multiple_of(MAX_FILES_RETURNED))
                .ok_or(fail("invalid_input"))?;
            if key != token {
                return Err(fail("stale_snapshot"));
            }
            offset
        }
    };
    let end = start.saturating_add(MAX_FILES_RETURNED);
    let mut index = 0;
    let mut take = || {
        let include = (start..end).contains(&index);
        index += 1;
        include
    };
    snapshot.git_repos.retain_mut(|repo| {
        repo.touched_files.retain(|_| take());
        repo.uncommitted_files.retain(|_| take());
        repo.commits.retain(|_| take());
        !repo.touched_files.is_empty()
            || !repo.uncommitted_files.is_empty()
            || !repo.commits.is_empty()
    });
    snapshot.workspaces.retain_mut(|ws| {
        ws.batches.retain_mut(|batch| {
            batch.files.retain(|_| take());
            !batch.files.is_empty()
        });
        !ws.batches.is_empty()
    });
    snapshot.files.retain(|_| take());
    snapshot.source_reports.retain(|_| take());
    if start > 0 && start >= index {
        return Err(fail("invalid_input"));
    }
    Ok((index > end).then(|| format!("{token}.{end}")))
}

#[cfg(test)]
pub(super) fn expire(state: &AppState, id: &str) {
    state
        .plugins
        .cache
        .lock()
        .unwrap()
        .deliverables
        .get_mut(id)
        .unwrap()
        .built_at = Instant::now() - CACHE_TTL;
}

fn collect_native_write_events(
    writes: &[FileWrite],
    session_map: &HashMap<&str, &SessionSummary>,
    out: &mut Vec<RawWriteEvent>,
) {
    for write in writes {
        let session = session_map.get(write.session_id.as_str()).copied();
        if session.is_none() {
            continue;
        }
        let session_title = session
            .map(|s| s.title.clone())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "未命名会话".into());
        let session_project_path =
            session.and_then(|s| s.project_root.clone().or_else(|| s.project_path.clone()));
        let occurred_at = write.occurred_at.clone();
        let product = write.agent_product_id.as_deref();
        let agent_label = agent_display_label(&write.agent_id, product);
        for file in &write.files {
            out.push(RawWriteEvent {
                previous_path: file.previous_path.clone(),
                source_id: None,
                path: file.path.clone(),
                operation: match file.operation.as_str() {
                    "shared" | "exported" => "write".into(),
                    _ => file.operation.clone(),
                },
                added: file.added.map(|n| n as u64),
                removed: file.removed.map(|n| n as u64),
                agent_id: product.unwrap_or(&write.agent_id).to_owned(),
                call_id: write.call_id.clone(),
                agent_label: agent_label.clone(),
                session_id: write.session_id.clone(),
                session_title: session_title.clone(),
                session_project_path: session_project_path.clone(),
                tool: write.tool.clone(),
                occurred_at: occurred_at.clone(),
            });
        }
    }
}

#[derive(Clone, Debug)]
struct AggregatedFile {
    source_id: Option<String>,
    path: String,
    category: DeliverableFileCategory,
    operation: String,
    agent_id: String,
    agent_label: String,
    session_id: String,
    session_title: String,
    tool: String,
    occurred_at: Option<String>,
    added: Option<u64>,
    removed: Option<u64>,
    write_count: u64,
    agents: BTreeSet<String>,
    sessions: BTreeSet<String>,
}

#[allow(clippy::too_many_arguments)]
fn build_snapshot(
    raw_events: &[RawWriteEvent],
    allowed: Option<&ProjectDir<'_>>,
    home: Option<&Path>,
    def: &DeliverablesDef,
    filter: &QueryFilter,
    now: DateTime<Utc>,
    sources_partial: bool,
    check: &dyn Fn() -> Result<()>,
) -> Result<DeliverablesSnapshot> {
    let started = Instant::now();
    let mut issues = vec![];
    if sources_partial {
        issues.push("部分来源未就绪或索引不完整".to_owned());
    }
    let days = if filter.window.is_some() {
        0
    } else {
        filter.days.unwrap_or(def.default_days)
    };
    let search = filter.query.as_ref().map(|v| v.to_lowercase());
    let moved = filter.arrangement.and_then(|_| purpose::moved(raw_events));
    let raw_events = moved.as_deref().unwrap_or(raw_events);
    let mut identities = BTreeMap::<&str, purpose::Identity>::new();
    if filter.arrangement.is_some() {
        for event in raw_events
            .iter()
            .filter(|e| in_days_window(e.occurred_at.as_deref(), days, now, filter.window))
        {
            identities.entry(&event.path).or_default().add(event);
        }
    }
    // Classify paths using the authorized time window, but filter contributors
    // before aggregating counts or choosing the displayed session.
    let mut grouping = BTreeMap::new();
    let mut filtered_events = Vec::new();
    let mut by_path: BTreeMap<String, AggregatedFile> = BTreeMap::new();
    let mut by_path_and_session: BTreeMap<(String, String), AggregatedFile> = BTreeMap::new();
    for ev in raw_events {
        if !in_days_window(ev.occurred_at.as_deref(), days, now, filter.window) {
            continue;
        }
        let category = catalog::category(Path::new(&ev.path), filter);
        let matches = filter.agent.as_ref().is_none_or(|a| a == &ev.agent_id)
            && filter
                .category
                .as_ref()
                .is_none_or(|c| c == "project" || c == category.as_str())
            && search.as_ref().is_none_or(|q| {
                [&ev.path, &ev.session_title, &ev.agent_label]
                    .iter()
                    .any(|s| s.to_lowercase().contains(q))
                    || identities.get(ev.path.as_str()).is_some_and(|i| {
                        i.old_names
                            .iter()
                            .any(|name| name.to_lowercase().contains(q))
                    })
            });
        if filter.arrangement.is_some()
            || matches
            || matches!(
                category,
                DeliverableFileCategory::Code | DeliverableFileCategory::Config
            )
        {
            let (latest, _) = grouping.entry(&ev.path).or_insert((ev, category));
            if ev.occurred_at > latest.occurred_at {
                *latest = ev;
            }
        }
        if !matches {
            continue;
        }
        filtered_events.push(ev);
        update_agg(&mut by_path, ev.path.clone(), category, ev);
        if filter.arrangement.is_none() {
            update_agg(
                &mut by_path_and_session,
                (ev.path.clone(), ev.session_id.clone()),
                category,
                ev,
            );
        }
    }

    // 2. Detect container for each distinct path (Git repo > Workspace marker > Folder batch > Standalone file)
    let mut dir_cache: HashMap<PathBuf, ContainerHit> = HashMap::new();
    let mut path_containers: HashMap<String, ContainerHit> = HashMap::new();
    let mut fallback_folder_counts: HashMap<PathBuf, usize> = HashMap::new();

    check()?;
    for (index, (&path, (event, category))) in grouping.iter().enumerate() {
        if index % 128 == 0 {
            if started.elapsed() > Duration::from_secs(6) {
                issues.push("文件核验达到时间上限".into());
                break;
            }
            check()?;
        }
        let Some(root) = allowed.filter(|_| permitted(Path::new(path), allowed)) else {
            continue;
        };
        let hit = detect_container(Path::new(path), root, home, &mut dir_cache);
        if filter.arrangement.is_none()
            && hit == ContainerHit::None
            && matches!(
                category,
                DeliverableFileCategory::Code | DeliverableFileCategory::Config
            )
            && let Some(proj) = &event.session_project_path
        {
            let proj_path = PathBuf::from(proj);
            if proj_path.starts_with(root.root)
                && !is_generic_user_dir(&proj_path, home)
                && Path::new(path).starts_with(&proj_path)
            {
                *fallback_folder_counts.entry(proj_path).or_insert(0) += 1;
            }
        }
        path_containers.insert(path.clone(), hit);
    }

    // Upgrade non-git coding folders with >= 2 code/config files into CodeWorkspace("folder-batch")
    for (&path, (event, category)) in &grouping {
        if path_containers.get(path) == Some(&ContainerHit::None)
            && matches!(
                category,
                DeliverableFileCategory::Code | DeliverableFileCategory::Config
            )
            && let Some(proj) = &event.session_project_path
        {
            let proj_path = PathBuf::from(proj);
            if fallback_folder_counts.get(&proj_path).copied().unwrap_or(0) >= 2
                && Path::new(path).starts_with(&proj_path)
            {
                path_containers.insert(
                    path.clone(),
                    ContainerHit::CodeWorkspace {
                        root: proj_path,
                        marker: "folder-batch".into(),
                    },
                );
            }
        }
    }

    // 3. Bucket files into Git repos, Non-Git Workspaces, and Standalone Files
    let mut git_repo_paths: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    let mut workspace_paths: BTreeMap<PathBuf, (String, Vec<String>)> = BTreeMap::new();
    let mut standalone_files: Vec<DeliverableFileItem> = Vec::new();
    let mut disk_cache: HashMap<String, (DeliverableDiskState, Option<u64>, Option<String>)> =
        HashMap::new();

    let mut disk_info = |path: &str| {
        if let Some(cached) = disk_cache.get(path) {
            return cached.clone();
        }
        let res = if path_containers.contains_key(path) && permitted(Path::new(path), allowed) {
            probe_disk(Path::new(path), allowed)
        } else {
            (DeliverableDiskState::Unknown, None, None)
        };
        disk_cache.insert(path.to_owned(), res.clone());
        res
    };

    let catalog = filter.arrangement;
    let projection = catalog
        .map(|mode| {
            catalog::project(
                mode,
                filter,
                &by_path,
                &filtered_events,
                raw_events,
                &identities,
                days,
                now,
                home,
                &path_containers,
                &mut disk_info,
                check,
            )
        })
        .transpose()?;
    let written: BTreeSet<_> = filtered_events
        .iter()
        .filter(|e| e.is_write())
        .map(|e| e.path.as_str())
        .collect();
    let scenario = filter.scenario.as_deref();
    let show_files = scenario.is_none_or(|s| s == "file");
    for (path, agg) in &by_path {
        if projection
            .as_ref()
            .is_some_and(|view| !view.contains(path) || !written.contains(path.as_str()))
        {
            continue;
        }
        if catalog.is_some() && !matches!(path_containers.get(path), Some(ContainerHit::GitRepo(_)))
        {
            continue;
        }
        // Restrict the path list before querying Git or computing group totals.
        if filter.only_existing && disk_info(path).0 != DeliverableDiskState::Exists {
            continue;
        }
        let container = match path_containers.get(path) {
            Some(ContainerHit::GitRepo(root)) => {
                if scenario.is_none_or(|s| s == "git-repo") {
                    git_repo_paths
                        .entry(root.clone())
                        .or_default()
                        .push(path.clone());
                }
                Some(root)
            }
            Some(ContainerHit::CodeWorkspace { root, marker }) => {
                if scenario.is_none_or(|s| s == "code-workspace") {
                    workspace_paths
                        .entry(root.clone())
                        .or_insert_with(|| (marker.clone(), Vec::new()))
                        .1
                        .push(path.clone());
                }
                Some(root)
            }
            _ => None,
        };
        if catalog.is_some()
            || !show_files
            || (container.is_some()
                && !(def.separate_non_code_files && is_non_code_deliverable(agg.category)))
        {
            continue;
        }
        let name = container.map(|root| {
            root.file_name()
                .unwrap_or(root.as_os_str())
                .to_string_lossy()
                .into_owned()
        });
        let relative = container.and_then(|root| {
            Path::new(path)
                .strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
        });
        let (disk_state, size_bytes, modified_at) = disk_info(path);
        standalone_files.push(to_file_item(
            agg,
            DeliverableScenario::File,
            name,
            container.map(|root| root.to_string_lossy().into_owned()),
            relative,
            None,
            disk_state,
            size_bytes,
            modified_at,
        ));
    }

    // 4. Build GitRepoDeliverable list with safe read-only Git snapshot + commits
    let mut git_repos: Vec<GitRepoDeliverable> = Vec::new();
    if git_repo_paths.len() > MAX_GIT_REPOS || workspace_paths.len() > MAX_WORKSPACES {
        issues.push("仓库或工作区数量已达上限，请缩小范围".into());
    }
    let mut first_writes = HashMap::new();
    if catalog == Some(catalog::Arrangement::Outcome) {
        for event in &filtered_events {
            if event.is_write()
                && let Some(at) = parse_rfc3339_utc(event.occurred_at.as_deref())
            {
                let first = first_writes
                    .entry(event.path.as_str())
                    .or_insert(at.timestamp());
                *first = (*first).min(at.timestamp());
            }
        }
    }
    for (root, paths) in git_repo_paths.into_iter().take(MAX_GIT_REPOS) {
        if started.elapsed() > Duration::from_secs(6) {
            issues.push("仓库核验达到时间上限".into());
            break;
        }
        check()?;
        let root_str = root.to_string_lossy().into_owned();
        let repo_name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root_str.clone());
        let mut agents = BTreeSet::new();
        let mut session_ids = BTreeSet::new();
        let mut last_activity_at: Option<String> = None;
        let mut touched_files = Vec::new();
        let mut touched_by_rel: HashMap<String, &AggregatedFile> = HashMap::new();
        let mut total_added = 0u64;
        let mut total_removed = 0u64;

        for p in &paths {
            let Some(agg) = by_path.get(p) else {
                continue;
            };
            agents.extend(agg.agents.iter().cloned());
            session_ids.extend(agg.sessions.iter().cloned());
            if let Some(ts) = &agg.occurred_at
                && last_activity_at.as_ref().is_none_or(|prev| ts > prev)
            {
                last_activity_at = Some(ts.clone());
            }
            total_added = total_added.saturating_add(agg.added.unwrap_or(0));
            total_removed = total_removed.saturating_add(agg.removed.unwrap_or(0));
            let rel = Path::new(p)
                .strip_prefix(&root)
                .ok()
                .map(|r| r.to_string_lossy().into_owned());
            if let Some(r) = &rel {
                touched_by_rel.insert(r.clone(), agg);
            }
            let (disk_state, size_bytes, modified_at) = disk_info(p);
            touched_files.push(to_file_item(
                agg,
                DeliverableScenario::GitRepo,
                Some(repo_name.clone()),
                Some(root_str.clone()),
                rel,
                None,
                disk_state,
                size_bytes,
                modified_at,
            ));
        }

        let mut git_state = "ready".to_owned();
        let mut branch = None;
        let mut remote = None;
        let mut uncommitted_files = Vec::new();
        let mut commits = Vec::new();
        let mut relative: Vec<_> = touched_by_rel.keys().map(String::as_str).collect();
        relative.sort_unstable();
        let mut partial = relative.len() > MAX_FILES_RETURNED;
        relative.truncate(MAX_FILES_RETURNED);
        let project = allowed.ok_or(fail("permission_denied"))?;
        if def.include_uncommitted_git {
            match project.git(&root, &relative, false) {
                Ok(bytes) => {
                    for line in bytes.split(|b| *b == 0).filter(|line| !line.is_empty()) {
                        let Ok(line) = std::str::from_utf8(line) else {
                            partial = true;
                            continue;
                        };
                        if let Some(name) = line.strip_prefix("## ") {
                            branch = Some(name.split("...").next().unwrap_or(name).to_owned());
                            continue;
                        }
                        let Some(rel) = line.get(3..) else {
                            partial = true;
                            continue;
                        };
                        if let Some(item) = touched_files
                            .iter()
                            .find(|item| item.relative_path.as_deref() == Some(rel))
                        {
                            let mut item = item.clone();
                            item.git_status = Some(line[..2].trim().to_owned());
                            item.attribution = DeliverableAttribution::UnconfirmedGit;
                            uncommitted_files.push(item);
                        }
                    }
                }
                Err(_) => partial = true,
            }
        }
        if def.include_git_commits {
            check()?;
            match project.git(&root, &relative, true) {
                Ok(bytes) => {
                    commits = read_git_commits_numstat(
                        &bytes,
                        &mut partial,
                        &touched_by_rel,
                        &first_writes,
                    );
                    let needle = search.as_deref().filter(|q| {
                        !root_str.to_lowercase().contains(q)
                            && !branch
                                .as_ref()
                                .is_some_and(|b| b.to_lowercase().contains(q))
                    });
                    commits.retain(|c| {
                        in_days_window(Some(&c.occurred_at), days, now, filter.window)
                            && (catalog.is_some() || commit_matches(c, filter, needle))
                    });
                    if !commits.is_empty() && catalog == Some(catalog::Arrangement::Outcome) {
                        remote = project
                            .git_dir(&root)
                            .ok()
                            .and_then(|dir| projects::git::deliverable_origin(&dir));
                    }
                }
                Err(_) => partial = true,
            }
        }
        if partial {
            git_state = "partial".into();
            issues.push(format!("{repo_name} 的 Git 记录不完整，请缩小范围或重试"));
        }
        touched_files.sort_by(|a, b| b.occurred_at.cmp(&a.occurred_at).then(a.path.cmp(&b.path)));
        git_repos.push(GitRepoDeliverable {
            id: format!("git:{}", stable_hash(&root_str)),
            name: repo_name,
            root_path: root_str,
            branch,
            remote,
            git_state,
            last_activity_at,
            agents: agents.into_iter().collect(),
            session_ids: session_ids.into_iter().collect(),
            commits,
            uncommitted_files,
            touched_files,
            total_added,
            total_removed,
        });
    }
    git_repos.sort_by(|a, b| {
        b.last_activity_at
            .cmp(&a.last_activity_at)
            .then(a.name.cmp(&b.name))
    });

    // 5. Build WorkspaceDeliverable list (non-Git coding workspaces grouped by session batch)
    if let (Some(arrangement), Some(projection)) = (catalog, projection) {
        let mut result = catalog::build(
            arrangement,
            projection,
            &by_path,
            &filtered_events,
            days,
            now,
            &git_repos,
            &mut disk_info,
            check,
        )?;
        catalog::attach_git(&mut result, git_repos);
        result.issues = issues;
        if !result.issues.is_empty() {
            result.coverage = "partial".into();
        }
        return Ok(result);
    }
    let mut workspaces: Vec<WorkspaceDeliverable> = Vec::new();
    for (root, (marker, paths)) in workspace_paths.into_iter().take(MAX_WORKSPACES) {
        let root_str = root.to_string_lossy().into_owned();
        let ws_name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root_str.clone());
        let path_set: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
        let mut by_session: BTreeMap<String, Vec<&AggregatedFile>> = BTreeMap::new();
        for ((p, sid), agg) in &by_path_and_session {
            if path_set.contains(p.as_str()) {
                by_session.entry(sid.clone()).or_default().push(agg);
            }
        }
        let mut batches = Vec::new();
        let mut agents = BTreeSet::new();
        let mut session_ids = BTreeSet::new();
        let mut last_activity_at: Option<String> = None;
        let mut total_added = 0u64;
        let mut total_removed = 0u64;

        for (sid, entries) in by_session {
            let Some(first) = entries.first() else {
                continue;
            };
            let mut batch_occurred: Option<String> = None;
            let mut batch_added = 0u64;
            let mut batch_removed = 0u64;
            let mut batch_files = Vec::new();
            for agg in &entries {
                agents.extend(agg.agents.iter().cloned());
                session_ids.insert(sid.clone());
                if let Some(ts) = &agg.occurred_at {
                    if batch_occurred.as_ref().is_none_or(|prev| ts > prev) {
                        batch_occurred = Some(ts.clone());
                    }
                    if last_activity_at.as_ref().is_none_or(|prev| ts > prev) {
                        last_activity_at = Some(ts.clone());
                    }
                }
                batch_added = batch_added.saturating_add(agg.added.unwrap_or(0));
                batch_removed = batch_removed.saturating_add(agg.removed.unwrap_or(0));
                let rel = Path::new(&agg.path)
                    .strip_prefix(&root)
                    .ok()
                    .map(|r| r.to_string_lossy().into_owned());
                let (disk_state, size_bytes, modified_at) = disk_info(&agg.path);
                batch_files.push(to_file_item(
                    agg,
                    DeliverableScenario::CodeWorkspace,
                    Some(ws_name.clone()),
                    Some(root_str.clone()),
                    rel,
                    None,
                    disk_state,
                    size_bytes,
                    modified_at,
                ));
            }
            batch_files.sort_by(|a, b| a.path.cmp(&b.path));
            total_added = total_added.saturating_add(batch_added);
            total_removed = total_removed.saturating_add(batch_removed);
            batches.push(WorkspaceSessionBatch {
                session_id: sid,
                session_title: first.session_title.clone(),
                agent_id: first.agent_id.clone(),
                agent_label: first.agent_label.clone(),
                occurred_at: batch_occurred,
                file_count: batch_files.len() as u64,
                total_added: batch_added,
                total_removed: batch_removed,
                files: batch_files,
            });
        }
        batches.sort_by(|a, b| b.occurred_at.cmp(&a.occurred_at));
        workspaces.push(WorkspaceDeliverable {
            id: format!("ws:{}", stable_hash(&root_str)),
            name: ws_name,
            root_path: root_str,
            marker,
            last_activity_at,
            agents: agents.into_iter().collect(),
            session_ids: session_ids.into_iter().collect(),
            file_count: paths.len() as u64,
            total_added,
            total_removed,
            batches,
        });
    }
    workspaces.sort_by(|a, b| {
        b.last_activity_at
            .cmp(&a.last_activity_at)
            .then(a.name.cmp(&b.name))
    });

    standalone_files.sort_by(|a, b| b.occurred_at.cmp(&a.occurred_at).then(a.path.cmp(&b.path)));

    let stats = compute_stats(&git_repos, &workspaces, &standalone_files);
    let mut result = DeliverablesSnapshot {
        git_detail: None,
        nodes: None,
        as_of: now.to_rfc3339_opts(SecondsFormat::Millis, true),
        coverage: if issues.is_empty() {
            "complete"
        } else {
            "partial"
        }
        .into(),
        source_reports: vec![],
        write_count: 0,
        issues,
        applied_days: days,
        stats,
        available_agents: vec![],
        git_repos,
        workspaces,
        files: standalone_files,
    };
    let visible: BTreeSet<_> = result
        .files
        .iter()
        .chain(result.git_repos.iter().flat_map(|r| &r.touched_files))
        .chain(
            result
                .workspaces
                .iter()
                .flat_map(|w| &w.batches)
                .flat_map(|b| &b.files),
        )
        .map(|f| f.path.as_str())
        .collect();
    result.write_count = filtered_events
        .into_iter()
        .filter(|e| visible.contains(e.path.as_str()))
        .map(|e| (&e.agent_id, &e.session_id, &e.call_id))
        .collect::<BTreeSet<_>>()
        .len() as u64;
    Ok(result)
}

fn update_agg<K: Ord>(
    map: &mut BTreeMap<K, AggregatedFile>,
    key: K,
    category: DeliverableFileCategory,
    ev: &RawWriteEvent,
) {
    map.entry(key)
        .and_modify(|existing| {
            if !ev.is_write() && existing.write_count > 0 {
                existing.sessions.insert(ev.session_id.clone());
                return;
            }
            if ev.is_write() && existing.write_count == 0 {
                existing.occurred_at = None;
            }
            existing.write_count += u64::from(ev.is_write());
            existing.agents.insert(ev.agent_label.clone());
            existing.sessions.insert(ev.session_id.clone());
            if let Some(a) = ev.added {
                existing.added = Some(existing.added.unwrap_or(0).saturating_add(a));
            }
            if let Some(r) = ev.removed {
                existing.removed = Some(existing.removed.unwrap_or(0).saturating_add(r));
            }
            if let Some(ts) = &ev.occurred_at
                && existing.occurred_at.as_ref().is_none_or(|prev| ts > prev)
            {
                existing.occurred_at = Some(ts.clone());
                existing.operation = ev.operation.clone();
                existing.source_id = ev.source_id.clone();
                existing.agent_id = ev.agent_id.clone();
                existing.agent_label = ev.agent_label.clone();
                existing.session_id = ev.session_id.clone();
                existing.session_title = ev.session_title.clone();
                existing.tool = ev.tool.clone();
            }
        })
        .or_insert_with(|| {
            let mut agents = BTreeSet::new();
            agents.insert(ev.agent_label.clone());
            let mut sessions = BTreeSet::new();
            sessions.insert(ev.session_id.clone());
            AggregatedFile {
                source_id: ev.source_id.clone(),
                path: ev.path.clone(),
                category,
                operation: ev.operation.clone(),
                agent_id: ev.agent_id.clone(),
                agent_label: ev.agent_label.clone(),
                session_id: ev.session_id.clone(),
                session_title: ev.session_title.clone(),
                tool: ev.tool.clone(),
                occurred_at: ev.occurred_at.clone(),
                added: ev.added,
                removed: ev.removed,
                write_count: u64::from(ev.is_write()),
                agents,
                sessions,
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn to_file_item(
    agg: &AggregatedFile,
    scenario: DeliverableScenario,
    repo_name: Option<String>,
    repo_root: Option<String>,
    relative_path: Option<String>,
    git_status: Option<String>,
    disk_state: DeliverableDiskState,
    size_bytes: Option<u64>,
    modified_at: Option<String>,
) -> DeliverableFileItem {
    let p = Path::new(&agg.path);
    let file_name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| agg.path.clone());
    let parent_dir = p
        .parent()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".into());
    let extension = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    DeliverableFileItem {
        classification: None,
        source_id: agg.source_id.clone(),
        id: format!(
            "file:{}",
            stable_hash(&format!("{}:{}", agg.path, agg.session_id))
        ),
        path: agg.path.clone(),
        file_name,
        parent_dir,
        relative_path,
        extension,
        file_category: agg.category,
        scenario,
        repo_name,
        repo_root,
        operation: agg.operation.clone(),
        attribution: match agg.operation.as_str() {
            "shared" => DeliverableAttribution::ReplyLink,
            "exported" => DeliverableAttribution::ExportReceipt,
            _ => DeliverableAttribution::ConfirmedWrite,
        },
        git_status,
        agent_id: Some(agg.agent_id.clone()),
        agent_label: Some(agg.agent_label.clone()),
        session_id: Some(agg.session_id.clone()),
        session_title: Some(agg.session_title.clone()),
        tool: Some(agg.tool.clone()),
        occurred_at: agg.occurred_at.clone(),
        added: agg.added,
        removed: agg.removed,
        write_count: agg.write_count,
        disk_state,
        size_bytes,
        modified_at,
    }
}

fn compute_stats(
    git_repos: &[GitRepoDeliverable],
    workspaces: &[WorkspaceDeliverable],
    files: &[DeliverableFileItem],
) -> DeliverablesStats {
    let mut distinct_paths: BTreeMap<&str, DeliverableDiskState> = BTreeMap::new();
    let mut git_commit_count = 0u64;
    for repo in git_repos {
        git_commit_count = git_commit_count.saturating_add(repo.commits.len() as u64);
        for f in &repo.touched_files {
            distinct_paths.insert(f.path.as_str(), f.disk_state);
        }
        for f in &repo.uncommitted_files {
            distinct_paths
                .entry(f.path.as_str())
                .or_insert(f.disk_state);
        }
    }
    for ws in workspaces {
        for batch in &ws.batches {
            for f in &batch.files {
                distinct_paths.insert(f.path.as_str(), f.disk_state);
            }
        }
    }
    for f in files {
        distinct_paths.insert(f.path.as_str(), f.disk_state);
    }
    let existing_files = distinct_paths
        .values()
        .filter(|s| **s == DeliverableDiskState::Exists)
        .count() as u64;
    let missing_files = distinct_paths
        .values()
        .filter(|s| **s == DeliverableDiskState::Missing)
        .count() as u64;
    let git_repo_count = git_repos.len() as u64;
    let workspace_count = workspaces.len() as u64;
    let file_count = files.len() as u64;
    DeliverablesStats {
        inventory: None,
        total_deliverables: git_repo_count + workspace_count + file_count,
        git_repo_count,
        workspace_count,
        file_count,
        total_files_touched: distinct_paths.len() as u64,
        existing_files,
        missing_files,
        git_commit_count,
    }
}

fn commit_matches(
    commit: &GitCommitDeliverable,
    filter: &QueryFilter,
    query: Option<&str>,
) -> bool {
    filter
        .agent
        .as_ref()
        .is_none_or(|a| commit.attributed_agents.contains(a))
        && filter.category.as_ref().is_none_or(|cat| {
            cat == "project"
                || commit.files.is_empty()
                || commit
                    .files
                    .iter()
                    .any(|f| catalog::category(Path::new(f), filter).as_str() == cat)
        })
        && query.is_none_or(|q| {
            commit.subject.to_lowercase().contains(q)
                || commit.short_hash.to_lowercase().contains(q)
                || commit.files.iter().any(|f| f.to_lowercase().contains(q))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};
    fn permit(root: &Path) -> ProjectDir<'_> {
        ProjectDir {
            root,
            handle: File::open(root).unwrap(),
        }
    }
    use tempfile::tempdir;

    #[test]
    fn scope_rejects_parent_paths_unselected_projects_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let selected = root.join("selected");
        fs::create_dir(&selected).unwrap();
        std::os::unix::fs::symlink(&root, selected.join("outside")).unwrap();
        assert!(!permitted(&selected.join("a.md"), None));
        assert!(!permitted(
            &selected.join("../a.md"),
            Some(&permit(&selected))
        ));
        assert!(!permitted(
            &selected.join("outside/a.md"),
            Some(&permit(&selected))
        ));
        assert!(!permitted(
            &root.join("other/a.md"),
            Some(&permit(&selected))
        ));
        assert!(permitted(&selected.join("a.md"), Some(&permit(&selected))));
    }

    #[test]
    fn each_contributor_is_filterable_before_file_dedup_and_paging() {
        let now = Utc::now();
        let event = |agent: &str, path: String| RawWriteEvent {
            previous_path: None,
            source_id: None,
            call_id: format!("{agent}:{path}"),
            path,
            agent_id: agent.into(),
            agent_label: agent.into(),
            session_id: agent.into(),
            session_title: "title".into(),
            session_project_path: None,
            operation: "write".into(),
            added: None,
            removed: None,
            tool: "write".into(),
            occurred_at: Some(now.to_rfc3339()),
        };
        let mut events: Vec<_> = (0..MAX_FILES_RETURNED)
            .map(|n| event("first", format!("/owned/{n}.md")))
            .collect();
        let shared = "/owned/z.md";
        events.push(event("first", shared.into()));
        events.push(event("second", shared.into()));
        let query = |agent: Option<&str>| {
            let filter = QueryFilter {
                agent: agent.map(String::from),
                ..Default::default()
            };
            build_snapshot(
                &events,
                None,
                None,
                &default_def(),
                &filter,
                now,
                true,
                &|| Ok(()),
            )
            .unwrap()
        };
        let all = query(None);
        assert_eq!(all.stats.total_files_touched, 501);
        assert_eq!(all.files.last().unwrap().write_count, 2);
        assert!(!all.issues.is_empty());
        for agent in ["first", "second"] {
            let found = query(Some(agent));
            let item = found.files.iter().find(|item| item.path == shared).unwrap();
            assert_eq!(item.write_count, 1);
            assert_eq!(item.agent_id.as_deref(), Some(agent));
        }
        let mut second = query(Some("second"));
        assert!(page(&mut second, "only", None).unwrap().is_none());
        assert_eq!(second.files.len(), 1);
    }

    #[test]
    fn pages_keep_all_source_reports_and_reject_other_scopes() {
        let mut snapshot = build_snapshot(
            &[],
            None,
            None,
            &default_def(),
            &QueryFilter::default(),
            Utc::now(),
            false,
            &|| Ok(()),
        )
        .unwrap();
        for i in 0..=MAX_FILES_RETURNED {
            snapshot.source_reports.push(SourceWriteReport {
                source_id: "owned".into(),
                session_id: "test".into(),
                title: "owned".into(),
                agent_label: "test".into(),
                path: format!("{i}.md"),
                occurred_at: None,
                disk_state: DeliverableDiskState::Unknown,
            });
        }
        let key = CacheKey {
            digest: "owned".into(),
            epoch: 1,
            revision: "1".into(),
            signature: "same-source".into(),
            directory: None,
            filter: QueryFilter::default(),
        };
        let token = page_token(&key, &snapshot).unwrap();
        let mut first = snapshot.clone();
        let cursor = page(&mut first, &token, None).unwrap().unwrap();
        assert_eq!(first.source_reports.len(), MAX_FILES_RETURNED);
        assert!(page(&mut snapshot, "changed", Some(&cursor)).is_err());
        let mut rebuilt = snapshot.clone();
        rebuilt.as_of = "later".into();
        assert_eq!(page_token(&key, &rebuilt).unwrap(), token);
        rebuilt.source_reports.remove(1);
        let changed = page_token(&key, &rebuilt).unwrap();
        assert_eq!(
            page(&mut rebuilt, &changed, Some(&cursor))
                .unwrap_err()
                .code,
            "stale_snapshot"
        );
        assert_eq!(page(&mut snapshot, &token, Some(&cursor)).unwrap(), None);
        assert_eq!(snapshot.source_reports[0].path, "500.md");
        assert_eq!(snapshot.source_reports.len(), 1);
    }

    fn default_def() -> DeliverablesDef {
        DeliverablesDef {
            default_days: 30,
            include_git_commits: true,
            include_uncommitted_git: true,
            separate_non_code_files: true,
        }
    }

    #[test]
    fn classifies_file_categories_accurately() {
        assert_eq!(
            classify_file_category(Path::new("/a/report.md")),
            DeliverableFileCategory::Document
        );
        assert_eq!(
            classify_file_category(Path::new("/a/metrics.csv")),
            DeliverableFileCategory::Data
        );
        assert_eq!(
            classify_file_category(Path::new("/a/diagram.svg")),
            DeliverableFileCategory::Media
        );
        assert_eq!(
            classify_file_category(Path::new("/a/main.rs")),
            DeliverableFileCategory::Code
        );
        assert_eq!(
            classify_file_category(Path::new("/a/package.json")),
            DeliverableFileCategory::Config
        );
        assert_eq!(
            classify_file_category(Path::new("/a/release.laplug")),
            DeliverableFileCategory::Archive
        );
    }

    #[test]
    fn protects_generic_user_directories_from_workspace_grouping() {
        let home = Path::new("/Users/tester");
        assert!(is_generic_user_dir(home, Some(home)));
        assert!(is_generic_user_dir(&home.join("Desktop"), Some(home)));
        assert!(is_generic_user_dir(&home.join("Downloads"), Some(home)));
        assert!(is_generic_user_dir(Path::new("/tmp"), Some(home)));
        assert!(!is_generic_user_dir(
            &home.join("Desktop/my-app"),
            Some(home)
        ));
    }

    #[test]
    fn classifies_git_workspace_and_standalone_files_with_dual_surface() {
        let tmp = tempdir().unwrap();
        let home = tmp.path();
        let desktop = home.join("Desktop");
        let git_repo = home.join("projects/alpha-repo");
        let non_git_ws = home.join("projects/beta-app");
        let folder_batch = home.join("projects/gamma-scripts");

        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(git_repo.join(".git")).unwrap();
        fs::create_dir_all(git_repo.join("src")).unwrap();
        fs::create_dir_all(git_repo.join("docs")).unwrap();
        fs::create_dir_all(non_git_ws.join("src/components")).unwrap();
        fs::create_dir_all(&folder_batch).unwrap();

        let desktop_doc = desktop.join("weekly-report.md");
        let git_code = git_repo.join("src/lib.rs");
        let git_doc = git_repo.join("docs/design.md");
        let ws_pkg = non_git_ws.join("package.json");
        let ws_code = non_git_ws.join("src/components/App.tsx");
        let batch_a = folder_batch.join("a.py");
        let batch_b = folder_batch.join("b.py");

        fs::write(&desktop_doc, "# Report\n").unwrap();
        fs::write(&git_code, "pub fn ok() {}\n").unwrap();
        fs::write(&git_doc, "# Design\n").unwrap();
        fs::write(&ws_pkg, "{}\n").unwrap();
        fs::write(&ws_code, "export const App = () => null;\n").unwrap();
        fs::write(&batch_a, "print(1)\n").unwrap();
        fs::write(&batch_b, "print(2)\n").unwrap();

        let now = Utc::now();
        let ts = now.to_rfc3339();
        let events = vec![
            RawWriteEvent {
                previous_path: None,
                source_id: None,
                call_id: line!().to_string(),
                path: desktop_doc.to_string_lossy().into(),
                operation: "write".into(),
                added: Some(12),
                removed: None,
                agent_id: "claude".into(),
                agent_label: "Claude Code".into(),
                session_id: "s-1".into(),
                session_title: "Write weekly report".into(),
                session_project_path: Some(desktop.to_string_lossy().into()),
                tool: "Write".into(),
                occurred_at: Some(ts.clone()),
            },
            RawWriteEvent {
                previous_path: None,
                source_id: None,
                call_id: line!().to_string(),
                path: git_code.to_string_lossy().into(),
                operation: "edit".into(),
                added: Some(30),
                removed: Some(5),
                agent_id: "claude".into(),
                agent_label: "Claude Code".into(),
                session_id: "s-2".into(),
                session_title: "Implement alpha".into(),
                session_project_path: Some(git_repo.to_string_lossy().into()),
                tool: "Edit".into(),
                occurred_at: Some(ts.clone()),
            },
            RawWriteEvent {
                previous_path: None,
                source_id: None,
                call_id: line!().to_string(),
                path: git_doc.to_string_lossy().into(),
                operation: "write".into(),
                added: Some(40),
                removed: None,
                agent_id: "opencode".into(),
                agent_label: "OpenCode".into(),
                session_id: "s-3".into(),
                session_title: "Write design doc".into(),
                session_project_path: Some(git_repo.to_string_lossy().into()),
                tool: "write".into(),
                occurred_at: Some(ts.clone()),
            },
            RawWriteEvent {
                previous_path: None,
                source_id: None,
                call_id: line!().to_string(),
                path: ws_code.to_string_lossy().into(),
                operation: "write".into(),
                added: Some(25),
                removed: None,
                agent_id: "hermes".into(),
                agent_label: "Hermes Agent".into(),
                session_id: "s-4".into(),
                session_title: "Build beta UI".into(),
                session_project_path: Some(non_git_ws.to_string_lossy().into()),
                tool: "write_file".into(),
                occurred_at: Some(ts.clone()),
            },
            RawWriteEvent {
                previous_path: None,
                source_id: None,
                call_id: line!().to_string(),
                path: batch_a.to_string_lossy().into(),
                operation: "write".into(),
                added: Some(10),
                removed: None,
                agent_id: "claude".into(),
                agent_label: "Claude Code".into(),
                session_id: "s-5".into(),
                session_title: "Create scripts".into(),
                session_project_path: Some(folder_batch.to_string_lossy().into()),
                tool: "Write".into(),
                occurred_at: Some(ts.clone()),
            },
            RawWriteEvent {
                previous_path: None,
                source_id: None,
                call_id: line!().to_string(),
                path: batch_b.to_string_lossy().into(),
                operation: "write".into(),
                added: Some(8),
                removed: None,
                agent_id: "claude".into(),
                agent_label: "Claude Code".into(),
                session_id: "s-5".into(),
                session_title: "Create scripts".into(),
                session_project_path: Some(folder_batch.to_string_lossy().into()),
                tool: "Write".into(),
                occurred_at: Some(ts.clone()),
            },
        ];

        let def = default_def();
        let snap = build_snapshot(
            &events,
            Some(&permit(home)),
            Some(home),
            &def,
            &QueryFilter::default(),
            now,
            false,
            &|| Ok(()),
        )
        .unwrap();

        assert_eq!(snap.git_repos.len(), 1);
        assert_eq!(snap.git_repos[0].name, "alpha-repo");
        assert_eq!(snap.git_repos[0].touched_files.len(), 2);

        // Two non-git workspaces: beta-app (marker: package.json) and gamma-scripts (marker: folder-batch)
        assert_eq!(snap.workspaces.len(), 2);
        assert!(
            snap.workspaces
                .iter()
                .any(|w| w.name == "beta-app" && w.marker == "package.json")
        );
        assert!(
            snap.workspaces
                .iter()
                .any(|w| w.name == "gamma-scripts" && w.marker == "folder-batch")
        );
        let single_script = build_snapshot(
            &events,
            Some(&permit(home)),
            Some(home),
            &def,
            &QueryFilter {
                scenario: Some("code-workspace".into()),
                query: Some("a.py".into()),
                ..Default::default()
            },
            now,
            false,
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(single_script.workspaces.len(), 1);
        assert_eq!(single_script.workspaces[0].marker, "folder-batch");
        assert_eq!(single_script.workspaces[0].file_count, 1);
        assert_eq!(single_script.write_count, 1);

        // Standalone files include Desktop report AND dual-surfaced docs/design.md inside git repo!
        assert_eq!(snap.files.len(), 2);
        assert!(snap.files.iter().any(|f| f.file_name == "weekly-report.md"));
        assert!(
            snap.files
                .iter()
                .any(|f| f.file_name == "design.md" && f.repo_name.as_deref() == Some("alpha-repo"))
        );

        // Filtering by agent and category
        let filtered = build_snapshot(
            &events,
            Some(&permit(home)),
            Some(home),
            &def,
            &QueryFilter {
                agent: Some("opencode".into()),
                category: Some("document".into()),
                only_existing: true,
                ..Default::default()
            },
            now,
            false,
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(filtered.files.len(), 1);
        assert_eq!(filtered.files[0].file_name, "design.md");
        assert_eq!(filtered.workspaces.len(), 0);
    }

    #[test]
    fn correlates_real_git_commits_and_uncommitted_attribution_honestly() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path().join("real-repo");
        fs::create_dir_all(&repo).unwrap();
        let run_git = |args: &[&str]| {
            let status = Command::new("/usr/bin/git")
                .current_dir(&repo)
                .args(args)
                .env("GIT_AUTHOR_NAME", "Tester")
                .env("GIT_AUTHOR_EMAIL", "tester@example.com")
                .env("GIT_COMMITTER_NAME", "Tester")
                .env("GIT_COMMITTER_EMAIL", "tester@example.com")
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };
        run_git(&["init"]);
        let committed_file = repo.join("src.rs");
        fs::write(&committed_file, "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
        run_git(&["add", "src.rs"]);
        run_git(&["commit", "-m", "feat: initial agent implementation"]);

        let agent_dirty = repo.join("agent_new.rs");
        let human_dirty = repo.join("human_note.txt");
        fs::write(&agent_dirty, "pub const X: i32 = 1;\n").unwrap();
        fs::write(&human_dirty, "manual edit\n").unwrap();
        run_git(&["add", "human_note.txt"]);
        run_git(&["commit", "-m", "manual unrelated change"]);
        fs::write(&human_dirty, "more manual edits\n").unwrap();

        let now = Utc::now();
        let ts = now.to_rfc3339();
        let canonical_repo = projects::canonical(&repo).unwrap();
        let events = vec![
            RawWriteEvent {
                previous_path: None,
                source_id: None,
                call_id: line!().to_string(),
                path: canonical_repo.join("src.rs").to_string_lossy().into(),
                operation: "write".into(),
                added: Some(3),
                removed: None,
                agent_id: "claude".into(),
                agent_label: "Claude Code".into(),
                session_id: "s-git-1".into(),
                session_title: "Build src.rs".into(),
                session_project_path: Some(canonical_repo.to_string_lossy().into()),
                tool: "Write".into(),
                occurred_at: Some(ts.clone()),
            },
            RawWriteEvent {
                previous_path: None,
                source_id: None,
                call_id: line!().to_string(),
                path: canonical_repo.join("agent_new.rs").to_string_lossy().into(),
                operation: "write".into(),
                added: Some(1),
                removed: None,
                agent_id: "claude".into(),
                agent_label: "Claude Code".into(),
                session_id: "s-git-1".into(),
                session_title: "Build src.rs".into(),
                session_project_path: Some(canonical_repo.to_string_lossy().into()),
                tool: "Write".into(),
                occurred_at: Some(ts.clone()),
            },
        ];

        let snap = build_snapshot(
            &events,
            Some(&permit(&canonical_repo)),
            Some(tmp.path()),
            &default_def(),
            &QueryFilter::default(),
            now,
            false,
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(snap.git_repos.len(), 1);
        let r = &snap.git_repos[0];
        assert_eq!(r.git_state, "ready");
        assert_eq!(r.commits.len(), 1);
        assert_eq!(r.commits[0].subject, "feat: initial agent implementation");
        assert_eq!(
            r.commits[0].attribution,
            DeliverableAttribution::UnconfirmedGit
        );
        assert!(r.commits[0].attributed_agents.is_empty());

        let agent_uncommitted = r
            .uncommitted_files
            .iter()
            .find(|f| f.relative_path.as_deref() == Some("agent_new.rs"))
            .unwrap();
        assert_eq!(
            agent_uncommitted.attribution,
            DeliverableAttribution::UnconfirmedGit
        );

        assert!(
            !r.uncommitted_files
                .iter()
                .any(|f| f.relative_path.as_deref() == Some("human_note.txt"))
        );
        fs::remove_file(&committed_file).unwrap();
        let existing = |events: &[RawWriteEvent]| {
            build_snapshot(
                events,
                Some(&permit(&canonical_repo)),
                Some(tmp.path()),
                &default_def(),
                &QueryFilter {
                    only_existing: true,
                    ..Default::default()
                },
                now,
                false,
                &|| Ok(()),
            )
            .unwrap()
        };
        let mixed = existing(&events);
        assert_eq!(mixed.git_repos[0].touched_files.len(), 1);
        assert!(mixed.git_repos[0].commits.is_empty());
        assert_eq!(mixed.git_repos[0].total_added, 1);
        assert_eq!(mixed.write_count, 1);
        let missing = existing(&events[..1]);
        assert!(missing.git_repos.is_empty());
        assert_eq!(missing.stats.total_files_touched, 0);
        assert_eq!(missing.write_count, 0);
    }
}
