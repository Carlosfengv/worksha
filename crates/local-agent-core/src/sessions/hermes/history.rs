use super::{Reader, field, read_timestamp, timestamp, unavailable};
use crate::sessions::{
    Conversation, Event, IndexedFile, NativeError, NativeResult, SessionSummary,
    parser::{content_text, safe_text},
    source_plugins::SourceContext,
};
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const PAGE: usize = 40;
const MAX_ROWS: usize = 50_000;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const FIELD_BYTES: usize = 256 * 1024;
const DISPLAY_CHARS: usize = 64 * 1024;

#[derive(Serialize)]
struct Message {
    id: i64,
    role: String,
    content: Option<String>,
    time: Option<f64>,
    call_id: Option<String>,
    calls: Option<String>,
    tool_name: Option<String>,
}

impl Reader {
    pub(super) fn ranked_messages(&self, condition: &str) -> String {
        let position = field(&self.messages, "m", "display_order");
        let active = field(&self.messages, "m", "active");
        let display_filter = if self.messages.contains("display_metadata") {
            "AND CASE WHEN json_valid(m.display_metadata)
         THEN COALESCE(json_extract(m.display_metadata, '$.model_only'), 0) = 0
         ELSE 1 END"
        } else {
            ""
        };
        format!(
            "SELECT m.id, COALESCE({position},m.id) AS position,
          ROW_NUMBER() OVER (PARTITION BY m.session_id,COALESCE({position},m.id)
              ORDER BY COALESCE({active},1) DESC,m.id DESC) AS copy
          FROM messages AS m WHERE {condition} AND {} {display_filter}",
            self.visible()
        )
    }
}

pub(super) fn conversation(
    context: &SourceContext<'_>,
    indexed: &IndexedFile,
    page_cursor: Option<&str>,
    anchor: Option<&str>,
) -> NativeResult<Conversation> {
    let reader = Reader::open(context.home, &indexed.path)?;
    if reader.identity != (indexed.stamp.2, indexed.stamp.3) {
        return Err(NativeError::new(
            "stale_snapshot",
            "Hermes 会话库已替换，请重新读取",
        ));
    }
    let session = &indexed.summary;
    let exists = reader
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)",
            [&session.native_id],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|_| unavailable())?;
    if !exists {
        return Err(NativeError::new("not_found", "Hermes 会话已删除"));
    }
    let [call_id, calls, tool_name] =
        ["tool_call_id", "tool_calls", "tool_name"].map(|name| field(&reader.messages, "m", name));
    // Hermes can retain several generations of the same display position.
    // Choose the visible copy using metadata before fetching message bodies.
    let sql = format!(
        "WITH ranked AS ({}), shown AS (
             SELECT id, position FROM ranked WHERE copy = 1 ORDER BY position LIMIT ?2
         )
         SELECT m.id, substr(m.role, 1, 32), substr(CAST(m.content AS BLOB), 1, ?3), m.timestamp,
                substr({call_id}, 1, 256), substr(CAST({calls} AS BLOB), 1, ?3), substr({tool_name}, 1, 200)
           FROM shown JOIN messages AS m ON m.id = shown.id ORDER BY shown.position",
        reader.ranked_messages("m.session_id = ?1"),
    );
    let mut query = reader.db.prepare(&sql).map_err(|_| unavailable())?;
    let mut rows = query
        .query(params![
            &session.native_id,
            (MAX_ROWS + 1) as i64,
            (FIELD_BYTES + 1) as i64,
        ])
        .map_err(|_| unavailable())?;
    let mut hash = Sha256::new();
    hash.update(session.id.as_bytes());
    let mut events = Vec::new();
    let mut pending = HashMap::new();
    let mut turn = format!("{}:turn:unknown", session.id);
    let mut bytes = 0;
    let mut partial = false;
    for offset in 0..=MAX_ROWS {
        context.check()?;
        let Some(row) = rows.next().map_err(|_| unavailable())? else {
            break;
        };
        let record = |row: &rusqlite::Row<'_>| -> rusqlite::Result<Message> {
            let bounded_text = |index| -> rusqlite::Result<Option<String>> {
                Ok(row.get::<_, Option<Vec<u8>>>(index)?.map(|bytes| {
                    String::from_utf8(bytes).unwrap_or_else(|error| {
                        String::from_utf8_lossy(error.as_bytes()).into_owned()
                    })
                }))
            };
            Ok(Message {
                id: row.get(0)?,
                role: row.get(1)?,
                content: bounded_text(2)?,
                time: read_timestamp(row, 3)?,
                call_id: row.get(4)?,
                calls: bounded_text(5)?,
                tool_name: row.get(6)?,
            })
        };
        let record = record(row).map_err(|_| unavailable())?;
        let encoded = serde_json::to_vec(&record).map_err(|_| unavailable())?;
        bytes += encoded.len();
        if offset == MAX_ROWS || bytes > MAX_BYTES {
            partial = true;
            break;
        }
        hash.update(encoded);
        if record.role == "user" {
            pending.clear();
            turn = format!("{}:turn:{}", session.id, record.id);
        }
        partial |= [record.content.as_deref(), record.calls.as_deref()]
            .into_iter()
            .flatten()
            .any(|body| body.len() > FIELD_BYTES);
        append(
            &mut events,
            &mut pending,
            session,
            &turn,
            record,
            offset + 1,
        );
    }
    hash.update([u8::from(partial)]);
    reader.check(context.home)?;
    context.check()?;
    let fingerprint = format!("hermes-{:x}", hash.finalize());
    let offset = crate::sessions::cursor(page_cursor, &fingerprint)?;
    let start = if let Some(anchor) = anchor {
        let index = events
            .iter()
            .position(|event| event.id == anchor || event.native_id == anchor)
            .ok_or_else(|| NativeError::new("not_found", "此消息或工具记录已变更"))?;
        index / PAGE * PAGE
    } else {
        offset
    };
    let total = events.len();
    if start > total {
        return Err(NativeError::new(
            "stale_snapshot",
            "Hermes 会话已更新，请重新打开",
        ));
    }
    let mut summary = session.clone();
    summary.partial |= partial;
    Ok(Conversation {
        context: Default::default(),
        session: summary,
        items: events.into_iter().skip(start).take(PAGE).collect(),
        total,
        next_cursor: (start + PAGE < total).then(|| format!("{fingerprint}:{}", start + PAGE)),
        as_of: crate::sessions::now(),
        coverage: if partial { "partial" } else { "native_history" },
        warnings: if partial {
            vec!["部分 Hermes 正文超过读取范围。".into()]
        } else {
            vec![]
        },
    })
}

