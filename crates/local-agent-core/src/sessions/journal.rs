//! A bounded view of activity already in the read-only session index.
//! No transcript, project file, command arguments or diagnostic body is opened here.
use super::{NativeResult, NativeSessions, SessionSummary, unique_files};
use chrono::{DateTime, Utc};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum JournalEvent {
    UserMessage,
    ModelCall,
    ModelError,
    ToolCall,
    ToolError,
    WriteConfirmed,
    Interrupted,
    Activity,
}

/// One timestamp per category, so retries do not drown out other work.
#[derive(Default, Debug)]
pub struct JournalEvents(BTreeMap<JournalEvent, DateTime<Utc>>);

impl JournalEvents {
    pub fn record(&mut self, kind: JournalEvent, at: DateTime<Utc>) {
        let latest = self.0.entry(kind).or_insert(at);
        *latest = (*latest).max(at);
    }

    pub fn latest(&self) -> Option<DateTime<Utc>> {
        self.0.values().max().copied()
    }

    pub fn kinds(&self) -> impl Iterator<Item = JournalEvent> + '_ {
        self.0.keys().copied()
    }
}

/// Drop pasted attachment envelopes and link destinations before budgeting a
/// journal excerpt. The local image index never becomes part of a model prompt.
pub fn journal_text(text: &str) -> String {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let text = match text.split_once("## My request:") {
        Some((_, body)) => body,
        // A shortened session title may contain only the attachment header.
        None if text
            .trim_start()
            .starts_with("# Files mentioned by the user:") =>
        {
            return String::new();
        }
        None => text,
    }
    .replace("[图片内容，当前只读视图不加载二进制附件]", "");
    if !text.contains("](") && !text.contains("![") && !text.contains("data:image/") {
        return text.trim().to_owned();
    }
    let mut plain = String::new();
    let mut image = false;
    for item in Parser::new(&text) {
        match item {
            Event::Start(Tag::Image { .. }) => image = true,
            Event::End(TagEnd::Image) => image = false,
            Event::Text(t) | Event::Code(t) if !image && !t.contains("data:image/") => {
                plain.push_str(&t)
            }
            Event::SoftBreak | Event::HardBreak | Event::End(TagEnd::Paragraph) => plain.push(' '),
            _ => {}
        }
    }
    plain.trim().to_owned()
}

/// Rank deliberate previews above incidental image writes.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum OutputKind {
    Write,
    Image,
    Model,
    Preview,
    Screenshot,
}

/// Indexed output references stay local. A path alone grants no file access.
#[derive(Clone)]
pub struct OutputImage {
    pub path: std::path::PathBuf,
    pub at: DateTime<Utc>,
    pub kind: OutputKind,
}

#[derive(Clone, Default)]
pub(super) struct ImageIndex {
    candidates: Vec<OutputImage>,
    inputs: BTreeSet<std::path::PathBuf>,
    screenshots: BTreeMap<String, std::path::PathBuf>,
}

impl ImageIndex {
    fn path(raw: &str, cwd: Option<&str>) -> Option<std::path::PathBuf> {
        use std::path::{Component, Path};
        if raw.len() > 2048 || raw.contains("://") || raw.chars().any(char::is_control) {
            return None;
        }
        let raw = raw.replace("%20", " ");
        let path = Path::new(&raw);
        if !matches!(
            path.extension()?.to_str()?.to_ascii_lowercase().as_str(),
            "png" | "jpeg" | "jpg" | "webp" | "3mf" | "stl"
        ) || path.file_name()?.to_str()?.starts_with("codex-clipboard-")
        {
            return None;
        }
        let path = if path.is_absolute() {
            path.to_owned()
        } else {
            Path::new(cwd?).join(path)
        };
        (path.is_absolute() && !path.components().any(|c| c == Component::ParentDir))
            .then_some(path)
    }

    pub(super) fn record(
        &mut self,
        stamp: Option<&str>,
        raw: &str,
        cwd: Option<&str>,
        kind: OutputKind,
    ) {
        if let (Some(path), Some(at)) = (Self::path(raw, cwd), time(stamp)) {
            let kind = if Self::model(&path) {
                OutputKind::Model
            } else {
                kind
            };
            if self.candidates.len() == 32 {
                self.candidates.remove(0);
            }
            self.candidates.push(OutputImage { path, at, kind });
        }
    }

