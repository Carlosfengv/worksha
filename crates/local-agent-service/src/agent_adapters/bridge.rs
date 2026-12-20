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
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub(super) enum Kind {
    Access,
    Status,
    History,
    Quota,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Read {
    kind: Kind,
}

pub(crate) async fn read(
    State(state): State<AppState>,
    Path(agent): Path<String>,
    Json(Read { kind }): Json<Read>,
) -> ApiResult {
    match resolve(&agent).map_err(|e| error(e.into()))?.1 {
        Bridge::Antigravity => antigravity::read(state, kind).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dispatch_requires_registration_and_rejects_user_paths() {
        assert_eq!(resolve("antigravity").unwrap().0.cli, Some("agy"));
        for other in ["dsh", "codex", "unknown"] {
            assert!(resolve(other).is_err())
        }
        for input in [
            serde_json::json!({"action":"install","digest":"x","path":"/tmp/other"}),
            serde_json::json!({"action":"install"}),
            serde_json::json!({"action":"upgrade-unchecked"}),
        ] {
            assert!(serde_json::from_value::<Operation>(input).is_err())
        }
        assert!(
            serde_json::from_value::<Read>(serde_json::json!({"kind":"quota","args":["other"]}))
                .is_err()
        );
    }
}