fn append(
    events: &mut Vec<Event>,
    pending: &mut HashMap<String, usize>,
    session: &SessionSummary,
    turn: &str,
    message: Message,
    line: usize,
) {
    let ts = timestamp(message.time);
    let event = |native_id: String, kind: &str, name: &str, role: Option<String>| Event {
        commentary: false,
        runtime_check_at: None,
        skill: None,
        id: format!("{}:{native_id}", session.id),
        native_id,
        turn_id: turn.into(),
        agent_attribution: Some("native_record"),
        agent_product_id: session.agent_product_id.clone(),
        kind: kind.into(),
        role,
        name: safe_text(name, 200).0,
        timestamp: ts.clone(),
        end_time: None,
        status: "recorded".into(),
        text: None,
        input: None,
        output: None,
        model: None,
        model_response_id: None,
        provider: None,
        usage: None,
        raw_usage: None,
        call_id: None,
        server: None,
        tool_source: None,
        duration_ms: None,
        truncated: false,
        source_line: line,
        failure: None,
    };
    let message_id = format!("message:{}", message.id);
    let (body, clipped) = message.content.as_deref().map(display).unwrap_or_default();
    if message.role == "tool" {
        let previous = message.call_id.as_ref().and_then(|id| pending.remove(id));
        if let Some(index) = previous {
            let result = &mut events[index];
            result.output = Some(body);
            result.end_time = ts;
            result.status = if result.name == "skill_view" {
                super::skills::status(message.content.as_deref().unwrap_or_default())
            } else {
                "returned"
            }
            .into();
            result.truncated |= clipped;
        } else {
            let mut result = event(
                message_id,
                "event",
                message.tool_name.as_deref().unwrap_or("工具结果"),
                None,
            );
            result.output = Some(body);
            result.truncated = clipped;
            events.push(result);
        }
        return;
    }
    if !body.is_empty() {
        let (kind, name) = match message.role.as_str() {
            "user" => ("message", "用户"),
            "assistant" => ("message", "Hermes Agent 回复"),
            "system" | "developer" => ("runtime-context", "运行上下文"),
            _ => ("event", "Hermes 记录"),
        };
        let mut entry = event(message_id, kind, name, Some(message.role.clone()));
        entry.text = Some(body);
        entry.truncated = clipped;
        events.push(entry);
    }
    if let Some(calls) = message
        .calls
        .and_then(|calls| serde_json::from_str::<Vec<Value>>(&calls).ok())
    {
        for (index, call) in calls.into_iter().enumerate() {
            let function = &call["function"];
            let Some(name) = function["name"].as_str() else {
                continue;
            };
            let mut entry = event(format!("tool:{}:{index}", message.id), "tool", name, None);
            let (input, clipped) = function
                .get("arguments")
                .map(|args| safe_text(&content_text(args), DISPLAY_CHARS))
                .unwrap_or_default();
            entry.input = (!input.is_empty()).then_some(input);
            entry.truncated = clipped;
            entry.status = "missing_result".into();
            entry.call_id = call["id"]
                .as_str()
                .filter(|id| id.len() <= 256 && !id.is_empty())
                .map(str::to_owned);
            if let Some(id) = &entry.call_id {
                pending.insert(id.clone(), events.len());
            }
            events.push(entry);
        }
    }
}

fn display(raw: &str) -> (String, bool) {
    // Hermes prefixes structured parts with NUL. SQLite's TEXT substr stops
    // there, so the query above uses a byte-limited BLOB projection instead.
    if let Some(json) = raw.strip_prefix("\0json:") {
        return match serde_json::from_str::<Value>(json) {
            Ok(value) => safe_text(&content_text(&value), DISPLAY_CHARS),
            Err(_) => ("[结构化消息不可读取]".into(), true),
        };
    }
    safe_text(raw, DISPLAY_CHARS)
}
