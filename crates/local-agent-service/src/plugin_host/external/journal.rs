//! Cross-agent gateway activity journal collector, summarizer, and scheduler.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{LazyLock, Mutex},
    time::Duration,
};

use chrono::{DateTime, Local, Utc};
use local_agent_core::{
    Provider,
    domain::{SessionFilter, facts::FactCandidate},
    observation::ModelObservation,
    plugin::platform::{
        JournalCadence, JournalDef, JournalNoteDetail, JournalNoteSummary, JournalStatus,
        JournalStorageMode, JournalTargetKind, JournalTargetOption,
    },
    sessions::{SessionQuery, SessionSummary},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, process::Command};

use crate::AppState;

use super::{Checked, PlatformStore, Result, Selection, directory, fail, open_store, run_sync};

const MAX_CONTEXT_BYTES: usize = 20 * 1024;
const MAX_NOTE_BYTES: usize = 256 * 1024;
const MAX_NOTES_LIST: usize = 200;
const HTTP_TIMEOUT: Duration = Duration::from_secs(90);
const CLI_TIMEOUT: Duration = Duration::from_secs(120);

static RUNNING_PLUGINS: LazyLock<Mutex<BTreeSet<String>>> = LazyLock::new(Default::default);

struct RunGuard(String);

impl RunGuard {
    fn try_acquire(plugin_id: &str) -> Option<Self> {
        let mut set = RUNNING_PLUGINS.lock().ok()?;
        if set.insert(plugin_id.to_owned()) {
            Some(Self(plugin_id.to_owned()))
        } else {
            None
        }
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = RUNNING_PLUGINS.lock() {
            set.remove(&self.0);
        }
    }
}

fn is_running(plugin_id: &str) -> bool {
    RUNNING_PLUGINS
        .lock()
        .ok()
        .is_some_and(|set| set.contains(plugin_id))
}

#[derive(Clone, Debug)]
struct SavedConfig {
    cadence: JournalCadence,
    target_kind: Option<JournalTargetKind>,
    target_id: Option<String>,
    custom_dir_path: Option<String>,
    custom_device: Option<i64>,
    custom_inode: Option<i64>,
    last_run_at: Option<String>,
    last_window_end: Option<String>,
    last_error: Option<String>,
    updated_at: Option<String>,
}

pub(super) fn default_dir(state: &AppState, plugin_id: &str) -> PathBuf {
    state.plugins.root.join("plugin-journals").join(plugin_id)
}

fn parse_cadence(raw: &str) -> Option<JournalCadence> {
    match raw {
        "1h" => Some(JournalCadence::Hourly1),
        "2h" => Some(JournalCadence::Hourly2),
        "4h" => Some(JournalCadence::Hourly4),
        "daily" => Some(JournalCadence::Daily),
        "weekly" => Some(JournalCadence::Weekly),
        "manual" => Some(JournalCadence::Manual),
        _ => None,
    }
}

fn parse_target_kind(raw: &str) -> Option<JournalTargetKind> {
    match raw {
        "model-service" => Some(JournalTargetKind::ModelService),
        "provider" => Some(JournalTargetKind::Provider),
        "local-agent" => Some(JournalTargetKind::LocalAgent),
        _ => None,
    }
}

fn load_config(
    db: &Connection,
    plugin_id: &str,
    selection: &Selection,
    def: &JournalDef,
) -> Result<SavedConfig> {
    let row = db
        .query_row(
            "SELECT digest, host_revision, cadence, target_kind, target_id,
                    custom_dir_path, custom_device, custom_inode,
                    last_run_at, last_window_end, last_error, updated_at
             FROM ext_journal_configs
             WHERE plugin_id = ?1",
            [plugin_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                    r.get::<_, Option<i64>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, Option<String>>(11)?,
                ))
            },
        )
        .optional()
        .checked("invalid_record")?;

    let Some((
        digest,
        host_revision,
        cadence_raw,
        target_kind_raw,
        target_id,
        custom_dir_path,
        custom_device,
        custom_inode,
        last_run_at,
        last_window_end,
        last_error,
        updated_at,
    )) = row
    else {
        return Ok(SavedConfig {
            cadence: def.default_cadence,
            target_kind: None,
            target_id: None,
            custom_dir_path: None,
            custom_device: None,
            custom_inode: None,
            last_run_at: None,
            last_window_end: None,
            last_error: None,
            updated_at: None,
        });
    };

    let custom_valid =
        digest == selection.digest && host_revision == selection.revision.to_string();
    Ok(SavedConfig {
        cadence: parse_cadence(&cadence_raw).unwrap_or(def.default_cadence),
        target_kind: target_kind_raw.as_deref().and_then(parse_target_kind),
        target_id,
        custom_dir_path: if custom_valid { custom_dir_path } else { None },
        custom_device: if custom_valid { custom_device } else { None },
        custom_inode: if custom_valid { custom_inode } else { None },
        last_run_at,
        last_window_end,
        last_error,
        updated_at,
    })
}

fn note_count(db: &Connection, plugin_id: &str) -> Result<u64> {
    let count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM ext_journal_notes WHERE plugin_id = ?1",
            [plugin_id],
            |r| r.get(0),
        )
        .checked("invalid_record")?;
    count.try_into().checked("invalid_record")
}

fn list_notes(db: &Connection, plugin_id: &str) -> Result<Vec<JournalNoteSummary>> {
    let mut stmt = db
        .prepare(
            "SELECT note_id, title, cadence, window_start, window_end, date_key,
                    time_label, generator_label, request_count, relative_path, created_at
             FROM ext_journal_notes
             WHERE plugin_id = ?1
             ORDER BY window_end DESC, created_at DESC
             LIMIT ?2",
        )
        .checked("invalid_record")?;
    let rows = stmt
        .query_map(params![plugin_id, MAX_NOTES_LIST as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, String>(9)?,
                r.get::<_, String>(10)?,
            ))
        })
        .checked("invalid_record")?;
    let mut out = Vec::new();
    for item in rows {
        let (
            note_id,
            title,
            cadence_raw,
            window_start,
            window_end,
            date_key,
            time_label,
            generator_label,
            request_count,
            relative_path,
            created_at,
        ) = item.checked("invalid_record")?;
        out.push(JournalNoteSummary {
            note_id,
            title,
            cadence: parse_cadence(&cadence_raw).unwrap_or(JournalCadence::Hourly1),
            window_start,
            window_end,
            date_key,
            time_label,
            generator_label,
            request_count: request_count.max(0) as u64,
            relative_path,
            created_at,
        });
    }
    Ok(out)
}

fn load_note_detail(
    db: &Connection,
    plugin_id: &str,
    note_id: &str,
) -> Result<Option<JournalNoteDetail>> {
    let markdown: Option<String> = db
        .query_row(
            "SELECT markdown FROM ext_journal_notes WHERE plugin_id = ?1 AND note_id = ?2",
            params![plugin_id, note_id],
            |r| r.get(0),
        )
        .optional()
        .checked("invalid_record")?;
    Ok(markdown.map(|markdown| JournalNoteDetail {
        note_id: note_id.to_owned(),
        markdown,
    }))
}

