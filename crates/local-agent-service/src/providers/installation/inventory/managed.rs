//! The preference, rollback pointer and last operation share a single atomic file.
//! Never replace or unlink a previously published runtime.
use super::{Adapter, Installation, Locations, MISSING, baseline, files, releases, scan};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) type Result<T> = std::result::Result<T, &'static str>;
const WRITE: &str = "无法保存受管版本记录，请检查目录权限和剩余空间";
const INVALID: &str = "版本偏好记录损坏，请检查本机数据目录";

#[derive(Clone, Serialize, Deserialize, Default)]
pub(super) struct Book {
    pub current: Option<String>,
    pub previous: Option<Previous>,
    pub copies: Vec<Installed>,
    pub history: Vec<Event>,
    #[serde(skip)]
    pub revision: Option<files::Stamp>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Previous {
    pub id: Option<String>,
    pub label: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Installed {
    pub version: String,
    pub id: String,
    pub sha256: String,
    pub integrity: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Event {
    pub id: String,
    pub at: String,
    pub action: String,
    pub from: String,
    pub to: String,
    pub result: String,
    pub message: String,
}

pub(super) fn lock(root: &Path, agent: &str) -> Result<fs::File> {
    files::private_dir(root).map_err(|_| WRITE)?;
    files::exclusive_lock(&root.join(format!("{agent}.lock")))
        .map_err(|_| "该 Agent 有其他版本操作正在进行")
}

pub(super) fn target(root: &Path, agent: &str, version: &str) -> Result<PathBuf> {
    releases::exact(agent, version)?;
    let path = root
        .join("managed")
        .join(agent)
        .join(releases::ARCH)
        .join(version)
        .join(entry(agent));
    files::checked_path(&path).map_err(|_| "受管目录含链接或权限异常")?;
    Ok(path)
}

pub(super) fn entry(agent: &str) -> &str {
    match agent {
        "antigravity" => "agy",
        "codex" => "runtime/bin/codex",
        "dsh" => "DeepSeek Harness.app",
        _ => agent,
    }
}

pub(super) fn executable_path(path: &Path, agent: &str) -> PathBuf {
    if agent == "dsh" {
        path.join("Contents/MacOS/DeepSeek Harness")
    } else {
        path.to_owned()
    }
}

pub(super) fn stamp(path: &Path, sha256: &str) -> Result<String> {
    files::checked_path(path).map_err(|_| MISSING)?;
    let m = fs::symlink_metadata(path).map_err(|_| MISSING)?;
    if !m.is_file()
        || m.nlink() != 1
        || m.mode() & 0o777 != 0o500
        || m.len() > releases::MAX_BINARY
        || m.len() == 0
    {
        return Err(MISSING);
    }
    let bytes = serde_json::to_vec(&(
        path,
        sha256,
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    ))
    .map_err(|_| MISSING)?;
    Ok(files::hash(&bytes))
}

impl Installed {
    pub fn path(&self, root: &Path, agent: &str) -> Result<PathBuf> {
        let path = target(root, agent, &self.version)?;
        if stamp(&executable_path(&path, agent), &self.sha256)? != self.id {
            return Err(MISSING);
        }
        Ok(path)
    }

    fn row(&self, root: &Path, agent: &str) -> Option<Installation> {
        let path = self.path(root, agent).ok()?;
        let m = path.metadata().ok()?;
        let baseline = baseline(agent, Some(&self.version));
        Some(Installation {
            id: self.id.clone(),
            target: path.clone(),
            path,
            aliases: vec![],
            kind: if agent == "dsh" {
                "managedDesktop"
            } else {
                "managed"
            },
            parent: None,
            channel: "Worksha 受管",
            version: Some(self.version.clone()),
            evidence: match agent {
                "dsh" => "SHA-256、DeepSeek 签名与应用版本",
                "codex" => "npm SHA-512、平台与版本清单",
                "antigravity" => "SHA-512、Google 签名与 CLI 版本",
                _ => "平台包 SHA-512 与程序版本复核",
            },
            on_path: false,
            executable: true,
            matched_processes: None,
            selectable: true,
            update: None,
            baseline: baseline.map(|b| b.0),
            below_baseline: baseline.map(|b| b.1),
            bridges: if agent == "dsh" {
                super::bridges(semver::Version::parse(&self.version).ok().as_ref())
            } else {
                vec![]
            },
            identity: (m.dev(), m.ino()),
        })
    }
}

impl Book {
    pub fn load(root: &Path, agent: &str) -> Result<Self> {
        if !super::selectable_agent(agent) {
            return Ok(Self::default());
        }
        let snapshot = files::read(&root.join(format!("preferred-{agent}.json")))
            .map_err(|_| "无法读取首选版本")?;
        let mut book = Self::default();
        if let Some(bytes) = snapshot.bytes {
            // Read legacy string/null preferences until the first write.
            if let Ok(current) = serde_json::from_slice::<Option<String>>(&bytes) {
                book.current = current;
            } else {
                book = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            }
        }
        book.revision = Some(snapshot.stamp);
        Ok(book)
    }
    pub fn save(&mut self, root: &Path, agent: &str) -> Result<()> {
        let data = serde_json::to_vec(self).map_err(|_| WRITE)?;
        if data.len() as u64 > files::LIMIT {
            return Err(WRITE);
        }
        let path = root.join(format!("preferred-{agent}.json"));
        let expected = self.revision.as_ref().ok_or(INVALID)?;
        let conflict = "首选记录已变化，请重新检测";
        files::replace(&path, expected, Some(&data), 0o600).map_err(|e| {
            if e.code == "conflict" {
                conflict
            } else {
                WRITE
            }
        })?;
        let saved = files::read(&path).map_err(|_| WRITE)?;
        if saved.bytes.as_ref() != Some(&data) {
            return Err(conflict);
        }
        self.revision = Some(saved.stamp);
        Ok(())
    }
    pub fn rows(
        &self,
        loc: &Locations,
        root: &Path,
        a: &Adapter,
        probe: bool,
    ) -> Vec<Installation> {
        let mut rows = scan(loc, a, probe);
        for item in &self.copies {
            if let Some(mut row) = item.row(root, a.id) {
                if let Some(index) = rows.iter().position(|r| r.identity == row.identity) {
                    let existing = rows.remove(index);
                    row.on_path = existing.on_path;
                    row.aliases = existing.aliases;
                    if existing.path != row.path {
                        row.aliases.push(existing.path);
                    }
                }
                rows.push(row);
            }
        }
        rows
    }
    pub fn from(&self, rows: &[Installation]) -> String {
        let Some(id) = &self.current else {
            return "自动选择".into();
        };
        rows.iter()
            .find(|r| r.id == *id)
            .map(label)
            .unwrap_or_else(|| "首选已失效".into())
    }
    pub fn record(&mut self, event: Event) {
        self.history.insert(0, event);
        self.history.truncate(16);
    }
    pub fn activate(&mut self, next: Option<String>, from: String) {
        if self.current != next {
            self.previous = Some(Previous {
                id: self.current.take(),
                label: from,
            });
            self.current = next;
        }
    }
}

pub(super) fn label(row: &Installation) -> String {
    format!(
        "{} · {}",
        row.channel,
        row.version.as_deref().unwrap_or("版本未知")
    )
}

pub(super) fn choose(
    root: &Path,
    loc: &Locations,
    a: &Adapter,
    expected: Option<&str>,
    next: Option<&str>,
) -> Result<()> {
    let _guard = lock(root, a.id)?;
    let mut book = Book::load(root, a.id)?;
    if book.current.as_deref() != expected {
        return Err("首选版本已变更，请刷新后重试");
    }
    let rows = book.rows(loc, root, a, false);
    let to = if let Some(id) = next {
        let row = rows
            .iter()
            .find(|r| r.id == id && r.selectable)
            .ok_or(MISSING)?;
        if matches!(row.kind, "managed" | "managedDesktop") {
            return Err("切换到受管版本需要先预览并确认");
        }
        label(row)
    } else {
        "自动选择".to_owned()
    };
    if book.current.as_deref() == next {
        return Ok(());
    }
    let from = book.from(&rows);
    book.activate(next.map(str::to_owned), from.clone());
    book.record(Event {
        id: Uuid::new_v4().to_string(),
        at: Utc::now().to_rfc3339(),
        action: "切换首选".into(),
        from,
        to,
        result: "succeeded".into(),
        message: "已保存首选版本".into(),
    });
    book.save(root, a.id)
}
