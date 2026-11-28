use super::{NativeActivity, Tail};
use crate::sessions::activity_performance::MessageUsage;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::HashMap;

pub(super) fn record_token_usage(
    tail: &mut Tail,
    database_recent: &mut HashMap<String, NativeActivity>,
    v: &Value,
    p: &Value,
    id: &str,
) {
    if let Some(turn) = p["turn_id"].as_str()
        && let Some(usage) = MessageUsage::codex(v, id, turn)
    {
        if tail.message_usages.len() >= 128 && !tail.message_usages.contains_key(turn) {
            let oldest = tail
                .message_usages
                .iter()
                .min_by_key(|(_, value)| &value.at)
                .map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                tail.message_usages.remove(&oldest);
            }
        }
        let mut previous = tail.message_usages.get(turn).cloned();
        MessageUsage::merge(&mut previous, Some(usage.clone()));
        if let Some(previous) = previous {
            tail.message_usages.insert(turn.into(), previous);
        }
        for activity in database_recent.values_mut().chain(tail.activity.iter_mut()) {
            if activity.session_id == format!("codex:{id}") && activity.message_id() == Some(turn) {
                MessageUsage::merge(&mut activity.message_usage, Some(usage.clone()));
            }
        }
    }
}

pub(super) fn update_exec_evidence(
    tail: &mut Tail,
    v: &Value,
    p: &Value,
    ts: DateTime<Utc>,
    declared_client: &Option<Option<String>>,
) -> bool {
    // Exec identifies this turn, unlike the Session creator. Keep the
    // proof in the live tail; context and history retain their own identity.
    if tail
        .activity
        .as_ref()
        .is_some_and(|a| a.event_at > ts.to_rfc3339())
    {
        return false;
    }
    let turn = p["turn_id"]
        .as_str()
        .or_else(|| p["internal_chat_message_metadata_passthrough"]["turn_id"].as_str());
    if turn.is_some_and(|id| tail.exec_turn_id.as_deref() != Some(id)) {
        tail.exec_turn_id = None;
    }
    if v["type"] == "event_msg" && p["type"] == "task_started" {
        tail.exec_turn_id = exec_turn_id(p).map(str::to_owned);
    }
    let exec_evidence = tail.exec_turn_id.is_some()
        && tail.exec_turn_id.as_deref() == turn.or(tail.turn_id.as_deref());
    if declared_client
        .as_ref()
        .is_some_and(|id| id.as_deref() != Some("codex-cli"))
    {
        tail.exec_turn_id = None;
    }
    exec_evidence
}

pub(super) fn codex_phase(v: &Value, p: &Value, has_input: bool) -> Option<(&'static str, String)> {
    match (
        v["type"].as_str().unwrap_or(""),
        p["type"].as_str().unwrap_or(""),
    ) {
        _ if has_input => Some(("processing", "收到原生消息输入".into())),
        ("event_msg", "task_started") => Some(("processing", "本轮任务已开始".to_string())),
        ("event_msg", "error" | "stream_error" | "turn_failed") => Some((
            "error",
            "原生调用报告异常；详情见会话，最终结果以原生记录为准".into(),
        )),
        ("event_msg", "task_complete") if !p["error"].is_null() => {
            Some(("error", "本轮未成功完成".into()))
        }
        ("event_msg", "task_complete") => Some(("waiting_input", "本轮已完成，等待输入".into())),
        ("event_msg", "turn_aborted") => Some(("cancelled", "本轮已中止".into())),
        ("event_msg", "item_completed")
            if ["CommandExecution", "McpToolCall", "FileChange", "Extension"]
                .contains(&p["item"]["type"].as_str().unwrap_or("")) =>
        {
            Some((
                "tool_returned",
                format!("{}已返回", p["item"]["type"].as_str().unwrap_or("工具")),
            ))
        }
        ("event_msg", "item_completed") if p["item"]["type"] == "Reasoning" => {
            Some(("thinking", "收到原生推理进度".into()))
        }
        ("response_item", "reasoning") => Some(("thinking", "收到原生推理进度".into())),
        ("event_msg", "item_completed")
            if p["item"]["type"] == "AgentMessage" && p["item"]["phase"] == "commentary" =>
        {
            Some(("processing", "已记录进度回复".into()))
        }
        ("response_item", "message") if p["role"] == "assistant" && p["phase"] == "commentary" => {
            Some(("processing", "已记录进度回复".into()))
        }
        ("response_item", "function_call" | "custom_tool_call") => Some((
            "tool_requested",
            format!("已提出调用：{}", p["name"].as_str().unwrap_or("工具")),
        )),
        ("response_item", "function_call_output" | "custom_tool_call_output") => {
            Some(("tool_returned", "工具结果已记录".into()))
        }
        ("response_item", "message") if p["role"] == "assistant" => {
            Some(("reply_recorded", "收到模型回复".into()))
        }
        _ => None,
    }
}

// Only the exact root exec-turn marker observed in native CLI output is supported.
// Composer, Session originator, subagent triggers and partial metadata are insufficient.
pub(super) fn exec_turn_id(payload: &Value) -> Option<&str> {
    let id = payload["turn_id"].as_str()?;
    let evidence = &payload["turn_attribution"];
    (!id.is_empty()
        && id.len() <= 512
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        && evidence["turn_trigger"] == "exec"
        && evidence["turn_id"] == id
        && evidence["root_turn_id"] == id
        && payload["root_turn_id"] == id
        && evidence.get("parent_turn_id").is_some_and(Value::is_null)
        && evidence
            .get("initiating_agent_path")
            .is_some_and(Value::is_null))
    .then_some(id)
}
