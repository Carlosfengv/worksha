use super::*;
use prost::Message;
use rusqlite::{Connection, OpenFlags};
use std::time::Duration;

// Agent Host v1 stores the active conversation as ordered content-addressed
// message references in its latest root. Older roots also remain in the DB.
#[derive(prost::Message)]
struct ConversationRoot {
    #[prost(bytes = "vec", repeated, tag = "1")]
    messages: Vec<Vec<u8>>,
}

fn transcript(dir: &Path, s: &mut Session) -> Result<std::collections::HashMap<String, usize>> {
    let path = dir.join("session.sqlite");
    for file in [
        "session.sqlite",
        "session.sqlite-wal",
        "session.sqlite-shm",
        "session.sqlite-journal",
    ] {
        let f = dir.join(file);
        files::checked_path(&f).checked("permission_denied")?;
        if let Ok(m) = f.symlink_metadata()
            && (!m.is_file() || m.nlink() != 1 || m.uid() != unsafe { libc::geteuid() })
        {
            return Err(fail("permission_denied"));
        }
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let wal_nonempty = dir
        .join("session.sqlite-wal")
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() > 0);
    let mut db = if wal_nonempty {
        Connection::open_with_flags(&path, flags)
    } else {
        let mut uri = url::Url::from_file_path(&path).map_err(|_| fail("invalid_record"))?;
        uri.set_query(Some("immutable=1"));
        Connection::open_with_flags(uri.as_str(), flags | OpenFlags::SQLITE_OPEN_URI)
    }
    .checked("unavailable")?;
    db.busy_timeout(Duration::from_millis(150))
        .checked("unavailable")?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")
        .checked("unavailable")?;
    let tx = db.transaction().checked("unavailable")?;
    let manifest:String=tx.query_row("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key='agentHost:sessionManifest' AND length(value)<=65536",[],|r|r.get(0)).checked("invalid_record")?;
    let manifest: Value = serde_json::from_str(&manifest).checked("invalid_record")?;
    if manifest["manifestVersion"] != 1 || manifest["sessionId"] != s.id {
        return Err(fail("invalid_record"));
    }
    if let Ok(proj_raw) = tx.query_row(
        "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key='agentHost:listingProjection' AND length(value)<=65536",
        [],
        |r| r.get::<_, String>(0),
    ) && let Ok(proj) = serde_json::from_str::<Value>(&proj_raw)
    {
        if let Some(title) = proj["title"].as_str() {
            s.set_title(Some(title));
        }
        if s.updated.is_none() {
            s.updated = iso(&proj["updatedAtMs"]);
        }
    }
    let root = manifest["latestRootBlobIdHex"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(fail("invalid_record"))?;
    let mut stmt = tx
        .prepare(
            "SELECT CAST(value AS BLOB) FROM cursorDiskKV WHERE key=?1 AND length(value)<=2097152",
        )
        .checked("invalid_record")?;
    let mut blob =
        |id: &str| stmt.query_row([format!("agentKv:blob:{id}")], |r| r.get::<_, Vec<u8>>(0));
    let root = ConversationRoot::decode(blob(root).checked("invalid_record")?.as_slice())
        .checked("invalid_record")?;
    let offset = root.messages.len().saturating_sub(MAX_EVENTS * 2);
    s.partial |= offset > 0;
    let mut ids = HashSet::new();
    let mut turn_seq: usize = 0;
    let mut turn_has_response = false;
    let mut response_turns: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for (i, id) in root.messages.into_iter().enumerate().skip(offset) {
        if id.len() != 32 {
            s.partial = true;
            continue;
        }
        let key = id.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let Some(j) = blob(&key)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            s.partial = true;
            continue;
        };
        let Some(role) = j["role"]
            .as_str()
            .filter(|r| matches!(*r, "user" | "assistant" | "tool"))
        else {
            continue;
        };
        let parts = match &j["content"] {
            Value::String(v) => vec![json!({"type":"text","text":v})],
            Value::Array(v) => v.clone(),
            _ => vec![],
        };
        // The same text blob may legitimately occur more than once.
        let event_id = if ids.insert(key.clone()) {
            key
        } else {
            format!("{key}-{i}")
        };
        if s.events.len() > MAX_EVENTS * 2 {
            s.trim_front(MAX_EVENTS);
        }
        let first_event = s.events.len();
        for (idx, part) in parts.iter().enumerate() {
            let ty = part["type"].as_str().unwrap_or("text");
            let mut text = part["text"]
                .as_str()
                .or_else(|| part["content"].as_str())
                .unwrap_or("")
                .to_owned();
            let kind = match ty {
                "tool-call" | "tool_use" => "tool-call",
                "tool-result" | "tool_result" => "tool-result",
                "reasoning" | "thinking" => "reasoning",
                "text" if role == "tool" => "tool-result",
                "text" => "message",
                _ => {
                    s.partial = true;
                    continue;
                }
            };
            if role == "user" {
                let Some(extracted) = extract_user_query(&text) else {
                    continue;
                };
                text = extracted;
            }
            if kind.starts_with("tool-") && text.is_empty() {
                text = serde_json::to_string(part).unwrap_or_default();
            }
            s.push(
                &format!("{event_id}-{idx}"),
                role,
                kind,
                &text,
                j["model"].as_str(),
            );
        }
        if let Some(calls) = j["tool_calls"].as_array() {
            for (idx, call) in calls.iter().enumerate() {
                s.push(
                    &format!("{event_id}-tool-{idx}"),
                    "assistant",
                    "tool-call",
                    &call.to_string(),
                    None,
                );
            }
        }
        if role == "user" && s.events.len() > first_event && turn_has_response {
            turn_seq += 1;
            turn_has_response = false;
        }
        if role == "assistant" {
            let before = s.responses.len();
            s.response(&event_id, first_event, None, j["model"].as_str());
            if s.responses.len() > before {
                response_turns.insert(format!("{}:{event_id}", s.id), turn_seq);
                turn_has_response = true;
            }
        }
    }
    s.trim_front(MAX_EVENTS);
    Ok(response_turns)
}

