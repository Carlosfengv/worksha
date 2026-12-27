//! A bounded view of activity already in the read-only session index.
//! Index queries never open a transcript. Explicit message reads use the
//! authorized conversation adapter and retain only text in the requested range.
mod deliveries;
use super::source_plugins::ConversationWindow;
use super::{NativeResult, NativeSessions, SessionSummary, unique_files};
use chrono::{DateTime, Utc};
pub use deliveries::{DeliveryTarget, SessionDelivery, is_commit_url};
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
    ImageGenerated,
    ImageShared,
    Screenshot,
    ModelFile,
    FileShared,
    HtmlShared,
    CommitShared,
    Interrupted,
    Activity,
}

/// One timestamp per category, so retries do not drown out other work.
#[derive(Default, Debug)]
pub struct JournalEvents(BTreeMap<JournalEvent, DateTime<Utc>>);

impl JournalEvents {
    pub fn has_output(&self) -> bool {
        self.kinds().any(|kind| {
            matches!(
                kind,
                JournalEvent::ImageGenerated
                    | JournalEvent::ImageShared
                    | JournalEvent::Screenshot
                    | JournalEvent::ModelFile
                    | JournalEvent::FileShared
                    | JournalEvent::HtmlShared
                    | JournalEvent::CommitShared
            )
        })
    }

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
    let answers;
    let text = if let Some(body) = text
        .trim()
        .strip_prefix("<send_user_message_question_reply>")
    {
        // A pasted form includes the entire previous question and internal IDs.
        // Keep only what the person actually answered.
        let Some(rows) = body
            .trim()
            .strip_suffix("</send_user_message_question_reply>")
            .and_then(|s| serde_json::from_str::<Vec<serde_json::Value>>(s).ok())
        else {
            return String::new();
        };
        answers = rows
            .iter()
            .filter_map(|v| v["answer"].as_str())
            .collect::<Vec<_>>()
            .join(" ");
        &answers
    } else {
        text
    };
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
    // Plain, autolinked and captioned URLs must not enter model excerpts.
    static URL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?i)(?:https?|file)://[^\s<>"'，。；、）\x60]+"#).unwrap()
    });
    if !text.contains("](")
        && !text.contains("![")
        && !text.contains("data:image/")
        && !text.contains("://")
        && !text.contains('/')
    {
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
            // Keep row boundaries for the journal's before/after comparisons.
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => plain.push('\n'),
            _ => {}
        }
    }
    let plain = URL.replace_all(plain.trim(), "");
    static LOCAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r#"(?:~?/)(?:Users|home|private|tmp|var|Volumes|\.codex)/[^\s<>"'，。；、）\x60]+"#,
        )
        .unwrap()
    });
    LOCAL.replace_all(&plain, "").trim().to_owned()
}

/// Rank deliberate previews above incidental image writes.
#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize,
)]
pub enum OutputKind {
    Write,
    Progress,
    Image,
    Generated,
    Model,
    Preview,
    Screenshot,
    Design,
}

/// Indexed output references stay local. A path alone grants no file access.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct OutputImage {
    pub path: std::path::PathBuf,
    pub at: DateTime<Utc>,
    pub kind: OutputKind,
}

