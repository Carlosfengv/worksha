use super::NativeActivity;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

/// Bounded metadata for one observed turn. Correlation IDs stay inside the reader.
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivitySpan {
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    #[serde(deserialize_with = "crate::sessions::storage::snapshot::label")]
    pub phase: crate::sessions::CachedLabel,
    pub tool: Option<String>,
    pub returned: bool,
    #[serde(skip)]
    call: Option<String>,
}

impl ActivitySpan {
    pub(in crate::sessions) fn new(
        start_ms: i64,
        phase: &'static str,
        tool: Option<String>,
    ) -> Self {
        Self {
            start_ms,
            phase,
            tool,
            end_ms: None,
            returned: false,
            call: None,
        }
    }

    pub(in crate::sessions) fn push(self, spans: &mut Vec<Self>) {
        if spans.len() == 32 {
            spans.remove(0);
        }
        spans.push(self);
    }
}

impl NativeActivity {
    pub fn note_approval(&mut self, tool: &str, start: i64, end: Option<i64>) {
        // A permission prompt can overlap a reported tool lifetime. Split only
        // one unambiguous match and preserve any parallel, unrelated work.
        let mut matching = self.spans.iter_mut().filter(|s| {
            s.start_ms <= start
                && s.end_ms.is_none_or(|at| at > start)
                && (s.phase == "processing"
                    || s.tool.as_ref().is_some_and(|name| {
                        name.eq_ignore_ascii_case(tool) || (tool == "edit" && name == "Write")
                    }))
        });
        if let Some(span) = matching.next()
            && matching.next().is_none()
        {
            let mut after = span.clone();
            span.end_ms = Some(start);
            span.returned = false;
            if let Some(at) = end
                && after.end_ms.is_none_or(|t| t > at)
            {
                after.start_ms = at;
                after.push(&mut self.spans);
            }
        }
        let mut approval = ActivitySpan::new(start, "waiting_approval", Some(tool.into()));
        approval.end_ms = end;
        approval.push(&mut self.spans);
    }
}