    fn model(path: &std::path::Path) -> bool {
        path.extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("stl") || s.eq_ignore_ascii_case("3mf"))
    }

    pub(super) fn input(&mut self, raw: &str, cwd: Option<&str>) {
        if self.inputs.len() < 64
            && let Some(path) = Self::path(raw, cwd)
        {
            self.inputs.insert(path);
        }
    }

    // Only accept a dedicated screenshot tool and an explicit file argument.
    // Shell text, URLs and arbitrary result strings never supply a filename.
    pub(super) fn screenshot_request(
        &mut self,
        id: &str,
        name: &str,
        args: &serde_json::Value,
        cwd: Option<&str>,
    ) {
        let tool = name.rsplit("__").next().unwrap_or(name);
        if !matches!(
            tool,
            "browser_take_screenshot" | "take_screenshot" | "browser_screenshot"
        ) || id.is_empty()
            || id.len() > 256
            || self.screenshots.len() >= 32
        {
            return;
        }
        let parsed = args
            .as_str()
            .filter(|s| s.len() <= 8192)
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
        let args = parsed.as_ref().unwrap_or(args);
        if let Some(file) = ["filename", "filePath", "path"]
            .iter()
            .find_map(|key| args[key].as_str())
            && let Some(path) = Self::path(file, cwd)
            && !Self::model(&path)
        {
            self.screenshots.entry(id.to_owned()).or_insert(path);
        }
    }

    pub(super) fn screenshot_result(
        &mut self,
        id: &str,
        stamp: Option<&str>,
        output: &serde_json::Value,
        completed: bool,
        failed: bool,
    ) {
        let Some(path) = self.screenshots.remove(id) else {
            return;
        };
        if failed || crate::projects::writes::explicit_failure(output) || output["isError"] == true
        {
            return;
        }
        let parsed = output
            .as_str()
            .filter(|s| s.len() <= 8192)
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
        let result = parsed.as_ref().unwrap_or(output);
        if result["isError"] != true
            && (completed
                || result["success"] == true
                || result["isError"] == false
                || result["status"] == "completed"
                || result["status"] == "success")
            && let Some(file) = path.to_str()
        {
            self.record(stamp, file, None, OutputKind::Screenshot);
        }
    }

    pub(super) fn message(&mut self, event: &super::Event, text: &str, cwd: Option<&str>) {
        use pulldown_cmark::{Event, LinkType, Parser, Tag, TagEnd};
        if event.commentary || text.len() > 64 * 1024 {
            return;
        }
        let user = event.role.as_deref() == Some("user");
        if user && let Some((files, _)) = text.split_once("## My request:") {
            for path in files
                .lines()
                .filter_map(|l| l.split_once(": ").map(|(_, p)| p))
            {
                self.input(path.trim(), cwd);
            }
        }
        if !text.contains("](") {
            return;
        }
        // Keep only the output type. Captions and filenames stay out of the report payload.
        let mut links = Vec::new();
        for item in Parser::new(text) {
            match item {
                Event::Start(tag @ (Tag::Image { .. } | Tag::Link { .. })) => {
                    let embedded = matches!(tag, Tag::Image { .. });
                    let (Tag::Image {
                        dest_url,
                        link_type,
                        ..
                    }
                    | Tag::Link {
                        dest_url,
                        link_type,
                        ..
                    }) = tag
                    else {
                        unreachable!()
                    };
                    links.push((dest_url, link_type, embedded, String::new()));
                }
                Event::Text(t) | Event::Code(t) => {
                    if let Some((_, _, _, caption)) = links.last_mut()
                        && caption.len() < 256
                    {
                        caption.extend(t.chars().take(128));
                    }
                }
                Event::End(TagEnd::Image | TagEnd::Link) => {
                    let Some((url, LinkType::Inline, embedded, caption)) = links.pop() else {
                        continue;
                    };
                    if user {
                        self.input(&url, cwd);
                        continue;
                    }
                    if event.role.as_deref() != Some("assistant") {
                        continue;
                    }
                    let Some(path) = Self::path(&url, cwd) else {
                        continue;
                    };
                    let lower = caption.to_lowercase();
                    let contains = |words: &[&str]| words.iter().any(|w| lower.contains(w));
                    if contains(&[
                        "原图",
                        "参考图",
                        "改前",
                        "旧版",
                        "输入图",
                        "原始截图",
                        "before",
                        "reference",
                    ]) {
                        continue;
                    }
                    let kind = if contains(&["截图", "截屏", "screenshot", "screen shot"]) {
                        OutputKind::Screenshot
                    } else if contains(&[
                        "预览",
                        "效果图",
                        "渲染图",
                        "正视图",
                        "成品图",
                        "preview",
                        "render",
                    ]) {
                        OutputKind::Preview
                    } else if embedded || Self::model(&path) {
                        OutputKind::Image
                    } else {
                        continue;
                    };
                    self.record(event.timestamp.as_deref(), &url, cwd, kind);
                }
                _ => {}
            }
        }
    }

    pub(super) fn finish(
        mut self,
        writes: &[crate::projects::writes::FileWrite],
    ) -> Vec<OutputImage> {
        // Prefer the pictures the assistant actually showed over intermediate
        // files. A successful structured write also works without a final reply.
        let shown = std::mem::take(&mut self.candidates);
        for write in writes.iter().rev().take(128).rev() {
            for file in &write.files {
                if matches!(file.operation.as_str(), "write" | "add" | "create") {
                    self.record(
                        write.occurred_at.as_deref(),
                        &file.path,
                        None,
                        OutputKind::Write,
                    );
                }
            }
        }
        self.candidates.extend(shown);
        self.candidates
            .retain(|entry| !self.inputs.contains(&entry.path));
        self.candidates
            .sort_by_key(|entry| std::cmp::Reverse((entry.kind, entry.at)));
        self.candidates.truncate(32);
        self.candidates
    }
}

