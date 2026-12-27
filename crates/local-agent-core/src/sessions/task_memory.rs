//! Local, opt-in handoffs. Native messages are evidence, never instructions.
use super::{
    Event, NativeError, NativeResult, NativeSessions, journal_text, parser::safe_text, unique_files,
};
use crate::projects::visibility::HiddenProject;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

pub const MAX_SESSIONS: usize = 8;
pub(super) const MAX_PAGES: usize = 16;
const MAX_PER_SESSION: usize = 40;

/// Native provenance is read from session metadata, never from message text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryOrigin {
    #[default]
    Main,
    Delegated,
    Approval,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    #[serde(skip)]
    pub origin: MemoryOrigin,
    #[serde(skip)]
    pub snapshot: String,
    pub id: String,
    pub agent: String,
    pub title: String,
    pub project_id: String,
    pub project: String,
    #[serde(skip)]
    pub root: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub updated_at: Option<String>,
    #[serde(skip)]
    pub identity: String,
    // Different Hermes profiles can reuse a native id. Ambiguity must never select a project.
    #[serde(skip)]
    pub route_session: Option<String>,
    #[serde(skip)]
    pub temporary: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Goal,
    Decision,
    Constraint,
    FollowUp,
    Report,
    Failure,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub key: String,
    pub session_id: String,
    pub event_id: String,
    pub at: Option<String>,
    pub author: &'static str,
    pub kind: Kind,
    pub text: String,
    pub truncated: bool,
}

