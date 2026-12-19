//! Typed domain queries are additive; the original 96 commands keep their scope.
use crate::backend::{Backend, ConnectionContext};
use local_agent_core::domain::SourceConsentQuery;
use local_agent_core::domain::{SourceConsent, UnifiedConversationRequest, UnifiedSessionQuery};
use local_agent_core::plugin::full;
use tauri::{Manager, path::BaseDirectory};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
pub(crate) async fn perform_agent_model_connection(
    backend: tauri::State<'_, Backend>,
    input: serde_json::Value,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/agents/model-connection",
            Some(input),
        )
        .await
}

#[tauri::command]
pub(crate) async fn query_unified_requests(
    backend: tauri::State<'_, Backend>,
    query: local_agent_core::domain::requests::query::UnifiedRequestQuery,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/requests",
            Some(serde_json::to_value(query).map_err(|_| "请求查询参数无效")?),
        )
        .await
}

#[tauri::command]
pub(crate) async fn query_unified_activity(
    backend: tauri::State<'_, Backend>,
    query: local_agent_core::domain::activity::query::UnifiedActivityQuery,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/activity",
            Some(serde_json::to_value(query).map_err(|_| "活动查询参数无效")?),
        )
        .await
}

#[tauri::command]
pub(crate) async fn get_fact_conversation(
    backend: tauri::State<'_, Backend>,
    query: UnifiedConversationRequest,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/fact-conversation",
            Some(serde_json::to_value(query).map_err(|_| "事实正文参数无效")?),
        )
        .await
}

#[tauri::command]
pub(crate) async fn set_domain_project_visibility(
    backend: tauri::State<'_, Backend>,
    input: local_agent_core::domain::facts::query::ProjectVisibility,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/project-visibility",
            Some(serde_json::to_value(input).map_err(|_| "项目显示参数无效")?),
        )
        .await
}

