use crate::agent_adapters::connection::{self, Approval, Channel, Effect};
use crate::observation::policy::{CooldownSnapshot, unknown_health};
use crate::{ApiResult, AppState, json_value, providers};
use axum::{
    Extension, Json,
    extract::{Path, Query, State},
};
use local_agent_core::{
    model_services::{
        ModelService, ServiceDraft,
        operations::{OperationAction, OperationRequest, RECEIPT_LIMIT},
    },
    projects::routing::{self, RoutingProjectQuery},
    providers::{BindingDraft, ConfigError, fingerprint, select_model},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) mod preview;

fn unavailable() -> (axum::http::StatusCode, Json<Value>) {
    providers::error(ConfigError::new("service_unavailable", "模型服务暂不可用"))
}

pub(crate) async fn routing_projects(
    State(state): State<AppState>,
    Query(query): Query<RoutingProjectQuery>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        // Source consent changes and plugin composition use this same lock.
        let _composition = state.readonly.configuration().map_err(|_| unavailable())?;
        let (authorized, hidden) = {
            let store = state.store.lock().map_err(|_| unavailable())?;
            (
                store.native_sources().map_err(|_| unavailable())?,
                store.hidden_projects().map_err(|_| unavailable())?,
            )
        };
        let choices = state
            .sessions
            .routing_project_choices(&authorized)
            .map_err(crate::native_error)?;
        let page = routing::page(choices, query, &hidden).map_err(crate::native_error)?;
        if crate::projects::hidden(&state)? != hidden {
            return Err(crate::native_error(
                local_agent_core::sessions::NativeError {
                    code: "stale_snapshot",
                    message: "项目可见性已更新，请重新读取".into(),
                },
            ));
        }
        json_value(page)
    })
    .await
}

pub(crate) fn verify_snapshot(
    store: &local_agent_core::Store,
    manager: &local_agent_core::providers::ProviderManager,
    service: &ModelService,
) -> Result<(), ConfigError> {
    let sources = store
        .providers()
        .map_err(|_| ConfigError::new("service_unavailable", "Provider 不可读取"))?;
    verify_sources(store, service, &sources)?;
    connection::check_evidence(
        store,
        manager,
        service,
        &local_agent_core::model_services::Capabilities::common(&service.models),
    )
}

