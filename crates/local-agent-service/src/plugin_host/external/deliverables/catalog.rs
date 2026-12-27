//! Opt-in deliverables explorer. All grouping below uses visible records only.
//! Filesystem access remains confined to the collector's authorized probes.
use super::*;
use local_agent_core::plugin::platform::{
    DeliverableChange, DeliverableNode as Node, DeliverableNodeKind as Kind, DeliverableOverview,
};
use std::collections::VecDeque;

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arrangement {
    Outcome,
    Directory,
    File,
}

pub(super) fn category(path: &Path, filter: &QueryFilter) -> DeliverableFileCategory {
    if filter.arrangement.is_none() {
        return classify_file_category(path);
    }
    use DeliverableFileCategory::*;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "odp" | "key" => Presentation,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "aiff" | "mp4" | "mov" | "mkv"
        | "webm" | "m4v" | "avi" => AudioVideo,
        "docm" | "pages" | "dotx" => Document,
        "xlsm" | "xlsb" | "ods" | "numbers" => Data,
        _ => classify_file_category(path),
    }
}

fn specific(dir: &Path, home: Option<&Path>) -> bool {
    dir.is_absolute()
        && dir.parent().is_some_and(|p| p.parent().is_some())
        && !dir
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && !is_generic_user_dir(dir, home)
        && !(dir.starts_with("/Users") && dir.components().count() == 3)
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

type Session<'a> = (Option<&'a str>, &'a str);
fn session(ev: &RawWriteEvent) -> Session<'_> {
    (ev.source_id.as_deref(), &ev.session_id)
}

#[derive(Default)]
struct Evidence<'a> {
    verified: bool,
    roots: BTreeSet<&'a Path>,
    sessions: BTreeSet<Session<'a>>,
    titles: BTreeMap<Session<'a>, &'a str>,
    handoffs: BTreeSet<(Session<'a>, &'a str)>,
}

#[derive(Default)]
struct DirectoryEvidence<'a> {
    files: usize,
    direct: bool,
    code: bool,
    project_dirs: BTreeSet<&'a str>,
}

impl<'a> DirectoryEvidence<'a> {
    fn include(&mut self, dir: &Path, path: &'a Path, code: bool) {
        self.files += 1;
        self.direct |= path.parent() == Some(dir);
        // A session may work on a temporary checkout outside its recorded cwd.
        // Only count actual child directories, never a file named "src".
        if let Some(child) = path
            .strip_prefix(dir)
            .ok()
            .and_then(Path::parent)
            .and_then(|p| p.iter().next())
            .and_then(|s| s.to_str())
            && matches!(
                child,
                "src"
                    | "tests"
                    | "test"
                    | "packages"
                    | "crates"
                    | "scripts"
                    | "docs"
                    | "components"
                    | "lib"
                    | "apps"
                    | "app"
                    | "examples"
                    | "spec"
            )
        {
            self.project_dirs.insert(child);
            self.code |= code;
        }
    }

    fn is_project(&self) -> bool {
        self.code && self.project_dirs.len() >= 2
    }
}

// Resolve the boundary before applying category, text and contributor filters.
// A shared session alone is insufficient. Require a concrete output folder
// or multiple links together in one final response in a generic folder.
struct Index<'a> {
    evidence: BTreeMap<&'a Path, Evidence<'a>>,
    projects: BTreeSet<&'a Path>,
    directories: BTreeMap<(Session<'a>, &'a Path), DirectoryEvidence<'a>>,
}

