//! Local, opt-in handoffs. Native messages are evidence, never instructions.
use super::{
    Event, NativeError, NativeResult, NativeSessions, journal_text, parser::safe_text, unique_files,
};
use crate::projects::visibility::HiddenProject;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

pub const MAX_SESSIONS: usize = 8;
const MAX_PAGES: usize = 16;
const MAX_PER_SESSION: usize = 40;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: String,
    pub agent: String,
    pub title: String,
    pub project_id: String,
    pub project: String,
    pub updated_at: Option<String>,
    #[serde(skip)]
    pub identity: String,
    // Different Hermes profiles can reuse a native id. Ambiguity must never select a project.
    #[serde(skip)]
    pub route_session: Option<String>,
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
    pub candidates: Vec<Candidate>,
    pub partial: bool,
}

pub fn clean(text: &str, max: usize) -> (String, bool) {
    let (text, truncated) = safe_text(text, max);
    (
        text.split_whitespace().collect::<Vec<_>>().join(" "),
        truncated,
    )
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

fn candidate(source: &Source, event: &Event) -> Option<Candidate> {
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
            let (text, truncated) = clean(&journal_text(raw), 480);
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

impl NativeSessions {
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
            let identity = format!(
                "{:x}",
                Sha256::digest(format!(
                    "{}\0{}\0{}\0{}",
                    s.agent_id, s.id, s.source_path, project_id
                ))
            );
            let project = s
                .project_root
                .as_deref()
                .and_then(|p| std::path::Path::new(p).file_name()?.to_str())
                .or(s.project_name.as_deref())
                .unwrap_or("未命名项目");
            result.insert(
                s.id.clone(),
                Source {
                    id: s.id.clone(),
                    agent: s.agent_id.clone(),
                    title: clean(&s.title, 120).0,
                    project_id: project_id.clone(),
                    project: clean(project, 100).0,
                    updated_at: s.updated_at.clone(),
                    identity,
                    route_session: (native_ids[&(&s.agent_id, &s.native_id)] == 1
                        && !s.native_id.is_empty())
                    .then(|| format!("{}:{}", s.agent_id, s.native_id)),
                },
            );
        }
        Ok(result)
    }

    pub fn memory_preview(&self, sources: &[&Source]) -> NativeResult<Preview> {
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
        let mut candidates = Vec::new();
        let mut partial = false;
        let mut seen = HashSet::new();
        for source in sources {
            let mut cursor = None;
            let mut entries = Vec::new();
            for remaining in (0..MAX_PAGES).rev() {
                let page = self.conversation(&source.id, cursor.as_deref(), None)?;
                if page.session.project_id.as_ref() != Some(&source.project_id)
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
                    if let Some(c) = candidate(source, event)
                        && seen.insert(c.key.clone())
                    {
                        partial |= c.truncated;
                        entries.push(c);
                    }
                }
                cursor = page.next_cursor_for_tail(remaining);
                partial |= cursor != page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            if entries.len() > MAX_PER_SESSION {
                partial = true;
                // Preserve the opening request and most recent corrections.
                entries.drain(1..=entries.len() - MAX_PER_SESSION);
            }
            candidates.extend(entries);
        }
        candidates.sort_by(|a, b| a.at.cmp(&b.at));
        Ok(Preview {
            candidates,
            partial,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