pub(crate) fn verify_sources(
    store: &local_agent_core::Store,
    service: &ModelService,
    sources: &[local_agent_core::Provider],
) -> Result<(), ConfigError> {
    for model in &service.models {
        if let Some(child) = &model.child {
            store.model_service(&child.service_id)?;
            let published = store.model_service_child(child)?;
            // Publication already verified the frozen child targets. Recheck
            // their current configuration and account authorization on attach.
            verify_sources(store, &published, sources)?;
            continue;
        }
        let source = sources
            .iter()
            .find(|p| p.id == model.provider.id)
            .ok_or_else(|| ConfigError::new("conflict", "模型服务引用的 Provider 已移除"))?;
        if fingerprint(&select_model(source, Some(&model.provider.model))?)
            != fingerprint(&model.provider)
        {
            return Err(ConfigError::new(
                "conflict",
                "Provider 已改变，请重新验证并发布模型服务",
            ));
        }
        for account in service.routing_policy.accounts(&model.id) {
            store.upstream_account_target(&model.provider, account)?;
        }
    }
    Ok(())
}
pub async fn list(State(state): State<AppState>) -> ApiResult {
    let dsh = crate::agent_connections::dsh_snapshot(&state).await;
    let grok = crate::agent_connections::grok_snapshot(&state).await;
    crate::blocking::run(move||{
        let m=state.providers.lock().map_err(|_|unavailable())?;
        let status=m.status().map_err(providers::error)?;
        let configs=&status.configs;
        state.store_readers.read(unavailable, |store| {
        let services=store.model_services().map_err(providers::error)?;
        let bindings=store.dynamic_bindings().map_err(providers::error)?;
        let attachments=store.model_service_attachments().map_err(providers::error)?.into_iter().filter_map(|a|{
            let binding=bindings.iter().find(|b|b.id==a.binding_id);
            if binding.is_some_and(|b| b.agent_id == local_agent_core::iam::member_gateway::AGENT) { return None; }
            let endpoint=binding.map(|b|crate::gateway::dynamic::configured_endpoint(&state,b));
            let is_dsh = binding.is_some_and(|b| b.agent_id == crate::agent_connections::DSH_DESKTOP);
            let is_grok = binding.is_some_and(|b| b.agent_id == crate::grok::PRODUCT);
            let bridge_reference = binding.is_some_and(|b| crate::agent_connections::binding_authorized(&state.plugins, b));
            let attached = if is_dsh {
                bridge_reference && dsh.binding_id.as_deref() == Some(a.binding_id.as_str())
            } else if is_grok {
                bridge_reference && grok.as_ref().is_some_and(|g| g.binding_id.as_deref() == Some(a.binding_id.as_str()))
            } else {
                binding.is_some_and(|b|configs.iter().any(|c|c.agent_id==b.agent_id && c.path==b.scope && c.endpoint==endpoint && c.error.is_none()))
            };
            let referenced = bridge_reference || binding.is_some_and(|b|configs.iter().any(|c|c.agent_id==b.agent_id && c.path==b.scope && c.error.is_none() && (c.endpoint==endpoint || endpoint.as_ref().is_some_and(|e|c.catalog_endpoints.contains(e)))));
            let configuration_unknown = if is_dsh {
                dsh.config_state == "unavailable"
            } else if is_grok {
                grok.as_ref().is_none_or(|g| g.config_state == "unavailable")
            } else {
                binding.is_none_or(|b|configs.iter().find(|c|c.agent_id==b.agent_id && c.path==b.scope).is_none_or(|c|c.error.is_some()))
            };
            let current=services.iter().find(|s|s.id==a.service_id);
            let lifecycle=binding.filter(|b|crate::agent_adapters::native(&b.agent_id).is_ok()).map(|b|connection::lifecycle::classify(&state,&status,b));
            let directory_sync_required = if lifecycle.is_some_and(|s| matches!(s,connection::lifecycle::Lifecycle::Archived | connection::lifecycle::Lifecycle::CleanupPending)) {
                false
            } else if a.is_single_alias() {
                attached && binding.zip(current).is_some_and(|(b, service)| !connection::alias_window_current(&state, &m, b, service))
            } else {
                current.is_none_or(|s| {
                    let a_ids = a.installed.models.iter().map(|m| (&m.id, &m.name, &m.capabilities)).collect::<Vec<_>>();
                    let target = s.connection_catalog(binding.map_or("", |b| b.agent_id.as_str()));
                    let b_ids = target.models.iter().map(|m| (&m.id, &m.name, &m.capabilities)).collect::<Vec<_>>();
                    a.installed.id != s.id || a_ids != b_ids || a.installed.name != s.name
                        || a.installed.default_capabilities() != target.default_capabilities()
                }) || (attached && binding.is_some_and(|b| !m.service_window_current(&b.agent_id, &crate::gateway::dynamic::client(&state,b), &a)))
                || (attached
                    && binding.is_some_and(|b| b.agent_id == "codex")
                    && !m.codex_catalog_current(&crate::gateway::codex_catalog::service_catalog_bytes(&a)))
            };
            Some(json!({"bindingId":a.binding_id,"serviceId":a.service_id,"installed":a.installed,"catalogMode":a.catalog_mode,"agentId":binding.map(|b|&b.agent_id),"localEndpoint":endpoint,"attached":attached,"referenced":referenced,"configurationUnknown":configuration_unknown,"directorySyncRequired":directory_sync_required,"lifecycle":lifecycle}))
        }).collect::<Vec<_>>();
        let availability=connection::catalog_availability(store,&m,&services);
        let cooldowns=CooldownSnapshot::read(&state,store);
        let health=services.iter().flat_map(|s|s.models.iter().map(|m|json!({
            "serviceId":s.id,"modelId":m.id,
            "status":cooldowns.as_ref().filter(|_|m.child.is_none()).map_or_else(unknown_health,|snapshot|
                snapshot.pool(store,&m.provider,s.routing_policy.accounts(&m.id)))
        }))).collect::<Vec<_>>();
        Ok(Json(json!({"services":services,"attachments":attachments,"connectionAgents":crate::agent_adapters::native_ids(),"routingHealth":health,"availability":availability,"writeProtocol":{"version":1,"receiptLimit":RECEIPT_LIMIT,"storeId":store.model_service_operation_store_id().map_err(providers::error)?}})))
        })
    }).await.map_err(|e|providers::error(crate::blocking::config_error(e)))?
}
pub async fn save(
    State(state): State<AppState>,
    actor: Option<Extension<crate::iam::Actor>>,
    Json(draft): Json<ServiceDraft>,
) -> ApiResult {
    crate::blocking::run(move || {
        let m = state.providers.lock().map_err(|_| unavailable())?;
        let store = state.store.lock().map_err(|_| unavailable())?;
        policy_publication_guard(&state, &store, &draft.id, None)?;
        validate_draft(&store, &m, &draft).map_err(providers::error)?;
        json_value(
            store
                .save_model_service_as(draft, actor.as_ref().map(|actor| actor.0.0.as_str()))
                .map_err(providers::error)?,
        )
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))?
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Revision {
    pub expected_revision: u64,
}
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<Revision>,
) -> ApiResult {
    crate::blocking::run(move || {
        let m = state.providers.lock().map_err(|_| unavailable())?;
        let store = state.store.lock().map_err(|_| unavailable())?;
        policy_publication_guard(&state, &store, &id, None)?;
        let active = active_bindings(&state, &store, &m).map_err(providers::error)?;
        store
            .delete_model_service(&id, input.expected_revision, &active)
            .map_err(providers::error)?;
        Ok(Json(json!({"deleted":true})))
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))?
}
fn validate_draft(
    store: &local_agent_core::Store,
    manager: &local_agent_core::providers::ProviderManager,
    draft: &ServiceDraft,
) -> Result<(), ConfigError> {
    let sources = store
        .providers()
        .map_err(|_| ConfigError::new("service_unavailable", "Provider 不可读取"))?;
    let previous = match store.model_service(&draft.id) {
        Ok(service) => Some(service),
        Err(error) if error.code == "not_found" => None,
        Err(error) => return Err(error),
    };
    for model in &draft.models {
        if model.child.is_some() {
            // The core checks the immutable child graph in the publication transaction.
            continue;
        }
        let source = sources
            .iter()
            .find(|p| p.id == model.provider_id)
            .ok_or_else(|| ConfigError::new("invalid_provider", "请选择已保存 Provider"))?;
        let selected = select_model(source, Some(&model.model))?;
        let unchanged =
            same_published_target(previous.as_ref(), &model.id, &model.capabilities, &selected);
        let pool = draft.routing_policy.accounts(&model.id);
        let previous_pool = previous
            .as_ref()
            .map_or(&[][..], |s| s.routing_policy.accounts(&model.id));
        if pool.is_empty() && (!unchanged || !previous_pool.is_empty()) {
            manager.require_verification(&selected)?;
        }
        for account in pool {
            let (target, _) = store.upstream_account_target(&selected, account)?;
            if !unchanged || !previous_pool.contains(account) {
                manager.require_upstream_verification(&target, account)?;
            }
        }
    }
    Ok(())
}