pub(super) fn list_targets(state: &AppState) -> Vec<JournalTargetOption> {
    let mut targets = Vec::new();
    if let Ok((services, providers)) = state.store_readers.read(
        || fail("busy"),
        |store| {
            let services = store.model_services().unwrap_or_default();
            let providers = store.providers().unwrap_or_default();
            Ok((services, providers))
        },
    ) {
        for service in services {
            let available = !service.models.is_empty();
            let model_hint = service
                .models
                .first()
                .map(|m| format!("{} · {}", m.provider.name, m.provider.model));
            targets.push(JournalTargetOption {
                kind: JournalTargetKind::ModelService,
                id: service.id,
                label: format!("模型服务 · {}", service.name),
                available,
                detail: model_hint,
            });
        }
        for provider in providers {
            targets.push(JournalTargetOption {
                kind: JournalTargetKind::Provider,
                id: provider.id,
                label: format!("Provider · {} ({})", provider.name, provider.model),
                available: true,
                detail: Some(provider.protocol),
            });
        }
    }
    for (id, label) in [
        ("claude", "本机 Agent · Claude Code"),
        ("opencode", "本机 Agent · OpenCode"),
    ] {
        let bin = crate::providers::binary(id);
        targets.push(JournalTargetOption {
            kind: JournalTargetKind::LocalAgent,
            id: id.into(),
            label: label.into(),
            available: bin.is_some(),
            detail: bin.map(|p| p.display().to_string()),
        });
    }
    targets
}

pub(super) fn status_summary(
    state: &AppState,
    db: &Connection,
    plugin_id: &str,
    selection: &Selection,
    def: &JournalDef,
) -> Result<JournalStatus> {
    let config = load_config(db, plugin_id, selection, def)?;
    let (storage_mode, storage_path) = match &config.custom_dir_path {
        Some(path) => (JournalStorageMode::CustomDirectory, path.clone()),
        None => (
            JournalStorageMode::AppDefault,
            default_dir(state, plugin_id).display().to_string(),
        ),
    };
    Ok(JournalStatus {
        cadence: config.cadence,
        target_kind: config.target_kind,
        target_id: config.target_id,
        storage_mode,
        storage_path,
        running: is_running(plugin_id),
        last_run_at: config.last_run_at,
        last_error: config.last_error,
        note_count: note_count(db, plugin_id)?,
        targets: vec![],
        notes: vec![],
        selected_note: None,
    })
}

pub(super) fn slot_status(
    state: &AppState,
    db: &Connection,
    plugin_id: &str,
    selection: &Selection,
    def: &JournalDef,
    selected_note_id: Option<&str>,
) -> Result<JournalStatus> {
    let mut summary = status_summary(state, db, plugin_id, selection, def)?;
    summary.targets = list_targets(state);
    summary.notes = list_notes(db, plugin_id)?;
    let chosen_id = selected_note_id
        .filter(|id| summary.notes.iter().any(|n| n.note_id == *id))
        .or_else(|| summary.notes.first().map(|n| n.note_id.as_str()));
    if let Some(note_id) = chosen_id {
        summary.selected_note = load_note_detail(db, plugin_id, note_id)?;
    }
    Ok(summary)
}

pub(super) fn configure(
    db: &Connection,
    plugin_id: &str,
    selection: &Selection,
    def: &JournalDef,
    cadence: JournalCadence,
    target_kind: Option<JournalTargetKind>,
    target_id: Option<String>,
) -> Result<()> {
    if !def.cadences.is_empty() && !def.cadences.contains(&cadence) {
        return Err(fail("invalid_input"));
    }
    if target_kind.is_some() != target_id.as_ref().is_some_and(|id| !id.trim().is_empty()) {
        return Err(fail("invalid_input"));
    }
    let clean_target_id = target_id.map(|id| id.trim().to_owned());
    db.execute(
        "INSERT INTO ext_journal_configs (
            plugin_id, digest, host_revision, cadence, target_kind, target_id, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, strftime('%Y-%m-%dT%H:%M:%fZ','now'))
         ON CONFLICT(plugin_id) DO UPDATE SET
            digest = excluded.digest,
            host_revision = excluded.host_revision,
            cadence = excluded.cadence,
            target_kind = excluded.target_kind,
            target_id = excluded.target_id,
            last_error = NULL,
            updated_at = excluded.updated_at",
        params![
            plugin_id,
            selection.digest,
            selection.revision.to_string(),
            cadence.as_str(),
            target_kind.map(JournalTargetKind::as_str),
            clean_target_id,
        ],
    )
    .checked("unavailable")?;
    Ok(())
}

pub(super) fn set_custom_directory(
    db: &Connection,
    plugin_id: &str,
    selection: &Selection,
    def: &JournalDef,
    path: &str,
    device: i64,
    inode: i64,
) -> Result<()> {
    db.execute(
        "INSERT INTO ext_journal_configs (
            plugin_id, digest, host_revision, cadence, custom_dir_path, custom_device, custom_inode, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, strftime('%Y-%m-%dT%H:%M:%fZ','now'))
         ON CONFLICT(plugin_id) DO UPDATE SET
            digest = excluded.digest,
            host_revision = excluded.host_revision,
            custom_dir_path = excluded.custom_dir_path,
            custom_device = excluded.custom_device,
            custom_inode = excluded.custom_inode,
            last_error = NULL,
            updated_at = excluded.updated_at",
        params![
            plugin_id,
            selection.digest,
            selection.revision.to_string(),
            def.default_cadence.as_str(),
            path,
            device,
            inode,
        ],
    )
    .checked("unavailable")?;
    Ok(())
}

pub(super) fn reset_directory(db: &Connection, plugin_id: &str) -> Result<()> {
    db.execute(
        "UPDATE ext_journal_configs
         SET custom_dir_path = NULL, custom_device = NULL, custom_inode = NULL,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
         WHERE plugin_id = ?1",
        [plugin_id],
    )
    .checked("unavailable")?;
    Ok(())
}

pub(super) fn delete_note(db: &Connection, plugin_id: &str, note_id: &str) -> Result<()> {
    db.execute(
        "DELETE FROM ext_journal_notes WHERE plugin_id = ?1 AND note_id = ?2",
        params![plugin_id, note_id],
    )
    .checked("unavailable")?;
    Ok(())
}

