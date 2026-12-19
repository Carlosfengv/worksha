use super::super::{Checked, api::response, run_sync};
use crate::{ApiResult, AppState};
use axum::{
    Json, Router,
    extract::State,
    routing::{get, post},
};
use local_agent_core::plugin::full as f;

pub(in crate::plugin_host::external) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/plugin-sources", get(list))
        .route("/api/plugin-sources/inspect", post(inspect))
        .route("/api/plugin-sources/install", post(install))
        .route("/api/plugin-sources/state", post(change))
        .route("/api/plugin-sources/source", post(source))
        .route("/api/plugin-sources/connect-grok", post(connect_grok))
        .route("/api/plugin-sources/connect-native", post(connect_native))
        .route("/api/plugin-sources/refresh", post(refresh))
}
async fn list(State(state): State<AppState>) -> ApiResult {
    response(
        run_sync(move || {
            Ok(serde_json::json!({"apiVersion":f::API_VERSION,"items":state.plugins.full_list()?}))
        })
        .await,
    )
}
async fn inspect(
    State(state): State<AppState>,
    Json(input): Json<super::super::api::InspectPath>,
) -> ApiResult {
    response(
        run_sync(move || {
            serde_json::to_value(
                state
                    .plugins
                    .full_inspect(std::path::Path::new(&input.path))?,
            )
            .checked("invalid_record")
        })
        .await,
    )
}
async fn install(State(state): State<AppState>, Json(input): Json<f::Install>) -> ApiResult {
    response(
        run_sync(move || {
            serde_json::to_value(state.plugins.full_install(&input)?).checked("invalid_record")
        })
        .await,
    )
}
async fn change(State(state): State<AppState>, Json(input): Json<f::StateChange>) -> ApiResult {
    response(
        state
            .plugins
            .full_change(input)
            .await
            .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
    )
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SourcePath {
    package: f::PackageQuery,
    path: String,
}
async fn source(State(state): State<AppState>, Json(input): Json<SourcePath>) -> ApiResult {
    let manager = state.plugins.clone();
    let intake = state.readonly.intake.clone();
    let package = input.package.clone();
    response(
        run_sync(move || {
            serde_json::to_value(
                state
                    .plugins
                    .full_grant_source(&input.package, std::path::Path::new(&input.path))?,
            )
            .checked("invalid_record")
        })
        .await
        .and_then(|value| {
            manager.watch_source(package, intake)?;
            Ok(value)
        }),
    )
}
async fn connect_grok(
    State(state): State<AppState>,
    Json(input): Json<f::PackageQuery>,
) -> ApiResult {
    if !crate::grok::supported(&input.plugin_id, &input.digest) {
        return response(Err(super::super::fail("unsupported")));
    }
    connect_directory(state, input, None).await
}

async fn connect_native(
    State(state): State<AppState>,
    Json(input): Json<f::PackageQuery>,
) -> ApiResult {
    let Some(kind) = super::native::kind(&input) else {
        return response(Err(super::super::fail("unsupported")));
    };
    connect_directory(state, input, Some(kind)).await
}

async fn connect_directory(
    state: AppState,
    input: f::PackageQuery,
    native: Option<crate::agent_adapters::History>,
) -> ApiResult {
    response(
        async {
            let home = state.sessions.home().to_owned();
            let root = run_sync(move || match native {
                Some(kind) => super::native::root(&home, kind),
                None => crate::grok::root(&home),
            })
            .await?;
            let manager = state.plugins.clone();
            let status_manager = manager.clone();
            let package = input.clone();
            let status = run_sync(move || status_manager.full_status(&package)).await?;
            if !status.runtime_active {
                manager
                    .full_change(f::StateChange {
                        package: input.clone(),
                        action: f::StateAction::Enable,
                    })
                    .await?;
            }
            let query = input.clone();
            run_sync(move || {
                let existing = {
                    let host = manager.full.lock().checked("unavailable")?;
                    host.grants.get(&query.plugin_id).is_some_and(|g| {
                        g.native == native
                            && g.grok == native.is_none()
                            && g.unified
                            && g.persist_watch
                            && (native.is_some() || g.connection.is_some())
                            && g.path == root
                            && g.lease.digest == query.digest
                            && host.active.get(&query.plugin_id) == Some(&g.lease)
                            && super::runtime::stamp(g).is_ok()
                    })
                };
                if !existing {
                    manager.grant_history(&query, &root, native.is_none(), native)?;
                }
                Ok(())
            })
            .await?;
            state
                .plugins
                .watch_source(input.clone(), state.readonly.intake.clone())?;
            state.plugins.full_refresh(input).await?;
            Ok(serde_json::json!({"updated":true}))
        }
        .await,
    )
}
async fn refresh(State(state): State<AppState>, Json(input): Json<f::PackageQuery>) -> ApiResult {
    response(
        state
            .plugins
            .full_refresh(input)
            .await
            .and_then(|v| serde_json::to_value(v).checked("invalid_record")),
    )
}