fn same_published_target(
    previous: Option<&ModelService>,
    id: &str,
    capabilities: &local_agent_core::model_services::Capabilities,
    selected: &local_agent_core::Provider,
) -> bool {
    previous.is_some_and(|service| {
        service.models.iter().any(|model| {
            model.child.is_none()
                && model.id == id
                && &model.capabilities == capabilities
                && fingerprint(&model.provider) == fingerprint(selected)
        })
    })
}
fn active_bindings(
    state: &AppState,
    store: &local_agent_core::Store,
    manager: &local_agent_core::providers::ProviderManager,
) -> Result<Vec<String>, ConfigError> {
    let configs = manager.inspect_configs();
    Ok(store
        .dynamic_bindings()?
        .into_iter()
        .filter(|b| {
            crate::agent_connections::binding_authorized(&state.plugins, b)
                || configs.iter().any(|c| {
                    c.agent_id == b.agent_id
                        && c.path == b.scope
                        && (c.error.is_some()
                            || c.catalog_endpoints
                                .contains(&crate::gateway::dynamic::configured_endpoint(state, b))
                            || c.endpoint.as_deref()
                                == Some(
                                    crate::gateway::dynamic::configured_endpoint(state, b).as_str(),
                                ))
                })
        })
        .map(|b| b.id)
        .collect())
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperationScope {
    store_id: String,
}
pub async fn operation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<OperationScope>,
) -> ApiResult {
    crate::blocking::run(move || {
        let store = state.store.lock().map_err(|_| unavailable())?;
        json_value(
            store
                .model_service_operation(&id, &scope.store_id)
                .map_err(providers::error)?,
        )
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))?
}
pub async fn commit_operation(
    State(state): State<AppState>,
    actor: Option<Extension<crate::iam::Actor>>,
    Json(request): Json<OperationRequest>,
) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| unavailable())?;
        let store = state.store.lock().map_err(|_| unavailable())?;
        // The core transaction checks a prior receipt before this validation;
        // a retry cannot re-verify or re-publish an already committed operation.
        let receipt = store
            .commit_model_service_operation_as(
                &request,
                actor.as_ref().map(|actor| actor.0.0.as_str()),
                |action| {
                    policy_publication_guard(&state, &store, action.identity().1, Some(&request))
                        .map_err(|_| {
                        ConfigError::new("result_pending", "策略发布结果尚未确认，请核查原操作编号")
                    })?;
                    match action {
                        OperationAction::Save { draft } => {
                            validate_draft(&store, &manager, draft)?;
                            Ok(vec![])
                        }
                        OperationAction::Delete { .. } => active_bindings(&state, &store, &manager),
                    }
                },
            )
            .map_err(providers::error)?;
        json_value(receipt)
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))?
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Connect {
    #[serde(default)]
    pub(crate) approval: Option<Approval>,
    #[serde(default)]
    pub operation: Option<local_agent_core::providers::credential_scope::IdentityV3>,
    pub agent_id: String,
    pub expected_revision: String,
    pub service_id: String,
    pub expected_service_revision: u64,
}
pub async fn connect(State(state): State<AppState>, Json(input): Json<Connect>) -> ApiResult {
    crate::blocking::run(move || {
        connection::check_native(&input.agent_id).map_err(providers::error)?;
        let manager = state.providers.lock().map_err(|_| unavailable())?;
        let store = state.store.lock().map_err(|_| unavailable())?;
        if let Some(t) = crate::local_tokens::replay_service(&manager, &store, &input)
            .map_err(providers::error)?
        {
            return json_value(t);
        }
        connection::admit(&state, Channel::Service).map_err(providers::error)?;
        if let Some(a) = &input.approval {
            if a.intent.agent_id != input.agent_id
                || a.intent.expected_revision != input.expected_revision
            {
                return Err(providers::error(connection::changed()));
            }
            connection::confirm(
                &state,
                &store,
                &manager,
                a,
                (&input.service_id, input.expected_service_revision),
                Effect::Configure,
                None,
            )
            .map_err(providers::error)?;
        }
        let status = manager.status().map_err(providers::error)?;
        let config = status
            .configs
            .iter()
            .find(|c| c.agent_id == input.agent_id)
            .ok_or_else(unavailable)?;
        if config.error.is_some() || config.revision.as_deref() != Some(&input.expected_revision) {
            return Err(providers::error(ConfigError::new(
                "conflict",
                "Agent 配置已改变，请重新读取",
            )));
        }
        let service = store
            .model_service(&input.service_id)
            .map_err(providers::error)?;
        if service.revision != input.expected_service_revision {
            return Err(providers::error(ConfigError::new(
                "conflict",
                "模型服务已改变，请重新读取",
            )));
        }
        if let Some(pending) = status
            .transactions
            .iter()
            .find(|t| t.agent_id == input.agent_id && t.state == "pending")
        {
            let same_preview = pending
                .routing
                .as_ref()
                .map(|route| store.model_service_attachment(&route.id))
                .transpose()
                .map_err(providers::error)?
                .flatten()
                .is_some_and(|a| {
                    a.service_id == service.id && a.installed.version_id == service.version_id
                })
                && pending.before.revision.as_deref() == Some(input.expected_revision.as_str())
                && pending.before.path == config.path
                && pending.restore_of.is_none();
            if same_preview && input.operation.is_none() {
                return json_value(pending);
            }
            return Err(providers::error(ConfigError::new(
                "conflict",
                "已有未完成的配置切换，请继续处理或撤销现有预览后再选择服务",
            )));
        }
        verify_snapshot(
            &store,
            &manager,
            &service.connection_catalog(&input.agent_id),
        )
        .map_err(providers::error)?;
        let model = service
            .models
            .iter()
            .find(|m| m.id == service.default_model_id)
            .ok_or_else(unavailable)?;
        let source = store
            .providers()
            .map_err(crate::error)?
            .into_iter()
            .find(|p| p.id == model.provider.id)
            .ok_or_else(unavailable)?;
        let draft = BindingDraft {
            operation: input.operation,
            agent_id: input.agent_id,
            expected_revision: input.expected_revision,
            provider_id: Some(source.id.clone()),
            expected_provider_revision: Some(source.revision),
            model: Some(model.provider.model.clone()),
        };
        json_value(
            crate::local_tokens::model_service(&state, &manager, &store, &draft, &service)
                .map_err(providers::error)?,
        )
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rebind {
    #[serde(default)]
    pub(crate) approval: Option<Approval>,
    pub binding_id: String,
    pub expected_generation: String,
    pub service_id: String,
    pub expected_service_revision: u64,
}
pub async fn rebind(State(state): State<AppState>, Json(input): Json<Rebind>) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| unavailable())?;
        let store = state.store.lock().map_err(|_| unavailable())?;
        let binding = store
            .dynamic_binding(&input.binding_id)
            .map_err(providers::error)?
            .ok_or_else(|| {
                providers::error(ConfigError::new("not_found", "固定网关入口不存在"))
            })?;
        connection::admit(&state,Channel::Service).map_err(providers::error)?;
        let receipt=local_agent_core::providers::files::hash(&serde_json::to_vec(&(&input.approval,&input.binding_id,&input.expected_generation,&input.service_id,input.expected_service_revision)).map_err(|_|unavailable())?);
        let replay=store.matches_route_receipt(&binding.id,&binding.target.id,&receipt).map_err(providers::error)?;
        if !replay && let Some(a) = &input.approval {
            connection::confirm(&state,&store,&manager,a,(&input.service_id,input.expected_service_revision),Effect::Route,Some((&input.binding_id,&input.expected_generation))).map_err(providers::error)?;
        }
        crate::gateway::dynamic::attached(&state, &manager, &binding).map_err(providers::error)?;
        let status = manager.status().map_err(providers::error)?;
        if status
            .transactions
            .iter()
            .any(|t| t.agent_id == binding.agent_id && t.state == "pending")
        {
            return Err(providers::error(ConfigError::new(
                "conflict",
                "已有未完成的配置切换，请先完成或撤销后再热切换",
            )));
        }
        let service = store
            .model_service(&input.service_id)
            .map_err(providers::error)?;
        if service.revision != input.expected_service_revision {
            return Err(providers::error(ConfigError::new(
                "conflict",
                "模型服务已改变，请重新读取",
            )));
        }
        let (attachment, updated_binding) = if replay {
            let saved=store.model_service_attachment(&binding.id).map_err(providers::error)?.filter(|a|a.service_id==service.id).ok_or_else(||providers::error(connection::changed()))?;
            (saved,binding)
        }else {
            verify_sources(&store,&service,&store.providers().map_err(crate::error)?).map_err(providers::error)?;
            let installed=store.model_service_attachment(&binding.id).map_err(providers::error)?;
            let default = service.models.iter().find(|m|m.id==service.default_model_id).ok_or_else(unavailable)?;
            let floor=connection::route_floor(installed.as_ref(),&default.capabilities);
            if !default.capabilities.covers(&floor) {
                return Err(providers::error(ConfigError::new("catalog_sync_required","目标服务能力低于客户端当前目录，请先同步目录")));
            }
            connection::check_evidence(&store,&manager,&service,&floor).map_err(providers::error)?;
            store.rebind_model_service_with_receipt(&binding.id,&input.expected_generation,&service,Some(&receipt)).map_err(providers::error)?
        };
        let directory_sync_required = if attachment.is_single_alias() {
            !connection::alias_window_current(&state, &manager, &updated_binding, &service)
        } else {
            attachment.installed.id != service.id
                || attachment.installed.name != service.name
                || attachment.installed.default_capabilities() != service.default_capabilities()
                || attachment
                    .installed
                    .models
                    .iter()
                    .map(|m| (&m.id, &m.name, &m.capabilities))
                    .collect::<Vec<_>>()
                    != service
                        .models
                        .iter()
                        .map(|m| (&m.id, &m.name, &m.capabilities))
                        .collect::<Vec<_>>()
        };
        Ok(Json(json!({
            "binding": updated_binding,
            "attachment": {
                "bindingId": attachment.binding_id,
                "serviceId": attachment.service_id,
                "installed": attachment.installed,
                "catalogMode": attachment.catalog_mode,
                "agentId": updated_binding.agent_id,
                "localEndpoint": crate::gateway::dynamic::configured_endpoint(&state, &updated_binding),
                "attached": true,
                "referenced": true,
                "configurationUnknown": false,
                "directorySyncRequired": directory_sync_required,
            },
            "hotSwitched": true,
            "directorySyncRequired": directory_sync_required,
        })))
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))?
}

