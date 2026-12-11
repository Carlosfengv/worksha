use super::{
    NativeActivity, NativeWatch, Tail, changed_at, events_claude, events_codex, message_key,
    public_message_id, reconcile::CatalogSnapshot,
};
use crate::sessions::{
    NativeSessions, SourceStatus,
    activity_input::{self, UserInput},
    collect,
    context::Collector,
    parser, safe_path, sanitize_label,
};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::OpenOptions,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::PathBuf,
};

pub(super) fn scan_file_tails(
    watch: &mut NativeWatch,
    sessions: &NativeSessions,
    sources: &[SourceStatus],
    snapshot: &CatalogSnapshot,
) -> (HashSet<PathBuf>, bool) {
    let mut seen = HashSet::new();
    let mut failed = false;
    for source in sources.iter().filter(|s| s.enabled) {
        let mut paths = vec![];
        let mut skipped = 0;
        for root in sessions.activity_roots(&source.agent_id) {
            if root.exists() && safe_path(&sessions.home, &root) {
                collect(
                    &root,
                    if source.agent_id == "claude" { 1 } else { 3 },
                    &mut paths,
                    &mut skipped,
                    &mut failed,
                );
            }
        }
        for path in paths {
            if snapshot.indexed_paths.contains(&path) && !snapshot.meta.contains_key(&path) {
                continue;
            }
            let Ok(m) = std::fs::symlink_metadata(&path) else {
                failed = true;
                continue;
            };
            if !m.is_file() || m.len() > 512 * 1024 * 1024 || !safe_path(&sessions.home, &path) {
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    failed = true;
                    continue;
                }
            }
            let Ok(modified) = m.modified() else {
                continue;
            };
            let changed_at = changed_at(&m);
            #[cfg(unix)]
            let file_identity = {
                use std::os::unix::fs::MetadataExt;
                (m.dev(), m.ino())
            };
            #[cfg(not(unix))]
            let file_identity = (0, 0);
            // Old history belongs to the index, not the live activity surface.
            if modified.elapsed().is_ok_and(|age| age.as_secs() > 86400) {
                continue;
            }
            seen.insert(path.clone());
            let summary = snapshot.meta.get(&path).map(|(summary, _, _)| summary);
            let tail = watch.tails.entry(path.clone()).or_insert_with(|| Tail {
                message_usages: HashMap::new(),
                message_started_at: None,
                user_input: None,
                tool_calls: HashMap::new(),
                turn_id: None,
                exec_turn_id: None,
                turn_closed: false,
                agent: source.agent_id.clone(),
                context: Collector::new(false),
                activity_call_id: None,
                product: None,
                offset: 0,
                identity: summary.map(|s| s.native_id.clone()),
                activity: None,
                modified: std::time::UNIX_EPOCH,
                changed_at,
                file_identity,
            });
            if tail.identity.is_none()
                && let Some(summary) = summary
            {
                tail.identity = Some(summary.native_id.clone());
                tail.offset = 0;
            }
            // A completed index can supply labels without another native
            // event. Keep event identity, timing and response model intact.
            if let (Some(activity), Some(summary)) = (&mut tail.activity, summary)
                && activity.session_id == summary.id
            {
                activity.title = summary.title.clone();
                activity.project = summary.project_name.clone();
                if source.agent_id != "claude" {
                    activity.model = snapshot
                        .meta
                        .get(&path)
                        .and_then(|(_, model, _)| model.clone());
                }
            }
            if tail.offset == m.len()
                && tail.modified == modified
                && tail.changed_at == changed_at
                && tail.file_identity == file_identity
            {
                continue;
            }
            let reset = tail.file_identity != file_identity
                || tail.offset > m.len()
                || (tail.offset == m.len()
                    && (tail.modified != modified || tail.changed_at != changed_at));
            if reset {
                tail.message_usages.clear();
                if let Some(id) = &tail.identity {
                    let session = format!("{}:{id}", tail.agent);
                    watch.database_recent.retain(|_, a| a.session_id != session);
                    watch
                        .input_cache
                        .retain(|row| row.session_id.as_ref() != Some(&session));
                }
                tail.message_started_at = None;
                tail.user_input = None;
                tail.tool_calls.clear();
                tail.file_identity = file_identity;
                tail.identity = None;
                tail.activity_call_id = None;
                tail.offset = 0;
                tail.activity = None;
                tail.context = Collector::new(false);
                tail.turn_id = None;
                tail.exec_turn_id = None;
                tail.turn_closed = false;
            }
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW);
            }
            let Ok(mut file) = options.open(&path) else {
                failed = true;
                continue;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if file.metadata().is_ok_and(|m| m.nlink() > 1) {
                    continue;
                }
            }
            // Long transcripts can be tailed before the full index is ready.
            // Read only the bounded identity header, never its client as a
            // claim about later execution in a shared Session.
            if source.agent_id == "codex" && tail.identity.is_none() {
                let mut header = Vec::new();
                let read = BufReader::new(std::io::Read::by_ref(&mut file).take(256 * 1024 + 1))
                    .read_until(b'\n', &mut header);
                if read.is_ok()
                    && header.len() <= 256 * 1024
                    && header.ends_with(b"\n")
                    && let Ok(v) = serde_json::from_slice::<Value>(&header)
                    && v["type"] == "session_meta"
                    && let Some(id) = v["payload"]["id"].as_str()
                    && !id.is_empty()
                    && id.len() <= 512
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                {
                    tail.identity = Some(id.into());
                }
            }
            let mut offset = tail.offset;
            // Limit catch-up per file; a skipped prefix is explicitly not a live event feed.
            let skip = offset == 0 && m.len() > 2 * 1024 * 1024
                || m.len().saturating_sub(offset) > 8 * 1024 * 1024;
            if skip {
                if let Some(id) = &tail.identity {
                    let session = format!("{}:{id}", tail.agent);
                    watch.database_recent.retain(|_, a| a.session_id != session);
                }
                tail.message_started_at = None;
                tail.user_input = None;
                tail.tool_calls.clear();
                tail.exec_turn_id = None;
                offset = m.len().saturating_sub(2 * 1024 * 1024);
            }
            if file.seek(SeekFrom::Start(offset)).is_err() {
                failed = true;
                continue;
            }
            let mut reader = BufReader::new(file.take(m.len() - offset));
            let mut line = vec![];
            if skip {
                let _ = reader.read_until(b'\n', &mut line);
                offset += line.len() as u64;
            }
            loop {
                line.clear();
                let Ok(n) = std::io::Read::by_ref(&mut reader)
                    .take(8 * 1024 * 1024 + 1)
                    .read_until(b'\n', &mut line)
                else {
                    failed = true;
                    break;
                };
                if n == 0 || !line.ends_with(b"\n") {
                    break;
                }
                offset += n as u64;
                if n > 8 * 1024 * 1024 {
                    failed = true;
                    break;
                }
                let Ok(v) = serde_json::from_slice::<Value>(&line) else {
                    let session = tail
                        .identity
                        .as_ref()
                        .map(|id| format!("{}:{id}", tail.agent));
                    watch
                        .database_recent
                        .retain(|_, a| Some(&a.session_id) != session.as_ref());
                    tail.message_started_at = None;
                    tail.user_input = None;
                    tail.tool_calls.clear();
                    continue;
                };
                let native = if source.agent_id == "claude" {
                    v["sessionId"].as_str()
                } else if v["type"] == "session_meta" {
                    v["payload"]["id"].as_str()
                } else {
                    None
                };
                if let Some(id) = native {
                    if tail.identity.as_deref().is_some_and(|old| old != id) {
                        continue;
                    }
                    tail.identity = Some(id.into());
                }
                let Some(id) = tail.identity.clone() else {
                    continue;
                };
                let ts = v["timestamp"]
                    .as_str()
                    .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| t.with_timezone(&Utc));
                if ts.is_some_and(|ts| ts > Utc::now() + chrono::Duration::minutes(5)) {
                    continue;
                }
                let p = &v["payload"];
                if source.agent_id == "codex" && v["type"] == "token_usage_record" {
                    events_codex::record_token_usage(tail, &mut watch.database_recent, &v, p, &id);
                    // Accounting never creates a new row or advances task activity time.
                    continue;
                }
                let declared_client = if v["type"] == "session_meta" {
                    None
                } else {
                    crate::agents::native_client(&source.agent_id, &v)
                };
                tail.product = declared_client.clone().flatten();
                tail.context.observe(
                    &source.agent_id,
                    &v,
                    ts.as_ref().map(|_| v["timestamp"].as_str().unwrap()),
                    0,
                    tail.product.as_deref(),
                );
                let Some(ts) = ts else { continue };
                if tail
                    .activity
                    .as_ref()
                    .is_some_and(|a| a.event_at > ts.to_rfc3339())
                {
                    continue;
                }
                if source.agent_id == "codex"
                    && v["type"] == "event_msg"
                    && p["type"] == "task_started"
                    && p["turn_id"]
                        .as_str()
                        .is_none_or(|id| Some(id) != tail.turn_id.as_deref())
                {
                    tail.message_started_at = Some(ts.to_rfc3339());
                    tail.user_input = None;
                    tail.tool_calls.clear();
                }
                let input = if source.agent_id == "claude"
                    && v["type"] == "user"
                    && !v["message"]["content"]
                        .as_array()
                        .is_some_and(|parts| parts.iter().any(|p| p["type"] == "tool_result"))
                {
                    activity_input::preview(&v["message"]["content"])
                } else if source.agent_id == "codex" {
                    activity_input::codex(
                        &v,
                        p["turn_id"]
                            .as_str()
                            .or_else(|| {
                                p["internal_chat_message_metadata_passthrough"]["turn_id"].as_str()
                            })
                            .or(tail.turn_id.as_deref()),
                    )
                } else {
                    None
                };
                let has_input = input.is_some();
                if let Some(text) = input
                    && tail
                        .user_input
                        .as_ref()
                        .is_none_or(|old| old.at <= ts.to_rfc3339())
                {
                    if source.agent_id == "claude" {
                        let message = v["uuid"]
                            .as_str()
                            .filter(|id| !id.is_empty() && id.len() <= 512)
                            .map(str::to_owned)
                            .unwrap_or_else(|| ts.to_rfc3339());
                        if tail.turn_id.as_ref() != Some(&message) {
                            tail.message_started_at = Some(ts.to_rfc3339());
                        }
                        tail.turn_id = Some(message);
                    } else {
                        if let Some(turn) = p["turn_id"].as_str().or_else(|| {
                            p["internal_chat_message_metadata_passthrough"]["turn_id"].as_str()
                        }) && tail.turn_id.as_deref() != Some(turn)
                        {
                            tail.turn_id = Some(turn.into());
                            tail.message_started_at = Some(ts.to_rfc3339());
                            tail.turn_closed = false;
                        }
                        if tail.message_started_at.is_none() {
                            tail.message_started_at = Some(ts.to_rfc3339());
                        }
                    }
                    tail.user_input = Some(UserInput {
                        text,
                        at: ts.to_rfc3339(),
                    });
                    tail.tool_calls.clear();
                }
                let mut tool_names = Vec::new();
                let mut remember = |id: &str, name: &str| {
                    let name = parser::safe_text(name, 100).0;
                    if !name.is_empty() && !tool_names.contains(&name) {
                        tool_names.push(name.clone());
                    }
                    if !id.is_empty() && id.len() <= 512 {
                        if tail.tool_calls.len() >= 32 {
                            tail.tool_calls.clear();
                        }
                        tail.tool_calls.insert(id.into(), name);
                    }
                };
                if source.agent_id == "codex"
                    && matches!(
                        p["type"].as_str(),
                        Some("function_call" | "custom_tool_call")
                    )
                {
                    remember(
                        p["call_id"].as_str().unwrap_or(""),
                        p["name"].as_str().unwrap_or("工具"),
                    );
                } else if source.agent_id == "claude"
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
                if tool_names.is_empty() {
                    let ids = if source.agent_id == "claude" {
                        v["message"]["content"]
                            .as_array()
                            .into_iter()
                            .flatten()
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
                        if let Some(name) = tail.tool_calls.remove(id)
                            && !tool_names.contains(&name)
                        {
                            tool_names.push(name);
                        }
                    }
                }
                let exec_evidence = if source.agent_id == "codex" {
                    events_codex::update_exec_evidence(tail, &v, p, ts, &declared_client)
                } else {
                    false
                };
                let phase = if source.agent_id == "codex" {
                    events_codex::codex_phase(&v, p, has_input)
                } else {
                    events_claude::claude_phase(&v, &tool_names)
                };
                if let Some((phase, mut step)) = phase {
                    let mut pending = tail.tool_calls.values().cloned().collect::<Vec<_>>();
                    pending.sort();
                    pending.dedup();
                    pending.truncate(8);
                    if phase == "tool_requested" {
                        for name in pending {
                            if !tool_names.contains(&name) && tool_names.len() < 8 {
                                tool_names.push(name);
                            }
                        }
                        if !tool_names.is_empty() {
                            step = format!("已提出调用：{}", tool_names.join("、"));
                        }
                    } else if phase == "tool_returned" && !pending.is_empty() {
                        step = format!(
                            "{}；仍待返回：{}",
                            if tool_names.is_empty() {
                                "工具结果已记录".into()
                            } else {
                                format!("{} 已返回", tool_names.join("、"))
                            },
                            pending.join("、")
                        );
                    }
                    let previous = tail.activity.as_ref();
                    if previous.is_some_and(|a| a.event_at > ts.to_rfc3339()) {
                        continue;
                    }
                    if source.agent_id == "codex" {
                        let turn = p["turn_id"].as_str().or_else(|| {
                            p["internal_chat_message_metadata_passthrough"]["turn_id"].as_str()
                        });
                        let terminal = ["waiting_input", "cancelled", "error"].contains(&phase);
                        if !terminal
                            && tail.turn_closed
                            && (turn.is_none() || turn == tail.turn_id.as_deref())
                        {
                            tail.tool_calls.clear();
                            continue;
                        }
                        if let Some(turn) = turn {
                            // A late snapshot may first see a later turn in
                            // the middle of a step. Its start is unknown;
                            // never promote the step timestamp to a message.
                            if tail.turn_id.as_deref().is_some_and(|old| old != turn)
                                && p["type"] != "task_started"
                            {
                                tail.message_started_at = None;
                                tail.user_input = None;
                            }
                            tail.turn_id = Some(turn.into());
                        }
                        tail.turn_closed = terminal;
                    }
                    if ["waiting_input", "cancelled", "error"].contains(&phase) {
                        tail.tool_calls.clear();
                    }
                    let ttft = if p["type"] == "task_complete" && p["error"].is_null() {
                        p["time_to_first_token_ms"]
                            .as_f64()
                            .filter(|v| v.is_finite() && *v >= 0.0)
                    } else {
                        None
                    };
                    let model = if source.agent_id == "claude" {
                        if ["processing", "error", "cancelled"].contains(&phase) {
                            // The next turn's model is not established by its
                            // user message or a synthetic API error response.
                            None
                        } else {
                            v["message"]["model"]
                                .as_str()
                                .filter(|model| !model.is_empty() && model.len() <= 250)
                                .map(|model| sanitize_label(model, 250))
                                .or_else(|| previous.and_then(|a| a.model.clone()))
                        }
                    } else {
                        snapshot
                            .meta
                            .get(&path)
                            .and_then(|(_, model, _)| model.clone())
                            .or_else(|| previous.and_then(|a| a.model.clone()))
                    };
                    tail.activity_call_id = p["call_id"]
                        .as_str()
                        .or_else(|| p["item"]["id"].as_str())
                        .map(str::to_owned);
                    tail.activity = Some(NativeActivity {
                        message_usage: tail
                            .turn_id
                            .as_ref()
                            .and_then(|id| tail.message_usages.get(id))
                            .cloned(),
                        turn_id: tail.turn_id.clone(),
                        #[cfg(any(target_os = "macos", test))]
                        call_id: tail.activity_call_id.clone(),
                        agent_product_id: if exec_evidence && declared_client.is_none() {
                            Some("codex-cli".into())
                        } else if exec_evidence && tail.product.as_deref() == Some("codex-desktop")
                        {
                            None
                        } else {
                            tail.product.clone()
                        },
                        agent_attribution: if source.agent_id == "claude" {
                            crate::agents::claude_client_evidence(&v).map(str::to_owned)
                        } else if declared_client == Some(None) {
                            Some("unrecognized_client".into())
                        } else if exec_evidence && tail.product.as_deref() == Some("codex-desktop")
                        {
                            Some("conflicting_evidence".into())
                        } else if exec_evidence && declared_client.is_none() {
                            Some("native_exec_turn".into())
                        } else {
                            tail.product.as_ref().map(|_| "native_record".into())
                        },
                        id: format!("{}:{id}", source.agent_id),
                        session_id: format!("{}:{id}", source.agent_id),
                        agent_id: source.agent_id.clone(),
                        title: summary.map(|s| s.title.clone()).unwrap_or_else(|| {
                            previous
                                .map_or_else(|| "新会话 · 标题索引中".into(), |a| a.title.clone())
                        }),
                        project: summary
                            .and_then(|s| s.project_name.clone())
                            .or_else(|| previous.and_then(|a| a.project.clone())),
                        model,
                        phase: phase.into(),
                        step: parser::safe_text(&step, 160).0,
                        user_input: tail.user_input.clone(),
                        tool_names,
                        message_started_at: tail.message_started_at.clone(),
                        event_at: ts.to_rfc3339(),
                        turn_ttft_ms: ttft,
                        realtime: None,
                        telemetry: None,
                        stale: false,
                    });
                    // Preserve every observed message while a cold tail is
                    // replayed, not just the final message in the file.
                    if let Some(activity) = tail.activity.as_ref()
                        && (public_message_id(&activity.turn_id).is_some()
                            || activity.message_started_at.is_some())
                    {
                        let mut saved = activity.clone();
                        saved.id = message_key(&saved);
                        watch.database_recent.insert(saved.id.clone(), saved);
                        if watch.database_recent.len() > 512
                            && let Some(oldest) = watch
                                .database_recent
                                .values()
                                .min_by_key(|a| &a.event_at)
                                .map(|a| a.id.clone())
                        {
                            watch.database_recent.remove(&oldest);
                        }
                    }
                }
            }
            tail.offset = offset;
            tail.modified = modified;
            tail.changed_at = changed_at;
        }
    }
    (seen, failed)
}
