use crate::backend::{Backend, local_error};
use local_agent_core::{
    observation::telemetry::{TelemetryAgent, token_digest, valid_session_id},
    providers::files,
};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;
use zeroize::Zeroizing;

const STATUS: &str = "/api/native-telemetry";

#[tauri::command]
pub(crate) async fn get_native_telemetry(
    backend: tauri::State<'_, Backend>,
    agent_id: Option<TelemetryAgent>,
) -> Result<Value, String> {
    let agent = agent_id.unwrap_or_default();
    backend
        .request(
            Method::GET,
            &format!("{STATUS}/status?agentId={}", agent.id()),
            None,
        )
        .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreparedConfig {
    revision: i64,
    port: u16,
    ca_path: PathBuf,
}

#[tauri::command]
pub(crate) async fn enable_native_telemetry(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    expected_revision: i64,
    agent_id: Option<TelemetryAgent>,
) -> Result<Value, String> {
    let agent = agent_id.unwrap_or_default();
    let (title, file_name, filter, ext) = match agent {
        TelemetryAgent::Codex => (
            "保存 Codex 遥测配置片段",
            "worksha-codex-otel.toml",
            "TOML 文件",
            "toml",
        ),
        TelemetryAgent::Claude => (
            "保存 Claude Code 遥测启动脚本",
            "worksha-claude-otel.sh",
            "Shell 文件",
            "sh",
        ),
    };
    let context = backend.context()?;
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let selected = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title(title)
            .set_file_name(file_name)
            .add_filter(filter, &[ext])
            .blocking_save_file()
    })
    .await
    .map_err(|_| "本机文件选择中断")?;
    let Some(file) = selected else {
        return Ok(json!({"cancelled":true}));
    };
    let path = file.into_path().map_err(|_| "请选择本机文件位置")?;
    files::checked_path(&path).map_err(|error| local_error(&error.code, &error.message))?;
    if std::fs::symlink_metadata(&path).is_ok() {
        return Err(local_error("file_exists", "请选择新的配置片段文件位置"));
    }
    let prepared: PreparedConfig = serde_json::from_value(
        context
            .request(
                Method::POST,
                "/api/native-telemetry/prepare",
                Some(json!({"agentId":agent,"expectedRevision":expected_revision})),
            )
            .await?,
    )
    .map_err(|_| "遥测配置准备响应无效")?;
    if prepared.revision != expected_revision
        || prepared.port == 0
        || !prepared.ca_path.is_absolute()
    {
        return Err("遥测准备状态已变化，请刷新后重试".into());
    }
    let token = Zeroizing::new(format!(
        "worksha-otlp-{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    ));
    let digest = token_digest(&token);
    let body = Zeroizing::new(config_snippet(
        agent,
        prepared.port,
        &prepared.ca_path,
        &token,
    )?);
    context.ensure_current()?;
    tokio::task::spawn_blocking(move || {
        files::atomic_write_new_private(&path, body.as_bytes())
            .map_err(|error| local_error(&error.code, &error.message))
    })
    .await
    .map_err(|_| "配置片段保存状态待核查")??;
    context
        .request(
            Method::PUT,
            STATUS,
            Some(json!({
                "agentId":agent,
                "expectedRevision":prepared.revision,
                "port":prepared.port,
                "digest":digest
            })),
        )
        .await
}

fn config_snippet(
    agent: TelemetryAgent,
    port: u16,
    ca_path: &Path,
    token: &str,
) -> Result<String, String> {
    let ca_path = ca_path.to_str().ok_or("证书路径格式不支持")?;
    if matches!(agent, TelemetryAgent::Claude) {
        let ca = ca_path.replace('\'', "'\\''");
        return Ok(format!(
            r#"# Source this file in a terminal, then run worksha_claude with your usual arguments.
# Keep this file private. Organization-managed settings still apply.
worksha_claude() (
  export CLAUDE_CODE_ENABLE_TELEMETRY=1
  export OTEL_LOGS_EXPORTER=otlp OTEL_METRICS_EXPORTER=none OTEL_TRACES_EXPORTER=none
  export OTEL_EXPORTER_OTLP_LOGS_PROTOCOL=http/protobuf
  export OTEL_EXPORTER_OTLP_LOGS_ENDPOINT='https://127.0.0.1:{port}/v1/logs'
  export OTEL_EXPORTER_OTLP_LOGS_HEADERS='x-worksha-telemetry-token={token}'
  export NODE_EXTRA_CA_CERTS='{ca}'
  export OTEL_LOG_USER_PROMPTS=0 OTEL_LOG_ASSISTANT_RESPONSES=0 OTEL_LOG_TOOL_CONTENT=0
  export OTEL_LOG_TOOL_DETAILS=0 OTEL_LOG_RAW_API_BODIES=0 OTEL_LOG_RAW_API_RESPONSES=0
  command claude "$@"
)
"#
        ));
    }
    let ca = serde_json::to_string(ca_path).map_err(|_| "证书路径不可用")?;
    Ok(format!(
        "# Merge these keys with your user Codex config.toml. Keep this file private.\n\
         # Keep any exporter set by your organization.\n\
         [otel]\n\
         log_user_prompt = false\n\
         log_agent_responses = false\n\
         log_guardian_assessments = false\n\
         tool_result.max_bytes = 0\n\
         exporter = {{ otlp-http = {{ endpoint = \"https://127.0.0.1:{port}/v1/logs\", protocol = \"binary\", headers = {{ x-worksha-telemetry-token = \"{token}\" }}, tls = {{ ca-certificate = {ca} }} }} }}\n"
    ))
}

#[tauri::command]
pub(crate) async fn revoke_native_telemetry(
    backend: tauri::State<'_, Backend>,
    expected_revision: i64,
    agent_id: Option<TelemetryAgent>,
) -> Result<Value, String> {
    backend
        .request(
            Method::POST,
            "/api/native-telemetry/revoke",
            Some(json!({"agentId":agent_id.unwrap_or_default(),"expectedRevision":expected_revision})),
        )
        .await
}

#[tauri::command]
pub(crate) async fn set_codex_managed_telemetry(
    backend: tauri::State<'_, Backend>,
    enabled: bool,
    expected_revision: i64,
    expected_config_revision: Option<String>,
) -> Result<Value, String> {
    backend
        .request(
            Method::POST,
            "/api/native-telemetry/codex/managed",
            Some(json!({
                "enabled": enabled,
                "expectedRevision": expected_revision,
                "expectedConfigRevision": expected_config_revision,
            })),
        )
        .await
}

#[tauri::command]
pub(crate) async fn query_native_telemetry(
    backend: tauri::State<'_, Backend>,
    session_id: String,
) -> Result<Value, String> {
    if !session_id
        .split_once(':')
        .is_some_and(|(agent, id)| valid_session_id(agent, id))
    {
        return Err("遥测会话标识无效".into());
    }
    backend
        .request(
            Method::GET,
            &format!("{STATUS}/sessions/{session_id}"),
            None,
        )
        .await
}

#[tauri::command]
pub(crate) async fn get_opencode_event_status(
    backend: tauri::State<'_, Backend>,
) -> Result<Value, String> {
    backend
        .request(Method::GET, &format!("{STATUS}/opencode/status"), None)
        .await
}

#[tauri::command]
pub(crate) async fn set_opencode_events(
    backend: tauri::State<'_, Backend>,
    enabled: bool,
    revision: i64,
) -> Result<Value, String> {
    backend
        .request(
            Method::PUT,
            &format!("{STATUS}/opencode"),
            Some(json!({"enabled":enabled,"revision":revision})),
        )
        .await
}
