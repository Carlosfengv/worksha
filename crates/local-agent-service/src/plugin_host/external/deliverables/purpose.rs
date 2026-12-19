//! Delivery evidence and user decisions are independent from disk state and Git history.
use super::*;
use DeliverableChoice as Choice;
use DeliverablePurpose as Role;
use local_agent_core::plugin::platform::{MAX_BYTES, MAX_ROWS};
use rusqlite::Connection;

impl RawWriteEvent {
    pub(super) fn is_write(&self) -> bool {
        !matches!(self.operation.as_str(), "shared" | "exported")
    }
    fn deleted(&self) -> bool {
        matches!(self.operation.as_str(), "remove" | "delete" | "deleted")
    }
}

// Follow explicit, chronological moves only. Reverse order keeps writes to a
// recreated old path separate. Never follow links or compare file contents.
pub(super) fn moved(events: &[RawWriteEvent]) -> Option<Vec<RawWriteEvent>> {
    if !events.iter().any(|e| e.previous_path.is_some()) {
        return None;
    }
    let mut events = events.to_vec();
    events.sort_by(|a, b| b.occurred_at.cmp(&a.occurred_at));
    let mut moves = HashMap::<String, String>::new();
    for ev in &mut events {
        if ev.occurred_at.is_none() {
            continue;
        }
        let original = ev.path.clone();
        if let Some(target) = moves.get(&original) {
            ev.path.clone_from(target);
        }
        if let Some(previous) = &ev.previous_path {
            moves.insert(previous.clone(), ev.path.clone());
        }
        if matches!(ev.operation.as_str(), "add" | "create" | "rename") {
            moves.remove(&original);
        }
        if original != ev.path && ev.previous_path.is_none() {
            ev.previous_path = Some(original);
        }
    }
    Some(events)
}

#[derive(Default)]
pub(super) struct Identity<'a> {
    sources: BTreeSet<&'a str>,
    generation: Option<(&'a str, &'a str, &'a str)>,
    pub(super) old_names: BTreeSet<&'a str>,
}

impl<'a> Identity<'a> {
    pub(super) fn add(&mut self, e: &'a RawWriteEvent) {
        self.sources
            .insert(e.source_id.as_deref().unwrap_or("native"));
        if e.deleted() || matches!(e.operation.as_str(), "add" | "create" | "rename") {
            let mark = (
                e.occurred_at.as_deref().unwrap_or(""),
                e.session_id.as_str(),
                e.call_id.as_str(),
            );
            self.generation = self.generation.max(Some(mark));
        }
        if let Some(old) = e.previous_path.as_deref() {
            self.old_names.insert(old);
        }
    }
    fn id(&self, path: &str) -> String {
        format!(
            "d_{}",
            &stable_hash(&format!("{:?}|{:?}|{path}", self.sources, self.generation))[..62]
        )
    }
}

fn process_reason(path: &Path, comparison: bool) -> Option<&'static str> {
    if comparison {
        return Some("临时工程中的基线对比与重复验证");
    }
    let parent = path.parent()?;
    for part in parent.iter().filter_map(|s| s.to_str()) {
        match part {
            "test-results" | "playwright-report" | "coverage" | ".nyc_output"
            | "allure-results" | "test-reports" => return Some("测试运行产生的报告或追踪文件"),
            "node_modules" | ".cache" | "__pycache__" | ".pytest_cache" | "CACHEDIR.TAG"
            | ".next" | "incremental" | ".turbo" => return Some("依赖或构建缓存"),
            _ => (),
        }
    }
    let name = path.file_name()?.to_str()?.to_lowercase();
    if parent.iter().any(|p| {
        matches!(
            p.to_str(),
            Some("previews" | "thumbnails" | "排版预览" | "预览图")
        )
    }) && matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("png" | "jpg" | "jpeg" | "webp")
    ) {
        return Some("排版预览或缩略图");
    }
    let transient = parent.iter().any(|p| {
        matches!(
            p.to_str(),
            Some(".work" | "tmp" | "target" | "dist" | "build" | "temp")
        )
    });
    if transient
        && (name.ends_with(".log")
            || name.ends_with(".tmp")
            || name.starts_with("trace.")
            || name.contains("verification")
            || name.starts_with("verify-")
            || name.starts_with("temporary-")
            || parent.iter().any(|p| {
                p.to_str()
                    .is_some_and(|p| p.starts_with("verification-") || p.starts_with("smoke-"))
            }))
    {
        return Some("临时目录中的验证输出");
    }
    None
}

