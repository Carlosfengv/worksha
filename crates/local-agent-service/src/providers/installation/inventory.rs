//! Inspect all known installations without executing arbitrary PATH entries.
//! Each task resolves the selected identity again before using its executable.
mod artifact;
pub(crate) mod maintenance;
mod managed;
pub(crate) mod releases;
#[cfg(test)]
mod tests;
use super::{Locations, bundle_version, executable, parse};
use crate::agent_adapters::{ADAPTERS, Adapter, History};
use local_agent_core::providers::files;
use semver::Version;
use serde::Serialize;
use serde_json::Value;
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Installation {
    pub id: String,
    pub path: PathBuf,
    target: PathBuf,
    aliases: Vec<PathBuf>,
    kind: &'static str,
    parent: Option<PathBuf>,
    channel: &'static str,
    version: Option<String>,
    evidence: &'static str,
    on_path: bool,
    executable: bool,
    matched_processes: Option<usize>,
    pub selectable: bool,
    update: Option<releases::Comparison>,
    baseline: Option<&'static str>,
    below_baseline: Option<bool>,
    bridges: Vec<Bridge>,
    #[serde(skip)]
    identity: (u64, u64),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bridge {
    name: &'static str,
    version: String,
    requirement: String,
    matches: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Group {
    agent_id: &'static str,
    name: &'static str,
    history: Option<History>,
    pub installations: Vec<Installation>,
    preferred_id: Option<String>,
    can_choose: bool,
    task_cli: bool,
    releases: Vec<releases::Release>,
    rollback: Option<String>,
    operations: Vec<managed::Event>,
    active_operation: Option<String>,
}

pub(super) fn metadata_bytes(path: &Path) -> Option<Vec<u8>> {
    const LIMIT: u64 = 1024 * 1024;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LIMIT).then_some(bytes)
}

fn package(path: &Path, expected: Option<&str>) -> Option<Version> {
    let value: Value = serde_json::from_slice(&metadata_bytes(path)?).ok()?;
    if expected.is_some_and(|name| value["name"] != name) {
        return None;
    }
    parse(value["version"].as_str()?)
}

fn bridges(version: Option<&Version>) -> Vec<Bridge> {
    [
        (
            "只读桥接",
            include_str!("../../../../../sdk/plugins/examples/dsh-desktop/bridge/package.json"),
        ),
        (
            "模型桥接",
            include_str!(
                "../../../../../sdk/plugins/examples/dsh-desktop/connection-bridge/package.json"
            ),
        ),
    ]
    .into_iter()
    .filter_map(|(name, manifest)| {
        let v: Value = serde_json::from_str(manifest).ok()?;
        let requirement = v["engines"]["dsh"].as_str()?.to_owned();
        let matches = Version::parse(&requirement)
            .ok()
            .and_then(|exact| version.map(|actual| actual.cmp_precedence(&exact).is_eq()));
        Some(Bridge {
            name,
            version: v["version"].as_str()?.to_owned(),
            requirement,
            matches,
        })
    })
    .collect()
}

pub(crate) fn baseline(agent: &str, version: Option<&str>) -> Option<(&'static str, bool)> {
    let baseline = ADAPTERS.iter().find(|a| a.id == agent)?.baseline?;
    let behind = parse(version?)?
        .cmp_precedence(&Version::parse(baseline).ok()?)
        .is_lt();
    Some((baseline, behind))
}

fn cli_metadata(
    a: &Adapter,
    loc: &Locations,
    path: &Path,
    target: &Path,
    parent: Option<&Path>,
    probe: bool,
) -> (&'static str, Option<Version>, &'static str) {
    if let Some(app) = parent {
        let resources = app.join("Contents/Resources");
        let version = match a.id {
            "opencode" => metadata_bytes(&resources.join("opencode-cli.version"))
                .and_then(|v| parse(std::str::from_utf8(&v).ok()?)),
            "codex" => package(&resources.join("codex-cli/codex-package.json"), None),
            "dsh" => package(&resources.join("runtime/cli/package.json"), None),
            _ => None,
        };
        return ("随应用维护", version, "内嵌 CLI 清单");
    }
    // Standalone Codex ships a version manifest beside bin/. Never launch it to
    // distinguish its version from the desktop application or its bundled CLI.
    if a.id == "codex"
        && target.ends_with("bin/codex")
        && let Some(root) = target.ancestors().nth(2)
        && let Some(bytes) = metadata_bytes(&root.join("codex-package.json"))
        && let Ok(doc) = serde_json::from_slice::<Value>(&bytes)
        && doc["variant"] == "codex"
        && doc["entrypoint"] == "bin/codex"
        && let Some(version) = doc["version"].as_str().and_then(parse)
    {
        return ("Codex 原生安装", Some(version), "codex-package.json");
    }
    let packages: &[&str] = match a.id {
        "claude" => &["@anthropic-ai/claude-code"],
        "opencode" => &["opencode-ai", "@opencode/cli"],
        "codex" => &["@openai/codex"],
        _ => &[],
    };
    for dir in target.ancestors().take(6) {
        for name in packages {
            if dir.ends_with(Path::new("node_modules").join(name)) {
                let version = package(&dir.join("package.json"), Some(name));
                return ("npm", version, "package.json");
            }
        }
    }
    if let Some(home) = loc.home.as_ref() {
        if a.id == "claude" && target.parent() == Some(&home.join(".local/share/claude/versions")) {
            return (
                "Claude 原生安装",
                target.file_name().and_then(|v| parse(v.to_str()?)),
                "安装目录",
            );
        }
        if a.id == "antigravity" && path == home.join(".local/bin/agy") && path == target {
            let version = if probe && std::env::var_os("LOCAL_AGENT_TEST_MEMORY_VAULT").is_none() {
                artifact::google_cli_version(path)
            } else {
                None
            };
            return ("独立安装", version, "Google 签名与 CLI --version");
        }
        // Only probe this fixed standalone OpenCode location, never arbitrary PATH entries.
        if a.id == "opencode"
            && path == home.join(".opencode/bin/opencode")
            && path == target
            && files::checked_path(path).is_ok()
            && !cfg!(test)
            && std::env::var_os("LOCAL_AGENT_TEST_MEMORY_VAULT").is_none()
        {
            return (
                "独立安装",
                probe.then(|| loc.probe_cli(path)).flatten(),
                "CLI --version",
            );
        }
    }
    for root in ["/opt/homebrew/Cellar", "/usr/local/Cellar"] {
        if let Ok(suffix) = target.strip_prefix(root) {
            return (
                "Homebrew",
                suffix.iter().nth(1).and_then(|v| parse(v.to_str()?)),
                "Cellar 目录",
            );
        }
    }
    ("来源未知", None, "仅发现可执行文件")
}

fn selectable_agent(id: &str) -> bool {
    ADAPTERS
        .iter()
        .any(|a| a.id == id && a.feeds.iter().any(|f| f.managed()))
}

fn scan(loc: &Locations, a: &Adapter, probe: bool) -> Vec<Installation> {
    let mut rows: Vec<Installation> = Vec::new();
    let path_hit = a.cli.and_then(|cli| {
        loc.inherited
            .iter()
            .map(|dir| dir.join(cli))
            .find(|path| executable(path))
    });
    let mut paths = vec![];
    for name in a.applications {
        for app in loc.app(name) {
            paths.push((app.clone(), true, None));
            for bin in a.bundled {
                let child = app.join(bin);
                if child.is_file() {
                    paths.push((child, false, Some(app.clone())))
                }
            }
        }
    }
    if let Some(cli) = a.cli {
        paths.extend(
            loc.path
                .iter()
                .map(|bin| bin.join(cli))
                .filter(|path| path.is_file())
                .map(|p| (p, false, None)),
        );
    }
    for (path, desktop, parent) in paths {
        let (Ok(target), Ok(meta)) = (path.canonicalize(), path.metadata()) else {
            continue;
        };
        if path.to_str().is_none() || target.to_str().is_none() {
            continue;
        }
        let identity = (meta.dev(), meta.ino());
        let on_path = path_hit.as_ref() == Some(&path);
        if let Some(row) = rows.iter_mut().find(|r| r.identity == identity) {
            if row.path != path && !row.aliases.contains(&path) {
                row.aliases.push(path)
            }
            row.on_path |= on_path;
            continue;
        }
        let executable = if desktop {
            target.join("Contents/Info.plist").is_file()
        } else {
            executable(&path)
        };
        let (channel, version, evidence) = if desktop {
            ("桌面应用", bundle_version(&target), "Info.plist")
        } else {
            cli_metadata(
                a,
                loc,
                &path,
                &target,
                parent.as_deref(),
                probe && executable,
            )
        };
        let kind = if desktop {
            "desktop"
        } else if parent.is_some() {
            "bundled"
        } else {
            "cli"
        };
        let id = files::hash(
            &serde_json::to_vec(&(
                a.id,
                kind,
                &target,
                &path,
                identity,
                meta.len(),
                meta.mtime(),
                meta.mtime_nsec(),
                meta.ctime(),
                meta.ctime_nsec(),
            ))
            .unwrap_or_default(),
        );
        let bridges = if desktop && a.history == Some(History::Dsh) {
            bridges(version.as_ref())
        } else {
            vec![]
        };
        let version = version.map(|v| v.to_string());
        let baseline = (!desktop)
            .then(|| baseline(a.id, version.as_deref()))
            .flatten();
        let selectable = !desktop
            && a.task_cli
            && executable
            && (version.is_some() || (!probe && channel == "独立安装"));
        rows.push(Installation {
            id,
            path,
            target,
            identity,
            aliases: vec![],
            kind,
            parent,
            channel,
            version,
            evidence,
            on_path,
            executable,
            matched_processes: None,
            selectable,
            update: None,
            baseline: baseline.map(|v| v.0),
            below_baseline: baseline.map(|v| v.1),
            bridges,
        });
    }
    rows
}

#[cfg(test)]
fn preference(root: &Path, agent: &str) -> Result<Option<String>, &'static str> {
    Ok(managed::Book::load(root, agent)?.current)
}

