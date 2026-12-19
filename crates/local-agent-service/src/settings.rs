use crate::{ApiResult, AppState, connections, error, json_value, native_error};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use local_agent_core::settings::{SettingsError, SettingsUpdate};
mod retention;
pub(crate) use retention::inventory as retention_inventory;
pub(crate) use retention::preview as retention_preview;

fn settings_error(error: SettingsError) -> (StatusCode, Json<serde_json::Value>) {
    let status = match error.code {
        "conflict" | "operation_conflict" | "operation_store_changed" | "operation_not_scoped" => {
            StatusCode::CONFLICT
        }
        "operation_not_found" => StatusCode::NOT_FOUND,
        "unavailable" | "invalid_record" | "busy" => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::BAD_REQUEST,
    };
    (status, Json(serde_json::json!(error)))
}

fn worker_error(error: crate::blocking::Error) -> (StatusCode, Json<serde_json::Value>) {
    let (code, message) = match error {
        crate::blocking::Error::Busy => ("busy", "设置读取或保存任务繁忙，请稍后重试"),
        crate::blocking::Error::Unavailable => {
            ("unavailable", "设置服务暂不可用，请保留原操作编号核查")
        }
    };
    settings_error(SettingsError { code, message })
}

fn database_bytes(path: &std::path::Path) -> Option<u64> {
    let main = std::fs::symlink_metadata(path).ok()?;
    if !main.is_file() {
        return None;
    }
    ["-wal", "-shm"]
        .into_iter()
        .try_fold(main.len(), |total, suffix| {
            let mut sidecar = path.as_os_str().to_os_string();
            sidecar.push(suffix);
            match std::fs::symlink_metadata(sidecar) {
                Ok(metadata) if metadata.is_file() => total.checked_add(metadata.len()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(total),
                _ => None,
            }
        })
}

pub(crate) async fn snapshot(State(state): State<AppState>) -> ApiResult {
    let snapshot_state = state.clone();
    let Json(mut value) = crate::blocking::run(move || {
        let store = state
            .store
            .lock()
            .map_err(|_| error("数据服务暂不可用".into()))?;
        let mut value = serde_json::to_value(store.snapshot().map_err(error)?)
            .map_err(|_| error("读取失败".into()))?;
        drop(store);
        if let Some(database) = value["databasePath"].as_str().map(std::path::PathBuf::from)
            && let Some(directory) = database.parent()
        {
            let observations = directory.join("observation").join("observations.sqlite3");
            value["sqliteStorage"] = serde_json::json!({
                "configuration": database_bytes(&database),
                "observation": database_bytes(&observations),
            });
        }
        let (plugin_agents, directory_problem) = crate::domain::plugin_agents(&state);
        if let Some(agents) = value["agents"].as_array_mut() {
            agents.extend(plugin_agents);
            if crate::plugin_host::features::active(&state, "builtin.agents") {
                crate::agent_connections::publish_bundled_dsh(agents);
            }
        }
        value["agentDirectoryError"] = serde_json::json!(directory_problem);
        // Source consent and runtime flags must describe the same composition,
        // including while a configuration worker retires the old generation.
        let composition = state.readonly.configuration().map_err(|_|error("内置组合暂不可用".into()))?;
        let bindings = state.observation.statuses();
        let gateway_ready = bindings.iter().any(|binding| binding.enabled);
        value["sessionSources"] =
            serde_json::to_value(state.sessions.sources().map_err(native_error)?)
                .map_err(|_| error("读取失败".into()))?;
        value["observationBindings"] =
            serde_json::to_value(bindings).map_err(|_| error("读取失败".into()))?;
        let recovery = composition.effective_profile == local_agent_core::plugin::builtin::Profile::Recovery || composition.problem.is_some();
        let connections_paused = recovery || !crate::plugin_host::features::active(&state,"builtin.agents") || !crate::plugin_host::features::active(&state,"builtin.providers");
        value["builtinComposition"] = serde_json::json!({"profile":composition.effective_profile,"problem":composition.problem,"nativeActivityActive":state.readonly.collectors.activity_active()});
        value["agentConnections"] = if connections_paused {
            serde_json::json!({"checkedAt":chrono::Utc::now().to_rfc3339(),"error":"相关插件已停用或卸载，未读取业务连接","items":[]})
        } else { serde_json::to_value(connections::snapshot(&state)).map_err(|_| error("读取连接状态失败".into()))? };
        value["gatewayStatus"] = serde_json::json!(if connections_paused {"paused"} else if gateway_ready {
            "ready"
        } else {
            "not_configured"
        });
        Ok(Json(value))
    })
    .await
    .map_err(worker_error)??;
    if value["agentConnections"]["error"].is_null()
        && let Some(items) = value["agentConnections"]["items"].as_array_mut()
    {
        let connection = crate::agent_connections::dsh_snapshot(&snapshot_state).await;
        items.push(serde_json::to_value(connection).map_err(|_| error("读取连接状态失败".into()))?);
        if let Some(grok) = crate::agent_connections::grok_snapshot(&snapshot_state).await {
            items.push(serde_json::to_value(grok).map_err(|_| error("读取连接状态失败".into()))?);
        }
    }
    Ok(Json(value))
}

pub(crate) async fn save_settings(
    State(state): State<AppState>,
    Json(settings): Json<SettingsUpdate>,
) -> ApiResult {
    crate::blocking::run(move || {
        let saved = state
            .store
            .lock()
            .map_err(|_| error("数据服务暂不可用".into()))?
            .save_settings(&settings)
            .map_err(settings_error)?;
        json_value(saved)
    })
    .await
    .map_err(worker_error)?
}

pub(crate) async fn settings_operation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult {
    crate::blocking::run(move || {
        let saved = state
            .store
            .lock()
            .map_err(|_| error("数据服务暂不可用".into()))?
            .settings_operation(&id)
            .map_err(settings_error)?;
        json_value(saved)
    })
    .await
    .map_err(worker_error)?
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsScope {
    store_id: String,
}

pub(crate) async fn scoped_operation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<SettingsScope>,
) -> ApiResult {
    crate::blocking::run(move || {
        let store = state
            .store
            .lock()
            .map_err(|_| worker_error(crate::blocking::Error::Unavailable))?;
        json_value(
            store
                .scoped_settings_operation(&id, &scope.store_id)
                .map_err(settings_error)?,
        )
    })
    .await
    .map_err(worker_error)?
}

pub(crate) async fn route_archive(
    State(state): State<AppState>,
    Json(request): Json<local_agent_core::routing::ArchiveRequest>,
) -> ApiResult {
    crate::blocking::run(move || {
        use local_agent_core::providers::ConfigError;
        let busy = || ConfigError::new("busy", "路由存储暂不可用，请重新预览");
        let preview = if request.confirmation.is_none() {
            state
                .store_readers
                .read(busy, |store| store.preview_route_archive(&request.store_id))
        } else {
            // Hold the gateway gate through the transaction, including when the
            // client disconnects before the blocking worker returns its receipt.
            let _archive = state.gateway.route_archive.try_write().map_err(|_| {
                settings_error(SettingsError {
                    code: "conflict",
                    message: "仍有动态请求在途，请等待结束后重新预览",
                })
            })?;
            state
                .store
                .lock()
                .map_err(|_| crate::providers::error(busy()))?
                .archive_route_sessions(&request)
        };
        json_value(preview.map_err(crate::providers::error)?)
    })
    .await
    .map_err(worker_error)?
}
pub(crate) mod native_storage;