struct WindowData {
    request_count: u64,
    context_text: String,
    fallback_markdown: String,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn extract_prompt_snippet(body: &Value) -> Option<String> {
    // OpenAI / Anthropic messages array: take the last non-system user message
    if let Some(messages) = body.get("messages").and_then(Value::as_array) {
        for message in messages.iter().rev() {
            if message.get("role").and_then(Value::as_str) != Some("user") {
                continue;
            }
            if let Some(text) = message.get("content").and_then(Value::as_str) {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return Some(truncate_chars(trimmed, 240));
                }
            }
            if let Some(parts) = message.get("content").and_then(Value::as_array) {
                for part in parts.iter().rev() {
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            return Some(truncate_chars(trimmed, 240));
                        }
                    }
                }
            }
        }
    }
    // OpenAI Responses API input
    if let Some(input) = body.get("input") {
        if let Some(text) = input.as_str() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(truncate_chars(trimmed, 240));
            }
        }
        if let Some(items) = input.as_array() {
            for item in items.iter().rev() {
                if item.get("role").and_then(Value::as_str) == Some("user") {
                    if let Some(text) = item.get("content").and_then(Value::as_str) {
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            return Some(truncate_chars(trimmed, 240));
                        }
                    }
                    if let Some(parts) = item.get("content").and_then(Value::as_array) {
                        for part in parts.iter().rev() {
                            if let Some(text) = part.get("text").and_then(Value::as_str) {
                                let trimmed = text.trim();
                                if !trimmed.is_empty() {
                                    return Some(truncate_chars(trimmed, 240));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn load_diagnostic_snippets(state: &AppState, request_ids: &[String]) -> BTreeMap<String, String> {
    let mut snippets = BTreeMap::new();
    if request_ids.is_empty() {
        return snippets;
    }
    let Some(data_dir) = state.plugins.root.parent() else {
        return snippets;
    };
    let diag_path = data_dir.join("observation/request-diagnostics.sqlite3");
    let Ok(db) = Connection::open_with_flags(
        diag_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    ) else {
        return snippets;
    };
    let _ = db.busy_timeout(Duration::from_millis(100));
    let Ok(mut stmt) = db.prepare(
        "SELECT body FROM exchange WHERE request_id = ?1 AND side IN (0, 2) AND body IS NOT NULL LIMIT 1",
    ) else {
        return snippets;
    };
    for id in request_ids {
        if let Ok(Some(body_str)) = stmt.query_row([id], |r| r.get::<_, String>(0)).optional()
            && let Ok(parsed) = serde_json::from_str::<Value>(&body_str)
            && let Some(snippet) = extract_prompt_snippet(&parsed)
        {
            snippets.insert(id.clone(), snippet);
        }
    }
    snippets
}

struct ObservedSessionItem {
    source_label: String,
    project: Option<String>,
    title: String,
    model: Option<String>,
    updated_at: DateTime<Utc>,
    input_tokens: u64,
    output_tokens: u64,
    message_count: usize,
    tool_calls: usize,
    highlights: Vec<String>,
}

fn parse_rfc3339_utc(value: Option<&str>) -> Option<DateTime<Utc>> {
    value
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

fn extract_conversation_highlights(
    state: &AppState,
    session_id: &str,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
) -> Vec<String> {
    let mut in_window: Vec<String> = Vec::new();
    let mut fallback: Vec<String> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..4 {
        let Ok(conv) = state
            .sessions
            .conversation(session_id, cursor.as_deref(), None)
        else {
            break;
        };
        for event in &conv.items {
            let Some(text) = event
                .text
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            else {
                continue;
            };
            let role = match event.role.as_deref() {
                Some("user") => "用户",
                Some("assistant") => "助手",
                _ => continue,
            };
            let clean = truncate_chars(&text.replace(['\r', '\n'], " "), 180);
            let entry = format!("{role}：{clean}");
            let ts = parse_rfc3339_utc(event.timestamp.as_deref());
            if ts.is_some_and(|dt| dt >= window_start && dt <= window_end) {
                in_window.push(entry);
            } else {
                fallback.push(entry);
            }
        }
        if conv.next_cursor.is_none() {
            break;
        }
        cursor = conv.next_cursor;
    }
    let chosen = if !in_window.is_empty() {
        in_window
    } else {
        fallback
    };
    let keep = chosen.len().saturating_sub(6);
    chosen.into_iter().skip(keep).collect()
}

fn update_latest_seen(
    latest: &mut Option<(DateTime<Utc>, String)>,
    stamp: DateTime<Utc>,
    label: &str,
) {
    if latest.as_ref().is_none_or(|(prev, _)| stamp > *prev) {
        *latest = Some((stamp, label.to_owned()));
    }
}

fn collect_observed_sessions(
    state: &AppState,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
) -> (Vec<ObservedSessionItem>, Option<(DateTime<Utc>, String)>) {
    let mut items: Vec<ObservedSessionItem> = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut latest_seen: Option<(DateTime<Utc>, String)> = None;

    // 1. Built-in native observed sessions (official subscriptions + local CLIs).
    // Keep `days: None` because `SessionQuery.days` only accepts [1, 7, 30] and
    // filters by `created_at` (which would drop multi-day sessions updated today).
    let mut cursor: Option<String> = None;
    let mut native_matches: Vec<(SessionSummary, DateTime<Utc>)> = Vec::new();
    for _ in 0..8 {
        let query = SessionQuery {
            agent: None,
            query: None,
            days: None,
            status: None,
            cursor: cursor.clone(),
            include_gateway: Some(true),
            project: None,
            model: None,
            sort: Some("updated".into()),
        };
        let Ok(page) = state.sessions.query(query) else {
            break;
        };
        let mut reached_older = false;
        for session in page.items {
            let stamp = parse_rfc3339_utc(session.updated_at.as_deref())
                .or_else(|| parse_rfc3339_utc(session.created_at.as_deref()));
            let Some(stamp) = stamp else {
                continue;
            };
            let source_label = session
                .agent_product_id
                .as_deref()
                .unwrap_or(&session.agent_id);
            update_latest_seen(&mut latest_seen, stamp, source_label);
            if stamp > window_end {
                continue;
            }
            if stamp < window_start {
                reached_older = true;
                continue;
            }
            if seen_ids.insert(session.id.clone()) {
                native_matches.push((session, stamp));
            }
        }
        if reached_older || page.next_cursor.is_none() || native_matches.len() >= 40 {
            break;
        }
        cursor = page.next_cursor;
    }

    for (idx, (session, stamp)) in native_matches.into_iter().enumerate() {
        let highlights = if idx < 12 {
            extract_conversation_highlights(state, &session.id, window_start, window_end)
        } else {
            vec![]
        };
        let source_label = session
            .agent_product_id
            .clone()
            .unwrap_or_else(|| session.agent_id.clone());
        items.push(ObservedSessionItem {
            source_label,
            project: session
                .project_name
                .clone()
                .or_else(|| session.project_path.clone()),
            title: if session.title.trim().is_empty() {
                "未命名会话".into()
            } else {
                session.title.clone()
            },
            model: session.primary_model.clone(),
            updated_at: stamp,
            input_tokens: session.usage.input_tokens.unwrap_or(0),
            output_tokens: session.usage.output_tokens.unwrap_or(0),
            message_count: session.message_count,
            tool_calls: session.tool_calls,
            highlights,
        });
    }

    // 2. Enabled external read-only session sources (e.g. Antigravity, DSH, directory adapters)
    let (views, _) = crate::domain::sources::external_sources(state);
    for view in &views {
        if !view.source().status.enabled {
            continue;
        }
        let source_name = view
            .products()
            .first()
            .map(|p| p.display_name.clone())
            .unwrap_or_else(|| view.source().id.clone());

        if let Some(snapshot) = view.fact_snapshot() {
            let mut projects: BTreeMap<&str, String> = BTreeMap::new();
            let mut latest_activity: BTreeMap<&str, DateTime<Utc>> = BTreeMap::new();
            let mut latest_model: BTreeMap<&str, String> = BTreeMap::new();
            for record in &snapshot.records {
                match &record.value {
                    FactCandidate::Project(project) => {
                        let label = if !project.name.trim().is_empty() {
                            project.name.clone()
                        } else {
                            project
                                .path_hint
                                .clone()
                                .unwrap_or_else(|| project.native_id.clone())
                        };
                        projects.insert(record.id.as_str(), label.clone());
                        projects.insert(project.native_id.as_str(), label);
                    }
                    FactCandidate::Response(resp) => {
                        if let Some(ts) = parse_rfc3339_utc(resp.occurred_at.as_deref()) {
                            latest_activity
                                .entry(resp.session_ref.as_str())
                                .and_modify(|prev| {
                                    if ts > *prev {
                                        *prev = ts;
                                    }
                                })
                                .or_insert(ts);
                        }
                        if let Some(model) = &resp.model {
                            latest_model
                                .entry(resp.session_ref.as_str())
                                .or_insert_with(|| model.clone());
                        }
                    }
                    FactCandidate::Activity(act) => {
                        if let Some(ts) = parse_rfc3339_utc(act.occurred_at.as_deref()) {
                            latest_activity
                                .entry(act.session_ref.as_str())
                                .and_modify(|prev| {
                                    if ts > *prev {
                                        *prev = ts;
                                    }
                                })
                                .or_insert(ts);
                        }
                    }
                    _ => {}
                }
            }
            for record in &snapshot.records {
                let FactCandidate::Session(session) = &record.value else {
                    continue;
                };
                let stamp = [
                    parse_rfc3339_utc(session.updated_at.as_deref()),
                    parse_rfc3339_utc(session.created_at.as_deref()),
                    latest_activity.get(record.id.as_str()).copied(),
                    latest_activity.get(session.native_id.as_str()).copied(),
                ]
                .into_iter()
                .flatten()
                .max();
                let Some(stamp) = stamp else {
                    continue;
                };
                update_latest_seen(&mut latest_seen, stamp, &source_name);
                if stamp < window_start || stamp > window_end {
                    continue;
                }
                let dedup_key = format!("ext:{}:{}", view.source().id, session.native_id);
                if !seen_ids.insert(dedup_key) {
                    continue;
                }
                let project = session
                    .project_ref
                    .as_deref()
                    .and_then(|key| projects.get(key).cloned());
                let model = latest_model
                    .get(record.id.as_str())
                    .or_else(|| latest_model.get(session.native_id.as_str()))
                    .cloned();
                items.push(ObservedSessionItem {
                    source_label: source_name.clone(),
                    project,
                    title: if session.title.trim().is_empty() {
                        "未命名会话".into()
                    } else {
                        session.title.clone()
                    },
                    model,
                    updated_at: stamp,
                    input_tokens: session
                        .usage
                        .input_tokens
                        .as_ref()
                        .map(|d| d.value())
                        .unwrap_or(0),
                    output_tokens: session
                        .usage
                        .output_tokens
                        .as_ref()
                        .map(|d| d.value())
                        .unwrap_or(0),
                    message_count: 0,
                    tool_calls: 0,
                    highlights: vec![],
                });
            }
            continue;
        }

        if let Ok((legacy_items, _)) = view.sessions(&SessionFilter::default(), None, None, &[]) {
            for item in legacy_items {
                let record = item.record;
                let stamp = parse_rfc3339_utc(record.updated_at.as_deref())
                    .or_else(|| parse_rfc3339_utc(record.created_at.as_deref()));
                let Some(stamp) = stamp else {
                    continue;
                };
                update_latest_seen(&mut latest_seen, stamp, &source_name);
                if stamp < window_start || stamp > window_end {
                    continue;
                }
                let dedup_key = format!("ext:{}:{}", view.source().id, record.native_id);
                if !seen_ids.insert(dedup_key) {
                    continue;
                }
                items.push(ObservedSessionItem {
                    source_label: source_name.clone(),
                    project: None,
                    title: if record.title.trim().is_empty() {
                        "未命名会话".into()
                    } else {
                        record.title
                    },
                    model: None,
                    updated_at: stamp,
                    input_tokens: record
                        .usage
                        .input_tokens
                        .as_ref()
                        .map(|d| d.value())
                        .unwrap_or(0),
                    output_tokens: record
                        .usage
                        .output_tokens
                        .as_ref()
                        .map(|d| d.value())
                        .unwrap_or(0),
                    message_count: 0,
                    tool_calls: 0,
                    highlights: vec![],
                });
            }
        }
    }

    items.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
    (items, latest_seen)
}

fn collect_gateway_window(
    state: &AppState,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
    cadence: JournalCadence,
) -> Result<WindowData> {
    let data_dir = state.plugins.root.parent().ok_or(fail("unavailable"))?;
    let obs_path = data_dir.join("observation/observations.sqlite3");
    let mut rows: Vec<ModelObservation> = Vec::new();
    if obs_path.is_file() {
        let db = Connection::open_with_flags(
            obs_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .checked("unavailable")?;
        db.busy_timeout(Duration::from_millis(150))
            .checked("unavailable")?;
        let start_iso = window_start.to_rfc3339();
        let end_iso = window_end.to_rfc3339();
        let mut stmt = db
            .prepare(
                "SELECT value FROM model_observations
                 WHERE started_at >= ?1 AND started_at <= ?2
                 ORDER BY started_at ASC
                 LIMIT 400",
            )
            .checked("unavailable")?;
        let iter = stmt
            .query_map(params![start_iso, end_iso], |r| r.get::<_, String>(0))
            .checked("unavailable")?;
        for item in iter {
            if let Ok(raw) = item
                && let Ok(obs) = serde_json::from_str::<ModelObservation>(&raw)
                && !obs.is_route_trace()
            {
                rows.push(obs);
            }
        }
    }

    let (observed_sessions, latest_seen) =
        collect_observed_sessions(state, window_start, window_end);
    let gateway_count = rows.len() as u64;
    let session_count = observed_sessions.len() as u64;
    let request_count = gateway_count.saturating_add(session_count);
    let request_ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let snippets = load_diagnostic_snippets(state, &request_ids);

    let session_ids: BTreeSet<&str> = rows
        .iter()
        .filter_map(|r| r.session_id.as_deref())
        .collect();
    let session_titles: BTreeMap<String, String> = if session_ids.is_empty() {
        BTreeMap::new()
    } else {
        state
            .sessions
            .platform_session_summaries(&session_ids)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(id, summary)| Some((id, summary.title?)))
            .collect()
    };

    let mut agents: BTreeMap<String, u64> = BTreeMap::new();
    let mut models: BTreeMap<String, u64> = BTreeMap::new();
    let mut projects: BTreeSet<String> = BTreeSet::new();
    let mut success_count: u64 = 0;
    let mut error_count: u64 = 0;
    let mut total_input: u64 = 0;
    let mut total_output: u64 = 0;

    for row in &rows {
        *agents.entry(row.agent_id.clone()).or_default() += 1;
        let model = row
            .reported_model
            .as_deref()
            .or(row.routed_model.as_deref())
            .or(row.model.as_deref())
            .or(row.requested_model.as_deref())
            .unwrap_or("unknown");
        *models.entry(model.to_owned()).or_default() += 1;
        if row.status == "success" {
            success_count += 1;
        } else if row.status == "error" || row.status == "interrupted" {
            error_count += 1;
        }
        total_input = total_input.saturating_add(row.usage.input_tokens.unwrap_or(0));
        total_output = total_output.saturating_add(row.usage.output_tokens.unwrap_or(0));
    }

    for session in &observed_sessions {
        *agents.entry(session.source_label.clone()).or_default() += 1;
        if let Some(model) = session.model.as_deref() {
            *models.entry(model.to_owned()).or_default() += 1;
        }
        if let Some(project) = session.project.as_deref() {
            projects.insert(project.to_owned());
        }
    }

    let local_start = window_start.with_timezone(&Local);
    let local_end = window_end.with_timezone(&Local);
    let mut context = format!(
        "时间范围（本地）：{} 至 {}\n统计周期：{}\n活动统计：已观测活跃会话 {} 个，经由网关请求 {} 条（成功 {}，异常/中断 {}）\n网关累计 Token：输入 {} / 输出 {}\n",
        local_start.format("%Y-%m-%d %H:%M"),
        local_end.format("%Y-%m-%d %H:%M"),
        cadence_label(cadence),
        session_count,
        gateway_count,
        success_count,
        error_count,
        total_input,
        total_output,
    );
    if !agents.is_empty() {
        let summary = agents
            .iter()
            .map(|(k, v)| format!("{k}({v})"))
            .collect::<Vec<_>>()
            .join("、");
        context.push_str(&format!("涉及来源/Agent：{summary}\n"));
    }
    if !projects.is_empty() {
        let summary = projects.iter().cloned().collect::<Vec<_>>().join("、");
        context.push_str(&format!("涉及项目：{summary}\n"));
    }
    if !models.is_empty() {
        let summary = models
            .iter()
            .map(|(k, v)| format!("{k}({v})"))
            .collect::<Vec<_>>()
            .join("、");
        context.push_str(&format!("涉及模型：{summary}\n"));
    }

    if !observed_sessions.is_empty() {
        context.push_str("\n一、本机已观测的活跃会话与任务（包含官方订阅未经过网关的会话）：\n");
        for session in &observed_sessions {
            let time_str = session
                .updated_at
                .with_timezone(&Local)
                .format("%m-%d %H:%M")
                .to_string();
            let mut block = format!(
                "- [{}] 来源={} 标题=「{}」",
                time_str,
                session.source_label,
                truncate_chars(&session.title, 100),
            );
            if let Some(project) = session.project.as_deref() {
                block.push_str(&format!(" 项目={}", truncate_chars(project, 60)));
            }
            if let Some(model) = session.model.as_deref() {
                block.push_str(&format!(" 模型={model}"));
            }
            if session.message_count > 0 || session.tool_calls > 0 {
                block.push_str(&format!(
                    " 消息数={} 工具调用={}",
                    session.message_count, session.tool_calls
                ));
            }
            if session.input_tokens > 0 || session.output_tokens > 0 {
                block.push_str(&format!(
                    " Token={}/{}",
                    session.input_tokens, session.output_tokens
                ));
            }
            block.push('\n');
            for h in &session.highlights {
                block.push_str(&format!("  * {h}\n"));
            }
            if context.len() + block.len() > MAX_CONTEXT_BYTES * 3 / 4 {
                context.push_str("- ...（其余会话已按上下文预算截断）\n");
                break;
            }
            context.push_str(&block);
        }
    }

    if !rows.is_empty() {
        context.push_str("\n二、经由网关的请求活动明细：\n");
        for row in &rows {
            let time_str = DateTime::parse_from_rfc3339(&row.started_at)
                .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S").to_string())
                .unwrap_or_else(|_| row.started_at.clone());
            let model = row
                .reported_model
                .as_deref()
                .or(row.routed_model.as_deref())
                .or(row.model.as_deref())
                .unwrap_or("unknown");
            let mut line = format!(
                "- [{}] 来源={} 模型={} 状态={} Token={}/{}",
                time_str,
                row.agent_id,
                model,
                row.status,
                row.usage.input_tokens.unwrap_or(0),
                row.usage.output_tokens.unwrap_or(0),
            );
            if let Some(sid) = row.session_id.as_deref()
                && let Some(title) = session_titles.get(sid)
            {
                line.push_str(&format!(" 会话=「{}」", truncate_chars(title, 80)));
            }
            if let Some(snippet) = snippets.get(&row.id) {
                let clean = snippet.replace(['\r', '\n'], " ");
                line.push_str(&format!(" 内容摘要=「{clean}」"));
            }
            line.push('\n');
            if context.len() + line.len() > MAX_CONTEXT_BYTES {
                context.push_str("- ...（其余活动记录已按上下文预算截断）\n");
                break;
            }
            context.push_str(&line);
        }
    }

    let latest_hint = match latest_seen {
        Some((ts, source)) => format!(
            "\n\n> 最近一条可观测活动时间：{}（来源：{}）。如需整理该时段活动，可将上方「整理频率」切换为「每 4 小时」「每天（日报）」或「每周（周报）」后点击「立即整理」。\n",
            ts.with_timezone(&Local).format("%Y-%m-%d %H:%M"),
            source,
        ),
        None => String::new(),
    };
    let fallback_markdown = format!(
        "# {} 活动整理\n\n> 时间范围：{} ~ {}\n\n该时间段内暂无经由 Local Agent 网关或已开启观测的原生/外部会话活动记录。{}",
        cadence_label(cadence),
        local_start.format("%Y-%m-%d %H:%M"),
        local_end.format("%Y-%m-%d %H:%M"),
        latest_hint,
    );

    Ok(WindowData {
        request_count,
        context_text: context,
        fallback_markdown,
    })
}

fn cadence_label(cadence: JournalCadence) -> &'static str {
    match cadence {
        JournalCadence::Hourly1 => "最近 1 小时",
        JournalCadence::Hourly2 => "最近 2 小时",
        JournalCadence::Hourly4 => "最近 4 小时",
        JournalCadence::Daily => "每日活动日报",
        JournalCadence::Weekly => "每周活动周报",
        JournalCadence::Manual => "手动活动整理",
    }
}

fn build_prompt(def: &JournalDef, cadence: JournalCadence, context: &str) -> String {
    let default_instruction = match cadence {
        JournalCadence::Daily => {
            "请根据下方跨越全部 Agent 的 Local Agent 活动记录（包含经由网关的请求以及仅只读观测的官方订阅原生/外部会话），整理一份清晰、简洁的中文 Markdown 活动日报。格式包含：\n\
            1. `# 今日活动日报` 与一句话总览（概括今天主要在做哪几件事、涉及哪些项目）；\n\
            2. `## 主要工作进展`（按项目或任务主题归纳，而不是简单流水账）；\n\
            3. `## 关键时间线`（列出关键时间点与进展）；\n\
            4. `## 资源与异常概览`（活跃会话/请求数、主要模型、报错或待跟进事项）。\n\
            严禁编造记录中未出现的事实；直接输出 Markdown 正文，不要包裹在额外的代码块中。"
        }
        JournalCadence::Weekly => {
            "请根据下方跨越全部 Agent 的 Local Agent 活动记录（包含网关请求与已观测原生/外部会话），整理一份结构化的中文 Markdown 活动周报。格式包含：\n\
            1. `# 本周活动周报` 与核心总结；\n\
            2. `## 重点成果与主题进展`；\n\
            3. `## 每日活动脉络`；\n\
            4. `## 用量统计与待跟进事项`。\n\
            严禁编造未出现的事实；直接输出 Markdown 正文。"
        }
        _ => {
            "请根据下方跨越全部 Agent 的 Local Agent 活动记录（包含网关请求与仅观测的官方订阅原生/外部会话），整理一份精炼的中文 Markdown 阶段活动笔记（例如“最近一小时主要在对 xxx 进行……”）。格式包含：\n\
            1. `# 阶段活动总结` 与核心概览（一两句话说明这段时间主要在做什么）；\n\
            2. `## 做了什么`（按项目/任务主题分点列出）；\n\
            3. `## 关键细节与待办`（如有报错、未完成事项或关键改动）。\n\
            严禁编造记录中未出现的事实；直接输出 Markdown 正文，不要包裹在额外的代码块中。"
        }
    };
    let instruction = def
        .prompt_template
        .as_deref()
        .unwrap_or(default_instruction);
    format!("{instruction}\n\n---\n\n{context}")
}

fn resolve_provider_for_target(
    state: &AppState,
    kind: JournalTargetKind,
    target_id: &str,
) -> Result<(Provider, String)> {
    state.store_readers.read(
        || fail("busy"),
        |store| match kind {
            JournalTargetKind::ModelService => {
                let service = store
                    .model_service(target_id)
                    .map_err(|_| fail("not_found"))?;
                let first = service.models.first().ok_or(fail("unavailable"))?;
                let provider = if let Some(child) = &first.child {
                    let child_service = store
                        .model_service_child(child)
                        .map_err(|_| fail("unavailable"))?;
                    child_service
                        .models
                        .first()
                        .ok_or(fail("unavailable"))?
                        .provider
                        .clone()
                } else {
                    first.provider.clone()
                };
                Ok((provider, format!("模型服务 · {}", service.name)))
            }
            JournalTargetKind::Provider => {
                let providers = store.providers().map_err(|_| fail("unavailable"))?;
                let provider = providers
                    .into_iter()
                    .find(|p| p.id == target_id)
                    .ok_or(fail("not_found"))?;
                let label = format!("Provider · {} ({})", provider.name, provider.model);
                Ok((provider, label))
            }
            JournalTargetKind::LocalAgent => Err(fail("invalid_input")),
        },
    )
}

fn join_endpoint(base: &str, suffix: &str) -> String {
    let trimmed = base.trim_end_matches('/');
    if trimmed.ends_with("/v1") && suffix.starts_with("/v1/") {
        format!("{trimmed}{}", &suffix[3..])
    } else {
        format!("{trimmed}{suffix}")
    }
}

async fn call_provider(state: &AppState, provider: &Provider, prompt: &str) -> Result<String> {
    let secret = if let Some(reference) = &provider.credential_ref {
        let bytes = crate::blocking::secret(state.credentials.clone(), reference.clone())
            .await
            .map_err(|_| fail("unavailable"))?;
        Some(String::from_utf8(bytes.to_vec()).checked("unavailable")?)
    } else {
        None
    };

    let (url, body, protocol) = match provider.protocol.as_str() {
        "messages" => (
            join_endpoint(&provider.endpoint, "/v1/messages"),
            json!({
                "model": provider.model,
                "max_tokens": 2048,
                "messages": [{ "role": "user", "content": prompt }],
            }),
            "messages",
        ),
        "responses" => (
            join_endpoint(&provider.endpoint, "/v1/responses"),
            json!({
                "model": provider.model,
                "input": prompt,
            }),
            "responses",
        ),
        _ => (
            join_endpoint(&provider.endpoint, "/v1/chat/completions"),
            json!({
                "model": provider.model,
                "messages": [
                    { "role": "system", "content": "你是一个严谨的本地开发活动日志整理助手，只输出清晰的中文 Markdown 笔记。" },
                    { "role": "user", "content": prompt }
                ],
                "temperature": 0.3,
            }),
            "chat-completions",
        ),
    };

    let mut req = state
        .provider_client
        .post(&url)
        .timeout(HTTP_TIMEOUT)
        .header("content-type", "application/json")
        .json(&body);

    if let Some(key) = secret {
        if protocol == "messages" {
            req = req
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01");
        } else {
            req = req.header("authorization", format!("Bearer {key}"));
        }
    }

    let response = req.send().await.map_err(|_| fail("unavailable"))?;
    if !response.status().is_success() {
        return Err(fail("unavailable"));
    }
    let payload: Value = response.json().await.map_err(|_| fail("invalid_record"))?;
    let text = match protocol {
        "messages" => payload
            .get("content")
            .and_then(Value::as_array)
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default(),
        "responses" => payload
            .get("output_text")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or_else(|| {
                payload
                    .get("output")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .flat_map(|item| {
                                item.get("content")
                                    .and_then(Value::as_array)
                                    .into_iter()
                                    .flatten()
                            })
                            .filter_map(|part| part.get("text").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
            })
            .unwrap_or_default(),
        _ => payload
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(fail("invalid_record"));
    }
    Ok(trimmed.to_owned())
}

async fn call_local_agent(agent_id: &str, prompt: &str) -> Result<(String, String)> {
    let (label, binary) = match agent_id {
        "claude" => (
            "本机 Agent · Claude Code".to_owned(),
            crate::providers::binary("claude").ok_or(fail("not_found"))?,
        ),
        "opencode" => (
            "本机 Agent · OpenCode".to_owned(),
            crate::providers::binary("opencode").ok_or(fail("not_found"))?,
        ),
        _ => return Err(fail("unsupported")),
    };

    let work_dir = std::env::temp_dir();
    let mut cmd = Command::new(&binary);
    cmd.current_dir(&work_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let prompt_bytes = prompt.as_bytes().to_vec();
    let pipe_stdin = match agent_id {
        "claude" => {
            cmd.args(["-p", "--output-format", "text"]);
            cmd.stdin(Stdio::piped());
            true
        }
        "opencode" => {
            cmd.args(["run", prompt]);
            cmd.stdin(Stdio::null());
            false
        }
        _ => return Err(fail("unsupported")),
    };

    let mut child = cmd.spawn().map_err(|_| fail("unavailable"))?;
    if pipe_stdin && let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&prompt_bytes).await;
        let _ = stdin.shutdown().await;
    }

    let output = tokio::time::timeout(CLI_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| fail("timeout"))?
        .map_err(|_| fail("unavailable"))?;

    if !output.status.success() {
        return Err(fail("unavailable"));
    }
    if output.stdout.len() > MAX_NOTE_BYTES {
        return Err(fail("resource_limit"));
    }
    let text = String::from_utf8(output.stdout).checked("invalid_record")?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(fail("invalid_record"));
    }
    Ok((trimmed.to_owned(), label))
}

fn ensure_default_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).checked("unavailable")?;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    Ok(())
}

fn write_markdown_file(
    state: &AppState,
    plugin_id: &str,
    config: &SavedConfig,
    relative_path: &str,
    content: &str,
) -> Result<()> {
    let base_dir = if let Some(custom) = &config.custom_dir_path {
        let path = PathBuf::from(custom);
        let dir = directory::open(&path)?;
        let meta = dir.metadata().checked("permission_denied")?;
        if Some(meta.dev() as i64) != config.custom_device
            || Some(meta.ino() as i64) != config.custom_inode
        {
            return Err(fail("grant_revoked"));
        }
        path
    } else {
        let path = default_dir(state, plugin_id);
        ensure_default_dir(&path)?;
        path
    };

    let target = base_dir.join(relative_path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).checked("unavailable")?;
    }
    let temp = target.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp);
        return Err(fail("unavailable"));
    }
    if fs::rename(&temp, &target).is_err() {
        let _ = fs::remove_file(&temp);
        return Err(fail("unavailable"));
    }
    Ok(())
}