pub(crate) fn list(root: &Path) -> Result<Vec<Group>, &'static str> {
    let loc = Locations::current();
    let processes = crate::providers::runtime::executable_paths();
    ADAPTERS
        .iter()
        .map(|a| {
            let mut book = managed::Book::load(root, a.id)?;
            let active_operation = maintenance::active(root, a.id);
            for event in &mut book.history {
                if event.result == "pending" && active_operation.as_ref() != Some(&event.id) {
                    event.result = "interrupted".into();
                    event.message = "上次操作中断，首选未变更。请重新预览。".into();
                }
            }
            let mut installations = book.rows(&loc, root, a, true);
            let releases = releases::list(root, a);
            for row in &mut installations {
                row.update = releases::compare(row, &releases);
                row.matched_processes = processes.as_ref().map(|paths| {
                    paths
                        .iter()
                        .filter(|p| {
                            if matches!(row.kind, "desktop" | "managedDesktop") {
                                p.starts_with(row.target.join("Contents/MacOS"))
                            } else {
                                **p == row.target || **p == row.path || row.aliases.contains(p)
                            }
                        })
                        .count()
                });
            }
            Ok(Group {
                agent_id: a.id,
                name: a.name,
                history: a.history,
                installations,
                preferred_id: book.current,
                can_choose: selectable_agent(a.id),
                task_cli: a.task_cli,
                releases,
                rollback: book.previous.map(|p| p.label),
                operations: book.history,
                active_operation,
            })
        })
        .collect()
}

