//! Single-use previews, one in-flight operation per product, and an atomic
//! preference change only after the new executable has been verified.
#[cfg(all(test, target_os = "macos"))]
mod tests;

use super::{
    Adapter, Installation, Locations, artifact, files,
    managed::{self, Book, Event, Result},
    releases::{self, Artifact},
};
use chrono::Utc;
use semver::Version;
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

const STALE: &str = "预览已过期或安装状态已变化，请重新检测并预览";
const BUSY: &str = "该 Agent 的版本操作尚未结束";
const CANCELLED: &str = "已取消操作，未切换首选";
const TTL: u64 = 300;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    id: String,
    action: String,
    from: String,
    from_path: Option<PathBuf>,
    to: String,
    path: Option<PathBuf>,
    source: String,
    integrity: Option<String>,
    size: Option<u64>,
    warnings: Vec<String>,
    expires_at: String,
}

struct Plan {
    view: Preview,
    expires: Instant,
    fingerprint: String,
    revision: Option<files::Stamp>,
    version: Option<String>,
    download: Option<Artifact>,
    next: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Progress {
    id: String,
    status: &'static str,
    message: String,
    bytes: u64,
    cancellable: bool,
}

pub(super) struct Job {
    state: Mutex<Progress>,
    stop: tokio::sync::Notify,
}

impl Job {
    fn new(id: String) -> Self {
        Self {
            state: Mutex::new(Progress {
                id,
                status: "running",
                message: "正在复核安装状态".into(),
                bytes: 0,
                cancellable: true,
            }),
            stop: tokio::sync::Notify::new(),
        }
    }
    fn snapshot(&self) -> Progress {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn phase(&self, step: &str) -> Result<()> {
        let mut p = self.state.lock().map_err(|_| BUSY)?;
        if p.status == "cancelling" {
            return Err(CANCELLED);
        }
        p.message = step.into();
        Ok(())
    }
    pub fn downloaded(&self, n: u64) {
        if let Ok(mut p) = self.state.lock() {
            p.bytes = n;
        }
    }
    fn seal(&self) -> Result<()> {
        let mut p = self.state.lock().map_err(|_| BUSY)?;
        if p.status == "cancelling" {
            return Err(CANCELLED);
        }
        p.cancellable = false;
        p.message = "正在核验并保存首选版本".into();
        Ok(())
    }
    fn finish(&self, result: Result<()>) {
        let mut p = self.state.lock().unwrap_or_else(|e| e.into_inner());
        p.cancellable = false;
        p.status = match result {
            Ok(()) => "succeeded",
            Err(CANCELLED) => "cancelled",
            Err(_) => "failed",
        };
        p.message = result
            .err()
            .unwrap_or("首选版本已更新，已有进程保持不变")
            .into();
    }
}

enum Slot {
    Ready(Box<Plan>),
    Running(Arc<Job>),
}
type Slots = HashMap<(PathBuf, &'static str), Slot>;
static SLOTS: LazyLock<Mutex<Slots>> = LazyLock::new(Default::default);

pub(super) fn active(root: &Path, agent: &'static str) -> Option<String> {
    let slots = SLOTS.lock().ok()?;
    if let Slot::Running(job) = slots.get(&(root.to_owned(), agent))? {
        let p = job.snapshot();
        if matches!(p.status, "running" | "cancelling") {
            return Some(p.id);
        }
    }
    None
}

pub(crate) fn status(root: &Path, agent: &'static str, id: &str, cancel: bool) -> Result<Progress> {
    let slots = SLOTS.lock().map_err(|_| BUSY)?;
    let Some(Slot::Running(job)) = slots.get(&(root.to_owned(), agent)) else {
        return Err(STALE);
    };
    let mut p = job.state.lock().map_err(|_| BUSY)?;
    if p.id != id {
        return Err(STALE);
    }
    if cancel && p.cancellable {
        p.status = "cancelling";
        p.message = "正在取消".into();
        p.cancellable = false;
        job.stop.notify_one();
    }
    Ok(p.clone())
}

fn fingerprint(book: &Book, rows: &[Installation]) -> Result<String> {
    let mut ids: Vec<_> = rows
        .iter()
        .map(|r| (&r.id, &r.version, r.on_path))
        .collect();
    ids.sort();
    serde_json::to_vec(&(&book.current, &book.previous, &book.copies, ids))
        .map(|s| files::hash(&s))
        .map_err(|_| STALE)
}

fn describe(old: Option<&Version>, target: &Version) -> &'static str {
    match old {
        None => "指定版本安装",
        Some(v) if target.major > v.major => "跨主版本升级",
        Some(v) if target.major < v.major => "跨主版本降级",
        Some(v) if target > v => "升级",
        Some(v) if target < v => "降级",
        _ => "切换安装来源",
    }
}

fn compatibility_notes(a: &Adapter, old: Option<&Version>, target: &Version) -> Vec<String> {
    let mut notes = vec![];
    if old.is_some_and(|prior| prior.major != target.major) {
        notes.push("跨主版本可能涉及配置和会话格式迁移，请核对项目兼容性".into());
    } else if old.is_none() {
        notes.push("原版本未固定或未知，请核对目标版本与现有项目的兼容性".into());
    }
    if let Some((base, true)) = super::baseline(a.id, Some(&target.to_string())) {
        notes.push(format!("低于 Worksha 验证基线 {base}，部分调用能力待验证"));
    }
    if matches!(a.id, "dsh" | "antigravity")
        && let Some(feed) = a.feeds.iter().find(|feed| feed.managed())
    {
        notes.extend(releases::warnings(
            a,
            *feed,
            target,
            &serde_json::Value::Null,
        ));
    }
    notes
}

fn prepare(
    root: &Path,
    a: &Adapter,
    expected: Option<&str>,
    version: Option<String>,
    rollback: bool,
) -> Result<Plan> {
    if !super::selectable_agent(a.id)
        || !cfg!(all(
            target_os = "macos",
            any(target_arch = "aarch64", target_arch = "x86_64")
        ))
    {
        return Err("本平台或产品暂不支持受管安装");
    }
    let book = Book::load(root, a.id)?;
    if book.current.as_deref() != expected {
        return Err(STALE);
    }
    let rows = book.rows(&Locations::current(), root, a, false);
    let current = rows.iter().find(|r| Some(&r.id) == book.current.as_ref());
    let old = current
        .and_then(|r| r.version.as_deref())
        .and_then(|s| Version::parse(s).ok());
    let from = book.from(&rows);
    let mut notes = vec![];
    let mut view = Preview {
        id: Uuid::new_v4().to_string(),
        action: String::new(),
        from,
        from_path: current.map(|r| r.path.clone()),
        to: String::new(),
        path: None,
        source: "本机安装，确认后复核".into(),
        integrity: None,
        size: None,
        warnings: vec![],
        expires_at: (Utc::now() + chrono::Duration::seconds(TTL as i64)).to_rfc3339(),
    };
    let next;
    if rollback {
        if version.is_some() {
            return Err(STALE);
        }
        let previous = book.previous.as_ref().ok_or("没有上一次首选记录")?;
        view.action = "回滚".into();
        view.to = previous.label.clone();
        next = previous.id.clone();
        if let Some(id) = &next {
            let row = rows
                .iter()
                .find(|r| r.id == *id && r.selectable)
                .ok_or("上一个安装已被移除或替换，无法回滚")?;
            view.path = Some(row.path.clone());
            if let Some(target) = row.version.as_deref().and_then(|v| Version::parse(v).ok()) {
                notes.extend(compatibility_notes(a, old.as_ref(), &target));
            } else {
                notes.push("回滚目标的版本未知，请重新核对兼容性".into());
            }
            if let Some(copy) = book.copies.iter().find(|c| c.id == *id) {
                view.integrity = Some(copy.integrity.clone())
            }
        } else {
            view.source = "自动选择".into();
            notes.push("恢复自动选择后由本机环境决定版本，原有程序不会被卸载".into());
        }
    } else {
        let target = version.as_deref().ok_or("请选择目标版本")?;
        let v = releases::exact(a.id, target)?;
        view.action = describe(old.as_ref(), &v).into();
        notes.extend(compatibility_notes(a, old.as_ref(), &v));
        view.path = Some(managed::target(root, a.id, target)?);
        view.to = format!("Worksha 受管 · {v}");
        next = if let Some(copy) = book.copies.iter().find(|c| c.version == target) {
            copy.path(root, a.id)?;
            if Some(&copy.id) == book.current.as_ref() {
                return Err("已在使用该受管版本");
            }
            view.integrity = Some(copy.integrity.clone());
            Some(copy.id.clone())
        } else {
            None
        };
    }
    if rollback || view.action.contains("降级") {
        notes.push("只回切程序选择，不恢复客户端数据或已迁移的数据库".into());
    }
    view.warnings = notes;
    Ok(Plan {
        view,
        expires: Instant::now() + Duration::from_secs(TTL),
        fingerprint: fingerprint(&book, &rows)?,
        revision: book.revision,
        version,
        download: None,
        next,
    })
}

pub(crate) async fn preview(
    root: PathBuf,
    a: &'static Adapter,
    expected: Option<String>,
    version: Option<String>,
    rollback: bool,
) -> Result<Preview> {
    if active(&root, a.id).is_some() {
        return Err(BUSY);
    }
    let dir = root.clone();
    let mut plan =
        crate::blocking::run(move || prepare(&dir, a, expected.as_deref(), version, rollback))
            .await
            .map_err(|_| BUSY)??;
    if let Some(version) = &plan.version
        && plan.next.is_none()
    {
        let info = releases::resolve(a.id, version).await?;
        plan.view.source = match a.id {
            "dsh" => "download.deepseek.com · Homebrew 校验摘要与 DeepSeek 签名".into(),
            "antigravity" => "storage.googleapis.com · Google 发布清单与签名".into(),
            _ => format!("registry.npmjs.org · {}", info.package),
        };
        plan.view.integrity = Some(info.integrity.clone());
        plan.view.size = info.size;
        plan.download = Some(info);
    }
    let view = plan.view.clone();
    let mut slots = SLOTS.lock().map_err(|_| BUSY)?;
    let key = (root, a.id);
    if let Some(Slot::Running(job)) = slots.get(&key)
        && matches!(job.snapshot().status, "running" | "cancelling")
    {
        return Err(BUSY);
    }
    slots.insert(key, Slot::Ready(Box::new(plan)));
    Ok(view)
}

struct Transaction {
    root: PathBuf,
    adapter: &'static Adapter,
    book: Book,
    _lock: fs::File,
}

impl Transaction {
    fn begin(root: PathBuf, a: &'static Adapter, plan: &Plan) -> Result<Self> {
        let guard = managed::lock(&root, a.id)?;
        let mut book = Book::load(&root, a.id)?;
        let rows = book.rows(&Locations::current(), &root, a, false);
        if Instant::now() >= plan.expires
            || book.revision != plan.revision
            || fingerprint(&book, &rows)? != plan.fingerprint
        {
            return Err(STALE);
        }
        book.record(Event {
            id: plan.view.id.clone(),
            at: Utc::now().to_rfc3339(),
            action: plan.view.action.clone(),
            from: plan.view.from.clone(),
            to: plan.view.to.clone(),
            result: "pending".into(),
            message: "准备版本变更".into(),
        });
        book.save(&root, a.id)?;
        Ok(Self {
            root,
            adapter: a,
            book,
            _lock: guard,
        })
    }
    fn finish(
        self,
        plan: &Plan,
        staged: Result<Option<artifact::Staged>>,
        job: &Job,
    ) -> Result<()> {
        let root = &self.root;
        let agent = self.adapter.id;
        let mut book = self.book;
        // A different writer owns the new state even when this job failed or was cancelled.
        if Book::load(root, agent)?.revision != book.revision {
            return Err(STALE);
        }
        let result = (|| {
            let staged = staged?;
            let rows = book.rows(&Locations::current(), root, self.adapter, false);
            if fingerprint(&book, &rows)? != plan.fingerprint {
                return Err(STALE);
            }
            job.seal()?;
            let next = if let Some(staged) = staged {
                let copy = staged.publish(root, agent, plan.download.as_ref().ok_or(STALE)?)?;
                let id = copy.id.clone();
                book.copies.push(copy);
                Some(id)
            } else {
                if let Some(id) = &plan.next {
                    if let Some(copy) = book.copies.iter().find(|c| c.id == *id) {
                        artifact::validate(root, agent, copy)?;
                    } else {
                        super::selected(&Locations::current(), agent, id)?;
                    }
                }
                plan.next.clone()
            };
            book.activate(next, plan.view.from.clone());
            Ok(())
        })();
        let e = &mut book.history[0];
        e.result = match result {
            Ok(()) => "succeeded",
            Err(CANCELLED) => "cancelled",
            Err(_) => "failed",
        }
        .into();
        e.message = result.err().unwrap_or("已复核并保存首选版本").into();
        book.save(root, agent)?;
        result
    }
}

async fn execute(root: PathBuf, a: &'static Adapter, plan: Box<Plan>, job: Arc<Job>) -> Result<()> {
    let (tx, plan) =
        crate::blocking::run(move || Transaction::begin(root, a, &plan).map(|tx| (tx, plan)))
            .await
            .map_err(|_| BUSY)??;
    let stage = if let Some(info) = &plan.download {
        tokio::select! {
            result=artifact::stage(&tx.root,a.id,info,&job)=>result.map(Some),
            _=job.stop.notified()=>Err(CANCELLED),
        }
    } else {
        Ok(None)
    };
    crate::blocking::run(move || tx.finish(&plan, stage, &job))
        .await
        .map_err(|_| BUSY)?
}

pub(crate) fn apply(root: PathBuf, a: &'static Adapter, id: String) -> Result<Progress> {
    let mut slots = SLOTS.lock().map_err(|_| BUSY)?;
    let slot = slots.get_mut(&(root.clone(), a.id)).ok_or(STALE)?;
    if let Slot::Running(job) = slot
        && job.snapshot().id == id
    {
        return Ok(job.snapshot());
    }
    let Slot::Ready(plan) = slot else {
        return Err(STALE);
    };
    if plan.view.id != id || Instant::now() >= plan.expires {
        return Err(STALE);
    }
    let job = Arc::new(Job::new(id));
    let Slot::Ready(plan) = std::mem::replace(slot, Slot::Running(job.clone())) else {
        unreachable!()
    };
    let progress = job.snapshot();
    tokio::spawn(async move {
        let result = execute(root, a, plan, job.clone()).await;
        job.finish(result);
    });
    Ok(progress)
}