pub(super) async fn run_now(
    state: AppState,
    plugin_id: String,
    digest: String,
    expected_grant_revision: Option<String>,
    cadence_override: Option<JournalCadence>,
    skip_if_empty: bool,
) -> Result<JournalStatus> {
    let _guard = RunGuard::try_acquire(&plugin_id).ok_or(fail("busy"))?;
    let snapshot = state.clone();
    let plugin_copy = plugin_id.clone();
    let digest_copy = digest.clone();
    let (selection, def, config) = run_sync(move || {
        let (selection, definition) = snapshot
            .plugins
            .active_platform(&plugin_copy, &digest_copy)?;
        let def = definition.journal.ok_or(fail("permission_denied"))?;
        let store = open_store(&snapshot)?;
        if let Some(expected) = expected_grant_revision
            && expected != PlatformStore::revision(&store.0, &plugin_copy, selection.revision)?
        {
            return Err(fail("grant_revoked"));
        }
        let config = load_config(&store.0, &plugin_copy, &selection, &def)?;
        Ok((selection, def, config))
    })
    .await?;

    let cadence = cadence_override.unwrap_or(config.cadence);
    let effective_cadence = if cadence == JournalCadence::Manual {
        JournalCadence::Hourly1
    } else {
        cadence
    };

    let window_end = Utc::now();
    let window_start = window_end - chrono::Duration::seconds(effective_cadence.window_seconds());

    let collect_state = state.clone();
    let window = run_sync(move || {
        collect_gateway_window(&collect_state, window_start, window_end, effective_cadence)
    })
    .await?;

    if skip_if_empty && window.request_count == 0 {
        let state_copy = state.clone();
        let plugin_copy = plugin_id.clone();
        return run_sync(move || {
            let store = open_store(&state_copy)?;
            status_summary(&state_copy, &store.0, &plugin_copy, &selection, &def)
        })
        .await;
    }

    let (markdown_body, generator_label) = if window.request_count == 0 {
        (window.fallback_markdown, "宿主空窗口记录".to_owned())
    } else {
        let (Some(kind), Some(target_id)) = (config.target_kind, config.target_id.clone()) else {
            record_error(&state, &plugin_id, &selection, &def, "未选择整理引擎").await;
            return Err(fail("invalid_input"));
        };
        let prompt = build_prompt(&def, effective_cadence, &window.context_text);
        let outcome = match kind {
            JournalTargetKind::ModelService | JournalTargetKind::Provider => {
                let state_copy = state.clone();
                let target_copy = target_id.clone();
                let resolved =
                    run_sync(move || resolve_provider_for_target(&state_copy, kind, &target_copy))
                        .await;
                match resolved {
                    Ok((provider, label)) => call_provider(&state, &provider, &prompt)
                        .await
                        .map(|text| (text, label)),
                    Err(error) => Err(error),
                }
            }
            JournalTargetKind::LocalAgent => call_local_agent(&target_id, &prompt).await,
        };
        match outcome {
            Ok(pair) => pair,
            Err(error) => {
                record_error(&state, &plugin_id, &selection, &def, error.code).await;
                return Err(error);
            }
        }
    };

    let local_start = window_start.with_timezone(&Local);
    let local_end = window_end.with_timezone(&Local);
    let date_key = local_end.format("%Y-%m-%d").to_string();
    let note_id = format!(
        "{}-{}-{}",
        local_end.format("%Y%m%d%H%M%S"),
        effective_cadence.as_str(),
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    );
    let time_label = match effective_cadence {
        JournalCadence::Daily => format!("{} 日报", local_end.format("%m-%d")),
        JournalCadence::Weekly => format!("{} 周报", local_end.format("%G-W%V")),
        _ => format!(
            "{} ~ {}",
            local_start.format("%H:%M"),
            local_end.format("%H:%M")
        ),
    };
    let title = match effective_cadence {
        JournalCadence::Daily => format!("{} 活动日报", local_end.format("%Y-%m-%d")),
        JournalCadence::Weekly => format!("{} 活动周报", local_end.format("%G-W%V")),
        _ => format!(
            "{} {}（{}）",
            local_end.format("%Y-%m-%d"),
            time_label,
            cadence_label(effective_cadence)
        ),
    };
    let relative_path = format!(
        "{}/{}/{}/{}-{}.md",
        local_end.format("%Y"),
        local_end.format("%m"),
        date_key,
        local_end.format("%H-%M-%S"),
        effective_cadence.as_str()
    );
    let file_content = format!(
        "---\ntitle: \"{}\"\ncadence: {}\nwindow_start: {}\nwindow_end: {}\ngenerator: \"{}\"\nrequests: {}\n---\n\n{}\n",
        title.replace('"', "'"),
        effective_cadence.as_str(),
        window_start.to_rfc3339(),
        window_end.to_rfc3339(),
        generator_label.replace('"', "'"),
        window.request_count,
        markdown_body.trim(),
    );

    let write_state = state.clone();
    let plugin_copy = plugin_id.clone();
    let config_copy = config.clone();
    let rel_copy = relative_path.clone();
    let file_copy = file_content.clone();
    run_sync(move || {
        write_markdown_file(
            &write_state,
            &plugin_copy,
            &config_copy,
            &rel_copy,
            &file_copy,
        )
    })
    .await?;

    let commit_state = state.clone();
    let plugin_copy = plugin_id.clone();
    let note_id_copy = note_id.clone();
    run_sync(move || {
        let mut store = open_store(&commit_state)?;
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .checked("unavailable")?;
        let now_iso = Utc::now().to_rfc3339();
        tx.execute(
            "INSERT INTO ext_journal_configs (
                plugin_id, digest, host_revision, cadence, target_kind, target_id,
                custom_dir_path, custom_device, custom_inode, last_run_at, last_window_end, last_error, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, ?10)
             ON CONFLICT(plugin_id) DO UPDATE SET
                digest = excluded.digest,
                host_revision = excluded.host_revision,
                last_run_at = excluded.last_run_at,
                last_window_end = excluded.last_window_end,
                last_error = NULL,
                updated_at = excluded.updated_at",
            params![
                plugin_copy,
                selection.digest,
                selection.revision.to_string(),
                config.cadence.as_str(),
                config.target_kind.map(JournalTargetKind::as_str),
                config.target_id,
                config.custom_dir_path,
                config.custom_device,
                config.custom_inode,
                now_iso,
                window_end.to_rfc3339(),
            ],
        )
        .checked("unavailable")?;
        tx.execute(
            "INSERT INTO ext_journal_notes (
                plugin_id, note_id, cadence, window_start, window_end, date_key,
                time_label, title, generator_label, request_count, relative_path, markdown, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                plugin_copy,
                note_id_copy,
                effective_cadence.as_str(),
                window_start.to_rfc3339(),
                window_end.to_rfc3339(),
                date_key,
                time_label,
                title,
                generator_label,
                window.request_count as i64,
                relative_path,
                markdown_body,
                now_iso,
            ],
        )
        .checked("unavailable")?;
        PlatformStore::bump_revision(&tx, &plugin_copy)?;
        let _commit = commit_state
            .plugins
            .platform_commit
            .lock()
            .checked("unavailable")?;
        commit_state
            .plugins
            .ensure_platform_current(&plugin_copy, &selection)?;
        tx.commit().checked("unavailable")?;
        commit_state.plugins.notify_lease_change();
        slot_status(
            &commit_state,
            &store.0,
            &plugin_copy,
            &selection,
            &def,
            Some(&note_id_copy),
        )
    })
    .await
}

