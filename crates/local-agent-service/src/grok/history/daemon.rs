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

fn transcript(dir: &Path, s: &mut Session) -> Result<()> {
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
    let mut db = if dir.join("session.sqlite-wal").exists() {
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
    let offset = root.messages.len().saturating_sub(MAX_EVENTS);
    s.partial |= offset > 0;
    let mut ids = HashSet::new();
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
            if role == "user" && text.starts_with("<user_info>") {
                continue;
            }
            if let Some(query) = text
                .strip_prefix("<user_query>")
                .and_then(|v| v.strip_suffix("</user_query>"))
            {
                text = query.trim().to_owned();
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
        if role == "assistant" {
            s.response(&event_id, first_event, None, j["model"].as_str());
        }
    }
    Ok(())
}

pub(super) fn read(dir: &Path) -> Result<Session> {
    let m = json_file(&dir.join("meta.json"))?;
    let id = m["sessionId"]
        .as_str()
        .filter(|id| Some(*id) == dir.file_name().and_then(|n| n.to_str()) && id.len() <= 128)
        .ok_or(fail("invalid_record"))?;
    let mut s = Session::from_meta(
        id,
        m["title"].as_str(),
        m.pointer("/workspacePaths/0").and_then(Value::as_str),
        iso(&m["createdAtMs"]),
        iso(&m["updatedAtMs"]),
    );
    let tally = json_file(&dir.join("usage.json"))?;
    s.usage = usage(&tally["session"]);
    s.model = files::read(&dir.join("grok-session-model"))
        .ok()
        .and_then(|r| r.bytes)
        .and_then(|b| String::from_utf8(b).ok())
        .map(|m| label(m.trim(), 195))
        .filter(|m| !m.is_empty());
    if transcript(dir, &mut s).is_err() {
        s.partial = true;
    }
    if let Some(last) = s.responses.last_mut() {
        let v = &mut last["fact"]["value"];
        if v["model"].is_null() {
            v["model"] = json!(s.model);
        }
        if let Some(turn) = tally["turns"].as_array().and_then(|v| v.last()) {
            v["occurredAt"] = json!(iso(&turn["endedAt"]));
            if turn["modelCalls"].as_u64() == Some(1) {
                v["usage"] = usage(turn);
            }
        }
    }
    Ok(s)
}
