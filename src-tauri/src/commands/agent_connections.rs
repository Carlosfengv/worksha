use crate::backend::Backend;
use serde_json::Value;

#[tauri::command]
pub(crate) async fn plan_agent_connection(
    backend: tauri::State<'_, Backend>,
    input: Value,
) -> Result<Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/model-services/connection-plan",
            Some(input),
        )
        .await
}

#[tauri::command]
pub(crate) async fn get_agent_connection(
    backend: tauri::State<'_, Backend>,
) -> Result<Value, String> {
    backend
        .request(reqwest::Method::GET, "/api/agents/connections", None)
        .await
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Apply {
    Configure { input: Value },
    Route { input: Value },
    PreviewArchive { input: Value },
}

#[tauri::command]
pub(crate) async fn apply_agent_connection(
    backend: tauri::State<'_, Backend>,
    input: Apply,
) -> Result<Value, String> {
    match input {
        Apply::PreviewArchive { input } => {
            backend
                .request(
                    reqwest::Method::POST,
                    "/api/agents/connections",
                    Some(input),
                )
                .await
        }
        Apply::Configure { input } if input["approval"].is_object() => {
            super::local_tokens::prepare_service(&backend, input).await
        }
        Apply::Route { input } if input["approval"].is_object() => {
            super::model_services::rebind_model_service(backend, input).await
        }
        _ => Err("请重新核对接入计划".into()),
    }
}

#[tauri::command]
pub(crate) async fn control_agent_connection(
    backend: tauri::State<'_, Backend>,
    transaction_id: String,
    action: String,
) -> Result<Value, String> {
    super::providers::provider_switch_action(backend, transaction_id, action).await
}