#[derive(Clone, Default)]
pub(super) struct ImageIndex {
    pub(super) deliveries: deliveries::Deliveries,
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
        self.deliveries.link(None, raw, cwd, true, "");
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
        self.deliveries.reply = Some(event.id.clone());
        self.collect_message(event, text, cwd);
        self.deliveries.reply = None;
    }
    fn collect_message(&mut self, event: &super::Event, text: &str, cwd: Option<&str>) {
        use pulldown_cmark::{Event, LinkType, Parser, Tag, TagEnd};
        if text.len() > 64 * 1024 {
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
        if !text.contains("](") && !text.contains("https://") && !text.contains('`') {
            return;
        }
        // Keep only the output type. Captions and filenames stay out of the report payload.
        let mut links = Vec::new();
        let output = event.role.as_deref() == Some("assistant") && !event.commentary;
        let mut code_block = false;
        let line_at = |offset: usize| {
            let start = text[..offset].rfind('\n').map_or(0, |p| p + 1);
            text[start..].lines().next().unwrap_or("")
        };
        for (item, range) in Parser::new(text).into_offset_iter() {
            match item {
                Event::Start(Tag::CodeBlock(_)) => code_block = true,
                Event::End(TagEnd::CodeBlock) => code_block = false,
                Event::Text(ref t)
                    if !code_block
                        && links.is_empty()
                        && (user || output)
                        && t.contains("https://") =>
                {
                    for (at, _) in t.match_indices("https://").take(16) {
                        let url = t[at..]
                            .split(|c: char| c.is_whitespace() || "，。；、）)<>\"".contains(c))
                            .next()
                            .unwrap_or("")
                            .trim_end_matches(['.', ',', ';']);
                        self.deliveries.link(
                            event.timestamp.as_deref(),
                            url,
                            cwd,
                            user,
                            line_at(range.start),
                        );
                    }
                }
                Event::Code(ref t) if links.is_empty() && (user || output) => {
                    let line = line_at(range.start);
                    if user
                        || t.starts_with("https://")
                        || [
                            "已生成",
                            "已导出",
                            "已保存",
                            "交付",
                            "生成了",
                            "导出了",
                            "打包完成",
                        ]
                        .iter()
                        .any(|s| line.contains(s))
                    {
                        self.deliveries
                            .link(event.timestamp.as_deref(), t, cwd, user, line);
                    }
                }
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
                    let Some((url, LinkType::Inline | LinkType::Autolink, embedded, caption)) =
                        links.pop()
                    else {
                        continue;
                    };
                    if user {
                        self.input(&url, cwd);
                        continue;
                    }
                    if event.role.as_deref() != Some("assistant") {
                        continue;
                    }
                    if output && !embedded {
                        self.deliveries.link(
                            event.timestamp.as_deref(),
                            &url,
                            cwd,
                            false,
                            line_at(range.start),
                        );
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
                        "过程图",
                        "待生成",
                        "草稿",
                        "draft",
                        "before",
                        "reference",
                    ]) {
                        continue;
                    }
                    let kind = if event.commentary {
                        // Deliberately shown interim pictures are a fallback only.
                        // Do not collect plans, ordinary links or intermediate model files.
                        if !embedded || Self::model(&path) {
                            continue;
                        }
                        OutputKind::Progress
                    } else if contains(&["截图", "截屏", "screenshot", "screen shot"]) {
                        OutputKind::Screenshot
                    } else if contains(&[
                        "设计方案",
                        "设计稿",
                        "对比图",
                        "对比稿",
                        "概念稿",
                        "图标方案",
                        "概念图",
                        "concept sheet",
                        "design options",
                    ]) {
                        OutputKind::Design
                    } else if contains(&[
                        "预览",
                        "效果图",
                        "渲染图",
                        "正视图",
                        "成品图",
                        "正式版",
                        "最终稿",
                        "定稿",
                        "preview",
                        "render",
                    ]) {
                        OutputKind::Preview
                    } else {
                        OutputKind::Image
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
    pub deliveries: Vec<SessionDelivery>,
    pub summary: SessionSummary,
    pub updated_at: DateTime<Utc>,
    pub events: JournalEvents,
}

fn time(value: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value?)
        .ok()
        .map(|at| at.to_utc())
}

// An install may finish after the last assistant update. Use only a
// successful, unambiguous runtime status line, not a command or build log.
// Return a message index, never output text, paths, IDs or version strings.
pub(super) fn matching_runtime_reply(
    events: &[super::Event],
    recent: &std::collections::VecDeque<usize>,
    output: &serde_json::Value,
    at: DateTime<Utc>,
) -> Option<usize> {
    use regex::Regex;
    use serde_json::Value;
    use std::sync::LazyLock;
    static STATUS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?im)^(?:confirmed|verified) (?:local )?(?:desktop|app) v?(\d+(?:\.\d+){2,3}) ",
            r"(?:plugin )?[a-z][a-z0-9_-]*(?:\.[a-z0-9_-]+)+ v?(\d+(?:\.\d+){2,3}) active\r?$"
        ))
        .unwrap()
    });
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[0-9]+(?:\.[0-9]+){2,}").unwrap());

    // Some session adapters wrap a subprocess result in a text content block.
    let decoded;
    let receipt = if let Some(parts) = output.as_array() {
        if parts.len() > 12 {
            return None;
        }
        let mut chunks = parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .filter(|s| s.len() <= 16384 && s.starts_with('{') && s.contains("\"exit_code\""));
        decoded = serde_json::from_str::<Value>(chunks.next()?).ok()?;
        if chunks.next().is_some() {
            return None;
        }
        &decoded
    } else {
        output
    };
    if receipt["exit_code"] != 0 || !receipt["error"].is_null() {
        return None;
    }
    let text = receipt["output"].as_str().filter(|s| s.len() <= 16384)?;
    let mut rows = STATUS.captures_iter(text);
    let status = rows.next()?;
    if rows.next().is_some() {
        return None;
    }

    recent.iter().rev().copied().find(|&i| {
        let reply = &events[i];
        if reply.role.as_deref() != Some("assistant")
            || reply.truncated
            || time(reply.timestamp.as_deref()).is_none_or(|t| t >= at)
        {
            return false;
        }
        let text = journal_text(reply.text.as_deref().unwrap_or_default());
        let lower = text.to_ascii_lowercase();
        if text.chars().count() > 180
            || !(text.contains("插件") || lower.contains("plugin"))
            || !(text.contains("应用")
                || text.contains("桌面")
                || lower.contains("app")
                || lower.contains("desktop"))
        {
            return false;
        }
        let mut versions = VERSION.find_iter(&text);
        [&status[1], &status[2]].into_iter().all(|expected| {
            versions
                .next()
                .is_some_and(|v| v.as_str() == expected && !text[v.end()..].starts_with(['-', '+']))
        }) && versions.next().is_none()
    })
}