pub(super) fn read(dir: &Path) -> Result<Session> {
    let m = json_file(&dir.join("meta.json"))?;
    let id = m["sessionId"]
        .as_str()
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && !id.chars().any(char::is_control)
                && Some(*id) == dir.file_name().and_then(|n| n.to_str())
        })
        .ok_or(fail("invalid_record"))?;
    let mut s = Session::from_meta(
        id,
        m["title"].as_str(),
        m.pointer("/workspacePaths/0").and_then(Value::as_str),
        iso(&m["createdAtMs"]),
        iso(&m["updatedAtMs"]),
    );
    let tally = match json_file(&dir.join("usage.json")) {
        Ok(v) => v,
        Err(_) => {
            s.partial = true;
            Value::Null
        }
    };
    s.usage = usage(&tally["session"]);
    s.model = files::read(&dir.join("grok-session-model"))
        .ok()
        .and_then(|r| r.bytes)
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|m| clean_model(Some(&m)));
    let response_turns = match transcript(dir, &mut s) {
        Ok(turns) => turns,
        Err(_) => {
            s.partial = true;
            std::collections::HashMap::new()
        }
    };
    s.finalize_title();
    for resp in &mut s.responses {
        let v = &mut resp["fact"]["value"];
        if v["model"].is_null() {
            v["model"] = json!(s.model);
        }
    }
    let mut turn_groups: Vec<Vec<usize>> = Vec::new();
    let mut last_turn: Option<usize> = None;
    for (idx, resp) in s.responses.iter().enumerate() {
        let key = resp["fact"]["value"]["nativeId"]
            .as_str()
            .and_then(|id| response_turns.get(id).copied());
        if key.is_some()
            && key == last_turn
            && let Some(group) = turn_groups.last_mut()
        {
            group.push(idx);
            continue;
        }
        turn_groups.push(vec![idx]);
        last_turn = key;
    }
    if let Some(turns) = tally["turns"].as_array()
        && !turns.is_empty()
        && !turn_groups.is_empty()
    {
        let take = turn_groups.len().min(turns.len());
        let group_start = turn_groups.len() - take;
        let turn_start = turns.len() - take;
        for (group, turn) in turn_groups[group_start..].iter().zip(&turns[turn_start..]) {
            let ended_at = iso(&turn["endedAt"]);
            for &idx in group {
                let v = &mut s.responses[idx]["fact"]["value"];
                if v["occurredAt"].is_null() && ended_at.is_some() {
                    v["occurredAt"] = json!(ended_at);
                }
            }
            if let Some(&last_idx) = group.last() {
                s.responses[last_idx]["fact"]["value"]["usage"] = usage(turn);
            }
        }
    } else if s.responses.len() == 1 {
        let v = &mut s.responses[0]["fact"]["value"];
        if v["occurredAt"].is_null() && s.updated.is_some() {
            v["occurredAt"] = json!(s.updated);
        }
        if v["usage"]["totalTokens"].is_null() && !s.usage["totalTokens"].is_null() {
            v["usage"] = s.usage.clone();
        }
    }
    Ok(s)
}