pub(super) fn observe_tools<'a>(
    agent: &str,
    v: &'a Value,
    pending: &mut HashMap<String, String>,
) -> (Vec<String>, Vec<&'a str>) {
    let p = &v["payload"];
    let mut tool_names = Vec::new();
    let mut remember = |id: &str, name: &str| {
        let name = crate::sessions::parser::safe_text(name, 100).0;
        if !name.is_empty() && !tool_names.contains(&name) {
            tool_names.push(name.clone());
        }
        if !id.is_empty() && id.len() <= 512 {
            if pending.len() >= 32 {
                pending.clear();
            }
            pending.insert(id.into(), name);
        }
    };
    if agent == "codex"
        && matches!(
            p["type"].as_str(),
            Some("function_call" | "custom_tool_call")
        )
    {
        remember(
            p["call_id"].as_str().unwrap_or(""),
            p["name"].as_str().unwrap_or("工具"),
        );
    } else if agent == "claude"
        && v["type"] == "assistant"
        && v["message"]["model"] != "<synthetic>"
        && let Some(parts) = v["message"]["content"].as_array()
    {
        for part in parts.iter().filter(|p| p["type"] == "tool_use").take(8) {
            remember(
                part["id"].as_str().unwrap_or(""),
                part["name"].as_str().unwrap_or("工具"),
            );
        }
    }
    let mut returned_ids = Vec::new();
    if tool_names.is_empty()
        && (agent == "claude"
            || matches!(
                p["type"].as_str(),
                Some("function_call_output" | "custom_tool_call_output" | "item_completed")
            ))
    {
        let ids = if agent == "claude" {
            v["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["type"] == "tool_result")
                .filter_map(|p| p["tool_use_id"].as_str())
                .take(8)
                .collect::<Vec<_>>()
        } else {
            vec![
                p["call_id"]
                    .as_str()
                    .or_else(|| p["item"]["id"].as_str())
                    .unwrap_or(""),
            ]
        };
        for id in ids {
            if let Some(name) = pending.remove(id) {
                returned_ids.push(id);
                if !tool_names.contains(&name) {
                    tool_names.push(name);
                }
            }
        }
    }
    (tool_names, returned_ids)
}

pub(in crate::sessions) fn index_event(
    agent: &str,
    value: &Value,
    at: i64,
    has_input: bool,
    pending: &mut HashMap<String, String>,
    spans: &mut Vec<ActivitySpan>,
) {
    let (tools, returned) = observe_tools(agent, value, pending);
    let phase = match agent {
        "codex" => super::events_codex::codex_phase(value, &value["payload"], has_input),
        "claude" => super::events_claude::claude_phase(value, &tools),
        _ => None,
    };
    if let Some((phase, _)) = phase {
        if matches!(phase, "waiting_input" | "cancelled" | "error") {
            pending.clear();
        }
        advance(spans, at, phase, pending, &returned);
    }
}

/// A JSONL tool request proves that a result is outstanding, not that the
/// runtime has started execution. Pair by native ID, including same-name calls.
pub(super) fn advance(
    spans: &mut Vec<ActivitySpan>,
    at: i64,
    phase: &'static str,
    pending: &HashMap<String, String>,
    returned: &[&str],
) {
    let mut continuing = false;
    for span in spans.iter_mut().filter(|s| s.end_ms.is_none()) {
        if let Some(id) = &span.call {
            if pending.contains_key(id) {
                continue;
            }
            span.returned = phase == "tool_returned" && returned.contains(&id.as_str());
        } else if span.phase == phase {
            continuing = true;
            continue;
        }
        span.end_ms = Some(at);
    }
    if phase == "tool_requested" {
        let mut calls = pending.iter().collect::<Vec<_>>();
        calls.sort_by_key(|(id, _)| *id);
        for (id, name) in calls {
            if !spans
                .iter()
                .any(|s| s.call.as_ref() == Some(id) && s.end_ms.is_none())
            {
                let mut span = ActivitySpan::new(at, phase, Some(name.clone()));
                span.call = Some(id.clone());
                span.push(spans);
            }
        }
    } else if phase == "tool_returned" && pending.is_empty() {
        // The last result closes the tool, not the user turn. Preserve this
        // interval for replay even when the next model request starts later.
        ActivitySpan::new(at, "processing", None).push(spans);
    } else if !continuing && matches!(phase, "processing" | "thinking" | "streaming") {
        ActivitySpan::new(at, phase, None).push(spans);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_identical_tools_return_independently_and_hide_ids() {
        let mut calls = HashMap::from([
            ("private-id-a".to_owned(), "Read".to_owned()),
            ("private-id-b".to_owned(), "Read".to_owned()),
        ]);
        let mut spans = Vec::new();
        advance(&mut spans, 20, "tool_requested", &calls, &[]);
        calls.remove("private-id-b");
        advance(&mut spans, 40, "tool_returned", &calls, &["private-id-b"]);
        assert_eq!(spans.len(), 2);
        assert!(spans[0].end_ms.is_none());
        assert_eq!(spans[1].end_ms, Some(40));
        assert!(spans[1].returned);
        advance(&mut spans, 50, "cancelled", &HashMap::new(), &[]);
        assert!(!spans[0].returned);
        assert!(
            !serde_json::to_string(&spans)
                .unwrap()
                .contains("private-id")
        );
    }

    #[test]
    fn approval_splits_only_the_waiting_tool_and_preserves_the_result() {
        let mut row = NativeActivity::default();
        let mut pending = ActivitySpan::new(10, "tool_requested", Some("Bash".into()));
        pending.returned = true;
        pending.end_ms = Some(60);
        pending.push(&mut row.spans);
        row.note_approval("bash", 20, Some(40));
        assert_eq!(row.spans.len(), 3);
        assert_eq!(row.spans[0].end_ms, Some(20));
        assert!(!row.spans[0].returned);
        assert_eq!(row.spans[1].start_ms, 40);
        assert!(row.spans[1].returned);
        assert_eq!(row.spans[2].phase, "waiting_approval");
    }
}
