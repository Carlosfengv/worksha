use super::{ActivitySpan, NativeActivity, NativeWatch, Tail, message_key, prune};
use crate::sessions::{
    NativeSessions, SessionSummary, SourceStatus,
    activity_input_cache::{CachedInput, CachedNative},
    activity_performance::MessageUsage,
    stamp, unique_files,
};
use chrono::{DateTime, Utc};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

pub(super) type AttributionMap = HashMap<String, (Option<String>, Option<&'static str>)>;
pub(super) type FileStamp = (u64, u128, u64, u64, u128);

impl Tail {
    fn matches_stamp(&self, mark: FileStamp) -> bool {
        mark.0 == self.offset
            && Some(mark.1)
                == self
                    .modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|age| age.as_nanos())
            && (mark.2, mark.3) == self.file_identity
            && mark.4 == self.changed_at
    }
}

pub(super) struct CatalogSnapshot {
    pub indexed_paths: HashSet<PathBuf>,
    pub indexed_source_paths: HashMap<String, PathBuf>,
    pub indexed_last: HashMap<String, (NativeActivity, FileStamp)>,
    pub indexed_history: Vec<NativeActivity>,
    completed_tools: HashMap<String, Vec<ActivitySpan>>,
    pub meta: HashMap<PathBuf, (SessionSummary, Option<String>, AttributionMap)>,
}

pub(super) fn build_catalog_snapshot(sessions: &NativeSessions) -> Option<CatalogSnapshot> {
    let Ok(catalog) = sessions.catalog.lock() else {
        return None;
    };
    let indexed_paths: HashSet<_> = catalog.files.keys().cloned().collect();
    let files = unique_files(&catalog)
        .into_iter()
        .map(|file| {
            (
                file.path.clone(),
                file.summary.clone(),
                file.calls.clone(),
                file.activity_messages.clone(),
                file.stamp,
            )
        })
        .collect::<Vec<_>>();
    drop(catalog);

    let mut meta = HashMap::new();
    let mut indexed_source_paths = HashMap::new();
    let mut indexed_last = HashMap::new();
    let mut history = Vec::new();
    let mut completed_tools = HashMap::<String, Vec<ActivitySpan>>::new();
    let now = Utc::now();
    for (path, summary, calls, messages, file_stamp) in files {
        // The native index records OpenCode execution start/end independently
        // of live polling. Only include measured intervals with exact turn IDs.
        if summary.agent_id == "opencode" {
            for call in calls.iter().rev().take(256) {
                if !matches!(call.kind.as_str(), "tool" | "mcp" | "skill") {
                    continue;
                }
                let (Some(end), Some(ms)) = (call.result_at, call.duration_ms) else {
                    continue;
                };
                if !(0..=10800).contains(&now.signed_duration_since(end).num_seconds()) {
                    continue;
                }
                let Some(start) = call
                    .timestamp
                    .as_deref()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                else {
                    continue;
                };
                if u64::try_from(end.signed_duration_since(start).num_milliseconds()) != Ok(ms)
                    || ms == 0
                {
                    continue;
                }
                let spans = completed_tools.entry(call.turn_id.clone()).or_default();
                if spans.len() < 32 {
                    let name = call.tool_name.as_deref().unwrap_or(&call.name);
                    let mut span = ActivitySpan::new(
                        start.timestamp_millis(),
                        "tool_running",
                        Some(crate::sessions::sanitize_label(name, 100)),
                    );
                    span.end_ms = Some(end.timestamp_millis());
                    span.returned = true;
                    spans.push(span);
                }
            }
        }
        indexed_source_paths.insert(summary.id.clone(), path.clone());
        let model = calls.iter().rev().find_map(|c| c.model.clone());
        let attribution = calls
            .iter()
            .filter(|c| {
                matches!(
                    c.agent_attribution,
                    Some("desktop_tool_execution" | "conflicting_evidence" | "ambiguous_evidence")
                )
            })
            .filter_map(|c| {
                c.id.strip_prefix(c.session_id.as_str())
                    .and_then(|rest| rest.strip_prefix(":call:"))
                    .map(|id| {
                        (
                            id.to_owned(),
                            (c.agent_product_id.clone(), c.agent_attribution),
                        )
                    })
            })
            .collect::<HashMap<_, _>>();
        let last_entry = messages.last().cloned();
        if let Some(last) = last_entry
            && let Some(current) = stamp(&path)
        {
            if current == file_stamp {
                indexed_last.insert(summary.id.clone(), (last, file_stamp));
            }
            if current == file_stamp
                || (current.0 > file_stamp.0
                    && (current.2, current.3) == (file_stamp.2, file_stamp.3))
            {
                history.extend(
                    messages
                        .iter()
                        .filter(|activity| {
                            DateTime::parse_from_rfc3339(&activity.event_at).is_ok_and(|at| {
                                (0..=86_400_000)
                                    .contains(&now.signed_duration_since(at).num_milliseconds())
                            })
                        })
                        .map(|activity| {
                            let mut activity = activity.clone();
                            activity.title = summary.title.clone();
                            activity.project = summary.project_name.clone();
                            activity
                        }),
                );
            }
        }
        meta.insert(path, (summary, model, attribution));
    }
    history.sort_by(|a, b| b.event_at.cmp(&a.event_at));
    let mut counts = HashMap::new();
    let indexed_history = history
        .into_iter()
        .filter(|activity| {
            let count = counts.entry(activity.agent_id.clone()).or_insert(0);
            *count += 1;
            *count <= 128
        })
        .collect::<Vec<_>>();

    Some(CatalogSnapshot {
        completed_tools,
        indexed_paths,
        indexed_source_paths,
        indexed_last,
        indexed_history,
        meta,
    })
}