pub(crate) fn ensure_enrollment(
    store: &local_agent_core::Store,
    manager: &local_agent_core::providers::ProviderManager,
    binding: &str,
) -> Result<bool, ConfigError> {
    if let Some(a) = store.model_service_attachment(binding)? {
        let service = store.model_service(&a.service_id)?;
        if service.version_id != a.installed.version_id {
            return Err(ConfigError::new(
                "conflict",
                "接入预览生成后模型服务已更新，请撤销旧预览并重新同步",
            ));
        }
        verify_snapshot(store, manager, &a.installed)?;
        return Ok(true);
    }
    Ok(false)
}

use local_agent_core::model_services::operations::VerifyMemberRequest as VerifyMember;
pub async fn verify_member(
    State(state): State<AppState>,
    Json(input): Json<VerifyMember>,
) -> ApiResult {
    let copy = state.clone();
    let expected = input.store_id;
    crate::blocking::run(move || {
        let store = copy.store.lock().map_err(|_| unavailable())?;
        store
            .require_model_service_store(&expected)
            .map_err(providers::error)
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))??;
    providers::verify_target(
        state,
        input.provider_id,
        providers::Verify {
            expected_revision: input.expected_revision,
            model: Some(input.model),
            upstream_account: input.upstream_account,
        },
        if input.catalog_only {
            providers::ProbeMode::LocalCatalog
        } else {
            providers::ProbeMode::Member
        },
    )
    .await
}

