//! Each operation is dispatched by the installed product registry. The request
//! carries neither an executable nor a filesystem path.
use super::{ADAPTERS, Adapter, Bridge, antigravity};
use crate::{ApiResult, AppState, error};
use axum::{
    Json,
    extract::{Path, State},
};
use serde::Deserialize;

pub(super) fn resolve(agent: &str) -> Result<(&'static Adapter, Bridge), &'static str> {
    ADAPTERS
        .iter()
        .find(|a| a.id == agent)
        .and_then(|a| a.bridge.map(|b| (a, b)))
        .ok_or("此 Agent 未注册桥接能力")
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Operation {
    Inspect,
    Install { digest: String },
    InitializeSnapshot { digest: String },
}

pub(crate) async fn manage(
    State(state): State<AppState>,
    Path(agent): Path<String>,
    Json(input): Json<Operation>,
) -> ApiResult {
    match resolve(&agent).map_err(|e| error(e.into()))?.1 {
        Bridge::Antigravity => antigravity::manage(state, input).await,
    }
}