const MISSING: &str = "首选版本已移除或发生变化，请在版本管理中重新选择";
fn selected(loc: &Locations, agent: &str, id: &str) -> Result<PathBuf, &'static str> {
    let a = ADAPTERS
        .iter()
        .find(|a| a.id == agent && selectable_agent(agent))
        .ok_or("不支持为该 Agent 选择版本")?;
    // Revalidation must not execute a binary which replaced the selected one.
    scan(loc, a, false)
        .into_iter()
        .find(|item| item.selectable && item.id == id)
        .map(|item| item.path)
        .ok_or(MISSING)
}

pub(crate) fn choose(
    root: &Path,
    agent: &str,
    expected: Option<&str>,
    next: Option<&str>,
) -> Result<(), &'static str> {
    save(root, &Locations::current(), agent, expected, next)
}

fn save(
    root: &Path,
    loc: &Locations,
    agent: &str,
    expected: Option<&str>,
    next: Option<&str>,
) -> Result<(), &'static str> {
    let adapter = ADAPTERS
        .iter()
        .find(|a| a.id == agent && selectable_agent(agent) && (next.is_none() || a.task_cli))
        .ok_or("该 Agent 暂不支持任务版本选择")?;
    managed::choose(root, loc, adapter, expected, next)
}

/// Resolve only a recorded copy, never an arbitrary supplied filesystem path.
pub(crate) fn managed_path(
    root: &Path,
    agent: &str,
    id: Option<&str>,
) -> Result<Option<PathBuf>, &'static str> {
    let book = managed::Book::load(root, agent)?;
    let Some(id) = id.or(book.current.as_deref()) else {
        return Ok(None);
    };
    let copy = book.copies.iter().find(|c| c.id == id).ok_or(MISSING)?;
    artifact::validate(root, agent, copy)?;
    copy.path(root, agent).map(Some)
}

pub(crate) fn resolve(root: &Path, agent: &str) -> Result<Option<PathBuf>, &'static str> {
    resolve_with(root, agent, || super::binary(agent))
}

// Conversation preparation must verify the publisher before even --version.
pub(crate) fn conversation_cli(root: &Path, agent: &str) -> Result<Option<PathBuf>, &'static str> {
    resolve_with(root, agent, || {
        Locations::current()
            .cli_candidates(agent)
            .into_iter()
            .next()
    })
}

fn resolve_with(
    root: &Path,
    agent: &str,
    fallback: impl FnOnce() -> Option<PathBuf>,
) -> Result<Option<PathBuf>, &'static str> {
    let book = managed::Book::load(root, agent)?;
    match book.current {
        Some(id) => match book.copies.iter().find(|c| c.id == id) {
            Some(copy) => copy.path(root, agent).map(Some),
            None => selected(&Locations::current(), agent, &id).map(Some),
        },
        None => Ok(fallback()),
    }
}