pub(super) fn reconcile_activities(
    watch: &mut NativeWatch,
    sessions: &NativeSessions,
    sources: &[SourceStatus],
    snapshot: CatalogSnapshot,
    seen: HashSet<PathBuf>,
    failed: bool,
) -> Vec<NativeActivity> {
    watch.tails.retain(|path, _| seen.contains(path));
    let canonical_sources = watch
        .canonical_tails()
        .into_iter()
        .map(|(session, (path, _))| (session, path.clone()))
        .collect::<HashMap<_, _>>();
    let valid_sessions = canonical_sources.keys().cloned().collect::<HashSet<_>>();
    watch.database_recent.retain(|_, a| {
        !["claude", "codex"].contains(&a.agent_id.as_str())
            || valid_sessions.contains(&a.session_id)
    });
    watch.checked_at = Some(Utc::now().to_rfc3339());
    let mut activities: HashMap<String, NativeActivity> = HashMap::new();
    for (path, tail) in watch.canonical_tails().into_values() {
        let Some(activity) = tail.activity.as_ref() else {
            continue;
        };
        let mut a = activity.clone();
        a.user_input = tail.user_input.clone();
        a.message_started_at = tail.message_started_at.clone();
        if let Some(indexed) = snapshot
            .indexed_last
            .get(&a.session_id)
            .filter(|(history, mark)| history.event_at == a.event_at && tail.matches_stamp(*mark))
            .map(|(history, _)| history)
            && ((a.turn_id.is_none() && a.message_started_at.is_none())
                || (a.turn_id.is_some() && a.turn_id == indexed.turn_id))
        {
            // The full index and tail describe the same unchanged file snapshot
            // and its last business event, so its message identity is explicit.
            a.turn_id = a.turn_id.or_else(|| indexed.turn_id.clone());
            a.message_started_at = a
                .message_started_at
                .or_else(|| indexed.message_started_at.clone());
            a.user_input = a.user_input.or_else(|| indexed.user_input.clone());
        }
        if let Some((product, attribution)) = tail.activity_call_id.as_ref().and_then(|id| {
            snapshot
                .meta
                .get(path)
                .and_then(|(_, _, calls)| calls.get(id))
        }) {
            let conflict =
                a.agent_product_id.is_some() && product.is_some() && a.agent_product_id != *product;
            a.agent_product_id = if conflict { None } else { product.clone() };
            a.agent_attribution = if conflict {
                Some("conflicting_evidence".into())
            } else {
                attribution.map(str::to_owned)
            };
        }
        // Silence is expected while a tool runs or hands control back to the
        // agent. Only the current, fully read tail can keep that turn live.
        let quiet = DateTime::parse_from_rfc3339(&a.event_at)
            .is_ok_and(|t| Utc::now().signed_duration_since(t).num_seconds() > 30);
        a.stale |= quiet
            && !matches!(a.phase.as_str(), "waiting_input" | "cancelled" | "error")
            && !(tail.tracks_tool() && stamp(path).is_some_and(|mark| tail.matches_stamp(mark)));
        a.id = message_key(&a);
        if activities
            .get(&a.id)
            .is_none_or(|old| old.event_at < a.event_at)
        {
            activities.insert(a.id.clone(), a);
        }
    }
    let mut current_ids = activities
        .values()
        .map(|row| (row.session_id.clone(), row.id.clone()))
        .collect::<HashMap<_, _>>();
    watch.database_recent.retain(|_, row| {
        row.turn_id.is_some()
            || row.message_started_at.is_some()
            || !snapshot.indexed_last.contains_key(&row.session_id)
    });
    for mut history in snapshot.indexed_history {
        if canonical_sources.get(&history.session_id)
            != snapshot.indexed_source_paths.get(&history.session_id)
        {
            continue;
        }
        history.id = message_key(&history);
        let current = activities
            .entry(history.id.clone())
            .or_insert_with(|| history.clone());
        MessageUsage::merge(&mut current.message_usage, history.message_usage.clone());
        if history.user_input.as_ref().is_some_and(|input| {
            current
                .user_input
                .as_ref()
                .is_none_or(|old| old.at <= input.at)
        }) {
            current.user_input = history.user_input;
        }
        current.message_started_at = current
            .message_started_at
            .clone()
            .or(history.message_started_at);
        current.model = current.model.clone().or(history.model);
        current.turn_ttft_ms = current.turn_ttft_ms.or(history.turn_ttft_ms);
    }
    // Several turns can share a session; resolve its label once from the
    // freshest event before updating older cached turns.
    let mut latest_label = HashMap::new();
    for row in activities.values() {
        let label = latest_label.entry(&row.session_id).or_insert(row);
        if (&row.event_at, &row.id) > (&label.event_at, &label.id) {
            *label = row;
        }
    }
    for old in watch.database_recent.values_mut() {
        if let Some(row) = latest_label.get(&old.session_id) {
            old.title.clone_from(&row.title);
            old.project.clone_from(&row.project);
        }
    }
    for activity in activities.values() {
        watch
            .database_recent
            .insert(activity.id.clone(), activity.clone());
    }
    watch.error = failed.then(|| "部分原生活动来源不可读取".into());
    for source in sources.iter().filter(|s| s.enabled) {
        match sessions.database_activities(source) {
            Ok(Some((rows, limited))) => {
                if source.agent_id == "opencode" && !limited {
                    let current = rows.iter().map(message_key).collect::<HashSet<_>>();
                    watch
                        .database_recent
                        .retain(|id, a| a.agent_id != "opencode" || current.contains(id));
                }
                if limited {
                    watch.error = Some("部分原生活动来源不可读取".into());
                }
                for mut activity in rows {
                    activity.id = message_key(&activity);
                    if activity.stale
                        && activity.phase == "processing"
                        && let Some(old) = watch.database_recent.get(&activity.id)
                        && old.event_at > activity.event_at
                    {
                        let input = activity.user_input.clone();
                        activity = old.clone();
                        activity.stale = true;
                        activity.user_input = input.or(activity.user_input);
                    }
                    watch
                        .database_recent
                        .insert(activity.id.clone(), activity.clone());
                    activities.insert(activity.id.clone(), activity);
                }
            }
            Ok(None) => {}
            Err(_) => {
                watch.error = Some("部分原生活动来源不可读取".into());
            }
        }
    }
    prune::trim_database_recent(watch, Utc::now());
    for activity in watch.database_recent.values() {
        activities.entry(activity.id.clone()).or_insert_with(|| {
            // Some databases only expose running steps. Absence is not
            // completion evidence: retain metadata with its original time.
            let mut retained = activity.clone();
            retained.stale =
                !["waiting_input", "cancelled", "error"].contains(&retained.phase.as_str());
            retained
        });
    }
    let mut rows: Vec<_> = activities.into_values().collect();
    rows.sort_by(|a, b| b.event_at.cmp(&a.event_at));
    #[cfg(target_os = "macos")]
    crate::sessions::codex_runtime::attribute(
        &sessions.home,
        &mut rows,
        &mut watch.runtime_evidence,
    );
    for row in &rows {
        watch.database_recent.insert(row.id.clone(), row.clone());
    }
    for row in &mut rows {
        if row.agent_id == "opencode"
            && let Some(turn) = &row.turn_id
            && let Some(spans) = snapshot
                .completed_tools
                .get(&format!("{}:turn:{turn}", row.session_id))
        {
            row.spans
                .extend(spans.iter().take(32 - row.spans.len()).cloned());
        }
    }
    let latest_sources = prune::recheck_published_sources(watch, sessions, &mut rows);
    let input_stamps: HashMap<_, _> = watch
        .canonical_tails()
        .into_iter()
        .map(|(session, (_, tail))| {
            let stamp = format!(
                "{}:{}:{}:{}:{}",
                tail.file_identity.0,
                tail.file_identity.1,
                tail.modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
                tail.offset,
                tail.changed_at
            );
            (session, stamp)
        })
        .collect();
    watch.input_cache.retain(|row| {
        latest_sources
            .iter()
            .any(|s| s.enabled && s.agent_id == row.agent)
            && row
                .session_id
                .as_ref()
                .is_some_and(|id| input_stamps.get(id) == row.source_stamp.as_ref())
    });
    for row in &mut rows {
        if row.turn_id.is_none()
            && row.message_started_at.is_none()
            && let Some(saved) = watch.input_cache.values().find(|saved| {
                saved.session_id.as_ref() == Some(&row.session_id)
                    && saved
                        .native
                        .as_ref()
                        .is_some_and(|native| native.latest && native.event_at == row.event_at)
            })
            && let Some(native) = &saved.native
        {
            row.turn_id = native.message_id.clone();
            row.message_usage = None;
            row.message_started_at = saved.started_at.clone();
            row.id = message_key(row);
            row.user_input = Some(saved.input.clone());
            row.model = row.model.clone().or(native.model.clone());
            row.turn_ttft_ms = row.turn_ttft_ms.or(native.ttft_ms);
            current_ids.insert(row.session_id.clone(), row.id.clone());
        }
    }
    let cached_bases: HashMap<_, _> = watch
        .canonical_tails()
        .into_iter()
        .filter_map(|(session, (_, tail))| {
            tail.activity.clone().map(|activity| (session, activity))
        })
        .collect();
    let mut restored_counts = HashMap::new();
    for row in &rows {
        *restored_counts
            .entry(row.agent_id.clone())
            .or_insert(0_usize) += 1;
    }
    let mut cached_messages = watch.input_cache.values().collect::<Vec<_>>();
    cached_messages.sort_by(|a, b| {
        b.native
            .as_ref()
            .map(|row| &row.event_at)
            .cmp(&a.native.as_ref().map(|row| &row.event_at))
            .then_with(|| a.key.cmp(&b.key))
    });
    for saved in cached_messages {
        let Some(native) = &saved.native else {
            continue;
        };
        let Some(mut row) = saved
            .session_id
            .as_ref()
            .and_then(|id| cached_bases.get(id))
            .cloned()
        else {
            continue;
        };
        if row.agent_id != saved.agent
            || restored_counts.get(&row.agent_id).copied().unwrap_or(0) >= 128
            || rows.iter().any(|row| row.id == saved.key)
            || !DateTime::parse_from_rfc3339(&native.event_at).is_ok_and(|at| {
                (0..=86_400_000).contains(&Utc::now().signed_duration_since(at).num_milliseconds())
            })
        {
            continue;
        }
        row.turn_id = native.message_id.clone();
        row.spans.clear();
        row.message_usage = None;
        row.message_started_at = saved.started_at.clone();
        row.id = message_key(&row);
        if row.id != saved.key {
            continue;
        }
        row.user_input = Some(saved.input.clone());
        row.model = native.model.clone();
        row.phase = native.phase.clone();
        row.stale = !["waiting_input", "cancelled", "error"].contains(&row.phase.as_str());
        row.step = "历史消息已恢复".into();
        row.event_at = native.event_at.clone();
        row.turn_ttft_ms = native.ttft_ms;
        row.tool_names.clear();
        row.agent_product_id = None;
        row.agent_attribution = None;
        #[cfg(any(target_os = "macos", test))]
        {
            row.call_id = None;
        }
        *restored_counts.entry(row.agent_id.clone()).or_default() += 1;
        rows.push(row);
    }
    for row in &mut rows {
        if row.user_input.is_none()
            && let Some(saved) = watch.input_cache.get(&row.id)
            && saved.agent == row.agent_id
            && saved.session_id.as_ref() == Some(&row.session_id)
            && saved
                .source_stamp
                .as_ref()
                .is_some_and(|stamp| input_stamps.get(&row.session_id) == Some(stamp))
            && DateTime::parse_from_rfc3339(&saved.input.at).ok()
                <= DateTime::parse_from_rfc3339(&row.event_at).ok()
        {
            row.user_input = Some(saved.input.clone());
            row.message_started_at = row.message_started_at.clone().or(saved.started_at.clone());
        }
        if let Some(input) = &row.user_input {
            if let Some(stamp) = input_stamps.get(&row.session_id) {
                watch.input_cache.insert(CachedInput {
                    key: row.id.clone(),
                    agent: row.agent_id.clone(),
                    session_id: Some(row.session_id.clone()),
                    started_at: row.message_started_at.clone(),
                    source_stamp: Some(stamp.clone()),
                    native: Some(CachedNative {
                        latest: current_ids.get(&row.session_id) == Some(&row.id),
                        message_id: row.turn_id.clone(),
                        event_at: row.event_at.clone(),
                        phase: row.phase.clone(),
                        model: row.model.clone(),
                        ttft_ms: row.turn_ttft_ms,
                    }),
                    input: input.clone(),
                });
            }
            watch.database_recent.insert(row.id.clone(), row.clone());
        }
    }
    if let Err(message) = watch.input_cache.commit() {
        watch.error = Some(message);
    } else if watch.error.is_none() {
        watch.error = watch.input_cache.error.clone();
    }
    rows.sort_by(|a, b| b.event_at.cmp(&a.event_at));
    rows
}
