//! Internal D1 metadata endpoint. Existing IPC and source authorization are unchanged.
use crate::plugin_host::external::{self, Checked};
use crate::{ApiResult, AppState, json_value, native_error};
use axum::Json;
use axum::extract::State;
use local_agent_core::domain as d;
pub(crate) mod activity;
pub(crate) mod consumer;
mod facts;
pub(crate) mod object_summary;
mod requests;
pub(crate) use requests::export as request_exports;
#[cfg(test)]
pub(crate) use requests::tests::Fixture;

pub(crate) async fn requests(
    State(state): State<AppState>,
    Json(input): Json<d::requests::query::UnifiedRequestQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        external::api::response(
            requests::query(&state, input)
                .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
        )
    })
    .await
}

pub(crate) async fn activity(
    State(state): State<AppState>,
    Json(input): Json<d::activity::query::UnifiedActivityQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        external::api::response(
            activity::query(&state, input)
                .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
        )
    })
    .await
}

pub(crate) async fn project_visibility(
    State(state): State<AppState>,
    Json(input): Json<d::facts::query::ProjectVisibility>,
) -> ApiResult {
    external::api::response(
        external::run_sync(move || {
            match state.plugins.full_project_visibility(&input) {
                Err(error) if error.code == "not_found" => {
                    external::platform::source_views(&state)?
                        .into_iter()
                        .find(|view| view.source.id == input.source_id)
                        .ok_or(error)?
                        .project_visibility(&state, &input)?
                }
                outcome => outcome?,
            }
            Ok(serde_json::json!({"updated":true}))
        })
        .await,
    )
}
mod plugin_services;
mod query;
pub(crate) mod sources;
pub(crate) use plugin_services::{refresh_plugin_report, validate_plugin_report};

/// Snapshot consumers use the same external product directory as domain queries.
/// An optional source failure must not hide the built-in Codex observations.
pub(crate) fn plugin_agents(state: &AppState) -> (Vec<serde_json::Value>, Option<String>) {
    let (sources, problem) = sources::external_sources(state);
    let mut agents = vec![];
    for source in sources {
        if !source.source().status.enabled {
            continue;
        }
        let capabilities: Vec<_> = source
            .capabilities()
            .into_iter()
            .map(|entry| {
                format!(
                    "{}@{}",
                    entry.provider.capability.name, entry.provider.capability.major
                )
            })
            .collect();
        let read_status = match &source {
            sources::SourceView::Directory(view) => Some(view.read_status()),
            _ => None,
        };
        for product in source.products() {
            agents.push(serde_json::json!({
                "id":product.id,"name":product.display_name,
                "family":source.plugin_id(),"configId":product.id,
                "found":true,"location":null,
                "connected":source.source().status.authorization == d::Authorization::Authorized,
                "readonly":true,"sourceId":source.source().id,
                "connectionAdapter": source.has_agent_connection().then_some("agent.connection@1"),
                "pluginId":source.plugin_id(),"directoryRead":read_status,"sourceState":source.source().status,"capabilities":capabilities
            }));
        }
    }
    (agents, problem)
}

pub(crate) async fn fact_conversation(
    State(state): State<AppState>,
    Json(input): Json<d::UnifiedConversationRequest>,
) -> ApiResult {
    external::api::response(
        facts::conversation(state, input)
            .await
            .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
    )
}

pub(crate) async fn facts(
    State(state): State<AppState>,
    Json(input): Json<d::facts::query::FactQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        external::api::response(
            facts::facts(&state, input)
                .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
        )
    })
    .await
}

pub(crate) async fn authorize_source(
    State(state): State<AppState>,
    Json(input): Json<external::api::SourcePath>,
) -> ApiResult {
    let manager = state.plugins.clone();
    let intake = state.readonly.intake.clone();
    let package = local_agent_core::plugin::full::PackageQuery {
        plugin_id: input.plugin_id.clone(),
        digest: input.digest.clone(),
    };
    external::api::response(
        external::run_sync(move || {
            state.plugins.domain_grant_source(
                &d::SourceConsentQuery {
                    plugin_id: input.plugin_id,
                    digest: input.digest,
                },
                std::path::Path::new(&input.path),
            )?;
            Ok(serde_json::json!({"updated":true}))
        })
        .await
        .and_then(|value| {
            manager.watch_source(package, intake)?;
            Ok(value)
        }),
    )
}
pub(crate) async fn refresh_source(
    State(state): State<AppState>,
    Json(input): Json<d::SourceConsentQuery>,
) -> ApiResult {
    external::api::response(
        async {
            if !external::platform::refresh_if_directory(state.clone(), input.clone()).await? {
                state.plugins.domain_refresh_source(input).await?;
            }
            Ok(serde_json::json!({"updated":true}))
        }
        .await,
    )
}

pub(crate) async fn capabilities(State(state): State<AppState>) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        external::api::response(
            query::capabilities(&state)
                .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
        )
    })
    .await
}

pub(crate) async fn catalog(State(state): State<AppState>) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        json_value(state.sessions.domain_catalog().map_err(native_error)?)
    })
    .await
}
pub(crate) async fn directory(State(state): State<AppState>) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        external::api::response(
            query::directory(&state)
                .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
        )
    })
    .await
}
pub(crate) async fn sessions(
    State(state): State<AppState>,
    Json(input): Json<d::UnifiedSessionQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        external::api::response(
            query::sessions(&state, input)
                .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
        )
    })
    .await
}
pub(crate) async fn consent(
    State(state): State<AppState>,
    Json(input): Json<d::SourceConsent>,
) -> ApiResult {
    let manager = state.plugins.clone();
    let intake = state.readonly.intake.clone();
    let package = local_agent_core::plugin::full::PackageQuery {
        plugin_id: input.plugin_id.clone(),
        digest: input.digest.clone(),
    };
    external::api::response(
        external::run_sync(move || {
            state.plugins.domain_consent(&input)?;
            Ok(serde_json::json!({"updated":true}))
        })
        .await
        .and_then(|value| {
            manager.watch_source(package, intake)?;
            Ok(value)
        }),
    )
}
pub(crate) async fn conversation(
    State(state): State<AppState>,
    Json(input): Json<d::UnifiedConversationRequest>,
) -> ApiResult {
    external::api::response(
        query::conversation(state, input)
            .await
            .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
    )
}
pub(crate) async fn prepare_consent(
    State(state): State<AppState>,
    Json(query): Json<d::SourceConsentQuery>,
) -> ApiResult {
    external::api::response(
        external::run_sync(move || {
            serde_json::to_value(state.plugins.domain_prepare_consent(&query)?)
                .checked("invalid_record")
        })
        .await,
    )
}