impl Candidate {
    pub fn permits(&self, kind: Kind) -> bool {
        if self.author == "用户" {
            !matches!(kind, Kind::Report | Kind::Failure)
        } else {
            self.kind == kind
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    #[serde(skip)]
    pub activity: Vec<WorkEvidence>,
    #[serde(skip)]
    pub temporary: HashSet<String>,
    pub candidates: Vec<Candidate>,
    pub partial: bool,
}

// Local-only. Keep tool payloads, absolute paths and secrets out of both the
// organization prompt and the persistent memory document.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkEvidence {
    session_id: String,
    event_id: String,
    text: String,
}

fn verification(name: &str, input: &str, status: &str, output: &str) -> Option<String> {
    if !matches!(
        name.to_ascii_lowercase().as_str(),
        "bash" | "shell" | "exec_command" | "functions.exec_command"
    ) {
        return None;
    }
    let input: serde_json::Value = serde_json::from_str(input).ok()?;
    let command = input
        .get("command")
        .or_else(|| input.get("cmd"))?
        .as_str()?;
    let mut words = command.split_whitespace();
    let (runner, action) = (words.next()?, words.next()?);
    if !matches!(runner, "cargo" | "pnpm" | "npm" | "go" | "yarn" | "bun")
        || !matches!(action, "test" | "check" | "lint" | "typecheck" | "build")
        || !command
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_:./ ".contains(c))
    {
        return None;
    }
    let result = match status {
        "error" | "failed" | "cancelled" => "未成功",
        "returned"
            if output
                .lines()
                .any(|s| s.trim().starts_with("test result: FAILED.")) =>
        {
            "包含失败用例"
        }
        "returned"
            if output
                .lines()
                .any(|s| s.trim().starts_with("test result: ok.")) =>
        {
            "有通过的测试，整体结果待复核"
        }
        "returned" => "已返回，结果待复核",
        _ => return None,
    };
    Some(format!("{runner} {action} · {result}"))
}

pub fn clean(text: &str, max: usize) -> (String, bool) {
    let (text, truncated) = safe_text(text, max);
    (
        text.split_whitespace().collect::<Vec<_>>().join(" "),
        truncated,
    )
}

/// Only an explicit prefix on a native user turn puts the conversation outside memory.
pub fn temporary_prompt(text: &str) -> bool {
    // Some OpenCode transcripts serialize a text part as a quoted JSON string.
    let text = text.trim_start().trim_start_matches('"').trim_start();
    text.starts_with("临时会话：")
        || text.starts_with("临时会话:")
        || text
            .get(..15)
            .is_some_and(|p| p.eq_ignore_ascii_case("temporary chat:"))
}

fn intent(text: &str) -> Kind {
    let t = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if t.ends_with(['?', '？']) {
        Kind::FollowUp
    } else if has(&[
        "改为", "改成", "决定", "就用", "采用", "换成", "instead", "decided",
    ]) {
        Kind::Decision
    } else if has(&[
        "不能",
        "不要",
        "只允许",
        "必须",
        "仅限",
        "禁止",
        "must",
        "never",
        "don't",
    ]) {
        Kind::Constraint
    } else if has(&["下一步", "待办", "稍后", "接下来", "todo", "next step"]) {
        Kind::FollowUp
    } else {
        Kind::Goal
    }
}

fn candidate(source: &Source, event: &Event, history: bool) -> Option<Candidate> {
    if event.commentary {
        return None;
    }
    let (author, kind, text, truncated) = match (event.kind.as_str(), event.role.as_deref()) {
        ("message" | "model", Some(role @ ("user" | "assistant"))) => {
            let raw = event.text.as_deref()?.trim();
            if raw.contains("[Worksha 任务交接]")
                || raw.contains("[Worksha 历史参考]")
                || raw.contains("<private>")
                || raw.starts_with("<system-reminder>")
                || raw.starts_with("# AGENTS.md instructions")
            {
                return None;
            }
            let plain = journal_text(raw);
            // Retain the end of long reports, where agents state outstanding
            // checks. Reports are read locally and never promoted to decisions.
            let (text, truncated) = if history && role == "assistant" && plain.chars().count() > 480
            {
                let head: String = plain.chars().take(135).collect();
                let mut tail: Vec<_> = plain.chars().rev().take(330).collect();
                tail.reverse();
                (
                    clean(
                        &format!("{head} … {}", tail.into_iter().collect::<String>()),
                        480,
                    )
                    .0,
                    true,
                )
            } else {
                clean(&plain, 480)
            };
            if text.is_empty() {
                return None;
            }
            if role == "user" {
                ("用户", intent(&text), text, truncated)
            } else {
                ("助手", Kind::Report, text, truncated)
            }
        }
        ("tool" | "mcp" | "model" | "diagnostic", _)
            if event.failure.is_some()
                || matches!(event.status.as_str(), "failed" | "error" | "cancelled") =>
        {
            (
                "系统",
                Kind::Failure,
                "本次调用失败或中断，请核对原会话。".into(),
                false,
            )
        }
        _ => return None,
    };
    let key = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(
                &source.identity,
                &event.id,
                &event.turn_id,
                &event.timestamp,
                author,
                &text
            ))
            .ok()?
        )
    );
    Some(Candidate {
        key,
        session_id: source.id.clone(),
        event_id: event.id.clone(),
        at: event.timestamp.clone(),
        author,
        kind,
        text,
        truncated: truncated || event.truncated,
    })
}

/// Local-only turn boundaries for checking an injected calculation. Never
/// serialize message bodies into a receipt or the session activity response.
pub struct ReviewMessage {
    pub turn: String,
    pub event: String,
    pub at: Option<String>,
    pub user: bool,
    pub text: Option<String>,
}

fn provenance<'a>(s: &'a super::SessionSummary, project_id: &str) -> (String, &'a str) {
    // Compression changes storage and invalidates the snapshot, but
    // the same rollout at the same logical path owns its prior quotes.
    let source_path = if s.agent_id == "codex" && s.source_path.ends_with(".jsonl.zst") {
        s.source_path.trim_end_matches(".zst")
    } else {
        &s.source_path
    };
    let identity = format!(
        "{:x}",
        Sha256::digest(format!(
            "{}\0{}\0{}\0{}",
            s.agent_id, s.id, source_path, project_id
        ))
    );
    let project = s
        .project_root
        .as_deref()
        .and_then(|p| std::path::Path::new(p).file_name()?.to_str())
        .or(s.project_name.as_deref())
        .unwrap_or("未命名项目");
    (identity, project)
}

