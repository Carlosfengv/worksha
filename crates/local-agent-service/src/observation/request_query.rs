use crate::{ApiResult, AppState, error};
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
};
use local_agent_core::{
    domain as d,
    observation::sql::History,
    requests::{self, Context},
    sessions::{CallSummary, NativeSessions, SourceStatus, Usage},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(crate) struct Sources {
    pub sources: Vec<SourceStatus>,
    pub as_of: Option<String>,
    pub catalog_revision: Option<u64>,
    pub error: Option<String>,
}
impl Sources {
    pub(crate) fn collectors(&self) -> Value {
        Value::Array(
            self.sources
                .iter()
                .map(|source| {
                    json!({
                        "agentId": source.agent_id,
                        "enabled": source.enabled,
                        "authorizationRevision": source.authorization_revision,
                        "status": source.status,
                        "error": source.error,
                    })
                })
                .collect(),
        )
    }

    pub(crate) fn check_consent(&self, sessions: &NativeSessions) -> Result<(), String> {
        check_authorizations(
            sessions,
            self.sources
                .iter()
                .filter(|source| source.enabled)
                .map(|source| {
                    (
                        Some(source.agent_id.as_str()),
                        Some(source.authorization_revision),
                    )
                }),
        )
    }
}
pub(crate) fn effective_sources(sessions: &NativeSessions) -> Result<Vec<SourceStatus>, String> {
    let mut sources = sessions.sources().map_err(|e| e.message)?;
    for source in &mut sources {
        if source.enabled && source.runtime_active == Some(false) {
            source.enabled = false;
            source.status = "stopped".into();
            source.error = None;
        }
    }
    Ok(sources)
}
/// The current metadata key only; unlike prepare_sources this never syncs history.
pub(crate) fn native_metadata_key(sessions: &NativeSessions) -> Result<String, String> {
    let sources = effective_sources(sessions)?;
    let (revision, _) = sessions.catalog_status().map_err(|e| e.message)?;
    source_key(revision, &sources, &[])
}

fn source_key(
    revision: u64,
    sources: &[SourceStatus],
    external_vectors: &[(String, String)],
) -> Result<String, String> {
    serde_json::to_string(&(
        revision,
        sources
            .iter()
            .map(|s| (&s.agent_id, s.enabled, s.authorization_revision))
            .collect::<Vec<_>>(),
        external_vectors,
    ))
    .map_err(|_| "来源版本不可用".into())
}

pub(crate) struct ExternalCatalog {
    pub vectors: Vec<(String, String)>,
    pub agents: HashSet<String>,
    pub contexts: HashMap<String, Context>,
    pub calls: Vec<CallSummary>,
}

fn convert_domain_usage(usage: &d::Usage) -> Option<Usage> {
    let input_tokens = usage.input_tokens.as_ref().map(d::Decimal::value);
    let output_tokens = usage.output_tokens.as_ref().map(d::Decimal::value);
    let cached_input_tokens = usage.cached_input_tokens.as_ref().map(d::Decimal::value);
    let cache_write_input_tokens = usage
        .cache_write_input_tokens
        .as_ref()
        .map(d::Decimal::value);
    let reasoning_output_tokens = usage
        .reasoning_output_tokens
        .as_ref()
        .map(d::Decimal::value);
    let total_tokens = usage
        .total_tokens
        .as_ref()
        .map(d::Decimal::value)
        .or_else(|| {
            input_tokens
                .zip(output_tokens)
                .map(|(i, o)| i.saturating_add(o))
        });
    (input_tokens.is_some()
        || output_tokens.is_some()
        || cached_input_tokens.is_some()
        || cache_write_input_tokens.is_some()
        || reasoning_output_tokens.is_some()
        || total_tokens.is_some())
    .then_some(Usage {
        input_tokens,
        output_tokens,
        cached_input_tokens,
        cache_write_input_tokens,
        reasoning_output_tokens,
        total_tokens,
    })
}

pub(crate) fn external_full_agents(state: &AppState) -> HashSet<String> {
    let mut agents = HashSet::new();
    let Ok(views) = state.plugins.full_source_views() else {
        return agents;
    };
    for view in views {
        if view.source.status.authorization != d::Authorization::Authorized {
            continue;
        }
        agents.insert(view.plugin_id.clone());
        for product in &view.products {
            agents.insert(product.id.clone());
        }
    }
    agents
}

pub(crate) fn external_full_catalog(state: &AppState) -> ExternalCatalog {
    let mut out = ExternalCatalog {
        vectors: Vec::new(),
        agents: HashSet::new(),
        contexts: HashMap::new(),
        calls: Vec::new(),
    };
    let Ok(views) = state.plugins.full_source_views() else {
        return out;
    };
    for view in views {
        let Some(snapshot) = view.snapshot() else {
            continue;
        };
        out.vectors.push((view.source.id.clone(), view.vector()));
        out.agents.insert(view.plugin_id.clone());
        for product in &view.products {
            out.agents.insert(product.id.clone());
        }
        // Product order is not attribution evidence. Keep the single-client
        // label stable, but never imply a client or upstream for shared sources.
        let (default_product, provider_label) = match view.products.as_slice() {
            [product] => (Some(product.id.clone()), product.display_name.clone()),
            _ => (
                None,
                format!("{} 原生观测 · 上游未区分", view.display_name()),
            ),
        };
        let hidden: HashSet<&str> = view.hidden_projects.iter().map(String::as_str).collect();
        let mut projects: HashMap<&str, &str> = HashMap::new();
        let mut sessions: HashMap<&str, (&str, Option<&str>)> = HashMap::new();
        for fact in &snapshot.records {
            match &fact.value {
                d::facts::FactCandidate::Project(p) if !hidden.contains(fact.id.as_str()) => {
                    projects.insert(fact.id.as_str(), p.name.as_str());
                }
                d::facts::FactCandidate::Session(s) => {
                    let project_ref = s.project_ref.as_deref().filter(|id| !hidden.contains(*id));
                    sessions.insert(fact.id.as_str(), (s.title.as_str(), project_ref));
                }
                _ => {}
            }
        }
        for (&session_id, &(title, project_ref)) in &sessions {
            let project_id = project_ref.map(str::to_owned);
            let project_name = project_ref
                .and_then(|id| projects.get(id).copied())
                .map(str::to_owned);
            out.contexts.insert(
                session_id.to_owned(),
                Context {
                    session_id: session_id.to_owned(),
                    title: title.to_owned(),
                    project_id,
                    project_name,
                },
            );
        }
        for fact in &snapshot.records {
            if let d::facts::FactCandidate::McpExecution(call) = &fact.value {
                out.calls.push(CallSummary::external_mcp(
                    format!("ext:{}:{}", view.source.id, fact.id),
                    view.plugin_id.clone(),
                    default_product.clone(),
                    call,
                ));
                continue;
            }
            let d::facts::FactCandidate::Response(resp) = &fact.value else {
                continue;
            };
            let (session_title, project_ref) = sessions
                .get(resp.session_ref.as_str())
                .copied()
                .unwrap_or(("", None));
            let project_id = project_ref.map(str::to_owned);
            let project_name = project_ref
                .and_then(|id| projects.get(id).copied())
                .map(str::to_owned);
            let status = match resp.outcome {
                d::facts::Outcome::Success => "returned",
                d::facts::Outcome::Failure => "error",
                d::facts::Outcome::Unknown => "recorded",
            };
            out.calls.push(CallSummary::external_model(
                format!("ext:{}:{}", view.source.id, fact.id),
                resp.session_ref.clone(),
                session_title.to_owned(),
                project_id,
                project_name,
                view.plugin_id.clone(),
                resp.product_id.clone().or_else(|| default_product.clone()),
                fact.id.clone(),
                status.into(),
                resp.occurred_at.clone(),
                resp.model.clone(),
                Some(provider_label.clone()),
                convert_domain_usage(&resp.usage),
                resp.duration_ms.as_ref().map(d::Decimal::value),
            ));
        }
    }
    out.vectors.sort();
    out
}

pub(crate) fn prepare_sources(state: &AppState, history: &mut History) -> Result<Sources, String> {
    prepare_sources_inner(state, history, false)
}

pub(crate) fn prepare_sources_with_external(
    state: &AppState,
    history: &mut History,
) -> Result<Sources, String> {
    prepare_sources_inner(state, history, true)
}

fn prepare_sources_inner(
    state: &AppState,
    history: &mut History,
    include_external: bool,
) -> Result<Sources, String> {
    history.use_directory(state.sessions.directory())?;
    let sources = effective_sources(&state.sessions)?;
    let (revision, as_of) = state.sessions.catalog_status().map_err(|e| e.message)?;
    let external = if include_external {
        Some(external_full_catalog(state))
    } else {
        None
    };
    history.set_external_agents(
        external
            .as_ref()
            .map(|e| e.agents.clone())
            .unwrap_or_default(),
    );
    let key = source_key(
        revision,
        &sources,
        external.as_ref().map_or(&[], |e| e.vectors.as_slice()),
    )?;
    if !history.native_matches(&key) {
        let mut catalog = state.sessions.project_catalog().map_err(|e| e.message)?;
        let mut contexts = HashMap::new();
        for s in catalog.sessions {
            if !sources
                .iter()
                .any(|source| source.enabled && source.agent_id == s.agent_id)
            {
                continue;
            }
            let context = Context {
                session_id: s.id.clone(),
                title: s.title,
                project_id: s.project_id,
                project_name: s.project_name,
            };
            contexts.insert(s.id, context.clone());
            contexts.insert(format!("{}:{}", s.agent_id, s.native_id), context);
        }
        catalog.calls.retain(|c| {
            sources
                .iter()
                .any(|s| s.enabled && s.agent_id == c.agent_id)
        });
        if let Some(ext) = external {
            contexts.extend(ext.contexts);
            catalog.calls.extend_chunk(ext.calls);
        }
        history.sync_native_catalog(key, &contexts, &catalog.calls)?;
    }
    history.refresh_native()?;
    Ok(Sources {
        sources,
        as_of: Some(as_of),
        catalog_revision: Some(revision),
        error: None,
    })
}

pub(crate) fn prepare_unified_sources(
    state: &AppState,
    history: &mut History,
) -> Result<Sources, String> {
    match prepare_sources(state, history) {
        Ok(sources) => Ok(sources),
        Err(reason) => unavailable_sources(history, reason),
    }
}

pub(crate) fn prepare_unified_sources_with_external(
    state: &AppState,
    history: &mut History,
) -> Result<Sources, String> {
    match prepare_sources_with_external(state, history) {
        Ok(sources) => Ok(sources),
        Err(reason) => unavailable_sources(history, reason),
    }
}

pub(crate) fn unavailable_sources(
    history: &mut History,
    reason: String,
) -> Result<Sources, String> {
    // Do not publish the last native projection or its links when the current
    // authorization or native catalog could not be read.
    if !history.native_matches("unavailable") {
        history.sync_native("unavailable".into(), &HashMap::new(), [])?;
    }
    Ok(Sources {
        sources: vec![],
        as_of: None,
        catalog_revision: None,
        error: Some(format!("原生来源当前不可读取：{reason}")),
    })
}

pub(crate) fn check_consent(state: &AppState, report: &Value) -> Result<(), String> {
    check_source_consent(&state.sessions, report)
}
fn check_source_consent(sessions: &NativeSessions, report: &Value) -> Result<(), String> {
    let enabled = report["collectors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|source| source["enabled"] == true)
        .map(|source| {
            (
                source["agentId"].as_str(),
                source["authorizationRevision"].as_u64(),
            )
        });
    check_authorizations(sessions, enabled)
}

fn check_authorizations<'a>(
    sessions: &NativeSessions,
    enabled: impl Iterator<Item = (Option<&'a str>, Option<u64>)>,
) -> Result<(), String> {
    let mut enabled = enabled.peekable();
    if enabled.peek().is_none() {
        return Ok(());
    }
    let current = effective_sources(sessions).map_err(|_| "原生授权状态读取失败")?;
    if enabled.any(|(agent_id, revision)| {
        !current.iter().any(|now| {
            Some(now.agent_id.as_str()) == agent_id
                && now.enabled
                && Some(now.authorization_revision) == revision
        })
    }) {
        return Err("原生来源授权已变化，请刷新；旧快照已停止提供".into());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stopping_an_enabled_source_invalidates_its_frozen_request_report() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = NativeSessions::new(dir.path().join("home"), &["claude".into()]);
        let source = sessions
            .sources()
            .unwrap()
            .into_iter()
            .find(|s| s.agent_id == "claude")
            .unwrap();
        assert!(source.enabled && sessions.source_active("claude"));
        let sources = Sources {
            sources: vec![source],
            as_of: None,
            catalog_revision: None,
            error: None,
        };
        let report = json!({"collectors":sources.collectors()});
        sources.check_consent(&sessions).unwrap();
        check_source_consent(&sessions, &report).unwrap();
        sessions.stop_source_plugin("claude").unwrap();
        assert!(
            sessions
                .sources()
                .unwrap()
                .into_iter()
                .find(|s| s.agent_id == "claude")
                .unwrap()
                .enabled,
            "saved enable intent is unchanged"
        );
        assert_eq!(
            sources.check_consent(&sessions).unwrap_err(),
            check_source_consent(&sessions, &report).unwrap_err(),
        );
    }
    #[test]
    fn a_fresh_report_excludes_stopped_readers_but_preserves_healthy_readers_and_enable_intent() {
        let dir = tempfile::tempdir().unwrap();
        let sessions =
            NativeSessions::new(dir.path().join("home"), &["claude".into(), "codex".into()]);
        sessions.stop_source_plugin("claude").unwrap();
        let effective = effective_sources(&sessions).unwrap();
        assert!(
            !effective
                .iter()
                .find(|s| s.agent_id == "claude")
                .unwrap()
                .enabled
        );
        assert!(
            effective
                .iter()
                .find(|s| s.agent_id == "codex")
                .unwrap()
                .enabled
        );
        assert!(
            sessions
                .sources()
                .unwrap()
                .iter()
                .find(|s| s.agent_id == "claude")
                .unwrap()
                .enabled
        );
        let report = json!({"collectors":effective.iter().map(|s|json!({"agentId":s.agent_id,"enabled":s.enabled,"authorizationRevision":s.authorization_revision})).collect::<Vec<_>>()});
        check_source_consent(&sessions, &report).unwrap();
    }
}
pub(super) fn stale(message: String) -> (StatusCode, Json<Value>) {
    (
        StatusCode::CONFLICT,
        Json(json!({"code":"stale_snapshot","message":message})),
    )
}
// A frozen request snapshot can outlive the project's visibility setting.
// Keep the record and its metrics, but do not offer a filter for a hidden ID.
fn apply_project_visibility(state: &AppState, mut response: Value) -> ApiResult {
    let hidden = crate::projects::hidden(state)?;
    if !hidden.is_empty() {
        let ids: HashSet<_> = hidden.iter().map(|p| p.id.as_str()).collect();
        let mask = |row: &mut Value| {
            if row["projectId"].as_str().is_some_and(|id| ids.contains(id)) {
                row["projectId"] = Value::Null;
                row["projectName"] = json!("项目已隐藏");
            }
        };
        if let Some(items) = response.get_mut("items").and_then(Value::as_array_mut) {
            items.iter_mut().for_each(mask);
        }
        if let Some(request) = response.get_mut("request") {
            mask(request);
        }
    }
    Ok(Json(response))
}

pub async fn dashboard(
    State(state): State<AppState>,
    Query(query): Query<requests::Query>,
) -> ApiResult {
    let external_agents = external_full_agents(&state);
    query
        .validate_with_external(state.sessions.directory(), &external_agents)
        .map_err(error)?;
    crate::blocking::query(state.query_capacity.clone(), move || {
        if let Some(id) = &query.snapshot {
            let result = state
                .observation
                .hub
                .cached_query(|history| {
                    history.set_external_agents(external_agents.clone());
                    let now = chrono::Utc::now();
                    let report = history.frozen_report(id)?;
                    check_consent(&state, &report)?;
                    let page = history.request_page(&query, now, Value::Null, None)?;
                    check_consent(&state, &report)?;
                    Ok(page)
                })
                .map_err(stale)?;
            return apply_project_visibility(&state, result);
        }
        let result = state
            .observation
            .hub
            .query(|history| {
                let source = if query.source.as_deref() == Some("unified") {
                    prepare_unified_sources_with_external(&state, history)?
                } else {
                    prepare_sources_with_external(&state, history)?
                };
                let now = chrono::Utc::now();
                let report = history.source_report(&query, now, source.sources, source.as_of)?;
                check_consent(&state, &report)?;
                let message = source.error.or(state.observation.hub.error());
                let page = history.request_page(&query, now, report.clone(), message)?;
                check_consent(&state, &report)?;
                Ok(page)
            })
            .map_err(error)?;
        apply_project_visibility(&state, result)
    })
    .await
}
#[derive(Deserialize)]
pub struct DetailQuery {
    id: String,
}
pub async fn detail(State(state): State<AppState>, Query(query): Query<DetailQuery>) -> ApiResult {
    if query.id.len() > 1024 {
        return Err(error("请求 ID 无效".into()));
    }
    crate::blocking::query(state.query_capacity.clone(), move ||{
        let result=state.observation.hub.query(|history|{
            let source=prepare_sources_with_external(&state,history)?;
            let request=history.request_detail(&query.id)?;
            let route_trace = request.as_ref()
                .filter(|row| row["source"] == "gateway")
                .and_then(|row| row["id"].as_str())
                .map(|id| history.request_route_trace(id))
                .transpose()?
                .flatten();
            let current=effective_sources(&state.sessions)?;
            if source.sources.iter().any(|old|old.enabled&&!current.iter().any(|now|now.enabled&&old.agent_id==now.agent_id&&old.authorization_revision==now.authorization_revision)){
                return Err("原生来源授权已变化，请刷新".into());
            }
            let mut detail = json!({"request":request,"asOf":chrono::Utc::now().to_rfc3339(),"sourceError":source.error.or(state.observation.hub.error())});
            if let Some(trace) = route_trace {
                detail["routeTrace"] = trace;
            }
            Ok(detail)
        }).map_err(error)?;
        apply_project_visibility(&state, result)
    }).await
}