async fn record_error(
    state: &AppState,
    plugin_id: &str,
    selection: &Selection,
    def: &JournalDef,
    code: &str,
) {
    let state = state.clone();
    let plugin_id = plugin_id.to_owned();
    let selection = selection.clone();
    let cadence = def.default_cadence.as_str().to_owned();
    let code = code.to_owned();
    let _ = run_sync(move || {
        let mut store = open_store(&state)?;
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .checked("unavailable")?;
        tx.execute(
            "INSERT INTO ext_journal_configs (
                plugin_id, digest, host_revision, cadence, last_error, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, strftime('%Y-%m-%dT%H:%M:%fZ','now'))
             ON CONFLICT(plugin_id) DO UPDATE SET
                last_error = excluded.last_error,
                updated_at = excluded.updated_at",
            params![
                plugin_id,
                selection.digest,
                selection.revision.to_string(),
                cadence,
                code,
            ],
        )
        .checked("unavailable")?;
        tx.commit().checked("unavailable")
    })
    .await;
}

pub(crate) async fn run(state: AppState, runtime: crate::runtime::Runtime) {
    let mut timer = tokio::time::interval(Duration::from_secs(60));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = runtime.stopped() => return,
            _ = timer.tick() => {}
        }
        if !state.plugins.root.join("platform.sqlite3").is_file() {
            continue;
        }
        let Some(permit) = state.readonly.intake.acquire_for(None) else {
            continue;
        };
        crate::plugin_host::intake::ACTIVE_JOB
            .scope(
                std::sync::Arc::new(permit),
                run_due_journals(&state, &runtime),
            )
            .await;
    }
}

