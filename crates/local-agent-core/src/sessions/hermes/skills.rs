//! Only an authorized Skill slot reads tool rows. Honor the same visible copies,
//! user turns and event IDs as the native Hermes conversation reader.
use super::{Reader, field, read_timestamp, timestamp};
use crate::{
    plugin::platform::SkillSignal,
    projects::writes::{FileWrite, explicit_failure, explicit_success, proposed_any},
    sessions::{
        CallSummary, SessionSummary, SkillEvidence,
        parser::safe_text,
        skills::{Reply, Session},
    },
};
use rusqlite::params;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

type Profiles = BTreeMap<(PathBuf, (u64, u64)), Vec<SessionSummary>>;

pub(in crate::sessions) fn load(
    home: &Path,
    profiles: Profiles,
    writes: bool,
    output: &mut Vec<Session>,
    current: &dyn Fn() -> bool,
) -> bool {
    let mut budget = Budget {
        rows: 50_000,
        bytes: 32 * 1024 * 1024,
        complete: true,
    };
    for ((path, identity), sessions) in profiles {
        if !current() || budget.rows == 0 || budget.bytes == 0 {
            return false;
        }
        let Ok(reader) = Reader::open(home, &path) else {
            budget.complete = false;
            continue;
        };
        if reader.identity != identity
            || !reader.messages.contains("tool_calls")
            || !reader.messages.contains("tool_call_id")
        {
            budget.complete = false;
            continue;
        }
        let profile = path
            .parent()
            .filter(|dir| {
                dir.parent()
                    .and_then(Path::file_name)
                    .is_some_and(|p| p == "profiles")
            })
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .map(|s| safe_text(s, 100).0)
            .unwrap_or_else(|| "默认".into());
        match scan(&reader, &sessions, profile, writes, &mut budget, current) {
            Ok(records) if reader.check(home).is_ok() && current() => output.extend(records),
            _ => budget.complete = false,
        }
    }
    budget.complete
}
struct Budget {
    rows: usize,
    bytes: usize,
    complete: bool,
}
#[derive(Default)]
struct Conversation {
    session: Session,
    turn: String,
    pending: HashMap<String, Option<(usize, Option<FileWrite>)>>,
}
fn scan(
    reader: &Reader,
    sessions: &[SessionSummary],
    profile: String,
    writes: bool,
    budget: &mut Budget,
    current: &dyn Fn() -> bool,
) -> rusqlite::Result<Vec<Session>> {
    let targets: HashMap<_, _> = sessions.iter().map(|s| (s.native_id.as_str(), s)).collect();
    let ids = serde_json::to_string(&targets.keys().collect::<Vec<_>>()).unwrap_or_default();
    let cwd = field(&reader.sessions, "s", "cwd");
    let ranked = reader.ranked_messages(
        "m.session_id IN (SELECT value FROM json_each(?1)) AND m.session_id IN
          (SELECT session_id FROM messages WHERE session_id IN (SELECT value FROM json_each(?1))
           AND role='assistant' AND instr(tool_calls,'skill_view')>0)",
    );
    let sql = format!(
        "WITH ranked AS ({ranked})
        SELECT m.session_id,m.id,m.role,m.timestamp,substr(m.tool_call_id,1,257),
        CASE WHEN m.role='assistant' THEN substr(CAST(m.tool_calls AS BLOB),1,131073)
             WHEN m.role='tool' THEN substr(CAST(m.content AS BLOB),1,131073) END,
        CASE WHEN m.role='assistant' THEN length(trim(m.content)) END,substr({cwd},1,2049)
        FROM ranked JOIN messages m ON m.id=ranked.id JOIN sessions s ON s.id=m.session_id
        WHERE ranked.copy=1 ORDER BY m.session_id,ranked.position LIMIT ?2"
    );
    let mut statement = reader.db.prepare(&sql)?;
    let mut rows = statement.query(params![ids, budget.rows as i64 + 1])?;
    let mut finished = vec![];
    let mut last = String::new();
    let mut c = Conversation::default();
    let mut line = 0;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let Some(summary) = targets.get(id.as_str()) else {
            continue;
        };
        if id != last {
            if !last.is_empty() {
                finished.push(c.session);
            }
            c = Conversation::default();
            c.turn = format!("{}:turn:unknown", summary.id);
            c.session.project = summary.project_name.clone();
            c.session.profile = Some(profile.clone());
            last = id;
            line = 0;
        }
        let raw: Option<Vec<u8>> = row.get(5)?;
        let bytes = raw.as_ref().map_or(0, Vec::len);
        if budget.rows == 0
            || bytes > budget.bytes
            || (budget.rows.is_multiple_of(256) && !current())
        {
            budget.complete = false;
            return Ok(finished); // do not treat a truncated turn as a finished reply
        }
        budget.rows -= 1;
        budget.bytes -= bytes;
        line += 1;
        let message: i64 = row.get(1)?;
        let role: String = row.get(2)?;
        let time = timestamp(read_timestamp(row, 3)?);
        let raw = raw.as_deref().unwrap_or_default();
        let Some(body) = std::str::from_utf8(raw).ok().filter(|_| bytes <= 131072) else {
            budget.complete = false;
            c.pending.clear();
            Arc::make_mut(&mut c.session.index).replies.remove(&c.turn);
            continue;
        };
        let body = body.strip_prefix("\0json:").unwrap_or(body);
        match role.as_str() {
            "user" => {
                c.turn = format!("{}:turn:{message}", summary.id);
                c.pending.clear();
            }
            "assistant" => {
                let Ok(calls) =
                    serde_json::from_str::<Vec<Value>>(if matches!(body.trim(), "" | "null") {
                        "[]"
                    } else {
                        body
                    })
                else {
                    budget.complete = false;
                    c.pending.clear();
                    Arc::make_mut(&mut c.session.index).replies.remove(&c.turn);
                    continue;
                };
                let replies = &mut Arc::make_mut(&mut c.session.index).replies;
                if calls.is_empty() {
                    if let Some(chars) = row.get::<_, Option<i64>>(6)?.filter(|&n| n > 0)
                        && let Some(at) = time.and_then(|t| t.parse().ok())
                    {
                        let native = format!("message:{message}");
                        replies.insert(
                            c.turn.clone(),
                            Reply {
                                id: format!("{}:{native}", summary.id),
                                native,
                                at: (at, line),
                                chars: chars as usize,
                            },
                        );
                    }
                    continue;
                }
                replies.remove(&c.turn);
                let cwd: Option<String> = row.get(7)?;
                let cwd = cwd
                    .as_deref()
                    .filter(|p| p.len() <= 2048 && Path::new(p).is_absolute());
                for (ordinal, request) in calls.into_iter().enumerate() {
                    let function = &request["function"];
                    let Some(tool) = function["name"].as_str() else {
                        continue;
                    };
                    let args = &function["arguments"];
                    let skill = if tool == "skill_view" {
                        skill_name(args)
                    } else {
                        None
                    };
                    let files = if writes {
                        proposed_any(tool, args, cwd)
                    } else {
                        vec![]
                    };
                    if skill.is_none() && files.is_empty() {
                        continue;
                    }
                    let mut call = CallSummary::external_model(
                        format!("{}:tool:{message}:{ordinal}", summary.id),
                        summary.id.clone(),
                        summary.title.clone(),
                        summary.project_id.clone(),
                        summary.project_name.clone(),
                        super::AGENT.into(),
                        summary.agent_product_id.clone(),
                        c.turn.clone(),
                        "missing_result".into(),
                        time.clone(),
                        summary.primary_model.clone(),
                        None,
                        None,
                        None,
                    );
                    call.kind = if skill.is_some() { "skill" } else { "tool" }.into();
                    call.name = tool.into();
                    call.skill = skill.map(|(name, version)| {
                        Box::new(SkillEvidence {
                            name: Some(name),
                            version,
                            signal: SkillSignal::SkillView,
                            ..Default::default()
                        })
                    });
                    if let Some(cid) = request["id"]
                        .as_str()
                        .filter(|id| !id.is_empty() && id.len() <= 256)
                    {
                        let proposed = (!files.is_empty()).then(|| FileWrite {
                            id: call.id.clone(),
                            project_id: summary.project_id.clone().unwrap_or_default(),
                            session_id: summary.id.clone(),
                            agent_id: super::AGENT.into(),
                            agent_product_id: summary.agent_product_id.clone(),
                            turn_id: c.turn.clone(),
                            call_id: cid.into(),
                            tool: tool.into(),
                            occurred_at: None,
                            source_line: line,
                            evidence: "同一 Hermes 回合和工具调用的成功回执".into(),
                            files,
                        });
                        c.pending
                            .entry(cid.into())
                            .and_modify(|e| *e = None)
                            .or_insert(Some((c.session.calls.len(), proposed)));
                    }
                    Arc::make_mut(&mut c.session.calls).push(call);
                }
            }
            "tool" => {
                let Some(cid) = row.get::<_, Option<String>>(4)? else {
                    continue;
                };
                let Some(Some((index, proposed))) = c.pending.remove(&cid) else {
                    continue;
                };
                let call = &mut Arc::make_mut(&mut c.session.calls)[index];
                if body.trim().is_empty() {
                    continue;
                }
                call.result_at = time.as_ref().and_then(|t| t.parse().ok());
                call.duration_ms = call
                    .timestamp
                    .as_ref()
                    .and_then(|t| t.parse::<chrono::DateTime<chrono::Utc>>().ok())
                    .and_then(|at| (call.result_at? - at).num_milliseconds().try_into().ok());
                call.status = status(body).into();
                if let Some(skill) = &mut call.skill {
                    skill.result_line = Some(line);
                }
                if let Some(mut write) = proposed
                    && explicit_success(&call.name, &Value::String(body.into()), false)
                {
                    write.occurred_at = time;
                    c.session.writes.push(write);
                }
            }
            _ => {}
        }
    }
    if !last.is_empty() {
        finished.push(c.session);
    }
    Ok(finished)
}
fn skill_name(args: &Value) -> Option<(Box<str>, Option<crate::plugin::platform::SkillVersion>)> {
    let parsed = args
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let input = parsed.as_ref().unwrap_or(args);
    if !input["path"].is_null() && input["path"] != "" {
        return None;
    }
    let name = input["name"].as_str()?.trim();
    (!name.is_empty()
        && !name.chars().any(char::is_control)
        && safe_text(name, 200) == (name.into(), false))
        .then(|| {
            (
                name.into(),
                crate::sessions::skills::recorded_version(input),
            )
        })
}
pub(super) fn status(raw: &str) -> &'static str {
    let raw = raw.strip_prefix("\0json:").unwrap_or(raw).trim();
    if raw.is_empty() {
        "missing_result"
    } else if explicit_failure(&Value::String(raw.into())) {
        "error"
    } else {
        "returned"
    }
}