impl<'a> Index<'a> {
    fn new(
        events: &'a [RawWriteEvent],
        days: u16,
        now: DateTime<Utc>,
        window: Option<local_agent_core::time_window::TimeWindow>,
        home: Option<&Path>,
        containers: &HashMap<String, ContainerHit>,
    ) -> Self {
        let mut evidence = BTreeMap::<&Path, Evidence>::new();
        let mut projects = BTreeSet::new();
        let mut directories = BTreeMap::<_, DirectoryEvidence>::new();
        let mut handoffs = BTreeMap::<_, BTreeSet<&Path>>::new();
        for ev in events {
            if !in_days_window(ev.occurred_at.as_deref(), days, now, window) {
                continue;
            }
            let path = Path::new(&ev.path);
            let entry = evidence.entry(path).or_default();
            entry.verified = matches!(
                containers.get(&ev.path),
                Some(ContainerHit::GitRepo(_) | ContainerHit::CodeWorkspace { .. })
            );
            entry.sessions.insert(session(ev));
            entry.titles.insert(session(ev), &ev.session_title);
            if ev.operation == "shared"
                && !ev.call_id.is_empty()
                && let Some(parent) = path.parent()
                && is_generic_user_dir(parent, home)
            {
                handoffs
                    .entry((parent, session(ev), ev.call_id.as_str()))
                    .or_default()
                    .insert(path);
            }
            if let Some(root) = ev.session_project_path.as_deref().map(Path::new)
                && specific(root, home)
                && path != root
                && path.starts_with(root)
            {
                entry.roots.insert(root);
                if matches!(
                    classify_file_category(path),
                    DeliverableFileCategory::Code | DeliverableFileCategory::Config
                ) && !entry.verified
                {
                    projects.insert(root);
                }
            }
        }
        for ((_, sid, reply), paths) in handoffs {
            if paths.len() > 1 {
                for path in paths {
                    evidence
                        .entry(path)
                        .or_default()
                        .handoffs
                        .insert((sid, reply));
                }
            }
        }
        for (path, item) in &evidence {
            if item.roots.len() > 1 || item.verified {
                continue;
            }
            let code = matches!(
                classify_file_category(path),
                DeliverableFileCategory::Code | DeliverableFileCategory::Config
            );
            for ancestor in path.ancestors().skip(1).take(MAX_ANCESTOR_DEPTH) {
                if !specific(ancestor, home)
                    || item
                        .roots
                        .first()
                        .is_some_and(|root| !ancestor.starts_with(root))
                {
                    break;
                }
                for sid in &item.sessions {
                    directories
                        .entry((*sid, ancestor))
                        .or_default()
                        .include(ancestor, path, code);
                }
            }
        }
        Self {
            evidence,
            projects,
            directories,
        }
    }

    fn boundary(
        &self,
        path: &Path,
        container: Option<&ContainerHit>,
        home: Option<&Path>,
        mode: Arrangement,
    ) -> Option<(PathBuf, Kind, String, String)> {
        let group = |p: &Path, kind| (p.to_owned(), kind, name(p), String::new());
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return None;
        }
        match container {
            Some(ContainerHit::GitRepo(p)) => return Some(group(p, Kind::Repository)),
            Some(ContainerHit::CodeWorkspace { root, .. }) => {
                return Some(group(root, Kind::Workspace));
            }
            _ => {}
        }
        let item = self.evidence.get(path)?;
        let parent = path.parent()?;
        let hint = item
            .roots
            .first()
            .copied()
            .filter(|_| item.roots.len() == 1);
        if let Some(root) = hint.filter(|p| self.projects.contains(p)) {
            return Some(group(root, Kind::Project));
        }
        // Scope inference to the same source and session. Do not join separate
        // checkouts by session title or absorb a verified nested repository.
        if item.roots.is_empty() {
            let mut inferred = None;
            for sid in &item.sessions {
                let root = parent
                    .ancestors()
                    .take(MAX_ANCESTOR_DEPTH)
                    .take_while(|dir| specific(dir, home))
                    .filter(|dir| {
                        self.directories
                            .get(&(*sid, *dir))
                            .is_some_and(DirectoryEvidence::is_project)
                    })
                    .last();
                if let Some(root) = root {
                    if inferred.is_some_and(|other| other != root) {
                        return None;
                    }
                    inferred = Some(root);
                }
            }
            if let Some(root) = inferred {
                return Some(group(root, Kind::Project));
            }
        }
        if mode == Arrangement::Directory {
            return hint
                .or_else(|| specific(parent, home).then_some(parent))
                .map(|p| group(p, Kind::Folder));
        }
        if item.roots.len() > 1 {
            return None;
        }
        if item.handoffs.len() == 1
            && let Some((sid, reply)) = item.handoffs.first()
        {
            let title = item.titles[sid].trim();
            let title = if title.is_empty() || title == "未命名会话" {
                "同次交付".into()
            } else {
                title.to_owned()
            };
            return Some((
                parent.to_owned(),
                Kind::Task,
                title,
                format!("{sid:?}|{reply}"),
            ));
        }
        // A later single-file edit should not break up the original office
        // delivery. Two independent task groups are ambiguous, so don't guess.
        let mut groups = item.sessions.iter().filter_map(|sid| {
            parent
                .ancestors()
                .take(MAX_ANCESTOR_DEPTH)
                .take_while(|p| specific(p, home) && hint.is_none_or(|root| p.starts_with(root)))
                .filter(|p| {
                    self.directories
                        .get(&(*sid, *p))
                        .is_some_and(|dir| dir.files >= 2 && dir.direct)
                })
                .last()
                .map(|p| (*sid, p))
        });
        if let Some((sid, p)) = groups.next() {
            if groups.next().is_some() {
                return None;
            }
            let title = item.titles[&sid].trim();
            let title = if title.is_empty() || title == "未命名会话" {
                name(p)
            } else {
                title.to_owned()
            };
            return Some((p.to_owned(), Kind::Task, title, format!("{sid:?}")));
        }
        None
    }
}