pub(super) fn classify(
    file: &AggregatedFile,
    events: &[&RawWriteEvent],
    identity: &Identity<'_>,
    filter: &QueryFilter,
    disk: DeliverableDiskState,
    project: bool,
    comparison: bool,
) -> DeliverableClassification {
    let target_id = identity.id(&file.path);
    let choice = filter.choices.get(&target_id).cloned();
    let last = events.iter().copied().find(|e| e.is_write());
    let deleted = last.is_some_and(RawWriteEvent::deleted);
    let recent = &events[..events
        .iter()
        .position(|e| e.deleted())
        .unwrap_or(events.len())];
    let share = recent.iter().copied().find(|e| !e.is_write());
    let shared_at = share.and_then(|e| e.occurred_at.clone());
    let newer = last.is_some_and(|e| shared_at.is_some() && e.occurred_at > shared_at);
    let path = Path::new(&file.path);
    let (purpose, reason) = if deleted || disk == DeliverableDiskState::Missing {
        (
            Role::History,
            if deleted {
                "已记录删除操作"
            } else {
                "核验目录中已找不到该文件"
            },
        )
    } else if let Some(Choice::Deliver) = choice {
        (Role::Delivery, "已手动标记为交付")
    } else if let Some(Choice::Process) = choice {
        (Role::Process, "已手动移至过程文件")
    } else if share.is_some() {
        if recent.iter().any(|r| r.operation == "exported") {
            (Role::Delivery, "工具提供了成功导出的成品路径")
        } else if has_shared_write(recent) {
            (Role::Delivery, "最终回复已提供文件，且同会话有成功写入")
        } else if disk == DeliverableDiskState::Exists {
            (Role::Delivery, "最终回复已提供文件，本机核验存在")
        } else {
            (Role::Pending, "回复提及此文件，尚缺成功写入或本机核验")
        }
    } else if let Some(reason) = process_reason(path, comparison) {
        (Role::Process, reason)
    } else if project
        || matches!(
            file.category,
            DeliverableFileCategory::Code | DeliverableFileCategory::Config
        )
    {
        let test = path
            .iter()
            .any(|p| matches!(p.to_str(), Some("tests" | "test" | "spec" | "__tests__")))
            || path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.contains(".test.") || n.contains(".spec."));
        (
            Role::Project,
            if test {
                "随项目维护的测试文件"
            } else {
                "项目中的文件改动"
            },
        )
    } else {
        (Role::Pending, "有写入记录，尚未确认交付用途")
    };
    DeliverableClassification {
        target_id,
        purpose,
        reason: reason.into(),
        shared_at,
        updated_since_share: newer && purpose == Role::Delivery,
        previous_paths: identity
            .old_names
            .iter()
            .take(30)
            .map(|v| (*v).to_owned())
            .collect(),
        choice,
    }
}

fn has_shared_write(events: &[&RawWriteEvent]) -> bool {
    // Newest first. An unverified mention in a later session cannot erase an earlier delivery.
    let mut replies = BTreeMap::new();
    for e in events {
        let key = (&e.source_id, &e.session_id);
        if !e.is_write() {
            replies.entry(key).or_insert(&e.occurred_at);
        }
    }
    events.iter().any(|e| {
        e.is_write()
            && replies
                .get(&(&e.source_id, &e.session_id))
                .is_some_and(|at| **at >= e.occurred_at)
    })
}

pub(super) fn matches(filter: &QueryFilter, role: Role) -> bool {
    match filter.purpose.as_deref() {
        None | Some("all") => true,
        Some("main") => matches!(role, Role::Delivery | Role::Project),
        Some("delivery") => role == Role::Delivery,
        Some("process") => role == Role::Process,
        Some("history") => role == Role::History,
        Some("project") => role == Role::Project,
        Some("pending") => role == Role::Pending,
        _ => false,
    }
}

pub(super) fn load(db: &Connection, plugin: &str) -> Result<BTreeMap<String, Choice>> {
    let mut stmt = db
        .prepare("SELECT key,value_json FROM ext_data_kv WHERE plugin_id=?1 AND key GLOB 'd_*'")
        .checked("unavailable")?;
    let mut rows = stmt.query([plugin]).checked("unavailable")?;
    let mut result = BTreeMap::new();
    while let Some(row) = rows.next().checked("unavailable")? {
        let key: String = row.get(0).checked("invalid_record")?;
        let value: String = row.get(1).checked("invalid_record")?;
        if key.len() == 64
            && let Ok(choice) = serde_json::from_str(&value)
        {
            result.insert(key, choice);
        }
    }
    Ok(result)
}

impl Reader<'_> {
    pub(in crate::plugin_host::external::platform) fn save_choice(
        &self,
        def: &DeliverablesDef,
        fields: &Fields,
        target: &str,
        choice: Choice,
    ) -> Result<()> {
        let filter = parse_filter(fields)?;
        if filter.arrangement.is_none() {
            return Err(fail("invalid_input"));
        }
        let (snapshot, signature, _) = self.query(def, &filter, false)?;
        let find = |key: &str| {
            snapshot
                .nodes
                .iter()
                .flatten()
                .filter_map(|n| n.file.as_ref())
                .find(|f| {
                    f.classification
                        .as_ref()
                        .is_some_and(|c| c.target_id == key)
                })
                .ok_or(fail("stale_snapshot"))
        };
        let file = find(target)?;
        if let Choice::Superseded { current_id } = &choice {
            let current = find(current_id)?;
            if current_id == target
                || current.parent_dir != file.parent_dir
                || current.extension != file.extension
                || current
                    .classification
                    .as_ref()
                    .is_none_or(|c| c.purpose != Role::Delivery)
            {
                return Err(fail("invalid_input"));
            }
        }
        if file
            .classification
            .as_ref()
            .is_some_and(|c| c.purpose == Role::History)
            && choice != Choice::Automatic
        {
            return Err(fail("invalid_input"));
        }
        if choice == Choice::Automatic {
            self.db
                .execute(
                    "DELETE FROM ext_data_kv WHERE plugin_id=?1 AND key=?2",
                    [self.plugin, target],
                )
                .checked("unavailable")?;
        } else {
            let json = serde_json::to_string(&choice).checked("invalid_record")?;
            PlatformStore::put_value(self.db, self.plugin, target, &json)?;
        }
        let (rows, bytes) = PlatformStore::usage(self.db, self.plugin)?;
        if rows > MAX_ROWS || bytes > MAX_BYTES {
            return Err(fail("resource_limit"));
        }
        if Scope::capture(self.state)?.signature != signature {
            return Err(fail("stale_snapshot"));
        }
        self.ensure()
    }
}