pub struct JournalSession {
    pub output_images: Vec<OutputImage>,
    pub summary: SessionSummary,
    pub updated_at: DateTime<Utc>,
    pub events: JournalEvents,
}

fn time(value: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value?)
        .ok()
        .map(|at| at.to_utc())
}

impl NativeSessions {
    pub fn journal_window(
        &self,
        sources: &BTreeSet<String>,
        window: Range<DateTime<Utc>>,
        limit: usize,
    ) -> NativeResult<Vec<JournalSession>> {
        // Use one catalog generation. Copy only the relevant summaries and
        // immutable call batches; scanning long call lists must not lock refresh.
        let candidates = {
            let state = self.lock()?;
            let enabled: BTreeSet<_> = state
                .sources
                .iter()
                .filter(|s| {
                    s.enabled && sources.contains(&s.agent_id) && self.source_active(&s.agent_id)
                })
                .map(|s| s.agent_id.as_str())
                .collect();
            let mut files: Vec<_> = unique_files(&state)
                .into_iter()
                .filter_map(|file| {
                    let s = &file.summary;
                    if !enabled.contains(s.agent_id.as_str()) {
                        return None;
                    }
                    let created = time(s.created_at.as_deref());
                    let last = time(s.updated_at.as_deref()).or(created)?;
                    (last >= window.start && created.is_none_or(|at| at < window.end))
                        .then_some((last, file))
                })
                .collect();
            files.sort_by_key(|(last, _)| std::cmp::Reverse(*last));
            // Later updates do not prove the session was active in this window.
            let later = files.partition_point(|(last, _)| *last >= window.end);
            files.truncate(later.saturating_add(limit));
            files
                .into_iter()
                .map(|(last, file)| {
                    let mut events = JournalEvents::default();
                    for turn in file.activity_messages.iter() {
                        if let Some(at) = turn
                            .user_input
                            .as_ref()
                            .and_then(|input| time(Some(&input.at)))
                            && window.contains(&at)
                        {
                            events.record(JournalEvent::UserMessage, at);
                        }
                        if let Some(at) =
                            time(Some(&turn.event_at)).filter(|at| window.contains(at))
                        {
                            match turn.phase.as_str() {
                                "cancelled" => events.record(JournalEvent::Interrupted, at),
                                "error" => events.record(JournalEvent::ModelError, at),
                                _ => events.record(JournalEvent::Activity, at),
                            }
                        }
                    }
                    for write in &file.writes {
                        if !write.files.is_empty()
                            && file.summary.project_id.as_ref() == Some(&write.project_id)
                            && let Some(at) =
                                time(write.occurred_at.as_deref()).filter(|at| window.contains(at))
                        {
                            events.record(JournalEvent::WriteConfirmed, at);
                        }
                    }
                    let images: Vec<_> = file
                        .output_images
                        .iter()
                        .filter(|image| window.contains(&image.at))
                        .cloned()
                        .collect();
                    for image in &images {
                        events.record(JournalEvent::Activity, image.at);
                    }
                    (
                        last,
                        file.summary.clone(),
                        file.calls.clone(),
                        events,
                        images,
                    )
                })
                .collect::<Vec<_>>()
        };
        let mut sessions = Vec::new();
        for (last, summary, calls, mut events, output_images) in candidates {
            for call in calls.iter() {
                let (request, failure) = match call.kind.as_str() {
                    "diagnostic" if call.failure.is_some() => {
                        if let Some(at) =
                            time(call.timestamp.as_deref()).filter(|t| window.contains(t))
                        {
                            events.record(JournalEvent::ModelError, at);
                        }
                        continue;
                    }
                    "model" => (JournalEvent::ModelCall, JournalEvent::ModelError),
                    "tool" | "mcp" | "skill" => (JournalEvent::ToolCall, JournalEvent::ToolError),
                    _ => continue,
                };
                let at = time(call.timestamp.as_deref());
                if let Some(started) = at.filter(|t| window.contains(t)) {
                    events.record(request, started);
                }
                if (call.failure.is_some() || matches!(call.status.as_str(), "error" | "failed"))
                    && let Some(failed) = call.result_at.or(at).filter(|t| window.contains(t))
                {
                    events.record(failure, failed);
                }
            }
            // A newer event may already have landed after the window closed.
            // Do not lose the earlier work or use the later event as evidence.
            if let Some(updated_at) = window
                .contains(&last)
                .then_some(last)
                .or_else(|| events.latest())
            {
                sessions.push(JournalSession {
                    output_images,
                    summary,
                    updated_at,
                    events,
                });
            }
        }
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        sessions.truncate(limit);
        Ok(sessions)
    }
}