fn node(path: &Path, kind: Kind, parent: Option<String>, title: String, salt: &str) -> Node {
    let id = stable_hash(&format!("{kind:?}|{parent:?}|{path:?}|{salt}"));
    Node {
        id,
        parent_id: parent,
        kind,
        name: title,
        path: path.to_string_lossy().into_owned(),
        file_count: 0,
        write_count: 0,
        occurred_at: None,
        file: None,
        git: None,
        changes: vec![],
        children_cursor: None,
        commit_hash: None,
        overview: None,
    }
}

type Boundary = (PathBuf, Kind, String, String);

// Compute distinguishing suffixes before pagination, including projects
// with the same basename in different clients' checkouts.
fn disambiguate(rows: &mut [Node], home: Option<&Path>) {
    let mut titles = HashMap::new();
    for n in rows
        .iter()
        .filter(|n| n.parent_id.is_none() && n.kind != Kind::File)
    {
        *titles.entry(n.name.clone()).or_insert(0usize) += 1;
    }
    let mut counts = HashMap::new();
    let mut renamed = vec![];
    for (index, n) in rows.iter().enumerate() {
        if n.parent_id.is_some() || n.kind == Kind::File || titles[&n.name] < 2 {
            continue;
        }
        let path = Path::new(&n.path);
        let mut suffixes = vec![];
        for dir in path.ancestors().skip(1).take_while(|p| specific(p, home)) {
            let Some(parent) = dir.parent() else { break };
            let Ok(suffix) = path.strip_prefix(parent) else {
                break;
            };
            let key = suffix.to_string_lossy().into_owned();
            *counts.entry(key.clone()).or_insert(0usize) += 1;
            suffixes.push(key);
        }
        renamed.push((index, suffixes));
    }
    for (i, parts) in renamed {
        rows[i].name = parts
            .iter()
            .find(|p| counts[*p] == 1)
            .or_else(|| parts.last())
            .cloned()
            .unwrap_or_else(|| name(Path::new(&rows[i].path)));
    }
}

pub(super) struct Projection {
    items: BTreeMap<String, (Option<Boundary>, DeliverableClassification)>,
    inventory: DeliverableInventory,
    home: Option<PathBuf>,
}

impl Projection {
    pub(super) fn contains(&self, key: &str) -> bool {
        self.items
            .get(key)
            .is_some_and(|(root, _)| root.as_ref().is_some_and(|g| g.1 == Kind::Repository))
    }
}

