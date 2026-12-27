use crate::{ApiResult, AppState, error, json_value, native_error};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use local_agent_core::domain as d;
use local_agent_core::domain::facts::{ActivityPhase, FactCandidate, Outcome, ProjectCandidate};
use local_agent_core::sessions::{
    CallQuery, ExternalSessions, SessionProjectQuery, SessionQuery, SessionSummary,
};
use local_agent_core::usage::Usage;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
pub(crate) mod work;

// Data generations can advance while a coherent read is in progress. Consent
// revisions remain a strict response boundary, independent of scan publication.
pub(crate) type Authorizations = Vec<(String, bool, u64)>;
pub(crate) fn authorizations(
    state: &AppState,
) -> Result<Authorizations, (axum::http::StatusCode, Json<serde_json::Value>)> {
    Ok(state
        .sessions
        .sources()
        .map_err(native_error)?
        .into_iter()
        .map(|s| (s.agent_id, s.enabled, s.authorization_revision))
        .collect())
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SourceChange {
    agent_id: String,
    enabled: bool,
}
pub(crate) async fn save_source(
    State(state): State<AppState>,
    Json(change): Json<SourceChange>,
) -> ApiResult {
    crate::blocking::management(move || {
        let _composition = state.readonly.configuration().map_err(|_| error("插件组合暂不可用".into()))?;
        #[cfg(test)]
        state.session_work.source_started.notify_one();
        state.session_work.ensure_open()?;
        if change.enabled && state.sessions.directory().source(&change.agent_id).is_some() && !state.sessions.source_active(&change.agent_id) {
            return Err(native_error(local_agent_core::sessions::NativeError {code:"plugin_disabled",message:"来源插件已停用，请先在插件管理中启用".into()}));
        }
        state.store.lock().map_err(|_| error("数据服务暂不可用".into()))?
            .save_native_source(&change.agent_id, change.enabled).map_err(error)?;
        state.sessions.set_enabled(&change.agent_id, change.enabled).map_err(native_error)?;
        // This belongs to the actual committed worker, not the cancelled waiter.
        work::after_source_change(&state, (!change.enabled).then_some(change.agent_id.clone()))?;
        Ok(Json(serde_json::json!({"status":if change.enabled {"pending"} else {"disabled"}, "affectedScope":change.agent_id})))
    }).await
}
pub(crate) async fn refresh_sessions(State(state): State<AppState>) -> ApiResult {
    work::refresh(&state)?;
    Ok(Json(serde_json::json!({"status":"scanning"})))
}
async fn query_session_projects(
    State(state): State<AppState>,
    Query(query): Query<SessionProjectQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        let _composition = state
            .readonly
            .configuration()
            .map_err(|_| error("插件组合暂不可用".into()))?;
        let authorization = authorizations(&state)?;
        let hidden = crate::projects::hidden(&state)?;
        let external = external_sessions(&state, &hidden);
        let page = state
            .sessions
            .session_projects(query, &hidden, &external.items, external.partial)
            .map_err(native_error)?;
        if authorization != authorizations(&state)?
            || hidden != crate::projects::hidden(&state)?
            || external.revision != external_revision(&state)
        {
            return Err(native_error(local_agent_core::sessions::NativeError {
                code: "stale_snapshot",
                message: "项目来源已更新，请重新读取".into(),
            }));
        }
        json_value(page)
    })
    .await
}

