use crate::{ApiResult, AppState, error, json_value, observation::request_query};
use axum::extract::{Query, State};
use local_agent_core::provider_usage::Query as UsageQuery;

pub async fn query(State(state): State<AppState>, Query(query): Query<UsageQuery>) -> ApiResult {
    query
        .validate_with_directory(state.sessions.directory())
        .map_err(|e| error(e.into()))?;
    crate::blocking::query(state.query_capacity.clone(), move || {
        let store = state
            .store
            .lock()
            .map_err(|_| error("供应商存储暂不可用".into()))?;
        let providers = store.providers().map_err(error)?;
        let subscription_scopes = (query.subscription_usage == Some(true))
            .then(|| crate::billing::subscription_usage_scopes(&store, &providers))
            .transpose()
            .map_err(crate::providers::error)?;
        drop(store);
        let mut evidence = state.gateway.usage_evidence().map_err(error)?;
        evidence.extend(state.observation.usage_evidence().map_err(error)?);
        if query.source == "gateway" {
            let value = state
                .observation
                .sql_query_now(|history, now| {
                    history.use_directory(state.sessions.directory())?;
                    history.set_evidence(&evidence)?;
                    let provider_id = query.provider_id.clone();
                    let mut page = history.provider_usage(
                        query,
                        &providers,
                        now.to_rfc3339(),
                        if state.observation.persistence_error() {
                            "partial"
                        } else {
                            "ready"
                        }
                        .into(),
                        now,
                    )?;
                    if let Some(scopes) = subscription_scopes {
                        page["subscriptionUsage"] = history.subscription_token_usage(
                            &providers,
                            &scopes,
                            provider_id.as_deref(),
                            now,
                        )?;
                    }
                    Ok(page)
                })
                .map_err(error)?;
            return json_value(value);
        }
        if query.source == "unified" {
            let (mut value, source) = state
                .observation
                .sql_query_now(|history, now| {
                    let mut sources = request_query::prepare_unified_sources(&state, history)?;
                    history.set_evidence(&evidence)?;
                    if sources.error.is_none()
                        && sources.sources.iter().any(|source| source.enabled)
                    {
                        let synced = state
                            .sessions
                            .project_catalog()
                            .map_err(|error| error.message)
                            .and_then(|catalog| history.sync_native_provider(&catalog, &evidence));
                        if let Err(reason) = synced {
                            sources = request_query::unavailable_sources(history, reason)?;
                        }
                    }
                    sources.check_consent(&state.sessions)?;
                    let status = if sources.error.is_some()
                        || state.observation.persistence_error()
                        || sources
                            .sources
                            .iter()
                            .any(|source| source.enabled && source.status != "ready")
                    {
                        "partial"
                    } else {
                        "ready"
                    };
                    let page = history.provider_usage(
                        query,
                        &providers,
                        sources.as_of.clone().unwrap_or_else(|| now.to_rfc3339()),
                        status.into(),
                        now,
                    )?;
                    Ok((page, sources))
                })
                .map_err(error)?;
            source.check_consent(&state.sessions).map_err(error)?;
            value["nativeSourceError"] = serde_json::json!(source.error);
            return json_value(value);
        }
        let authorization = crate::sessions::authorizations(&state)?;
        let catalog = state
            .sessions
            .project_catalog()
            .map_err(crate::native_error)?;
        let sources = state.sessions.sources().map_err(crate::native_error)?;
        let source_state = if !sources.iter().any(|source| source.enabled) {
            "disabled"
        } else if sources
            .iter()
            .any(|source| source.enabled && source.status != "ready")
        {
            "partial"
        } else {
            "ready"
        };
        let value = state
            .observation
            .sql_query(|h| {
                h.sync_native_provider(&catalog, &evidence)?;
                h.provider_usage(
                    query,
                    &providers,
                    catalog.as_of.clone(),
                    source_state.to_owned(),
                    chrono::Utc::now(),
                )
            })
            .map_err(error)?;
        if authorization != crate::sessions::authorizations(&state)? {
            return Err(error("原生来源已更新，请刷新供应商统计".into()));
        }
        json_value(value)
    })
    .await
}
