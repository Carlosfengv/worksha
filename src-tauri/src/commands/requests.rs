use crate::backend::{Backend, query_path};
use local_agent_core::requests::Query;
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;
mod save;

fn dashboard_path(query: Query) -> Result<String, String> {
    // IPC checks the shape of a namespaced product ID. The service checks
    // membership against the live, authorized source catalog on every query.
    let candidates = query
        .agent
        .iter()
        .filter(|id| {
            id.split_once(':').is_some_and(|(plugin, product)| {
                (5..=100).contains(&plugin.len())
                    && plugin.contains('.')
                    && plugin.split('.').all(|part| {
                        !part.is_empty()
                            && part
                                .bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    })
                    && (1..=64).contains(&product.len())
                    && product
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
            })
        })
        .cloned()
        .collect();
    query.validate_with_external(local_agent_core::agents::builtin_directory(), &candidates)?;
    query_path("/api/request-dashboard", query)
}

#[tauri::command]
pub(crate) async fn query_request_dashboard(
    backend: tauri::State<'_, Backend>,
    query: Query,
) -> Result<serde_json::Value, String> {
    backend
        .request(reqwest::Method::GET, &dashboard_path(query)?, None)
        .await
}

#[test]
fn antigravity_dashboard_accepts_product_filters_without_relaxing_other_fields() {
    for client in ["app", "cli"] {
        let mut query = Query {
            agent: Some(format!("net.worksha.antigravity.source:{client}")),
            source: Some("unified".into()),
            ..Default::default()
        };
        assert!(
            dashboard_path(query.clone())
                .unwrap()
                .contains(&format!("agent=net.worksha.antigravity.source%3A{client}"))
        );
        query.sort = Some("invalid".into());
        assert!(dashboard_path(query).is_err());
    }
    for agent in ["unknown-agent", "x.y.z:", "x.y.z:a:b", "x.y.z:a&sort=time"] {
        assert!(
            dashboard_path(Query {
                agent: Some(agent.into()),
                ..Default::default()
            })
            .is_err()
        );
    }
}
#[tauri::command]
pub(crate) async fn get_request_detail(
    backend: tauri::State<'_, Backend>,
    id: String,
) -> Result<serde_json::Value, String> {
    if id.is_empty() || id.len() > 1024 {
        return Err("请求 ID 无效".into());
    }
    backend
        .request(
            reqwest::Method::GET,
            &query_path("/api/request-detail", serde_json::json!({"id":id}))?,
            None,
        )
        .await
}

fn validate_diagnostic_scope(id: &str, attempt_id: Option<&str>) -> Result<(), String> {
    if std::iter::once(id)
        .chain(attempt_id)
        .any(|id| id.is_empty() || id.len() > 1024)
    {
        return Err("请求或尝试 ID 无效".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn get_request_diagnostics(
    backend: tauri::State<'_, Backend>,
    id: String,
    attempt_id: Option<String>,
    include_body: bool,
) -> Result<serde_json::Value, String> {
    validate_diagnostic_scope(&id, attempt_id.as_deref())?;
    backend
        .request(
            reqwest::Method::GET,
            &query_path(
                "/api/request-diagnostics",
                serde_json::json!({
                    "id": id, "attemptId": attempt_id, "includeBody": include_body
                }),
            )?,
            None,
        )
        .await
}

#[tauri::command]
pub(crate) async fn set_request_capture(
    backend: tauri::State<'_, Backend>,
    id: String,
    attempt_id: Option<String>,
    enabled: bool,
) -> Result<serde_json::Value, String> {
    validate_diagnostic_scope(&id, attempt_id.as_deref())?;
    backend
        .request(
            reqwest::Method::PUT,
            "/api/request-diagnostics/capture",
            Some(serde_json::json!({"id": id, "attemptId": attempt_id, "enabled": enabled})),
        )
        .await
}
#[tauri::command]
pub(crate) async fn export_request_csv(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    snapshot: String,
) -> Result<serde_json::Value, String> {
    if snapshot.len() > 100 {
        return Err("快照 ID 无效".into());
    }
    let context = backend.context()?;
    let Some(target) = select_export_target(app, "导出当前筛选的请求", "requests.csv").await?
    else {
        return Ok(serde_json::json!({"status":"cancelled","count":0}));
    };
    save::export_to(&context, snapshot, target).await
}
#[tauri::command]
pub(crate) async fn export_unified_request_csv(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    snapshot_token: String,
) -> Result<serde_json::Value, String> {
    if snapshot_token.is_empty() || snapshot_token.len() > 80 {
        return Err("统一快照 ID 无效".into());
    }
    let context = backend.context()?;
    let Some(target) =
        select_export_target(app, "导出当前冻结范围的全部请求", "unified-requests.csv").await?
    else {
        return Ok(serde_json::json!(
            local_agent_core::domain::requests::export::SaveReply::Cancelled {}
        ));
    };
    save::export_unified_to(&context, snapshot_token, target).await
}
async fn select_export_target(
    app: tauri::AppHandle,
    title: &'static str,
    name: &'static str,
) -> Result<Option<std::path::PathBuf>, String> {
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let target = tokio::task::spawn_blocking(move || {
        let selected = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title(title)
            .add_filter("CSV 文件", &["csv"])
            .set_file_name(name)
            .blocking_save_file();
        selected
            .map(|selected| {
                selected
                    .into_path()
                    .map_err(|_| "请选择本机文件位置".to_string())
            })
            .transpose()
    })
    .await
    .map_err(|_| "保存位置选择未完成")??;
    Ok(target)
}
