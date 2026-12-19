use super::{Entry, History, Result, fail, files};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    path::Path,
};

pub(super) struct Batch {
    pub id: String,
    pub project: Option<(String, Value)>,
    pub rows: Vec<Value>,
}

fn clipped(s: &str, limit: usize) -> &str {
    &s[..s.floor_char_boundary(s.len().min(limit))]
}
fn label(s: &str, limit: usize) -> Option<String> {
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = clipped(&line, limit).trim();
    (!line.is_empty() && !line.chars().any(char::is_control)).then(|| line.to_owned())
}
fn at(value: &Value) -> Option<String> {
    let time = if let Some(ms) = value.as_i64() {
        DateTime::from_timestamp_millis(ms)?
    } else {
        DateTime::parse_from_rfc3339(value.as_str()?)
            .ok()?
            .with_timezone(&Utc)
    };
    Some(time.to_rfc3339_opts(SecondsFormat::Millis, true))
}

type Usage = [Option<u64>; 6];
fn tokens(v: &Value, kind: History) -> Usage {
    let count =
        |key: &str, alias: &str| v.get(key).or_else(|| v.get(alias)).and_then(Value::as_u64);
    let cached =
        count("cache_read_tokens", "cacheReadTokens").or_else(|| v["cachedInputTokens"].as_u64());
    let write = count("cache_write_tokens", "cacheWriteTokens")
        .or_else(|| v["cacheWriteInputTokens"].as_u64());
    let input = count("input_tokens", "inputTokens").and_then(|n| {
        if kind == History::Dsh && v.get("cachedInputTokens").is_some() {
            Some(n)
        } else {
            n.checked_add(cached.unwrap_or(0))
        }
    });
    let output = count("output_tokens", "outputTokens");
    let reasoning = count("thinking_tokens", "reasoning_output_tokens")
        .or_else(|| v["reasoningOutputTokens"].as_u64());
    let total = v["totalTokens"]
        .as_u64()
        .or_else(|| input?.checked_add(output?));
    [
        input,
        output,
        cached.filter(|n| input.is_none_or(|i| *n <= i)),
        write,
        reasoning.filter(|n| output.is_none_or(|o| *n <= o)),
        total,
    ]
}
fn usage(values: Usage) -> Value {
    let [input, output, cached, write, reasoning, total] = values.map(|v| v.map(|n| n.to_string()));
    json!({"inputTokens":input,"outputTokens":output,"cachedInputTokens":cached,
        "cacheWriteInputTokens":write,"reasoningOutputTokens":reasoning,"totalTokens":total})
}

fn message(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["type"] == "text")
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn project(header: &Value) -> Option<(String, Value)> {
    let path = header["cwd"].as_str()?.trim();
    if !Path::new(path).is_absolute() || path.len() > 2048 || path.chars().any(char::is_control) {
        return None;
    }
    let name = label(Path::new(path).file_name()?.to_str()?, 200)?;
    let id = format!("cwd:{}", files::hash(path.as_bytes()));
    Some((
        id.clone(),
        json!({"fact":{"kind":"project","value":{"nativeId":id,"name":name,"pathHint":path}}}),
    ))
}

fn outcome(step: &Value) -> &'static str {
    if !step["error"].is_null() {
        return "failure";
    }
    match step["status"].as_str() {
        Some("DONE" | "SUCCESS" | "COMPLETED") => "success",
        Some("ERROR" | "FAILED" | "CANCELED") => "failure",
        _ => "unknown",
    }
}