// Use the parent of both validation copies, never the entire temporary
// directory. A session may also contain a separate real project next to it.
fn comparison_signal(path: &Path) -> Option<(&Path, u8)> {
    let tests = path
        .parent()?
        .ancestors()
        .take(MAX_ANCESTOR_DEPTH)
        .find(|p| {
            matches!(
                p.file_name().and_then(|s| s.to_str()),
                Some("tests" | "test" | "spec" | "__tests__")
            )
        })?;
    let copy = tests.parent()?;
    let signal = match copy.file_name()?.to_str()? {
        "repeat" | "recheck" | "replay" | "verify" => 2,
        s if s.starts_with("base-") || matches!(s, "baseline" | "original") => 1,
        _ => return None,
    };
    let root = copy.parent()?;
    let temporary = ["/tmp", "/private/tmp", "/var/tmp", "/private/var/tmp"]
        .iter()
        .any(|p| root.starts_with(p) && root != Path::new(p))
        || root.ancestors().skip(1).any(|p| {
            p.ends_with(".work") || (p.starts_with("/private/var/folders") && p.ends_with("T"))
        });
    temporary.then_some((root, signal))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn project(
    mode: Arrangement,
    filter: &QueryFilter,
    files: &BTreeMap<String, AggregatedFile>,
    filtered: &[&RawWriteEvent],
    events: &[RawWriteEvent],
    identities: &BTreeMap<&str, purpose::Identity<'_>>,
    days: u16,
    now: DateTime<Utc>,
    home: Option<&Path>,
    containers: &HashMap<String, ContainerHit>,
    disk_info: &mut impl FnMut(&str) -> (DeliverableDiskState, Option<u64>, Option<String>),
    check: &dyn Fn() -> Result<()>,
) -> Result<Projection> {
    let index = Index::new(events, days, now, filter.window, home, containers);
    let mut comparisons = BTreeMap::<_, u8>::new();
    for event in events {
        let path = Path::new(&event.path);
        if in_days_window(event.occurred_at.as_deref(), days, now, filter.window)
            && let Some((dir, signal)) = comparison_signal(path)
        {
            *comparisons.entry((dir, session(event))).or_default() |= signal;
        }
    }
    let mut by_path = BTreeMap::<&str, Vec<_>>::new();
    for e in filtered {
        by_path.entry(&e.path).or_default().push(*e);
    }
    let mut items = BTreeMap::new();
    let mut calls = BTreeSet::new();
    let mut paths = BTreeSet::new();
    let mut delivered = BTreeMap::new();
    for (i, (key, agg)) in files.iter().enumerate() {
        if i % 128 == 0 {
            check()?;
        }
        let path = Path::new(key);
        let mut boundary = index.boundary(path, containers.get(key), home, mode);
        let is_project = matches!(
            boundary.as_ref().map(|g| g.1),
            Some(Kind::Project | Kind::Repository | Kind::Workspace)
        );
        if filter.category.as_deref() == Some("project") && !is_project {
            continue;
        }
        let disk = disk_info(key).0;
        if filter.only_existing && disk != DeliverableDiskState::Exists {
            continue;
        }
        let mut records = by_path.remove(key.as_str()).unwrap_or_default();
        records.sort_by(|a, b| b.occurred_at.cmp(&a.occurred_at));
        calls.extend(
            records
                .iter()
                .filter(|e| e.is_write())
                .map(|e| (session(e), e.agent_id.as_str(), e.call_id.as_str())),
        );
        paths.insert(key.as_str());
        paths.extend(records.iter().filter_map(|e| e.previous_path.as_deref()));
        let comparison = !comparisons.is_empty()
            && path
                .ancestors()
                .skip(1)
                .take(MAX_ANCESTOR_DEPTH)
                .any(|dir| {
                    records
                        .iter()
                        .all(|e| comparisons.get(&(dir, session(e))) == Some(&3))
                });
        let info = purpose::classify(
            agg,
            &records,
            &identities[key.as_str()],
            filter,
            disk,
            is_project,
            comparison,
        );
        if info.purpose == DeliverablePurpose::Delivery
            && !matches!(info.choice, Some(DeliverableChoice::Superseded { .. }))
        {
            delivered.insert(info.target_id.clone(), name(path));
        }
        if mode == Arrangement::Outcome && info.choice == Some(DeliverableChoice::Separate) {
            boundary = None;
        }
        items.insert(key.clone(), (boundary, info));
    }
    let mut inventory = DeliverableInventory {
        write_count: calls.len() as u64,
        path_count: paths.len() as u64,
        ..Default::default()
    };
    items.retain(|_, (_, info)| {
        if let Some(DeliverableChoice::Superseded { current_id }) = &info.choice {
            info.purpose = DeliverablePurpose::History;
            info.updated_since_share = false;
            info.reason = delivered.get(current_id).map_or_else(
                || "已手动归入旧版".into(),
                |current| format!("已确认后续版本 · {current}"),
            );
        }
        *inventory.purposes.entry(info.purpose).or_default() += 1;
        purpose::matches(filter, info.purpose)
    });
    Ok(Projection {
        items,
        inventory,
        home: home.map(Path::to_owned),
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build(
    mode: Arrangement,
    mut view: Projection,
    files: &BTreeMap<String, AggregatedFile>,
    filtered: &[&RawWriteEvent],
    days: u16,
    now: DateTime<Utc>,
    repositories: &[GitRepoDeliverable],
    disk_info: &mut impl FnMut(&str) -> (DeliverableDiskState, Option<u64>, Option<String>),
    check: &dyn Fn() -> Result<()>,
) -> Result<DeliverablesSnapshot> {
    let home = view.home.as_deref();
    let repos: HashMap<_, _> = repositories
        .iter()
        .filter(|r| {
            mode == Arrangement::Outcome
                && (!r.commits.is_empty() || !r.uncommitted_files.is_empty())
        })
        .map(|r| (Path::new(&r.root_path), r))
        .collect();
    let mut commit_order = HashMap::new();
    let mut committed = HashMap::<_, Vec<_>>::new();
    let mut dirty = BTreeSet::new();
    for (root, repo) in &repos {
        for (index, commit) in repo.commits.iter().enumerate() {
            commit_order.insert(&commit.hash, index);
            for relative in &commit.files {
                committed
                    .entry(root.join(relative))
                    .or_default()
                    .push(commit);
            }
        }
        dirty.extend(repo.uncommitted_files.iter().map(|f| f.path.as_str()));
    }
    let mut history = BTreeMap::<&str, Vec<_>>::new();
    for ev in filtered.iter().filter(|e| e.is_write()) {
        history.entry(&ev.path).or_default().push(*ev);
    }
    let mut nodes = BTreeMap::<String, Node>::new();
    let mut calls = HashMap::<String, BTreeSet<_>>::new();
    let mut all_calls = BTreeSet::new();
    let mut stats = compute_stats(&[], &[], &[]);
    stats.inventory = Some(view.inventory);
    for (i, (key, agg)) in files.iter().enumerate() {
        if i % 128 == 0 {
            check()?;
        }
        let path = Path::new(key);
        let Some((boundary, classification)) = view.items.remove(key) else {
            continue;
        };
        let kind = boundary.as_ref().map(|g| g.1);
        let (disk, size, modified) = disk_info(key);
        stats.total_files_touched += 1;
        stats.existing_files += u64::from(disk == DeliverableDiskState::Exists);
        stats.missing_files += u64::from(disk == DeliverableDiskState::Missing);
        let mut changes = history.remove(key.as_str()).unwrap_or_default();
        changes.sort_by(|a, b| {
            b.occurred_at
                .cmp(&a.occurred_at)
                .then(a.call_id.cmp(&b.call_id))
        });
        let mut unique = BTreeSet::new();
        changes.retain(|e| unique.insert((session(e), e.agent_id.as_str(), e.call_id.as_str())));
        all_calls.extend(unique.iter().copied());
        let mut destinations = vec![(None, None)];
        let mut add = |part: Node| {
            let bucket = nodes.entry(part.id.clone()).or_insert(part);
            bucket.file_count += 1;
            let overview = bucket
                .overview
                .get_or_insert_with(DeliverableOverview::default);
            *overview.category_counts.entry(agg.category).or_default() += 1;
            *overview
                .purposes
                .get_or_insert_with(BTreeMap::new)
                .entry(classification.purpose)
                .or_default() += 1;
            if classification.purpose == DeliverablePurpose::Delivery
                && overview.primary_file.is_none()
            {
                overview.primary_file = Some(name(path));
            }
            if bucket.kind != Kind::Commit
                && (bucket.file_count == 1 || bucket.occurred_at < agg.occurred_at)
            {
                bucket.occurred_at.clone_from(&agg.occurred_at);
                overview.latest_path = path
                    .strip_prefix(&bucket.path)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .into_owned();
                overview.operation.clone_from(&agg.operation);
                if bucket.parent_id.is_none() {
                    overview.session_title = Some(agg.session_title.clone());
                }
            }
            let set = calls.entry(bucket.id.clone()).or_default();
            set.extend(unique.iter().copied());
            bucket.write_count = set.len() as u64;
            bucket.id.clone()
        };
        let root = boundary.as_ref().map(|g| g.0.as_path());
        if mode != Arrangement::File
            && let Some((p, kind, title, salt)) = &boundary
        {
            let repo_id = Some(add(node(p, *kind, None, title.clone(), salt)));
            if repos.contains_key(p.as_path()) {
                destinations.clear();
                let matching = committed.get(path);
                for commit in matching.into_iter().flatten() {
                    let mut group = node(
                        p,
                        Kind::Commit,
                        repo_id.clone(),
                        commit.subject.clone(),
                        &commit.hash,
                    );
                    group.occurred_at = Some(commit.occurred_at.clone());
                    group.commit_hash = Some(commit.hash.clone());
                    destinations.push((Some(add(group)), Some(commit.hash.clone())));
                }
                let pending = dirty.contains(key.as_str());
                let newer = matching.is_some_and(|commits| {
                    parse_rfc3339_utc(agg.occurred_at.as_deref()).is_some_and(|write| {
                        commits.iter().all(|c| {
                            parse_rfc3339_utc(Some(&c.occurred_at))
                                .is_some_and(|at| at.timestamp() < write.timestamp())
                        })
                    })
                });
                if pending || matching.is_none() || newer {
                    let (kind, title) = if pending {
                        (Kind::WorkingTree, "未提交变更")
                    } else {
                        (Kind::OtherWrites, "未关联到提交的写入")
                    };
                    destinations.push((Some(add(node(p, kind, repo_id, title.into(), ""))), None));
                }
            } else {
                destinations[0].0 = repo_id;
            }
            if let Ok(relative) = path.strip_prefix(p)
                && let Some(tail) = relative.parent()
            {
                for (parent, _) in &mut destinations {
                    let mut here = p.clone();
                    for (depth, segment) in tail.components().enumerate() {
                        if depth == MAX_ANCESTOR_DEPTH {
                            let rest = tail
                                .components()
                                .skip(depth)
                                .collect::<PathBuf>()
                                .to_string_lossy()
                                .into_owned();
                            *parent = Some(add(node(
                                &p.join(tail),
                                Kind::Folder,
                                parent.take(),
                                rest,
                                "",
                            )));
                            break;
                        }
                        here.push(segment);
                        *parent = Some(add(node(
                            &here,
                            Kind::Folder,
                            parent.take(),
                            name(&here),
                            "",
                        )));
                    }
                }
            }
        }
        let scenario = match kind {
            Some(Kind::Repository) => DeliverableScenario::GitRepo,
            Some(Kind::Project | Kind::Workspace) => DeliverableScenario::CodeWorkspace,
            _ => DeliverableScenario::File,
        };
        let mut file = to_file_item(
            agg,
            scenario,
            root.map(name),
            root.map(|r| r.to_string_lossy().into_owned()),
            root.and_then(|p| path.strip_prefix(p).ok())
                .map(|p| p.to_string_lossy().into_owned()),
            None,
            disk,
            size,
            modified,
        );
        file.write_count = changes.len() as u64;
        file.classification = Some(classification);
        let changes: Vec<_> = changes
            .into_iter()
            .take(30)
            .map(|e| DeliverableChange {
                source_id: e.source_id.clone(),
                session_id: e.session_id.clone(),
                session_title: e.session_title.clone(),
                agent_label: e.agent_label.clone(),
                operation: e.operation.clone(),
                occurred_at: e.occurred_at.clone(),
            })
            .collect();
        for (parent, hash) in destinations {
            let mut leaf = node(path, Kind::File, parent, file.file_name.clone(), "");
            leaf.commit_hash = hash;
            leaf.file_count = 1;
            leaf.write_count = file.write_count;
            leaf.occurred_at.clone_from(&agg.occurred_at);
            file.id.clone_from(&leaf.id);
            leaf.file = Some(file.clone());
            leaf.changes = changes.clone();
            nodes.insert(leaf.id.clone(), leaf);
        }
    }
    let mut rows: Vec<_> = nodes.into_values().collect();
    disambiguate(&mut rows, home);
    for row in rows.iter_mut().filter(|r| r.parent_id.is_none()) {
        stats.total_deliverables += 1;
        if let Some(repo) = repos.get(Path::new(&row.path))
            && let Some(latest) = repo.commits.iter().map(|c| &c.occurred_at).max()
            && row.occurred_at.as_ref() < Some(latest)
        {
            row.occurred_at = Some(latest.clone());
        }
        match row.kind {
            Kind::Repository => stats.git_repo_count += 1,
            Kind::Workspace | Kind::Project => stats.workspace_count += 1,
            Kind::File => stats.file_count += 1,
            _ => {}
        }
    }
    rows.sort_by(|a, b| {
        a.parent_id
            .cmp(&b.parent_id)
            .then_with(|| {
                if a.kind == Kind::Commit && b.kind == Kind::Commit {
                    let order = |n: &Node| n.commit_hash.as_ref().and_then(|h| commit_order.get(h));
                    b.occurred_at
                        .cmp(&a.occurred_at)
                        .then_with(|| order(a).cmp(&order(b)))
                } else if a.parent_id.is_none() {
                    b.occurred_at.cmp(&a.occurred_at)
                } else {
                    let order = |kind| match kind {
                        Kind::Commit => 0,
                        Kind::WorkingTree => 1,
                        Kind::File => 3,
                        _ => 2,
                    };
                    order(a.kind).cmp(&order(b.kind))
                }
            })
            .then(a.name.cmp(&b.name))
            .then(a.id.cmp(&b.id))
    });
    Ok(DeliverablesSnapshot {
        git_detail: None,
        nodes: Some(rows),
        stats,
        as_of: now.to_rfc3339_opts(SecondsFormat::Millis, true),
        applied_days: days,
        coverage: "complete".into(),
        write_count: all_calls.len() as u64,
        issues: vec![],
        source_reports: vec![],
        git_repos: vec![],
        workspaces: vec![],
        files: vec![],
        available_agents: vec![],
    })
}

pub(super) fn attach_git(snapshot: &mut DeliverablesSnapshot, repos: Vec<GitRepoDeliverable>) {
    let mut statuses = HashMap::new();
    let mut by_root = HashMap::new();
    for mut repo in repos {
        for file in repo.uncommitted_files.drain(..) {
            statuses.insert(file.path, file.git_status);
        }
        repo.touched_files.clear();
        snapshot.stats.git_commit_count += repo.commits.len() as u64;
        by_root.insert(repo.root_path.clone(), repo);
    }
    for n in snapshot.nodes.iter_mut().flatten() {
        if n.kind == Kind::Repository {
            n.git = by_root.remove(&n.path);
        }
        if n.commit_hash.is_none()
            && let Some(f) = &mut n.file
        {
            f.git_status = statuses.remove(&f.path).flatten();
        }
    }
}

fn cursor(token: &str, parent: &str, start: usize) -> String {
    format!(
        "{}.{parent}.{start}",
        stable_hash(&format!("{token}.{parent}.{start}"))
    )
}

// Root pages contain results, not a slice of a project's files. Preload small
// trees breadth-first; remaining children get an independent scoped cursor.
pub(super) fn page(
    snapshot: &mut DeliverablesSnapshot,
    token: &str,
    raw: Option<&str>,
) -> Result<Option<String>> {
    let (parent, start) = if let Some(raw) = raw {
        let mut parts = raw.split('.');
        let _ = parts.next();
        let p = parts.next().ok_or(fail("invalid_input"))?;
        let offset = parts
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or(fail("invalid_input"))?;
        if raw != cursor(token, p, offset) {
            return Err(fail("stale_snapshot"));
        }
        (p, offset)
    } else {
        ("", 0)
    };
    let mut children = HashMap::<String, Vec<Node>>::new();
    for n in snapshot.nodes.take().unwrap_or_default() {
        children
            .entry(n.parent_id.clone().unwrap_or_default())
            .or_default()
            .push(n);
    }
    let direct = children.remove(parent).unwrap_or_default();
    let reports = std::mem::take(&mut snapshot.source_reports);
    let total = if parent.is_empty() {
        direct.len().max(reports.len())
    } else {
        direct.len()
    };
    if raw.is_some() && start >= total {
        return Err(fail("invalid_input"));
    }
    let limit = if parent.is_empty() {
        100
    } else {
        MAX_FILES_RETURNED
    };
    let mut rows: Vec<_> = direct.into_iter().skip(start).take(limit).collect();
    if parent.is_empty() {
        snapshot.source_reports = reports.into_iter().skip(start).take(limit).collect();
    }
    let mut pending: VecDeque<_> = (0..rows.len()).collect();
    while let Some(index) = pending.pop_front() {
        let id = &rows[index].id;
        let Some(batch) = children.remove(id) else {
            continue;
        };
        let count = batch.len().min(MAX_FILES_RETURNED - rows.len());
        if count < batch.len() {
            rows[index].children_cursor = Some(cursor(token, id, count));
        }
        pending.extend(rows.len()..rows.len() + count);
        rows.extend(batch.into_iter().take(count));
    }
    snapshot.nodes = Some(rows);
    Ok((total > start + limit).then(|| cursor(token, parent, start + limit)))
}
