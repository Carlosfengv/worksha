//! Fresh, bounded SQLite metadata for tools executing between model requests.
//! Selects tool metadata and a bounded redacted excerpt of the latest user input.
use super::{
    NativeError, NativeResult,
    live::{ActivitySpan, NativeActivity},
    opencode,
    parser::safe_text,
};
use chrono::{DateTime, Utc};
use rusqlite::params;
use serde_json::Value;
use std::path::Path;

#[path = "opencode_live_v2.rs"]
mod v2;

fn unavailable() -> NativeError {
    NativeError::new("unavailable", "OpenCode 工具活动暂不可读取")
}
#[cfg(test)]
pub(super) fn activities(
    home: &Path,
    now: DateTime<Utc>,
) -> NativeResult<(Vec<NativeActivity>, bool)> {
    let db = opencode::open(home)?;
    live(&db, now, false)
}
pub(super) fn messages(
    home: &Path,
    now: DateTime<Utc>,
) -> NativeResult<(Vec<NativeActivity>, bool)> {
    let db = opencode::open_database(home)?;
    let has_v2 = opencode::has_table(&db, "session_v2")?;
    let current = has_v2 && opencode::has_table(&db, "session_message")?;
    let has_legacy = opencode::has_legacy_tables(&db)?;
    let mut limited = has_v2 && !current;
    let mut rows = Vec::new();
    if has_legacy {
        let (recent, recent_limited) = super::opencode_messages::recent(&db, now, current)?;
        rows = recent;
        let (active, live_limited) = live(&db, now, current)?;
        for activity in active {
            rows.retain(|old| {
                old.session_id != activity.session_id || old.turn_id != activity.turn_id
            });
            rows.insert(0, activity);
        }
        limited |= recent_limited || live_limited;
    }
    if current {
        match v2::messages(&db, now) {
            Ok((current_rows, current_limited)) => {
                rows.extend(current_rows);
                limited |= current_limited;
            }
            Err(_) if has_legacy => limited = true,
            Err(error) => return Err(error),
        }
    } else if !has_legacy {
        return Err(unavailable());
    }
    Ok((rows, limited))
}
fn live(
    db: &rusqlite::Connection,
    now: DateTime<Utc>,
    exclude_migrated: bool,
) -> NativeResult<(Vec<NativeActivity>, bool)> {
    let legacy = legacy_session_filter(exclude_migrated);
    let mut query = db.prepare(&format!("SELECT id,title,directory FROM session WHERE time_updated>=?1 {legacy} ORDER BY time_updated DESC,id LIMIT 129")).map_err(|_| unavailable())?;
    let sessions = query
        .query_map([now.timestamp_millis() - 86_400_000], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(|_| unavailable())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| unavailable())?;
    let mut limited = sessions.len() > 128;
    let mut result = vec![];
    for (session, title, directory) in sessions.into_iter().take(128) {
        if !opencode::valid_id(&session) {
            limited = true;
            continue;
        }
        // The latest user message is required. An older pending tool cannot
        // reactivate after a new turn, completion, cancellation or an error.
        let mut q = db.prepare("SELECT id,CASE WHEN length(CAST(data AS BLOB))<=8388608 AND json_valid(data) THEN json_object('role',json_extract(data,'$.role'),'parentID',json_extract(data,'$.parentID'),'completed',json_extract(data,'$.time.completed'),'error',json_type(data,'$.error'),'model',json_extract(data,'$.modelID'),'createdAt',time_created) END FROM message WHERE session_id=?1 ORDER BY time_created DESC,id DESC LIMIT 65").map_err(|_| unavailable())?;
        let messages = q
            .query_map([&session], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(|_| unavailable())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| unavailable())?;
        let parsed: Option<Vec<(String, Value)>> = messages
            .into_iter()
            .take(64)
            .map(|(id, raw)| Some((id, serde_json::from_str(&raw?).ok()?)))
            .collect();
        let Some(messages) = parsed else {
            limited = true;
            continue;
        };
        let Some(user) = messages
            .iter()
            .find(|(_, m)| m["role"] == "user")
            .map(|(id, _)| id)
        else {
            limited |= messages.len() == 64;
            continue;
        };
        let message_started_at = messages
            .iter()
            .find(|(id, _)| id == user)
            .and_then(|(_, message)| message["createdAt"].as_i64())
            .and_then(DateTime::<Utc>::from_timestamp_millis)
            .filter(|at| *at <= now)
            .map(|at| at.to_rfc3339());
        let Some((assistant_id, assistant)) = messages
            .iter()
            .take_while(|(id, _)| id != user)
            .find(|(_, m)| m["role"] == "assistant")
        else {
            continue;
        };
        if assistant["parentID"].as_str() != Some(user)
            || !assistant["completed"].is_null()
            || !(assistant["error"].is_null() || assistant["error"] == "null")
        {
            continue;
        }
        // Read only the current assistant's parts. A running tool need not
        // update its database row while it waits for a result.
        let mut q = db.prepare("SELECT id,time_created,CASE WHEN length(CAST(data AS BLOB))<=8388608 AND json_valid(data) THEN json_object('type',json_extract(data,'$.type'),'tool',json_extract(data,'$.tool'),'status',json_extract(data,'$.state.status'),'start',json_extract(data,'$.state.time.start'),'end',json_extract(data,'$.state.time.end'),'reasoningStart',json_extract(data,'$.time.start'),'reasoningEnd',json_extract(data,'$.time.end')) END FROM part WHERE session_id=?1 AND message_id=?2 ORDER BY time_updated DESC,id DESC LIMIT 129").map_err(|_| unavailable())?;
        let parts = q
            .query_map(params![session, assistant_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(|_| unavailable())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| unavailable())?;
        limited |= parts.len() > 128;
        let mut latest: Option<NativeActivity> = None;
        let mut active_names = Vec::new();
        let mut spans = Vec::new();
        for (id, created, raw) in parts.into_iter().take(128) {
            let Some(v) = raw.and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
                limited = true;
                continue;
            };
            if !opencode::valid_id(&id) {
                continue;
            }
            let (phase, time) = match (v["type"].as_str(), v["status"].as_str()) {
                (Some("reasoning"), _) if v["reasoningEnd"].is_null() => {
                    ("thinking", v["reasoningStart"].as_i64())
                }
                (Some("tool"), Some("running")) if v["end"].is_null() => {
                    ("tool_running", v["start"].as_i64())
                }
                (Some("tool"), Some("pending")) if v["end"].is_null() => {
                    ("tool_requested", Some(created))
                }
                (Some("tool"), Some("completed" | "error")) => ("tool_returned", v["end"].as_i64()),
                _ => continue,
            };
            let tool = phase != "thinking";
            let Some(at) = time
                .filter(|at| {
                    assistant["createdAt"]
                        .as_i64()
                        .is_some_and(|start| *at >= start)
                })
                .and_then(DateTime::<Utc>::from_timestamp_millis)
                .filter(|at| {
                    *at <= now
                        && (tool || now.signed_duration_since(*at).num_milliseconds() <= 30_000)
                })
            else {
                continue;
            };
            let name = v["tool"]
                .as_str()
                .map(|n| safe_text(n, 100).0)
                .unwrap_or_else(|| "未知工具".into());
            let returned = phase == "tool_returned";
            if tool && !returned && !active_names.contains(&name) && active_names.len() < 8 {
                active_names.push(name.clone());
            }
            if returned {
                // Measured completed intervals are supplied by the native index.
                if latest
                    .as_ref()
                    .is_some_and(|row| row.phase != "tool_returned")
                {
                    continue;
                }
            } else if spans.len() < 32 {
                ActivitySpan::new(at.timestamp_millis(), phase, tool.then(|| name.clone()))
                    .push(&mut spans);
            } else {
                limited = true;
            }
            let a = NativeActivity {
                spans: vec![],
                message_usage: None,
                turn_id: Some(user.clone()),
                #[cfg(any(target_os = "macos", test))]
                call_id: Some(id),
                agent_product_id: None,
                agent_attribution: None,
                id: format!("opencode:{session}"),
                agent_id: "opencode".into(),
                session_id: format!("opencode:{session}"),
                title: safe_text(&title, 200).0,
                project: Path::new(&directory)
                    .file_name()
                    .and_then(|p| p.to_str())
                    .map(|p| safe_text(p, 100).0),
                model: assistant["model"].as_str().map(|m| safe_text(m, 300).0),
                phase: if phase == "tool_running" {
                    "tool_requested"
                } else {
                    phase
                }
                .into(),
                step: match phase {
                    "tool_running" => format!("正在执行工具：{name}"),
                    "tool_requested" => format!("已提出工具调用：{name}"),
                    "tool_returned" => format!("工具已返回：{name}"),
                    _ => "收到原生思考进度".into(),
                },
                user_input: None,
                tool_names: if tool { vec![name] } else { vec![] },
                message_started_at: message_started_at.clone(),
                event_at: at.to_rfc3339(),
                turn_ttft_ms: None,
                realtime: None,
                telemetry: None,
                stale: false,
            };
            if latest.as_ref().is_none_or(|old| {
                (!returned && old.phase == "tool_returned") || old.event_at < a.event_at
            }) {
                latest = Some(a);
            }
        }
        if let Some(activity) = latest.as_mut() {
            activity.spans = spans;
            if activity.phase == "tool_requested" {
                activity.tool_names = active_names;
                if activity.tool_names.len() > 1 {
                    activity
                        .step
                        .push_str(&format!(" · 并行工具：{}", activity.tool_names.join("、")));
                }
            }
            let mut q = db.prepare("SELECT time_created,CASE WHEN length(CAST(data AS BLOB))<=8388608 AND json_valid(data) THEN json_object('type',json_extract(data,'$.type'),'text',substr(json_extract(data,'$.text'),1,16384),'synthetic',json_extract(data,'$.synthetic'),'ignored',json_extract(data,'$.ignored')) END FROM part WHERE session_id=?1 AND message_id=?2 ORDER BY time_created,id LIMIT 64").map_err(|_|unavailable())?;
            let parts = q
                .query_map(params![session, user], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .map_err(|_| unavailable())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| unavailable())?;
            let at = parts
                .first()
                .and_then(|(at, _)| DateTime::<Utc>::from_timestamp_millis(*at))
                .filter(|at| *at <= now)
                .map(|at| at.to_rfc3339());
            let parts = parts
                .into_iter()
                .filter_map(|(_, raw)| serde_json::from_str::<Value>(&raw?).ok())
                // SQLite projects JSON booleans as 0/1 in json_object.
                .filter(|p| {
                    p["synthetic"] != true
                        && p["synthetic"] != 1
                        && p["ignored"] != true
                        && p["ignored"] != 1
                })
                .collect();
            activity.user_input = super::activity_input::preview(&Value::Array(parts))
                .zip(at)
                .map(|(text, at)| super::activity_input::UserInput { text, at });
        }
        result.extend(latest);
    }
    Ok((result, limited))
}

pub(super) fn legacy_session_filter(exclude_migrated: bool) -> &'static str {
    if exclude_migrated {
        "AND NOT EXISTS (SELECT 1 FROM session_v2 WHERE session_v2.id=session.id)"
    } else {
        ""
    }
}