pub(crate) async fn query_sessions(
    State(state): State<AppState>,
    Query(query): Query<SessionQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        let authorization = authorizations(&state)?;
        if query.include_gateway == Some(true) {
            let (gateway, partial) = state
                .observation
                .gateway_sessions()
                .unwrap_or_else(|_| (Vec::new(), true));
            let hidden = crate::projects::hidden(&state)?;
            let external = external_sessions(&state, &hidden);
            let mut page = state
                .sessions
                .query_with_gateway_and_external(
                    query,
                    gateway,
                    partial || state.observation.history_query_partial(),
                    ExternalSessions {
                        items: external.items,
                        allowed_agents: &external.allowed_agents,
                        partial: external.partial,
                        revision: &external.revision,
                    },
                    &session_activity(&state),
                )
                .map_err(native_error)?;
            for session in &mut page.items {
                if session.external_source_id.is_none() {
                    local_agent_core::projects::visibility::mark_session(session, &hidden);
                }
            }
            if authorization != authorizations(&state)?
                || hidden != crate::projects::hidden(&state)?
                || external.revision != external_revision(&state)
            {
                return Err(native_error(local_agent_core::sessions::NativeError {
                    code: "stale_snapshot",
                    message: "会话来源已更新，请刷新后重试".into(),
                }));
            }
            return json_value(page);
        }
        let (mut page, catalog) = state
            .sessions
            .query_with_catalog(query)
            .map_err(native_error)?;
        let hidden = crate::projects::hidden(&state)?;
        for session in &mut page.items {
            local_agent_core::projects::visibility::mark_session(session, &hidden);
        }
        crate::associated_costs::with_index(&state, &catalog, |index| {
            let costs = index
                .summary(
                    &page.selected_session_ids,
                    page.applied_filter.agent.as_deref(),
                )
                .map_err(error)?;
            let mut value = json_value(page)?;
            value.0["associatedCosts"] = costs;
            if authorization != authorizations(&state)? {
                return Err(native_error(local_agent_core::sessions::NativeError {
                    code: "stale_snapshot",
                    message: "会话来源已更新，请刷新后重试".into(),
                }));
            }
            Ok(value)
        })
    })
    .await
}

fn session_activity(state: &AppState) -> HashMap<String, &'static str> {
    let now = chrono::Utc::now();
    let age = |value: &str| {
        chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|time| now.signed_duration_since(time).num_milliseconds())
    };
    let mut latest = HashMap::new();
    if state.observation.native_activity_collecting()
        && let Ok(publication) = state.observation.published_native_activity()
        && publication.error.is_none()
        && publication
            .checked_at
            .as_deref()
            .and_then(age)
            .is_some_and(|ms| (0..=15_000).contains(&ms))
    {
        let authorized: std::collections::HashSet<_> = publication
            .authorizations
            .iter()
            .filter(|source| source.ensure_current(&state.sessions).is_ok())
            .map(|source| source.source_id())
            .collect();
        for row in publication.rows {
            if !authorized.contains(row.agent_id.as_str()) {
                continue;
            }
            let Some(ms) = age(&row.event_at).filter(|ms| *ms >= 0) else {
                continue;
            };
            let status = match row.phase.as_str() {
                "waiting_input" | "error" | "cancelled" => Some("ended"),
                "processing" | "thinking" | "tool_requested" | "tool_returned" | "streaming"
                    if !row.stale && ms <= 30_000 =>
                {
                    Some("running")
                }
                _ => None,
            };
            let current = latest.entry(row.session_id).or_insert((i64::MAX, None));
            if ms < current.0 {
                *current = (ms, status);
            }
        }
    }
    let mut activity: HashMap<_, _> = latest
        .into_iter()
        .filter_map(|(id, (_, status))| status.map(|status| (id, status)))
        .collect();
    if let Ok(gateway) = state.observation.published_gateway_activity() {
        for row in gateway {
            if !row.stale
                && row.request.status == "in_progress"
                && let Some(id) = row.request.session_id
            {
                activity.insert(id, "running");
            }
        }
    }
    activity
}

struct ExternalSessionBundle {
    items: Vec<SessionSummary>,
    allowed_agents: Vec<String>,
    partial: bool,
    revision: String,
}

fn domain_usage(usage: &d::Usage) -> Usage {
    Usage {
        input_tokens: usage.input_tokens.as_ref().map(d::Decimal::value),
        output_tokens: usage.output_tokens.as_ref().map(d::Decimal::value),
        cached_input_tokens: usage.cached_input_tokens.as_ref().map(d::Decimal::value),
        cache_write_input_tokens: usage
            .cache_write_input_tokens
            .as_ref()
            .map(d::Decimal::value),
        reasoning_output_tokens: usage
            .reasoning_output_tokens
            .as_ref()
            .map(d::Decimal::value),
        total_tokens: usage.total_tokens.as_ref().map(d::Decimal::value),
    }
}

