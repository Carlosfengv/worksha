use serde_json::Value;

pub(super) fn claude_phase(v: &Value, tool_names: &[String]) -> Option<(&'static str, String)> {
    let content = &v["message"]["content"];
    let tool = content
        .as_array()
        .and_then(|a| a.iter().find(|c| c["type"] == "tool_use"));
    if v["isApiErrorMessage"] == true || (v["type"] == "system" && v["subtype"] == "api_error") {
        Some(("error", "原生 API 调用报告异常；详情见会话".into()))
    } else if v["type"] == "user"
        && v["interruptedMessageId"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    {
        Some(("cancelled", "本轮已中止".into()))
    } else if v["type"] == "assistant" && v["message"]["model"] == "<synthetic>" {
        None
    } else if v["type"] == "assistant" {
        Some(if tool.is_some() {
            (
                "tool_requested",
                format!("已提出调用：{}", tool_names.join("、")),
            )
        } else if content.as_array().is_some_and(|parts| {
            parts.iter().any(|p| p["type"] == "thinking")
                && !parts.iter().any(|p| {
                    p["type"] == "text" && p["text"].as_str().is_some_and(|s| !s.trim().is_empty())
                })
        }) {
            ("thinking", "收到原生思考进度".into())
        } else {
            ("reply_recorded", "收到模型回复".into())
        })
    } else if v["type"] == "user"
        && content
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c["type"] == "tool_result"))
    {
        Some((
            "tool_returned",
            if tool_names.is_empty() {
                "工具结果已记录".into()
            } else {
                format!("工具已返回：{}", tool_names.join("、"))
            },
        ))
    } else if v["type"] == "user" {
        Some(("processing", "收到新的用户消息".into()))
    } else if v["type"] == "system" && v["subtype"] == "turn_duration" {
        Some(("waiting_input", "本轮已完成，等待输入".into()))
    } else {
        None
    }
}
