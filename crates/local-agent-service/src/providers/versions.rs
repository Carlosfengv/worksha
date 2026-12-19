use super::inventory::{self, maintenance, releases};
use crate::agent_adapters::ADAPTERS;
use crate::{ApiResult, AppState, blocking, json_value};
use axum::{Json, extract::State};
use serde::Deserialize;
use serde_json::json;

fn conflict(message: &str) -> (axum::http::StatusCode, Json<serde_json::Value>) {
    (
        axum::http::StatusCode::CONFLICT,
        Json(json!({"code":"installation_changed","message":message})),
    )
}

pub(crate) async fn list(State(state): State<AppState>) -> ApiResult {
    blocking::query(state.query_capacity.clone(), move || {
        let groups = inventory::list(&state.plugins.agent_versions_dir()).map_err(conflict)?;
        json_value(json!({"groups":groups,"checkedAt":chrono::Utc::now().to_rfc3339()}))
    })
    .await
}

#[derive(Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "action",
    deny_unknown_fields
)]
pub(crate) enum Maintenance {
    Check {
        agent_id: String,
    },
    ManagedPath {
        agent_id: String,
        id: Option<String>,
    },
    Preview {
        agent_id: String,
        expected_id: Option<String>,
        version: Option<String>,
        rollback: bool,
    },
    Apply {
        agent_id: String,
        id: String,
    },
    Status {
        agent_id: String,
        id: String,
    },
    Cancel {
        agent_id: String,
        id: String,
    },
}

pub(crate) async fn manage(
    State(state): State<AppState>,
    Json(request): Json<Maintenance>,
) -> ApiResult {
    use Maintenance::*;
    let agent = match &request {
        Check { agent_id }
        | ManagedPath { agent_id, .. }
        | Preview { agent_id, .. }
        | Apply { agent_id, .. }
        | Status { agent_id, .. }
        | Cancel { agent_id, .. } => agent_id,
    };
    let a = ADAPTERS
        .iter()
        .find(|a| a.id == agent)
        .ok_or_else(|| conflict("未知 Agent"))?;
    let root = state.plugins.agent_versions_dir();
    let cancel = matches!(request, Cancel { .. });
    match request {
        ManagedPath { id, .. } => {
            blocking::management(move || {
                let path = inventory::managed_path(&root, a.id, id.as_deref()).map_err(conflict)?;
                json_value(json!({"path":path}))
            })
            .await
        }
        Check { .. } => {
            releases::check(&root, a).await.map_err(conflict)?;
            json_value(json!({"updated":true}))
        }
        Preview {
            expected_id,
            version,
            rollback,
            ..
        } => json_value(json!(
            maintenance::preview(root, a, expected_id, version, rollback)
                .await
                .map_err(conflict)?
        )),
        Apply { id, .. } => json_value(json!(maintenance::apply(root, a, id).map_err(conflict)?)),
        Status { id, .. } | Cancel { id, .. } => json_value(json!(
            maintenance::status(&root, a.id, &id, cancel).map_err(conflict)?
        )),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Selection {
    agent_id: String,
    expected_id: Option<String>,
    installation_id: Option<String>,
}

pub(crate) async fn choose(State(state): State<AppState>, Json(q): Json<Selection>) -> ApiResult {
    let root = state.plugins.agent_versions_dir();
    blocking::management(move || {
        inventory::choose(
            &root,
            &q.agent_id,
            q.expected_id.as_deref(),
            q.installation_id.as_deref(),
        )
        .map_err(conflict)?;
        json_value(json!({"updated":true}))
    })
    .await
}