fn usage_cache_ratio(usage: &Usage) -> Option<f64> {
    let input = usage.input_tokens?;
    let cached = usage.cached_input_tokens?;
    if input == 0 {
        return None;
    }
    Some((cached as f64 / input as f64).clamp(0.0, 1.0))
}

fn external_revision(state: &AppState) -> String {
    let (views, problem) = crate::domain::sources::external_sources(state);
    let vectors: Vec<_> = views
        .iter()
        .filter(|v| v.source().status.enabled)
        .map(crate::domain::sources::SourceView::vector)
        .collect();
    let directory_hidden = directory_visibility(state, &views);
    serde_json::json!([vectors, problem, directory_hidden]).to_string()
}

fn directory_visibility(
    state: &AppState,
    views: &[crate::domain::sources::SourceView],
) -> Option<Vec<String>> {
    if views
        .iter()
        .any(|v| matches!(v, crate::domain::sources::SourceView::Directory(_)))
    {
        state.plugins.hidden_directory_projects().ok()
    } else {
        Some(Vec::new())
    }
}

fn external_sessions(
    state: &AppState,
    hidden_global: &[local_agent_core::projects::visibility::HiddenProject],
) -> ExternalSessionBundle {
    let (views, problem) = crate::domain::sources::external_sources(state);
    let directory_hidden = directory_visibility(state, &views);
    let mut partial = problem.is_some() || directory_hidden.is_none();
    let mut allowed_agents = Vec::new();
    let mut vectors = Vec::new();
    let mut items = Vec::new();
    let global_hidden: HashSet<&str> = hidden_global.iter().map(|h| h.id.as_str()).collect();
    let now = chrono::Utc::now();

    for view in &views {
        if !view.source().status.enabled {
            continue;
        }
        vectors.push(view.vector());
        allowed_agents.push(view.plugin_id().to_owned());
        allowed_agents.push(view.source().id.clone());
        for product in view.products() {
            allowed_agents.push(product.id.clone());
        }

        if view.source().status.authorization != d::Authorization::Authorized {
            continue;
        }
        let source_state = view.state();
        if source_state.coverage == d::Coverage::Unavailable {
            partial = true;
            continue;
        }
        if source_state.coverage == d::Coverage::Partial {
            partial = true;
        }

        let source_id = view.source().id.clone();
        let plugin_id = view.plugin_id().to_owned();

        if let Some(snapshot) = view.fact_snapshot() {
            let mut hidden_ids: HashSet<&str> = global_hidden.clone();
            if matches!(view, crate::domain::sources::SourceView::Directory(_)) {
                let Some(hidden) = &directory_hidden else {
                    continue;
                };
                hidden_ids.extend(hidden.iter().map(String::as_str));
            }
            if let crate::domain::sources::SourceView::Full(full) = view {
                for id in &full.hidden_projects {
                    hidden_ids.insert(id.as_str());
                }
            }
            type ResponseStat = (usize, usize, Option<(String, String)>, u64, u64, usize);
            let mut projects: HashMap<&str, &ProjectCandidate> = HashMap::new();
            let mut response_stats: HashMap<&str, ResponseStat> = HashMap::new();
            let mut mcp_counts: HashMap<&str, usize> = HashMap::new();
            let mut latest_activity: HashMap<&str, (i64, Option<&'static str>)> = HashMap::new();

            for record in &snapshot.records {
                match &record.value {
                    FactCandidate::Project(project) => {
                        projects.insert(record.id.as_str(), project);
                        projects.insert(project.native_id.as_str(), project);
                    }
                    FactCandidate::Response(resp) => {
                        let entry = response_stats
                            .entry(resp.session_ref.as_str())
                            .or_insert((0, 0, None, 0, 0, 0));
                        entry.0 += 1;
                        if resp.outcome == Outcome::Failure {
                            entry.1 += 1;
                        }
                        if let Some(model) = &resp.model {
                            let stamp = resp.occurred_at.clone().unwrap_or_default();
                            if entry
                                .2
                                .as_ref()
                                .is_none_or(|(prev_stamp, _)| stamp >= *prev_stamp)
                            {
                                entry.2 = Some((stamp, model.clone()));
                            }
                        }
                        if let (Some(input), Some(cached)) = (
                            resp.usage.input_tokens.as_ref().map(d::Decimal::value),
                            resp.usage
                                .cached_input_tokens
                                .as_ref()
                                .map(d::Decimal::value),
                        ) && input > 0
                        {
                            entry.3 = entry.3.saturating_add(input);
                            entry.4 = entry.4.saturating_add(cached);
                            entry.5 += 1;
                        }
                    }
                    FactCandidate::McpExecution(mcp) => {
                        if let Some(session_ref) = &mcp.session_ref {
                            *mcp_counts.entry(session_ref.as_str()).or_insert(0) += 1;
                        }
                    }
                    FactCandidate::Activity(act) => {
                        let Some(ms) = act
                            .occurred_at
                            .as_deref()
                            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                            .map(|time| now.signed_duration_since(time).num_milliseconds())
                            .filter(|ms| *ms >= 0)
                        else {
                            continue;
                        };
                        let status = match act.phase {
                            ActivityPhase::Idle => Some("ended"),
                            ActivityPhase::Running
                            | ActivityPhase::Thinking
                            | ActivityPhase::Generating
                            | ActivityPhase::Tool
                                if ms <= 30_000 =>
                            {
                                Some("running")
                            }
                            _ => None,
                        };
                        let current = latest_activity
                            .entry(act.session_ref.as_str())
                            .or_insert((i64::MAX, None));
                        if ms < current.0 {
                            *current = (ms, status);
                        }
                    }
                    _ => {}
                }
            }

            for record in &snapshot.records {
                let FactCandidate::Session(session) = &record.value else {
                    continue;
                };
                let project_hidden = session
                    .project_ref
                    .as_deref()
                    .is_some_and(|id| hidden_ids.contains(id));
                let project = session
                    .project_ref
                    .as_deref()
                    .and_then(|id| projects.get(id).copied());
                let resp = response_stats
                    .get(record.id.as_str())
                    .or_else(|| response_stats.get(session.native_id.as_str()));
                let mcp_calls = mcp_counts
                    .get(record.id.as_str())
                    .or_else(|| mcp_counts.get(session.native_id.as_str()))
                    .copied()
                    .unwrap_or(0);
                let activity_status = latest_activity
                    .get(record.id.as_str())
                    .or_else(|| latest_activity.get(session.native_id.as_str()))
                    .and_then(|(_, status)| *status);
                let usage = domain_usage(&session.usage);
                let (model_calls, model_error_count, primary_model, cache_ratio, cache_samples) =
                    if let Some((calls, errors, model, sum_in, sum_cached, samples)) = resp {
                        let ratio = if *samples > 0 && *sum_in > 0 {
                            Some((*sum_cached as f64 / *sum_in as f64).clamp(0.0, 1.0))
                        } else {
                            usage_cache_ratio(&usage)
                        };
                        (
                            *calls,
                            *errors,
                            model.as_ref().map(|(_, m)| m.clone()),
                            ratio,
                            *samples,
                        )
                    } else {
                        (0, 0, None, usage_cache_ratio(&usage), 0)
                    };
                let products = session.product_ids.clone();
                let agent_product_id =
                    (!session.unknown_client && products.len() == 1).then(|| products[0].clone());
                let usage_quality = if usage.total_tokens.is_some() {
                    "native_cumulative"
                } else {
                    "unknown"
                };

                items.push(SessionSummary {
                    memory_origin: Default::default(),
                    project_hidden,
                    id: record.id.clone(),
                    native_id: session.native_id.clone(),
                    agent_id: plugin_id.clone(),
                    agent_product_id,
                    agent_products: products,
                    has_unknown_client: session.unknown_client,
                    agent_version: None,
                    title: session.title.clone(),
                    title_source: "native_title".to_owned(),
                    project_path: if project_hidden {
                        None
                    } else {
                        project.and_then(|p| p.path_hint.clone())
                    },
                    project_name: if project_hidden {
                        None
                    } else {
                        project.map(|p| p.name.clone())
                    },
                    project_id: if project_hidden {
                        None
                    } else {
                        session.project_ref.clone()
                    },
                    project_root: if project_hidden {
                        None
                    } else {
                        project.and_then(|p| p.path_hint.clone())
                    },
                    git_remote: None,
                    git_branch: None,
                    primary_model,
                    activity_status,
                    gateway_observed: false,
                    created_at: session.created_at.clone(),
                    updated_at: session
                        .updated_at
                        .clone()
                        .or_else(|| session.created_at.clone()),
                    status: "imported",
                    message_count: 0,
                    turn_count: None,
                    model_calls,
                    model_error_count,
                    latest_failure_id: None,
                    tool_calls: 0,
                    mcp_calls,
                    skill_calls: 0,
                    usage,
                    usage_quality,
                    cache_ratio,
                    cache_samples,
                    disk_bytes: 0,
                    disk_allocated_bytes: None,
                    disk_scope: "unreported",
                    source_path: String::new(),
                    partial: session.partial,
                    external_source_id: Some(source_id.clone()),
                });
            }
            continue;
        }

        let hidden_vec: Vec<String> = hidden_global.iter().map(|h| h.id.clone()).collect();
        if let Ok((legacy_items, _)) =
            view.sessions(&d::SessionFilter::default(), None, None, &hidden_vec)
        {
            for item in legacy_items {
                let record = item.record;
                let usage = domain_usage(&record.usage);
                let cache_ratio = usage_cache_ratio(&usage);
                let products = record.product_ids.clone();
                let agent_product_id =
                    (!record.unknown_client && products.len() == 1).then(|| products[0].clone());
                let usage_quality = if usage.total_tokens.is_some() {
                    "native_cumulative"
                } else {
                    "unknown"
                };
                items.push(SessionSummary {
                    memory_origin: Default::default(),
                    project_hidden: false,
                    id: record.id,
                    native_id: record.native_id,
                    agent_id: plugin_id.clone(),
                    agent_product_id,
                    agent_products: products,
                    has_unknown_client: record.unknown_client,
                    agent_version: None,
                    title: record.title,
                    title_source: "native_title".to_owned(),
                    project_path: None,
                    project_name: None,
                    project_id: record.project_ref,
                    project_root: None,
                    git_remote: None,
                    git_branch: None,
                    primary_model: None,
                    activity_status: None,
                    gateway_observed: false,
                    created_at: record.created_at.clone(),
                    updated_at: record.updated_at.or(record.created_at),
                    status: "imported",
                    message_count: 0,
                    turn_count: None,
                    model_calls: 0,
                    model_error_count: 0,
                    latest_failure_id: None,
                    tool_calls: 0,
                    mcp_calls: 0,
                    skill_calls: 0,
                    usage,
                    usage_quality,
                    cache_ratio,
                    cache_samples: 0,
                    disk_bytes: 0,
                    disk_allocated_bytes: None,
                    disk_scope: "unreported",
                    source_path: String::new(),
                    partial: record.partial,
                    external_source_id: Some(source_id.clone()),
                });
            }
        } else {
            partial = true;
        }
    }

    ExternalSessionBundle {
        items,
        allowed_agents,
        partial,
        revision: serde_json::json!([vectors, problem, directory_hidden]).to_string(),
    }
}

pub(crate) fn routes() -> crate::routes::Routes {
    use crate::routes::Routes;
    use crate::sessions;
    use axum::routing::get;
    Routes::owned("builtin.sessions", &["/api/sessions"])
        .route(
            "/api/domain/fact-conversation",
            axum::routing::post(crate::domain::fact_conversation),
        )
        .route(
            "/api/domain/project-visibility",
            axum::routing::post(crate::domain::project_visibility),
        )
        .route(
            "/api/domain/facts",
            axum::routing::post(crate::domain::facts),
        )
        .route(
            "/api/domain/source-refresh",
            axum::routing::post(crate::domain::refresh_source),
        )
        .route(
            "/api/domain/sessions",
            axum::routing::post(crate::domain::sessions),
        )
        .route(
            "/api/domain/conversation",
            axum::routing::post(crate::domain::conversation),
        )
        .route(
            "/api/sessions/refresh",
            axum::routing::post(sessions::refresh_sessions),
        )
        .route("/api/sessions", get(sessions::query_sessions))
        .route("/api/sessions/projects", get(query_session_projects))
        .route("/api/sessions/{id}", get(sessions::conversation))
        .route("/api/calls", get(sessions::query_calls))
}

pub(crate) fn mcp_routes() -> crate::routes::Routes {
    use crate::routes::Routes;
    use axum::routing::get;
    Routes::owned("builtin.mcp", &["/api/mcp/"]).route("/api/mcp", get(query_mcp))
}
pub(crate) async fn query_calls(
    State(state): State<AppState>,
    Query(query): Query<CallQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        let authorization = authorizations(&state)?;
        let hidden = crate::projects::hidden(&state)?;
        let mut page = state.sessions.calls(query).map_err(native_error)?;
        for item in &mut page.items {
            if item
                .project_id
                .as_ref()
                .is_some_and(|id| hidden.iter().any(|project| &project.id == id))
            {
                item.project_id = None;
                item.project_name = Some("项目已隐藏".into());
            }
        }
        if authorization != authorizations(&state)? || hidden != crate::projects::hidden(&state)? {
            return Err(native_error(local_agent_core::sessions::NativeError {
                code: "stale_snapshot",
                message: "调用来源已更新，请重新读取".into(),
            }));
        }
        json_value(page)
    })
    .await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MemoryQuery {
    file_id: Option<String>,
}
pub(crate) async fn memory(
    State(state): State<AppState>,
    Path(agent): Path<String>,
    Query(query): Query<MemoryQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        let hidden = crate::projects::hidden(&state)?;
        let paths = local_agent_core::projects::visibility::hidden_paths(
            &state.sessions.project_catalog().map_err(native_error)?,
            &hidden,
        );
        let snapshot = state
            .sessions
            .memory(&agent, query.file_id.as_deref(), &paths)
            .map_err(native_error)?;
        if hidden != crate::projects::hidden(&state)? {
            return Err(native_error(local_agent_core::sessions::NativeError {
                code: "stale_snapshot",
                message: "项目显示设置已变化，请刷新记忆列表".into(),
            }));
        }
        json_value(snapshot)
    })
    .await
}
pub(crate) async fn query_mcp(
    State(state): State<AppState>,
    Query(query): Query<local_agent_core::sessions::McpQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        let hidden = crate::projects::hidden(&state)?;
        let paths = local_agent_core::projects::visibility::hidden_paths(
            &state.sessions.project_catalog().map_err(native_error)?,
            &hidden,
        );
        let result = state
            .sessions
            .domain_mcp_with_hidden_projects(query, &paths)
            .map_err(native_error)?;
        if hidden != crate::projects::hidden(&state)? {
            return Err(native_error(local_agent_core::sessions::NativeError {
                code: "stale_snapshot",
                message: "项目显示设置已更新，请刷新后继续".into(),
            }));
        }
        json_value(result)
    })
    .await
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConversationQuery {
    cursor: Option<String>,
    anchor: Option<String>,
}
pub(crate) async fn conversation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ConversationQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        let revision = state.sessions.revision().map_err(native_error)?;
        let mut conversation = state
            .sessions
            .conversation(&id, query.cursor.as_deref(), query.anchor.as_deref())
            .map_err(native_error)?;
        local_agent_core::projects::visibility::mark_session(
            &mut conversation.session,
            &crate::projects::hidden(&state)?,
        );
        let catalog = state.sessions.project_catalog().map_err(native_error)?;
        crate::associated_costs::with_index(&state, &catalog, |index| {
            let costs = index
                .summary(std::slice::from_ref(&conversation.session.id), None)
                .map_err(error)?;
            let mut value = json_value(conversation)?;
            value.0["associatedCosts"] = costs;
            if revision != state.sessions.revision().map_err(native_error)? {
                return Err(native_error(local_agent_core::sessions::NativeError {
                    code: "stale_snapshot",
                    message: "会话来源已更新，请刷新后重试".into(),
                }));
            }
            Ok(value)
        })
    })
    .await
}