pub(super) type TimeWindow = Range<DateTime<Utc>>;

impl NativeSessions {
    /// Same source lease, redaction and snapshot rules as the conversation view.
    /// JSONL adapters filter messages during one pass. For paged databases find
    /// the last relevant page before collecting a bounded tail of that window.
    pub fn journal_messages(
        &self,
        id: &str,
        window: TimeWindow,
    ) -> NativeResult<Vec<super::Event>> {
        let mut page =
            self.read_conversation(id, None, None, ConversationWindow::Journal(window.clone()))?;
        let mut messages = Vec::new();
        let width = page.items.len();
        let mut pages = page.total.div_ceil(width.max(1));
        let mut offset = 0;
        if pages > 4
            && let Some((revision, _)) =
                page.next_cursor.as_deref().and_then(|c| c.rsplit_once(':'))
        {
            let mut lower = 1;
            let mut upper = pages;
            while lower < upper {
                let mid = (lower + upper) / 2;
                let cursor = format!("{revision}:{}", mid * width);
                let probe = self.read_conversation(
                    id,
                    Some(&cursor),
                    None,
                    ConversationWindow::Journal(window.clone()),
                )?;
                if probe
                    .items
                    .iter()
                    .find_map(|e| time(e.timestamp.as_deref()))
                    .is_some_and(|t| t >= window.end)
                {
                    upper = mid;
                } else {
                    lower = mid + 1;
                }
            }
            pages = lower;
        }
        loop {
            messages.extend(page.items.into_iter().filter(|event| {
                matches!(event.kind.as_str(), "message" | "model")
                    && matches!(event.role.as_deref(), Some("user" | "assistant"))
                    && time(event.timestamp.as_deref()).is_some_and(|t| window.contains(&t))
            }));
            offset = (offset + 1).max(pages.saturating_sub(3));
            if offset >= pages {
                break;
            }
            let Some((revision, _)) = page.next_cursor.as_deref().and_then(|c| c.rsplit_once(':'))
            else {
                break;
            };
            let cursor = format!("{revision}:{}", offset * width);
            page = self.read_conversation(
                id,
                Some(&cursor),
                None,
                ConversationWindow::Journal(window.clone()),
            )?;
        }
        Ok(messages)
    }

    pub fn journal_window(
        &self,
        sources: &BTreeSet<String>,
        window: Range<DateTime<Utc>>,
        limit: usize,
    ) -> NativeResult<Vec<JournalSession>> {
        // Use one catalog generation. Copy only the relevant summaries and
        // immutable call batches; scanning long call lists must not lock refresh.
        let spread = window.end - window.start > chrono::Duration::hours(6);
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
            if spread {
                sample_timeline(&mut files, later, limit);
            } else {
                files.truncate(later.saturating_add(limit));
            }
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
                    let deliveries: Vec<_> = file
                        .deliveries
                        .iter()
                        .filter(|entry| entry.export_call.is_none() && window.contains(&entry.at))
                        .cloned()
                        .collect();
                    for entry in &deliveries {
                        events.record(JournalEvent::Activity, entry.at);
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
                        deliveries,
                    )
                })
                .collect::<Vec<_>>()
        };
        let mut sessions = Vec::new();
        for (last, summary, calls, mut events, output_images, deliveries) in candidates {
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
                    deliveries,
                    summary,
                    updated_at,
                    events,
                });
            }
        }
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        if spread {
            sample_timeline(&mut sessions, 0, limit);
        } else {
            sessions.truncate(limit);
        }
        Ok(sessions)
    }
}

// Sorted newest first. Keep the unclassified prefix for timestamp checks.
// Sample across the full chronology without opening any more transcripts.
fn sample_timeline<T>(items: &mut Vec<T>, skip: usize, limit: usize) {
    let count = items.len().saturating_sub(skip);
    if count <= limit {
        return;
    }
    if limit < 2 {
        items.truncate(skip + limit);
        return;
    }
    let mut index = 0;
    let mut next = 0;
    items.retain(|_| {
        let keep = index < skip || index - skip == next * (count - 1) / (limit - 1);
        if index >= skip && keep {
            next += 1;
        }
        index += 1;
        keep
    });
}

#[test]
fn journal_sample_keeps_both_ends_and_unclassified_prefix() {
    let mut items = (0..=102).collect::<Vec<_>>();
    sample_timeline(&mut items, 2, 5);
    assert_eq!(items, [0, 1, 2, 27, 52, 77, 102]);
}