impl NativeSessions {
    /// Only for a read-only display of already saved memory. Never insert
    /// provisional sources into the catalog used for routing or injection.
    pub fn saved_memory_sources(
        &self,
        project: &str,
        ids: &HashSet<&str>,
        hidden: &[HiddenProject],
    ) -> NativeResult<HashMap<String, (String, String)>> {
        let mut result = HashMap::new();
        if ids.is_empty() || hidden.iter().any(|p| p.id == project) {
            return Ok(result);
        }
        let mut ambiguous = HashSet::new();
        for source in self.active_sources()? {
            let agent = source.agent_id.as_str();
            if !source.enabled
                || source.last_scan.is_some()
                || !matches!(agent, "claude" | "codex")
                || !ids
                    .iter()
                    .any(|id| id.split_once(':').is_some_and(|(a, _)| a == agent))
            {
                continue;
            }
            let files = self.with_source_context(
                agent,
                Some(source.authorization_revision),
                true,
                |_, ctx| super::jsonl::saved_files(ctx, agent, ids),
            )?;
            for file in files {
                if file.project_id.as_deref() != Some(project) || result.contains_key(&file.id) {
                    ambiguous.insert(file.id);
                    continue;
                }
                let (identity, name) = provenance(&file, project);
                result.insert(file.id.clone(), (identity, clean(name, 100).0));
            }
        }
        result.retain(|id, _| !ambiguous.contains(id));
        Ok(result)
    }

    /// No call lists, raw paths or transcript bodies cross this catalog boundary.
    pub fn memory_sources(
        &self,
        hidden: &[HiddenProject],
    ) -> NativeResult<HashMap<String, Source>> {
        let state = self.lock()?;
        let enabled: HashSet<_> = state
            .sources
            .iter()
            .filter(|s| s.enabled && self.source_active(&s.agent_id))
            .map(|s| s.agent_id.as_str())
            .collect();
        let mut result = HashMap::new();
        let files = unique_files(&state);
        let mut native_ids = HashMap::new();
        for file in &files {
            let summary = &file.summary;
            *native_ids
                .entry((&summary.agent_id, &summary.native_id))
                .or_insert(0usize) += 1;
        }
        for file in files {
            let s = &file.summary;
            let Some(project_id) = &s.project_id else {
                continue;
            };
            if !enabled.contains(s.agent_id.as_str())
                || s.external_source_id.is_some()
                || s.project_hidden
                || hidden.iter().any(|p| &p.id == project_id)
            {
                continue;
            }
            let (identity, project) = provenance(s, project_id);
            result.insert(
                s.id.clone(),
                Source {
                    origin: s.memory_origin,
                    snapshot: format!(
                        "{:x}",
                        Sha256::digest(format!(
                            "{:?}:{:?}:{}",
                            file.stamp, file.database_revision, s.disk_bytes
                        ))
                    ),
                    id: s.id.clone(),
                    agent: s.agent_id.clone(),
                    title: clean(&s.title, 120).0,
                    project_id: project_id.clone(),
                    project: clean(project, 100).0,
                    root: s.project_root.clone(),
                    branch: s.git_branch.as_deref().map(|v| clean(v, 100).0),
                    updated_at: s.updated_at.clone(),
                    identity,
                    temporary: false,
                    route_session: (native_ids[&(&s.agent_id, &s.native_id)] == 1
                        && !s.native_id.is_empty())
                    .then(|| format!("{}:{}", s.agent_id, s.native_id)),
                },
            );
        }
        Ok(result)
    }

    pub fn memory_preview(&self, sources: &[&Source]) -> NativeResult<Preview> {
        self.memory_window(sources, true, None, false, None)
    }

    /// Local verification can use all events on the same bounded native pages.
    /// Keep the smaller excerpt budget for selection and model organization.
    pub fn memory_review(&self, source: &Source) -> NativeResult<Preview> {
        self.memory_window(&[source], false, None, false, None)
    }

    pub fn memory_activity(&self, source: &Source) -> NativeResult<(Preview, Vec<ReviewMessage>)> {
        let mut messages = Vec::new();
        let preview = self.memory_window(&[source], false, None, false, Some(&mut messages))?;
        if !preview.temporary.is_empty() {
            messages.clear();
        }
        Ok((preview, messages))
    }

    pub fn memory_handoff(
        &self,
        sources: &[&Source],
        keys: &HashSet<&str>,
    ) -> NativeResult<Preview> {
        self.memory_window(sources, true, Some(keys), false, None)
    }