#[tauri::command]
pub(crate) async fn query_unified_facts(
    backend: tauri::State<'_, Backend>,
    query: local_agent_core::domain::facts::query::FactQuery,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/facts",
            Some(serde_json::to_value(query).map_err(|_| "事实查询参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn list_full_plugins(
    backend: tauri::State<'_, Backend>,
) -> Result<serde_json::Value, String> {
    backend
        .request(reqwest::Method::GET, "/api/plugin-sources", None)
        .await
}
#[tauri::command]
pub(crate) async fn inspect_full_plugin_package(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
) -> Result<serde_json::Value, String> {
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let selected = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title("选择完整只读来源插件包")
            .add_filter("Worksha 插件", &["laplug"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "未完成包选择")?;
    let Some(selected) = selected else {
        return Ok(serde_json::Value::Null);
    };
    let path = selected.into_path().map_err(|_| "请选择本机文件")?;
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugin-sources/inspect",
            Some(serde_json::json!({"path":path})),
        )
        .await
}
#[tauri::command]
pub(crate) async fn install_full_plugin_package(
    backend: tauri::State<'_, Backend>,
    input: local_agent_core::plugin::full::Install,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugin-sources/install",
            Some(serde_json::to_value(input).map_err(|_| "插件安装参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn change_full_plugin_state(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    input: full::StateChange,
) -> Result<serde_json::Value, String> {
    let origin = backend.context()?;
    if matches!(input.action, full::StateAction::Enable) {
        prepare_bundled_source(&app, &origin, &input.package).await?;
    }
    origin
        .request(
            reqwest::Method::POST,
            "/api/plugin-sources/state",
            Some(serde_json::to_value(input).map_err(|_| "插件状态参数无效")?),
        )
        .await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundledSource {
    resource: String,
    digest: String,
    signing_key: String,
}

pub(super) async fn prepare_bundled_source(
    app: &tauri::AppHandle,
    origin: &ConnectionContext,
    package: &full::PackageQuery,
) -> Result<(), String> {
    let bundles: std::collections::HashMap<String, BundledSource> =
        serde_json::from_str(include_str!("../../../sdk/plugins/bundled-sources.json"))
            .map_err(|_| "无法读取应用随附来源声明")?;
    let Some(bundle) = bundles
        .get(&package.plugin_id)
        .filter(|bundle| bundle.digest == package.digest)
    else {
        return Ok(());
    };
    let catalog: full::Catalog = serde_json::from_value(
        origin
            .request(reqwest::Method::GET, "/api/plugin-sources", None)
            .await?,
    )
    .map_err(|_| "无法核对已安装的来源版本")?;
    if let Some(current) = catalog.items.iter().find(|current| {
        current.manifest.id == package.plugin_id && current.digest == package.digest
    }) {
        if current.signing_key != bundle.signing_key {
            return Err("来源插件签名与应用声明不符".into());
        }
        return Ok(());
    }
    if catalog
        .items
        .iter()
        .any(|current| current.manifest.id == package.plugin_id)
    {
        return Err("已存在此来源的其他版本，请重新读取插件目录。".into());
    }
    let path = app
        .path()
        .resolve(&bundle.resource, BaseDirectory::Resource)
        .map_err(|_| "无法定位应用随附来源包")?;
    let review: full::Review = serde_json::from_value(
        origin
            .request(
                reqwest::Method::POST,
                "/api/plugin-sources/inspect",
                Some(serde_json::json!({"path":path})),
            )
            .await?,
    )
    .map_err(|_| "无法核对应用随附来源包")?;
    if review.manifest.id != package.plugin_id
        || review.digest != bundle.digest
        || review.signing_key != bundle.signing_key
    {
        return Err("来源插件签名或摘要与应用声明不符".into());
    }
    // The app authorizes its own exact signed bundle. The source grant is a separate operation.
    origin
        .request(
            reqwest::Method::POST,
            "/api/plugin-sources/install",
            Some(serde_json::json!({
                "packageRef":review.package_ref,
                "digest":review.digest,
                "approvePublisher":true,
                "expectedSigningKey":review.signing_key,
            })),
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn refresh_domain_source(
    backend: tauri::State<'_, Backend>,
    query: SourceConsentQuery,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/source-refresh",
            Some(serde_json::to_value(query).map_err(|_| "来源参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn connect_native_agent_history(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    query: full::PackageQuery,
) -> Result<serde_json::Value, String> {
    let origin = backend.context()?;
    prepare_bundled_source(&app, &origin, &query).await?;
    origin
        .request(
            reqwest::Method::POST,
            "/api/plugin-sources/connect-native",
            Some(serde_json::to_value(query).map_err(|_| "来源参数无效")?),
        )
        .await
}

#[tauri::command]
pub(crate) async fn connect_grok_cli(
    backend: tauri::State<'_, Backend>,
    query: SourceConsentQuery,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugin-sources/connect-grok",
            Some(serde_json::json!({"pluginId":query.plugin_id,"digest":query.digest})),
        )
        .await
}

#[tauri::command]
pub(crate) async fn authorize_domain_source(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    query: SourceConsentQuery,
) -> Result<serde_json::Value, String> {
    let catalog = backend
        .request(reqwest::Method::GET, "/api/domain/directory", None)
        .await?;
    let active = catalog["catalog"]["providers"]
        .as_array()
        .is_some_and(|providers| {
            providers.iter().any(|p| {
                p["pluginId"] == query.plugin_id
                    && p["implementationIdentity"] == query.digest
                    && p["executionKind"] != "builtin"
                    && catalog["catalog"]["sources"]
                        .as_array()
                        .is_some_and(|sources| {
                            sources.iter().any(|s| {
                                s["providerKey"] == p["providerKey"]
                                    && s["status"]["enabled"] == true
                                    && s["status"]["runtimeActive"] == true
                            })
                        })
            })
        });
    if !active {
        return Err("请先启用对应的只读来源插件".into());
    }
    let source_packages = backend
        .request(reqwest::Method::GET, "/api/plugin-sources", None)
        .await
        .ok();
    let seconds = source_packages
        .as_ref()
        .and_then(|packages| packages["items"].as_array())
        .and_then(|items| {
            items.iter().find(|item| {
                item["manifest"]["id"] == query.plugin_id && item["digest"] == query.digest
            })
        })
        .and_then(|item| item["manifest"]["source"]["refreshSeconds"].as_u64());
    let title = seconds.map_or_else(
        || "授权此来源读取所选 JSONL（包含全部正文）".to_owned(),
        |seconds| format!("授权此来源每 {seconds} 秒读取所选 JSONL（包含正文；停用后停止）"),
    );
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let selected = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title(title)
            .add_filter("JSONL 会话文件", &["jsonl"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "未完成来源选择")?;
    let Some(selected) = selected else {
        return Ok(serde_json::Value::Null);
    };
    let path = selected.into_path().map_err(|_| "请选择本机文件")?;
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/source-authorize",
            Some(serde_json::json!({"pluginId":query.plugin_id,"digest":query.digest,"path":path})),
        )
        .await
}

#[tauri::command]
pub(crate) async fn query_domain_capabilities(
    backend: tauri::State<'_, Backend>,
) -> Result<serde_json::Value, String> {
    backend
        .request(reqwest::Method::GET, "/api/domain/capabilities", None)
        .await
}

#[tauri::command]
pub(crate) async fn query_domain_catalog(
    backend: tauri::State<'_, Backend>,
) -> Result<serde_json::Value, String> {
    backend
        .request(reqwest::Method::GET, "/api/domain/directory", None)
        .await
}
#[tauri::command]
pub(crate) async fn query_unified_sessions(
    backend: tauri::State<'_, Backend>,
    query: UnifiedSessionQuery,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/sessions",
            Some(serde_json::to_value(query).map_err(|_| "统一会话参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn get_unified_conversation(
    backend: tauri::State<'_, Backend>,
    query: UnifiedConversationRequest,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/conversation",
            Some(serde_json::to_value(query).map_err(|_| "统一正文参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn prepare_domain_source_consent(
    backend: tauri::State<'_, Backend>,
    query: SourceConsentQuery,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/consent-review",
            Some(serde_json::to_value(query).map_err(|_| "展示范围参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn set_domain_source_consent(
    backend: tauri::State<'_, Backend>,
    input: SourceConsent,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/domain/consent",
            Some(serde_json::to_value(input).map_err(|_| "统一来源授权参数无效")?),
        )
        .await
}