async fn run_due_journals(state: &AppState, runtime: &crate::runtime::Runtime) {
    let snapshot = state.clone();
    let Ok(due) = run_sync(move || {
        let plugins = snapshot.plugins.list()?;
        let store = open_store(&snapshot)?;
        let now = Utc::now();
        let mut list = Vec::new();
        for plugin in plugins {
            if !plugin.enabled || plugin.runtime_status != "active" {
                continue;
            }
            let Ok((selection, definition)) = snapshot
                .plugins
                .active_platform(&plugin.manifest.id, &plugin.digest)
            else {
                continue;
            };
            let Some(def) = definition.journal else {
                continue;
            };
            let Ok(config) = load_config(&store.0, &plugin.manifest.id, &selection, &def) else {
                continue;
            };
            if config.cadence == JournalCadence::Manual || config.target_id.is_none() {
                continue;
            }
            // Back off 10 minutes after an error to avoid hammering an unreachable provider every minute.
            if config.last_error.is_some()
                && config
                    .updated_at
                    .as_deref()
                    .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())
                    .is_some_and(|dt| (now - dt.with_timezone(&Utc)).num_seconds() < 600)
            {
                continue;
            }
            let elapsed_due = match config.last_window_end.as_deref() {
                None => true,
                Some(ts) => DateTime::parse_from_rfc3339(ts)
                    .map(|dt| {
                        (now - dt.with_timezone(&Utc)).num_seconds()
                            >= config.cadence.window_seconds()
                    })
                    .unwrap_or(true),
            };
            if elapsed_due {
                list.push((plugin.manifest.id, plugin.digest));
            }
        }
        Ok(list)
    })
    .await
    else {
        return;
    };

    for (plugin_id, digest) in due {
        tokio::select! {
            _ = runtime.stopped() => return,
            _ = run_now(state.clone(), plugin_id, digest, None, None, true) => {}
        }
    }
}
