use super::*;

pub(super) fn read(dir: &Path) -> Result<Session> {
    let m = json_file(&dir.join("summary.json"))?;
    let name = dir
        .file_name()
        .and_then(|p| p.to_str())
        .filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
        .ok_or(fail("invalid_record"))?;
    let project = m
        .pointer("/info/cwd")
        .or_else(|| m.get("cwd"))
        .and_then(Value::as_str);
    let raw_title = ["title", "generated_title", "session_summary"]
        .into_iter()
        .find_map(|field| {
            m[field]
                .as_str()
                .filter(|v| clean_title(Some(v), name).is_some())
        });
    let mut s = Session::from_meta(
        name,
        raw_title,
        project,
        iso(&m["created_at"]),
        iso(&m["updated_at"]),
    );
    s.model = clean_model(m["current_model_id"].as_str());
    let sig = match json_file(&dir.join("signals.json")) {
        Ok(v) => v,
        Err(_) => {
            s.partial = true;
            Value::Null
        }
    };
    s.usage = usage(sig.get("usage").unwrap_or(&sig));
    let Some(bytes) = files::read_protected(&dir.join("updates.jsonl"))
        .ok()
        .and_then(|f| f.bytes)
    else {
        s.partial = true;
        return Ok(s);
    };
    let mut chunk: Option<(String, String, String, Option<String>, usize)> = None;
    let flush =
        |s: &mut Session, chunk: &mut Option<(String, String, String, Option<String>, usize)>| {
            if let Some((role, kind, mut text, at, i)) = chunk.take() {
                if role == "user" && kind == "message" {
                    let Some(extracted) = extract_user_query(&text) else {
                        return;
                    };
                    text = extracted;
                }
                let first = s.events.len();
                let key = i.to_string();
                s.push(&key, &role, &kind, &text, None);
                if role == "assistant" && kind == "message" {
                    s.response(&key, first, at, None);
                }
            }
        };
    for (i, line) in bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .enumerate()
    {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            s.partial = true;
            continue;
        };
        let u = &row["params"]["update"];
        let at = iso(&row["timestamp"]);
        match u["sessionUpdate"].as_str() {
            Some(ty @ ("user_message_chunk" | "agent_message_chunk" | "agent_thought_chunk")) => {
                let role = if ty == "user_message_chunk" {
                    "user"
                } else {
                    "assistant"
                };
                let kind = if ty == "agent_thought_chunk" {
                    "reasoning"
                } else {
                    "message"
                };
                if !chunk.as_ref().is_some_and(|c| c.0 == role && c.1 == kind) {
                    flush(&mut s, &mut chunk);
                }
                let c =
                    chunk.get_or_insert_with(|| (role.into(), kind.into(), String::new(), at, i));
                if let Some(t) = u.pointer("/content/text").and_then(Value::as_str) {
                    let part = short(t, MAX_TEXT.saturating_sub(c.2.len()));
                    s.partial |= part.len() != t.len();
                    c.2.push_str(&part);
                } else {
                    s.partial = true;
                }
            }
            Some(ty @ ("tool_call" | "tool_call_update")) => {
                flush(&mut s, &mut chunk);
                let (role, kind, detail) = if ty == "tool_call" {
                    ("assistant", "tool-call", u.get("rawInput"))
                } else {
                    ("tool", "tool-result", u.get("rawOutput"))
                };
                let text = format!(
                    "{} {}",
                    u["title"]
                        .as_str()
                        .or(u["toolCallId"].as_str())
                        .unwrap_or("tool"),
                    detail
                        .filter(|v| !v.is_null())
                        .map(Value::to_string)
                        .unwrap_or_default()
                );
                s.push(&i.to_string(), role, kind, text.trim(), None);
            }
            _ => flush(&mut s, &mut chunk),
        }
        if chunk.is_none() && s.events.len() > MAX_EVENTS * 2 {
            s.trim_front(MAX_EVENTS);
        }
    }
    flush(&mut s, &mut chunk);
    s.trim_front(MAX_EVENTS);
    s.finalize_title();
    if !s.has_title {
        s.set_title(m["last_turn_summary"].as_str());
    }
    for resp in &mut s.responses {
        let v = &mut resp["fact"]["value"];
        if v["model"].is_null() {
            v["model"] = json!(s.model);
        }
    }
    if s.responses.len() == 1 {
        let v = &mut s.responses[0]["fact"]["value"];
        if v["usage"]["totalTokens"].is_null() && !s.usage["totalTokens"].is_null() {
            v["usage"] = s.usage.clone();
        }
    }
    Ok(s)
}