fn policy_publication_guard(
    state: &AppState,
    store: &local_agent_core::Store,
    service: &str,
    operation: Option<&OperationRequest>,
) -> Result<(), (axum::http::StatusCode, Json<Value>)> {
    let id = store
        .model_service_operation_store_id()
        .map_err(providers::error)?;
    state
        .plugins
        .policy_publication_guard(&id, service, operation)
        .map_err(|e| {
            providers::error(ConfigError::new(
                e.code,
                crate::plugin_host::external::message(e.code),
            ))
        })
}

pub(crate) fn routes() -> crate::routes::Routes {
    use crate::routes::Routes;
    use axum::routing::get;
    Routes::owned("builtin.model-services", &["/api/model-service"])
        .route("/api/model-services", get(list).put(save))
        .route(
            "/api/model-services/connection-plan",
            axum::routing::post(connection::plan),
        )
        .route(
            "/api/model-service-latency",
            axum::routing::post(crate::observation::model_latency::service),
        )
        .route(
            "/api/model-services/{id}/delete",
            axum::routing::post(delete),
        )
        .route(
            "/api/model-service-operations",
            axum::routing::post(commit_operation),
        )
        .recovery(
            "/api/model-service-operations/{id}",
            get(operation),
            axum::http::Method::GET,
        )
        .route(
            "/api/model-services/preview",
            axum::routing::post(preview::read).layer(axum::extract::DefaultBodyLimit::max(65_536)),
        )
        .route(
            "/api/model-services/routing-projects",
            get(routing_projects),
        )
        .route(
            "/api/model-service-members/verify",
            axum::routing::post(verify_member),
        )
        .route(
            "/api/model-service-connections",
            axum::routing::post(connect),
        )
        .route("/api/model-service-rebind", axum::routing::post(rebind))
}