pub(super) fn parse(kind: History, file: &Entry, bytes: &[u8], mut partial: bool) -> Result<Batch> {
    let invalid = || fail("history_invalid");
    let mut lines = bytes.split(|&c| c == b'\n').filter(|l| !l.is_empty());
    let dsh = kind == History::Dsh;
    let header = if dsh {
        let h: Value =
            serde_json::from_slice(lines.next().ok_or_else(invalid)?).map_err(|_| invalid())?;
        if h["type"] != "session" || h["version"].as_u64().is_some_and(|v| v > 4) {
            return Err(invalid());
        }
        h
    } else {
        Value::Null
    };
    let id = if dsh {
        header["id"].as_str().ok_or_else(invalid)?
    } else {
        &file.session
    };
    if id.trim().is_empty() || id.len() > 200 || id.chars().any(char::is_control) {
        return Err(invalid());
    }
    let product = format!("{}:{}", kind.package(), file.client);
    let mut created = at(&header["createdAt"]);
    let mut updated = created.clone();
    let mut title = None;
    let mut turn = String::new();
    let mut rows = VecDeque::new();
    let mut messages = VecDeque::new();
    let mut seen = HashSet::new();
    let mut totals = None::<Usage>;
    let mut seeded = header["isSeeded"] == true && header["version"].as_u64().unwrap_or(0) >= 2;
    let seed_len = if header["version"].as_u64().unwrap_or(0) < 2 {
        header["seedLength"].as_u64().unwrap_or(0)
    } else {
        0
    };
    let mut recognized = dsh;
    for (index, line) in lines.enumerate() {
        if index >= 100_000 {
            return Err(fail("resource_limit"));
        }
        if line.len() > 2 * 1024 * 1024 {
            partial = true;
            continue;
        }
        let Ok(event) = serde_json::from_slice::<Value>(line) else {
            partial = true;
            continue;
        };
        let data = &event["data"];
        let tag = event["type"].as_str().unwrap_or_default();
        if seeded && tag == "session/end-seed" {
            seeded = false;
            if data["inherited"] == true {
                messages.clear();
                rows.clear();
                totals = None;
                turn.clear();
                title = None;
                seen.clear();
            }
            continue;
        }
        if dsh && event["seq"].as_u64().is_some_and(|seq| seq < seed_len) {
            continue;
        }
        let time = at(&event[if dsh { "time" } else { "created_at" }]);
        if let Some(t) = &time {
            if created.as_ref().is_none_or(|v| v > t) {
                created = time.clone()
            }
            if updated.as_ref().is_none_or(|v| v < t) {
                updated = time.clone()
            }
        }
        let user = match (kind, tag) {
            (History::Dsh, "session/title") => {
                if let Some(v) = data["title"].as_str() {
                    title = label(v, 480)
                }
                continue;
            }
            (History::Dsh, "user/message")
                if data["source"]["kind"].is_null() || data["source"]["kind"] == "user" =>
            {
                true
            }
            (History::Dsh, "assistant/message" | "assistant/attempt") => false,
            (History::Antigravity, "USER_INPUT") if event["source"] == "USER_EXPLICIT" => true,
            (History::Antigravity, "PLANNER_RESPONSE") => false,
            _ => continue,
        };
        recognized = true;
        let step = event[if dsh { "seq" } else { "step_index" }]
            .as_u64()
            .map_or_else(|| format!("line-{index}"), |n| n.to_string());
        if !seen.insert(step.clone()) {
            continue;
        }
        if user {
            turn = step.clone()
        }
        let mut model = None;
        let mut counts = None;
        if !user {
            let (raw_model, values, status) = if dsh {
                let source = &data["message"]["source"];
                (
                    source["replayState"]["response"]["responseModel"]
                        .as_str()
                        .or_else(|| source["model"].as_str()),
                    tokens(&data["usage"], kind),
                    if tag == "assistant/message" && data["interrupted"] != true {
                        "success"
                    } else {
                        "failure"
                    },
                )
            } else {
                (
                    event["model"].as_str(),
                    tokens(&event, kind),
                    outcome(&event),
                )
            };
            model = raw_model.and_then(|v| label(v, 200));
            counts = Some(usage(values));
            totals = Some(totals.map_or(values, |previous| {
                std::array::from_fn(|i| previous[i]?.checked_add(values[i]?))
            }));
            rows.push_back(json!({"fact":{"kind":"response","value":{
                "nativeId":format!("{id}:response:{step}"),"sessionRef":id,"productId":product,
                "occurredAt":time,"model":model,"outcome":status,"usage":counts,
                "reportedResponseId":null,"durationMs":null
            }}}));
            if rows.len() > 512 {
                rows.pop_front();
                partial = true
            }
            if tag == "assistant/attempt" {
                continue;
            }
        }
        let content = if dsh {
            message(data.get("content").unwrap_or(&data["message"]["content"]))
        } else {
            message(&event["content"])
        };
        let text = if user && !dsh {
            match content.split_once("<USER_REQUEST>") {
                Some((_, after)) => after.split_once("</USER_REQUEST>").map_or("", |(s, _)| s),
                None => &content,
            }
        } else {
            &content
        }
        .trim();
        if text.is_empty() {
            continue;
        }
        if user && title.is_none() {
            title = label(text, 240)
        }
        if text.len() > 4096 {
            partial = true
        }
        messages.push_back(json!({"id":step,"nativeId":step,"turnId":if turn.is_empty(){&step}else{&turn},
            "kind":"message","role":if user{"user"}else{"assistant"},"status":"recorded","text":clipped(text,4096),
            "input":null,"output":null,"model":model,"responseId":null,"usage":counts}));
        if messages.len() > 400 {
            messages.pop_front();
            partial = true
        }
    }
    if !recognized || seeded {
        return Err(invalid());
    }
    let project = project(&header);
    let title = title.unwrap_or_else(|| {
        format!(
            "{} {id}",
            if dsh {
                "DeepSeek Harness"
            } else {
                "Antigravity"
            }
        )
    });
    rows.push_front(json!({"fact":{"kind":"session","value":{
        "nativeId":id,"productIds":[product],"unknownClient":false,"title":title,
        "createdAt":created,"updatedAt":updated,"projectRef":project.as_ref().map(|p|&p.0),
        "usage":usage(totals.filter(|_|!partial).unwrap_or_default()),"partial":partial
    }},"conversation":messages}));
    Ok(Batch {
        id: id.to_owned(),
        project,
        rows: rows.into(),
    })
}