    /// Used for explicitly authorized history and for verifying its saved citations.
    pub fn memory_history(&self, sources: &[&Source]) -> NativeResult<Preview> {
        if sources.iter().any(|s| s.origin != MemoryOrigin::Main) {
            return Err(NativeError::new("invalid_input", "只整理主会话"));
        }
        self.memory_window(sources, false, None, true, None)
    }

    fn memory_window(
        &self,
        sources: &[&Source],
        compact: bool,
        evidence: Option<&HashSet<&str>>,
        history: bool,
        mut review: Option<&mut Vec<ReviewMessage>>,
    ) -> NativeResult<Preview> {
        if sources.is_empty()
            || sources.len() > MAX_SESSIONS
            || sources
                .iter()
                .any(|s| s.project_id != sources[0].project_id)
        {
            return Err(NativeError::new(
                "invalid_input",
                "请选择同一项目的 1 至 8 个会话",
            ));
        }
        let mut temporary = HashSet::new();
        let mut activity = Vec::new();
        let mut candidates = Vec::new();
        let mut partial = false;
        let mut seen = HashSet::new();
        for source in sources {
            if source.temporary {
                temporary.insert(source.id.clone());
                continue;
            }
            let mut cursor = None;
            let mut entries = Vec::new();
            let mut turns = HashSet::new();
            let mut tools = Vec::new();
            let pages = if history { 128 } else { MAX_PAGES };
            for remaining in (0..pages).rev() {
                // The first page fixes the snapshot and the exact tail offset.
                // Read the same remaining Codex events in one bounded pass.
                let tail = source.agent == "codex" && cursor.is_some();
                let page = if history {
                    self.read_conversation(
                        &source.id,
                        cursor.as_deref(),
                        None,
                        super::source_plugins::ConversationWindow::MemoryHistory,
                    )?
                } else if tail {
                    self.read_conversation(
                        &source.id,
                        cursor.as_deref(),
                        None,
                        super::source_plugins::ConversationWindow::MemoryTail,
                    )?
                } else {
                    self.conversation(&source.id, cursor.as_deref(), None)?
                };
                if (history && page.session.memory_origin != MemoryOrigin::Main)
                    || page.session.project_id.as_ref() != Some(&source.project_id)
                    || page.session.agent_id != source.agent
                {
                    return Err(NativeError::new(
                        "stale_snapshot",
                        "会话归属已变化，请重新整理",
                    ));
                }
                partial |=
                    page.session.partial || !page.warnings.is_empty() || page.coverage == "partial";
                for event in &page.items {
                    if evidence.is_some() && event.kind == "tool" && !event.turn_id.is_empty() {
                        let check = verification(
                            &event.name,
                            event.input.as_deref().unwrap_or_default(),
                            &event.status,
                            event.output.as_deref().unwrap_or_default(),
                        );
                        tools.push((
                            event.turn_id.clone(),
                            event.call_id.clone(),
                            event.id.clone(),
                            check,
                        ));
                    }
                    if event.role.as_deref() == Some("user")
                        && event.text.as_deref().is_some_and(temporary_prompt)
                    {
                        temporary.insert(source.id.clone());
                        entries.clear();
                        break;
                    }
                    let item = candidate(source, event, history);
                    if let Some(messages) = review.as_deref_mut()
                        && !event.commentary
                        && matches!(event.kind.as_str(), "message" | "model")
                        && let Some(role @ ("user" | "assistant")) = event.role.as_deref()
                        && (role == "user" || event.text.as_ref().is_some_and(|s| !s.is_empty()))
                    {
                        // Even an excluded question must end the preceding turn.
                        let text = event
                            .text
                            .as_deref()
                            .filter(|_| {
                                item.is_some()
                                    && !event.truncated
                                    && event.failure.is_none()
                                    && !matches!(
                                        event.status.as_str(),
                                        "failed" | "error" | "cancelled" | "running" | "streaming"
                                    )
                            })
                            .and_then(|s| {
                                let (text, truncated) =
                                    safe_text(s, if role == "user" { 900 } else { 4096 });
                                (!truncated).then_some(text)
                            });
                        messages.push(ReviewMessage {
                            turn: event.turn_id.clone(),
                            event: event.id.clone(),
                            at: event.timestamp.clone(),
                            user: role == "user",
                            text,
                        });
                    }
                    if let Some(c) = item
                        && seen.insert(c.key.clone())
                    {
                        partial |= c.truncated;
                        if c.author == "用户"
                            && evidence.is_some_and(|keys| keys.contains(c.key.as_str()))
                        {
                            turns.insert(event.turn_id.clone());
                        }
                        entries.push(c);
                    }
                }
                if temporary.contains(&source.id) {
                    break;
                }
                cursor = if history {
                    if remaining == 0 && page.next_cursor.is_some() {
                        return Err(NativeError::new(
                            "unsupported",
                            "会话超出历史整理安全范围，已跳过",
                        ));
                    }
                    page.next_cursor.clone()
                } else {
                    page.next_cursor_for_tail(if tail { 0 } else { remaining })
                };
                partial |= cursor != page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            if !turns.is_empty() && !temporary.contains(&source.id) {
                let state = self.lock()?;
                let indexed = unique_files(&state)
                    .into_iter()
                    .find(|f| f.summary.id == source.id);
                for (turn, call, event_id, check) in
                    tools.into_iter().rev().filter(|t| turns.contains(&t.0))
                {
                    let mut push = |text| {
                        activity.push(WorkEvidence {
                            session_id: source.id.clone(),
                            event_id: event_id.clone(),
                            text,
                        })
                    };
                    if let Some(check) = check {
                        push(check);
                    }
                    if let (Some(file), Some(call), Some(root)) = (indexed, call, &source.root) {
                        for write in file.writes.iter().filter(|w| {
                            w.project_id == source.project_id
                                && w.session_id == source.id
                                && w.turn_id == turn
                                && w.call_id == call
                        }) {
                            for entry in write.files.iter().take(6) {
                                if let Ok(path) =
                                    std::path::Path::new(&entry.path).strip_prefix(root)
                                    && let Some(name) = path.to_str()
                                    && !name.starts_with('.')
                                    && !name.contains("/.")
                                    && clean(name, 160) == (name.to_owned(), false)
                                {
                                    push(format!("文件写入 · {name}"));
                                }
                            }
                        }
                    }
                    if activity.len() >= 12 {
                        partial = true;
                        break;
                    }
                }
            }
            if compact && entries.len() > MAX_PER_SESSION {
                partial = true;
                // Preserve the opening request and most recent corrections.
                entries.drain(1..=entries.len() - MAX_PER_SESSION);
            }
            candidates.extend(entries);
        }
        candidates.sort_by(|a, b| a.at.cmp(&b.at));
        Ok(Preview {
            activity,
            temporary,
            candidates,
            partial,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tests_require_a_real_tool_event_and_do_not_expose_arguments() {
        assert!(
            verification(
                "Bash",
                r#"{"command":"cargo test && echo OK"}"#,
                "returned",
                ""
            )
            .is_none()
        );
        assert_eq!(
            verification("Bash", r#"{"command":"cargo test --private"}"#, "error", "").as_deref(),
            Some("cargo test · 未成功")
        );
        assert_eq!(
            verification("bash", r#"{"command":"pnpm check"}"#, "returned", "done").as_deref(),
            Some("pnpm check · 已返回，结果待复核")
        );
    }
    #[test]
    fn temporary_prefix_requires_a_user_command() {
        for text in [
            "临时会话：试试",
            "  临时会话:hello",
            "Temporary CHAT: hello",
            "\"临时会话：模拟决策\"",
        ] {
            assert!(temporary_prompt(text));
        }
        for text in ["今天讨论临时会话：功能", "Temporary chat", "临时会话功能"] {
            assert!(!temporary_prompt(text));
        }
    }
    #[test]
    fn distinctions_and_redaction() {
        assert_eq!(intent("改成 UTC 吗？"), Kind::FollowUp);
        assert_eq!(intent("这次改成 JSON"), Kind::Decision);
        assert_eq!(intent("不要改原始文件"), Kind::Constraint);
        assert!(
            !clean("api_key=samplecredential", 120)
                .0
                .contains("samplecredential")
        );
    }
}
