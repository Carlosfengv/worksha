pub(crate) mod catalog_connection;
pub(crate) mod catalog_source;
pub(crate) mod credential_scope;
pub(crate) mod draft_catalog;
pub(crate) mod draft_grant;
pub(crate) mod draft_recovery;
mod installation;
pub(crate) use installation::inventory;
pub(crate) mod operations;
pub(crate) mod presets;
mod process;
mod runtime;
pub(crate) mod source_operation;
pub(crate) mod upstream_accounts;
pub(crate) mod versions;

use self::runtime::runtimes;
pub(crate) use self::runtime::{binary, check_idle, require_supported, supported_version};
use crate::{ApiResult, AppState, json_value};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use local_agent_core::{
    Provider,
    providers::{self, BindingDraft, ConfigError, Verification, files, fingerprint, select_model},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use zeroize::Zeroizing;

pub(crate) fn error(e: ConfigError) -> (StatusCode, Json<Value>) {
    let policy = providers::error_policy(&e.code);
    let status = StatusCode::from_u16(policy.http_status).expect("bundled provider error status");
    let mut value = json!(e);
    if policy.outcome_unknown {
        value["outcomeUnknown"] = json!(true);
    }
    (status, Json(value))
}
fn unavailable() -> ConfigError {
    ConfigError::new("unavailable", "配置服务暂不可用")
}

// Check while holding the main store lock. A cancelled HTTP request can leave a
// blocking write running, and composition changes hold the same lock.
pub(crate) fn ensure_write_enabled(state: &AppState) -> Result<(), ConfigError> {
    if crate::plugin_host::features::active(state, "builtin.providers") {
        Ok(())
    } else {
        Err(ConfigError::new(
            "plugin_disabled",
            "Providers 已停用或卸载，请在插件中心恢复后再创建连接",
        ))
    }
}

#[cfg(test)]
mod error_contract_tests {
    use super::*;

    #[test]
    fn http_status_and_unknown_outcome_follow_the_shared_contract() {
        let contract: Value = serde_json::from_str(include_str!(
            "../../../resources/provider-error-contract.json"
        ))
        .unwrap();
        for (code, policy) in contract["errors"].as_object().unwrap() {
            let (status, Json(body)) = error(ConfigError::new(code, "fixture"));
            assert_eq!(
                status.as_u16() as u64,
                policy["httpStatus"].as_u64().unwrap(),
                "{code}"
            );
            assert_eq!(body["code"], *code);
            assert_eq!(
                body["outcomeUnknown"].as_bool().unwrap_or(false),
                policy["outcomeUnknown"].as_bool().unwrap(),
                "{code}"
            );
        }
        let (status, Json(body)) = error(ConfigError::new("future_error", "fixture"));
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(!body["outcomeUnknown"].as_bool().unwrap_or(false));
    }
}
pub async fn import_candidates(State(state): State<AppState>) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| error(unavailable()))?;
        let saved = state
            .store
            .lock()
            .map_err(|_| error(unavailable()))?
            .providers()
            .map_err(crate::error)?;
        json_value(manager.discover_imports(&saved))
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
pub async fn import_native(
    State(state): State<AppState>,
    Json(input): Json<providers::imports::ImportRequest>,
) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| error(unavailable()))?;
        let store = state.store.lock().map_err(|_| error(unavailable()))?;
        ensure_write_enabled(&state).map_err(error)?;
        json_value(manager.import_provider(&store, input).map_err(error)?)
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
pub async fn import_protocol(State(state): State<AppState>) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| error(unavailable()))?;
        let store = state.store.lock().map_err(|_| error(unavailable()))?;
        json_value(manager.native_import_protocol(&store).map_err(error)?)
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
async fn import_result(
    state: AppState,
    input: providers::imports::ImportRequest,
    cancel: bool,
) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| error(unavailable()))?;
        let store = state.store.lock().map_err(|_| error(unavailable()))?;
        json_value(
            manager
                .native_import_operation(&store, &input, cancel)
                .map_err(error)?,
        )
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
pub async fn query_import(
    State(state): State<AppState>,
    Json(input): Json<providers::imports::ImportRequest>,
) -> ApiResult {
    import_result(state, input, false).await
}
pub async fn cancel_import(
    State(state): State<AppState>,
    Json(input): Json<providers::imports::ImportRequest>,
) -> ApiResult {
    import_result(state, input, true).await
}
pub async fn status(State(state): State<AppState>) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| error(unavailable()))?;
        let mut value = serde_json::to_value(manager.status().map_err(error)?)
            .map_err(|_| error(unavailable()))?;
        if let Some(warning) = manager.opencode_upgrade_warning()
            && let Some(configs) = value["configs"].as_array_mut()
            && let Some(opencode) = configs.iter_mut().find(|config| config["agentId"] == "opencode")
            && let Some(warnings) = opencode["warnings"].as_array_mut()
        {
            warnings.push(json!(warning));
        }
        let mut verifications = manager.verifications().map_err(error)?;
        {
            let store = state.store.lock().map_err(|_| error(unavailable()))?;
            value["localTokenProtocol"] = json!(manager.local_token_protocol(&store).map_err(error)?);
        }
        drop(manager);
        let observed = state.observation.dynamic_route_observations();
        {
            let store = state.store.lock().map_err(|_| error(unavailable()))?;
            let bindings = store.dynamic_bindings().map_err(error)?;
            let service_bindings: std::collections::HashSet<_> = store
                .model_service_binding_ids()
                .map_err(error)?
                .into_iter()
                .collect();
            value["dynamicBindings"] = json!(
                bindings
                    .iter()
                    .map(|b| {
                        let mut v = json!(b);
                        v["localEndpoint"] =
                            json!(crate::gateway::dynamic::configured_endpoint(&state, b));
                        if service_bindings.contains(&b.id) {
                            v["modelService"] = json!(true);
                        }
                        if let Some(row)=observed.iter().find(|row|row.routing.as_ref().is_some_and(|r|r.binding_id==b.id && r.route_version_id==b.target.id)) {
                            v["lastObserved"]=json!({"providerName":row.provider,"model":row.routed_model,"status":row.status,"routeVersionId":row.routing.as_ref().map(|r|&r.route_version_id),"startedAt":row.started_at});
                        }
                        v
                    })
                    .collect::<Vec<_>>()
            );
            value["dynamicChanges"] = json!(store.dynamic_changes().map_err(error)?);
            value["dynamicLeases"] = json!(store.dynamic_lease_summary().map_err(error)?);
        }
        let providers = state
            .store
            .lock()
            .map_err(|_| error(unavailable()))?
            .providers()
            .map_err(crate::error)?;
        for v in &mut verifications {
            if !providers.iter().any(|p| {
                p.id == v.provider_id
                    && select_model(p, v.model.as_deref())
                        .is_ok_and(|p| fingerprint(&p) == v.fingerprint)
            }) {
                v.state = "outdated".into();
            } else if v.state == "verified"
                && !chrono::DateTime::parse_from_rfc3339(&v.checked_at).is_ok_and(|date| {
                    chrono::Utc::now().signed_duration_since(date) < chrono::Duration::minutes(15)
                })
            {
                v.state = "expired".into();
            }
        }
        value["verifications"] = json!(verifications);
        value["runtimes"] = json!(runtimes());
        Ok(Json(value))
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Credential {
    label: String,
    secret: String,
    operation_id: Option<String>,
}
pub async fn credential(
    State(state): State<AppState>,
    input: Result<Json<Credential>, axum::extract::rejection::JsonRejection>,
) -> ApiResult {
    let Json(input) =
        input.map_err(|_| error(ConfigError::new("invalid_credential", "凭据请求格式无效")))?;
    let secret = Zeroizing::new(input.secret);
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| error(unavailable()))?;
        if let Some(id) = input.operation_id {
            json_value(
                manager
                    .create_credential_operation(&id, &input.label, secret)
                    .map_err(error)?,
            )
        } else {
            let scope = {
                let store = state.store.lock().map_err(|_| error(unavailable()))?;
                let id = store.database_id().map_err(error)?;
                store.credential_scope(&id).map_err(error)?
            };
            // Keep the original two-field response. A server-owned v3 intent
            // makes a lost reply discoverable without claiming idempotence.
            json_value(
                manager
                    .compatibility_credential(&scope, &input.label, secret)
                    .map_err(error)?,
            )
        }
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
pub async fn credential_operation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| error(unavailable()))?;
        json_value(manager.credential_operation(&id).map_err(error)?)
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
pub async fn cancel_credential_operation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| error(unavailable()))?;
        json_value(manager.cancel_credential_operation(&id).map_err(error)?)
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
fn provider(state: &AppState, id: &str) -> Result<Provider, (StatusCode, Json<Value>)> {
    state
        .store
        .lock()
        .map_err(|_| error(unavailable()))?
        .providers()
        .map_err(crate::error)?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| error(ConfigError::new("not_found", "服务商不存在")))
}
pub async fn prepare(State(state): State<AppState>, Json(draft): Json<BindingDraft>) -> ApiResult {
    crate::blocking::run(move || {
        let m = state.providers.lock().map_err(|_| error(unavailable()))?;
        let store = state.store.lock().map_err(|_| error(unavailable()))?;
        if let Some(t) = crate::local_tokens::replay_draft(
            &m,
            &store,
            &draft,
            providers::local_tokens::Purpose::FixedRoute,
        )
        .map_err(error)?
        {
            return json_value(t);
        }
        use crate::agent_adapters::connection::{Channel, admit};
        admit(&state, Channel::Fixed).map_err(error)?;
        if draft.provider_id.is_none() && draft.operation.is_some() {
            return Err(error(ConfigError::new(
                "invalid_local_token",
                "官方登录不创建本机令牌，请重新核对草稿",
            )));
        }
        let p = draft
            .provider_id
            .as_ref()
            .map(|id| {
                store
                    .providers()
                    .map_err(crate::error)?
                    .into_iter()
                    .find(|p| &p.id == id)
                    .ok_or_else(|| error(ConfigError::new("not_found", "服务商不存在")))
            })
            .transpose()?;
        if draft
            .expected_provider_revision
            .is_some_and(|revision| p.as_ref().is_none_or(|p| p.revision != revision))
        {
            return Err(error(ConfigError::new(
                "conflict",
                "供应商已改变，请重新选择连接",
            )));
        }
        require_supported(&draft.agent_id).map_err(error)?;
        if p.is_none()
            && !crate::agent_adapters::native(&draft.agent_id)
                .map_err(error)?
                .supports_native_login()
        {
            return Err(error(ConfigError::new(
                "unsupported",
                "当前客户端没有原生登录入口",
            )));
        }
        if p.is_none() && draft.model.is_some() {
            return Err(error(ConfigError::new(
                "invalid_model",
                "官方原生登录的模型由 Agent 管理",
            )));
        }
        let selected = p
            .as_ref()
            .map(|p| select_model(p, draft.model.as_deref()).map_err(error))
            .transpose()?;
        if let Some(source) = &p {
            if crate::agent_adapters::native(&draft.agent_id)
                .map_err(error)?
                .supports_model_catalog()
            {
                m.require_model_verifications(source, source.enabled_model_ids())
                    .map_err(error)?;
            } else {
                m.require_verification(selected.as_ref().unwrap())
                    .map_err(error)?;
            }
        }
        // API configuration switches use an owned route for timing and Session
        // correlation even when the upstream already speaks the Agent protocol.
        match (p.as_ref(), selected.as_ref()) {
            (Some(source), Some(selected)) => json_value(
                crate::local_tokens::fixed(&state, &m, &store, draft, source, selected)
                    .map_err(error)?,
            ),
            _ => json_value(m.prepare_routed(draft, None, None).map_err(error)?),
        }
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
pub async fn cancel(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    crate::blocking::run(move || {
        let cancelled = state
            .providers
            .lock()
            .map_err(|_| error(unavailable()))?
            .cancel(&id)
            .map_err(error)?;
        crate::agent_adapters::connection::lifecycle::after_cancel(&state);
        json_value(cancelled)
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
pub async fn restore(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    crate::blocking::run(move || {
        json_value(
            state
                .providers
                .lock()
                .map_err(|_| error(unavailable()))?
                .prepare_restore(&id)
                .map_err(error)?,
        )
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
pub async fn apply(
    State(state): State<AppState>,
    Path(id): Path<String>,
    actor: Option<Extension<crate::iam::Actor>>,
    headers: HeaderMap,
) -> ApiResult {
    switch(state, id, true, actor, headers).await
}
pub async fn check_switch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    actor: Option<Extension<crate::iam::Actor>>,
    headers: HeaderMap,
) -> ApiResult {
    switch(state, id, false, actor, headers).await
}
pub async fn defer_switch(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    activation(state, id, "deferred").await
}
pub async fn launch_requested(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    activation(state, id, "launch_requested").await
}
async fn activation(state: AppState, id: String, intent: &'static str) -> ApiResult {
    crate::blocking::run(move || {
        json_value(
            state
                .providers
                .lock()
                .map_err(|_| error(unavailable()))?
                .activation(&id, intent)
                .map_err(error)?,
        )
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}
async fn switch(
    state: AppState,
    id: String,
    commit: bool,
    actor: Option<Extension<crate::iam::Actor>>,
    headers: HeaderMap,
) -> ApiResult {
    let t = {
        let manager = state.providers.clone();
        let id = id.clone();
        crate::blocking::run(move || {
            let m = manager.lock().map_err(|_| error(unavailable()))?;
            m.status()
                .map_err(error)?
                .transactions
                .into_iter()
                .find(|t| t.id == id)
                .ok_or_else(|| error(ConfigError::new("not_found", "找不到配置事务")))
        })
        .await
        .map_err(|e| error(crate::blocking::config_error(e)))??
    };
    let remote = t
        .routing
        .as_ref()
        .is_some_and(|route| state.gateway.iam_client_route(&route.id));
    let approval = if remote && t.state == "pending" && t.restore_of.is_none() {
        let source = t.provider.as_ref().ok_or_else(|| error(unavailable()))?;
        Some(crate::iam::client::binding::verify_apply(&state, actor, &headers, source).await?)
    } else {
        None
    };
    crate::blocking::run(move || {
        let current = if remote {
            approval
                .as_ref()
                .map(|(provider, _, _)| provider.clone())
                .or_else(|| t.provider.clone())
        } else {
            t.provider
                .as_ref()
                .map(|p| provider(&state, &p.id))
                .transpose()?
        };
        if commit && t.state == "applied" {
            return json_value(t);
        }
        if t.restore_of.is_none() {
            require_supported(&t.agent_id).map_err(error)?;
        }
        let mut m = state.providers.lock().map_err(|_| error(unavailable()))?;
        // Hold the store through the verification and config commit so a
        // concurrent publication cannot replace the checked enrollment.
        let store = state.store.lock().map_err(|_| error(unavailable()))?;
        if t.state == "pending" && t.is_opencode_archive() {
            use crate::agent_adapters::connection::{Channel, admit};
            admit(&state, Channel::Dynamic).map_err(error)?;
            m.check_opencode_archive(&t, |port, id| {
                crate::gateway::upgrade::detached(&state, &store, &m, port, id)
            })
            .map_err(error)?;
        }
        if t.state == "pending"
            && t.restore_of.is_none()
            && let Some(p) = &current
        {
            let selected = select_model(p, t.model.as_deref()).map_err(error)?;
            let binding = t
                .routing
                .as_ref()
                .map(|route| store.dynamic_binding(&route.id))
                .transpose()
                .map_err(error)?
                .flatten();
            let service_verified = match &binding {
                Some(b) => {
                    crate::model_services::ensure_enrollment(&store, &m, &b.id).map_err(error)?
                }
                None => false,
            };
            use crate::agent_adapters::connection::{Channel, admit};
            admit(
                &state,
                if remote {
                    Channel::Member
                } else if service_verified {
                    Channel::Service
                } else if binding.is_some() {
                    Channel::Dynamic
                } else {
                    Channel::Fixed
                },
            )
            .map_err(error)?;
            if remote {
                let identity = t
                    .local_token_operation
                    .as_ref()
                    .ok_or_else(|| error(unavailable()))?;
                let recorded = store
                    .local_token_record(identity)
                    .map_err(error)?
                    .ok_or_else(|| error(unavailable()))?;
                let caps = approval.as_ref().map(|(_, capabilities, _)| capabilities);
                if recorded.request.iam_client_capabilities.as_ref() != caps {
                    return Err(error(ConfigError::new(
                        "conflict",
                        "远端服务能力已变化，请重新生成配置预览",
                    )));
                }
            } else if !service_verified {
                if t.routing
                    .as_ref()
                    .is_some_and(|route| !route.models.is_empty())
                {
                    m.require_model_verifications(p, p.enabled_model_ids())
                        .map_err(error)?;
                } else {
                    m.require_verification(&selected).map_err(error)?;
                }
            }
            if commit && let Some(route) = &t.routing {
                if let Some(b) = binding {
                    crate::gateway::dynamic::ensure(&b, route, &selected, &t.before.path)
                        .map_err(error)?;
                } else {
                    state.gateway.ensure(route, &selected).map_err(error)?;
                }
            }
        }
        if !commit {
            return json_value(m.check_switch(&id, current.as_ref()).map_err(error)?);
        }
        let applied = m
            .apply_checked(
                &id,
                || {
                    if remote {
                        return Ok(current.clone());
                    }
                    t.provider
                        .as_ref()
                        .map(|old| {
                            store
                                .providers()
                                .map_err(|_| unavailable())?
                                .into_iter()
                                .find(|p| p.id == old.id)
                                .ok_or_else(|| ConfigError::new("conflict", "服务商已删除"))
                        })
                        .transpose()
                },
                || check_idle(&state, &t.agent_id),
            )
            .map_err(error)?;
        if t.agent_id == "opencode" {
            drop(store);
            crate::gateway::upgrade::refresh_warning(&state, &mut m);
        }
        json_value(applied)
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Verify {
    pub(crate) expected_revision: u64,
    #[serde(default)]
    pub(crate) model: Option<String>,
    #[serde(default)]
    pub(crate) upstream_account: Option<providers::upstream_accounts::AccountRef>,
}
pub async fn verify(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<Verify>,
) -> ApiResult {
    verify_target(state, id, input, ProbeMode::Provider).await
}

#[derive(PartialEq, Eq)]
pub(crate) enum ProbeMode {
    Provider,
    Member,
    LocalCatalog,
}

pub(crate) async fn verify_target(
    state: AppState,
    id: String,
    input: Verify,
    mode: ProbeMode,
) -> ApiResult {
    let _permit = state
        .verification_capacity
        .clone()
        .try_acquire_owned()
        .map_err(|_| error(ConfigError::new("busy", "已有连接验证正在进行，请稍后重试")))?;
    let account = input.upstream_account;
    let p = {
        let state = state.clone();
        let id = id.clone();
        let account = account.clone();
        crate::blocking::run(move || {
            let p = provider(&state, &id)?;
            if p.revision != input.expected_revision {
                return Err(error(ConfigError::new(
                    "conflict",
                    "服务商版本已改变，请重新读取",
                )));
            }
            let p = select_model(&p, input.model.as_deref()).map_err(error)?;
            let p = verification_target(&state, p, account.as_ref()).map_err(error)?;
            providers::validate_source(&p).map_err(error)?;
            Ok(p)
        })
        .await
        .map_err(|e| error(crate::blocking::config_error(e)))??
    };
    let local = mode == ProbeMode::LocalCatalog;
    let result = if local && account.is_none() && crate::provider_models::loopback_refused(&p).await
    {
        Err(ConfigError::new(
            "probe_network",
            "本机模型服务拒绝连接，未发送推理请求",
        ))
    } else if mode != ProbeMode::Provider
        && account.is_none()
        && crate::provider_models::local_model_missing(&state, &p).await
    {
        Err(ConfigError::new(
            "probe_model_unloaded",
            "本机模型目录未列出所选模型，未发送推理请求",
        ))
    } else if local {
        // Presence, unsupported discovery and ambiguous errors are not proof
        // of health or failure. Preserve the previous verification in all cases.
        return Err(error(ConfigError::new(
            "verification_required",
            "仅凭本机目录无法判断模型可用性，未发送推理请求",
        )));
    } else {
        let secret = if let Some(reference) = &p.credential_ref {
            Some(
                crate::blocking::secret(state.credentials.clone(), reference.clone())
                    .await
                    .map_err(error)?,
            )
        } else {
            None
        };
        probe_detailed_with(&state.provider_adapters, &state.provider_client, &p, secret).await
    };
    let now = chrono::Utc::now().to_rfc3339();
    let v = Verification {
        provider_id: account
            .as_ref()
            .map_or_else(|| id.clone(), |a| a.id.clone()),
        account_revision: account.as_ref().map(|a| a.revision),
        model: Some(p.model.clone()),
        fingerprint: fingerprint(&p),
        failure_code: result.as_ref().err().map(|e| e.code.clone()),
        state: if result.is_ok() { "verified" } else { "failed" }.into(),
        checked_at: now,
        message: result.unwrap_or_else(|e| e.message),
    };
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| error(unavailable()))?;
        let store = state.store.lock().map_err(|_| error(unavailable()))?;
        let source = store
            .providers()
            .map_err(crate::error)?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| error(ConfigError::new("conflict", "服务商已移除")))?;
        let selected = select_model(&source, v.model.as_deref()).map_err(error)?;
        let current = if let Some(account) = &account {
            store
                .upstream_account_target(&selected, account)
                .map_err(error)?
                .0
        } else {
            selected
        };
        if fingerprint(&current) != v.fingerprint {
            return Err(error(ConfigError::new(
                "conflict",
                "验证期间服务商已改变，未保存旧验证结果",
            )));
        }
        manager.save_verification(v.clone()).map_err(error)?;
        crate::agent_adapters::connection::record_probe(&store, &current, &v).map_err(error)?;
        json_value(v)
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}

fn verification_target(
    state: &AppState,
    provider: Provider,
    account: Option<&providers::upstream_accounts::AccountRef>,
) -> Result<Provider, ConfigError> {
    let Some(account) = account else {
        return Ok(provider);
    };
    state
        .store
        .lock()
        .map_err(|_| unavailable())?
        .upstream_account_target(&provider, account)
        .map(|(target, _)| target)
}
#[cfg(test)]
pub(crate) async fn probe(
    client: &reqwest::Client,
    p: &Provider,
    secret: Option<Zeroizing<Vec<u8>>>,
) -> Result<String, ConfigError> {
    probe_with(
        &crate::provider_models::adapters::builtin(),
        client,
        p,
        secret,
    )
    .await
}
#[cfg(test)]
async fn probe_with(
    adapters: &crate::provider_models::adapters::Adapters,
    client: &reqwest::Client,
    p: &Provider,
    secret: Option<Zeroizing<Vec<u8>>>,
) -> Result<String, ConfigError> {
    probe_detailed_with(adapters, client, p, secret)
        .await
        .map_err(|e| {
            if e.code.starts_with("probe_") {
                ConfigError::new("verification_failed", &e.message)
            } else {
                e
            }
        })
}
#[cfg(test)]
pub(crate) async fn probe_detailed(
    client: &reqwest::Client,
    p: &Provider,
    secret: Option<Zeroizing<Vec<u8>>>,
) -> Result<String, ConfigError> {
    probe_detailed_with(
        &crate::provider_models::adapters::builtin(),
        client,
        p,
        secret,
    )
    .await
}
pub(crate) async fn probe_detailed_with(
    adapters: &crate::provider_models::adapters::Adapters,
    client: &reqwest::Client,
    p: &Provider,
    secret: Option<Zeroizing<Vec<u8>>>,
) -> Result<String, ConfigError> {
    probe_request(adapters, client, p, secret, true).await
}

pub(crate) async fn probe_short_with(
    adapters: &crate::provider_models::adapters::Adapters,
    client: &reqwest::Client,
    provider: &Provider,
    secret: Option<Zeroizing<Vec<u8>>>,
) -> Result<String, ConfigError> {
    probe_request(adapters, client, provider, secret, false).await
}

async fn probe_request(
    adapters: &crate::provider_models::adapters::Adapters,
    client: &reqwest::Client,
    p: &Provider,
    secret: Option<Zeroizing<Vec<u8>>>,
    allow_intrinsic_reasoning: bool,
) -> Result<String, ConfigError> {
    providers::subscription::validate_key(p, secret.as_deref().map(Vec::as_slice))?;
    let wire = crate::gateway::capabilities::builtin()
        .resolve(&p.protocol)
        .map_err(|message| ConfigError::new("incompatible", message))?;
    let adapter = adapters
        .resolve(&p.protocol)
        .map_err(|e| ConfigError::new("incompatible", &e.message))?;
    if adapter.verification_protocol() != wire.id() {
        return Err(ConfigError::new(
            "incompatible",
            "Provider 验证规则与所选协议不匹配",
        ));
    }
    let mut body = wire.verification_body(&p.model);
    let ollama = p.vendor == "ollama" || (p.vendor.is_empty() && p.id == "ollama");
    let intrinsic_reasoning =
        allow_intrinsic_reasoning && providers::subscription::intrinsic_reasoning(p);
    if intrinsic_reasoning {
        body[if p.protocol == "responses" {
            "max_output_tokens"
        } else {
            "max_tokens"
        }] = json!(256);
        crate::gateway::protocol::use_intrinsic_reasoning(&p.protocol, &mut body);
    } else if ollama {
        match p.protocol.as_str() {
            "messages" => body["thinking"] = json!({"type": "disabled"}),
            "chat-completions" => body["reasoning_effort"] = json!("none"),
            _ => body["reasoning"] = json!({"effort": "none"}),
        }
    }
    // Allow time for a local model to load within the desktop's 30-second request.
    let timeout = if ollama {
        25
    } else if intrinsic_reasoning {
        15
    } else {
        6
    };
    let network_error = |reason: &reqwest::Error, fallback: &str| {
        let message = if ollama && reason.is_connect() {
            "无法连接 Ollama 服务，请确认当前 Mac 可以访问该服务地址"
        } else if ollama && reason.is_timeout() {
            "等待 Ollama 模型回复超时，请核对模型加载状态后重试"
        } else {
            fallback
        };
        ConfigError::new("probe_network", message)
    };
    let mut request = client
        .post(wire.endpoint(&p.endpoint))
        .timeout(Duration::from_secs(timeout))
        .json(&body);
    if let Some(key) = secret.as_deref() {
        let key = std::str::from_utf8(key)
            .map_err(|_| ConfigError::new("invalid_credential", "凭据不是有效的 API Key"))?;
        request = request.bearer_auth(key);
        if wire.api_key_header() && !providers::subscription::minimax_plan(p) {
            request = request.header("x-api-key", key);
        }
    }
    for (name, value) in wire.headers() {
        request = request.header(*name, *value);
    }
    let mut response = request
        .send()
        .await
        .map_err(|reason| network_error(&reason, "网络、证书或连接超时；未保存成功验证"))?;
    adapter
        .ensure_active()
        .map_err(|e| ConfigError::new("incompatible", &e.message))?;
    let status = response.status();
    if !status.is_success() {
        return Err(ConfigError::new(
            match status.as_u16() {
                401 | 403 => "probe_auth",
                404 | 405 => "probe_path",
                429 => "probe_rate_limit",
                300..=399 => "probe_redirect",
                500..=599 => "probe_upstream",
                _ => "probe_rejected",
            },
            match status.as_u16() {
                401 | 403 => "鉴权被拒绝，请检查凭据与模型权限",
                404 | 405 => "目标不支持该协议路径，请检查端点",
                429 => "服务商限流或额度不足，本次未验证成功",
                300..=399 => "目标要求重定向；为保护凭据，未自动跟随",
                _ => "服务商拒绝验证请求；未保存成功状态",
            },
        ));
    }
    let mut bytes = Zeroizing::new(vec![]);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|reason| network_error(&reason, "验证响应中断"))?
    {
        adapter
            .ensure_active()
            .map_err(|e| ConfigError::new("incompatible", &e.message))?;
        if bytes.len() + chunk.len() > files::LIMIT as usize {
            return Err(ConfigError::new("probe_shape", "验证响应超过 1 MiB"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let mut body: Value = serde_json::from_slice(&bytes)
        .map_err(|_| ConfigError::new("probe_shape", "响应不是该协议的 JSON 结果"))?;
    let valid = wire.verification_valid(&body)
        && (!intrinsic_reasoning || {
            crate::gateway::protocol::remove_intrinsic_reasoning(&p.protocol, &mut body);
            crate::gateway::protocol::Answer::parse(&p.protocol, &body)
                .is_ok_and(|answer| !answer.text.trim().is_empty())
        });
    adapter
        .ensure_active()
        .map_err(|e| ConfigError::new("incompatible", &e.message))?;
    if !valid {
        return Err(ConfigError::new(
            "probe_shape",
            "响应结构不匹配，不能确认所选协议与模型可调用",
        ));
    }
    Ok("所选协议与模型的短请求验证成功；未验证完整工具循环、MCP 或所有模型能力".into())
}

pub(crate) async fn save_provider(
    State(state): State<AppState>,
    Json(provider): Json<Provider>,
) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state
            .providers
            .lock()
            .map_err(|_| crate::error("配置服务暂不可用".into()))?;
        let _guard = manager
            .provider_edit_guard()
            .map_err(|e| crate::error(e.message))?;
        let store = state
            .store
            .lock()
            .map_err(|_| crate::error("数据服务暂不可用".into()))?;
        ensure_write_enabled(&state).map_err(error)?;
        store.save_provider(provider).map_err(crate::error)?;
        Ok(Json(serde_json::json!({"saved":true})))
    })
    .await
    .map_err(|e| error(crate::blocking::config_error(e)))?
}

pub(crate) fn routes() -> crate::routes::Routes {
    use crate::routes::Routes;
    use crate::{billing, provider_models, provider_usage, providers};
    use axum::routing::get;
    Routes::owned(
        "builtin.providers",
        &[
            "/api/provider",
            "/api/catalog-provider",
            "/api/accounts",
            "/api/account-collectors",
        ],
    )
    .route("/api/accounts", get(billing::list))
    .route(
        "/api/accounts/{id}/automatic",
        axum::routing::put(billing::set_automatic),
    )
    .route(
        "/api/account-collectors/codex/consent",
        axum::routing::put(billing::codex_read_consent),
    )
    .route(
        "/api/accounts/{id}/refresh",
        axum::routing::post(billing::refresh),
    )
    .route(
        "/api/account-collectors/claude",
        axum::routing::post(billing::claude_launcher),
    )
    .route(
        "/api/account-collectors/claude/statusline",
        axum::routing::post(billing::statusline),
    )
    .route(
        "/api/providers",
        axum::routing::put(providers::save_provider),
    )
    .route("/api/provider-status", get(providers::status))
    .route(
        "/api/provider-model-latency",
        axum::routing::post(crate::observation::model_latency::provider),
    )
    .route(
        "/api/provider-upstream-accounts/{id}",
        axum::routing::post(providers::upstream_accounts::action),
    )
    .route(
        "/api/provider-credentials/legacy-policy",
        get(providers::credential_scope::legacy_policy),
    )
    .recovery(
        "/api/provider-credentials/v3/protocol",
        get(providers::credential_scope::protocol_v3),
        axum::http::Method::GET,
    )
    .route(
        "/api/provider-credentials/v3/initialize",
        axum::routing::post(providers::credential_scope::initialize_v3),
    )
    .route(
        "/api/provider-credentials/v3/legacy/{id}",
        get(providers::credential_scope::preview_legacy),
    )
    .route(
        "/api/provider-credentials/v3/discovery",
        get(crate::providers::credential_scope::discovery),
    )
    .route(
        "/api/provider-credentials/v3/legacy",
        axum::routing::post(providers::credential_scope::confirm_legacy),
    )
    .route(
        "/api/provider-credentials/v3",
        axum::routing::post(providers::credential_scope::create_v3),
    )
    .recovery(
        "/api/provider-credential-operations/v3/{id}",
        get(providers::credential_scope::query_v3),
        axum::http::Method::GET,
    )
    .recovery(
        "/api/provider-credential-operations/v3/cancel",
        axum::routing::post(providers::credential_scope::cancel_v3),
        axum::http::Method::POST,
    )
    .recovery(
        "/api/provider-credentials/protocol",
        get(providers::credential_scope::protocol),
        axum::http::Method::GET,
    )
    .route(
        "/api/provider-credentials/scoped",
        axum::routing::post(providers::credential_scope::create),
    )
    .recovery(
        "/api/provider-credential-operations/scoped/cancel",
        axum::routing::post(providers::credential_scope::cancel),
        axum::http::Method::POST,
    )
    .recovery(
        "/api/provider-credential-operations/scoped/{id}",
        get(providers::credential_scope::query),
        axum::http::Method::GET,
    )
    .recovery(
        "/api/provider-operations/protocol",
        get(providers::operations::protocol),
        axum::http::Method::GET,
    )
    .route(
        "/api/provider-operations",
        axum::routing::post(providers::operations::commit),
    )
    .recovery(
        "/api/provider-operations/cancel",
        axum::routing::post(providers::operations::cancel),
        axum::http::Method::POST,
    )
    .recovery(
        "/api/provider-operations/{id}",
        get(providers::operations::get),
        axum::http::Method::GET,
    )
    .route(
        "/api/provider-connect",
        axum::routing::post(crate::provider_connect::connect),
    )
    .route(
        "/api/provider-drafts/probe",
        axum::routing::post(crate::provider_connect::probe_draft),
    )
    .route(
        "/api/provider-source-operations",
        axum::routing::post(providers::source_operation::action).layer(
            axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024 + 32768),
        ),
    )
    .recovery(
        "/api/provider-source-operations/query",
        axum::routing::post(providers::source_operation::query).layer(
            axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024 + 32768),
        ),
        axum::http::Method::POST,
    )
    .route(
        "/api/provider-draft-catalog",
        axum::routing::post(providers::draft_catalog::action)
            .layer(axum::extract::DefaultBodyLimit::max(32768)),
    )
    .route(
        "/api/provider-draft-grant",
        axum::routing::post(providers::draft_grant::action)
            .layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)),
    )
    .recovery(
        "/api/provider-draft-recovery",
        axum::routing::post(providers::draft_recovery::action)
            .layer(axum::extract::DefaultBodyLimit::max(65536)),
        axum::http::Method::POST,
    )
    .route(
        "/api/provider-presets",
        axum::routing::post(providers::presets::action)
            .layer(axum::extract::DefaultBodyLimit::max(65536)),
    )
    .route(
        "/api/catalog-provider-operations",
        axum::routing::post(providers::catalog_connection::commit).layer(
            axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024 + 32768),
        ),
    )
    .recovery(
        "/api/catalog-provider-operations/query",
        axum::routing::post(providers::catalog_connection::get).layer(
            axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024 + 32768),
        ),
        axum::http::Method::POST,
    )
    .route(
        "/api/catalog-provider-scope",
        axum::routing::post(providers::catalog_connection::scoped)
            .layer(axum::extract::DefaultBodyLimit::max(65536)),
    )
    .route(
        "/api/provider-catalog-source",
        axum::routing::post(providers::catalog_source::action)
            .layer(axum::extract::DefaultBodyLimit::max(65536)),
    )
    .route("/api/provider-usage", get(provider_usage::query))
    .route(
        "/api/provider-models",
        axum::routing::post(provider_models::discover),
    )
    .route(
        "/api/provider-imports",
        get(providers::import_candidates).post(providers::import_native),
    )
    .recovery(
        "/api/provider-imports/protocol",
        get(providers::import_protocol),
        axum::http::Method::GET,
    )
    .recovery(
        "/api/provider-imports/operations/query",
        axum::routing::post(providers::query_import),
        axum::http::Method::POST,
    )
    .recovery(
        "/api/provider-imports/operations/cancel",
        axum::routing::post(providers::cancel_import),
        axum::http::Method::POST,
    )
    .route(
        "/api/provider-credentials",
        axum::routing::post(providers::credential),
    )
    .recovery(
        "/api/provider-credential-operations/{id}",
        get(providers::credential_operation),
        axum::http::Method::GET,
    )
    .recovery(
        "/api/provider-credential-operations/{id}/cancel",
        axum::routing::post(providers::cancel_credential_operation),
        axum::http::Method::POST,
    )
    .route(
        "/api/providers/{id}/verify",
        axum::routing::post(providers::verify),
    )
    .route(
        "/api/provider-switches",
        axum::routing::post(providers::prepare),
    )
    .route(
        "/api/provider-switches/{id}/apply",
        axum::routing::post(providers::apply),
    )
    .recovery(
        "/api/provider-switches/{id}/check",
        axum::routing::post(providers::check_switch),
        axum::http::Method::POST,
    )
    .recovery(
        "/api/provider-switches/{id}/defer",
        axum::routing::post(providers::defer_switch),
        axum::http::Method::POST,
    )
    .recovery(
        "/api/provider-switches/{id}/launched",
        axum::routing::post(providers::launch_requested),
        axum::http::Method::POST,
    )
    .recovery(
        "/api/provider-switches/{id}/cancel",
        axum::routing::post(providers::cancel),
        axum::http::Method::POST,
    )
    .recovery(
        "/api/provider-switches/{id}/restore",
        axum::routing::post(providers::restore),
        axum::http::Method::POST,
    )
}

pub(crate) fn dynamic_routes() -> crate::routes::Routes {
    use crate::{gateway, routes::Routes};
    Routes::gateway("builtin.providers", &["/api/dynamic-"])
        .route(
            "/api/dynamic-connections",
            axum::routing::post(gateway::dynamic::connect),
        )
        .route(
            "/api/dynamic-routes",
            axum::routing::post(gateway::dynamic::prepare),
        )
        .route(
            "/api/dynamic-routes/{id}",
            axum::routing::post(gateway::dynamic::action),
        )
}
