//! Host-owned admission and execution for new connections and legacy receipts.
use crate::{ApiResult, AppState, gateway::dynamic, providers};
use axum::{Json, extract::State};
use local_agent_core::{
    Store,
    agents::builtin_directory,
    model_services::{
        Capabilities, ModelService, ServiceAttachment, operations::VerifyMemberRequest,
    },
    providers::{ConfigError, ProviderManager, files},
    routing::Binding,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod inventory;
pub(crate) mod lifecycle;
pub(crate) use inventory::get;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Channel {
    Fixed,
    Dynamic,
    Service,
    Bridge,
    Member,
    Local,
    Launcher,
    Lan,
    JsonFile,
}

/// All new grants and destination changes go through this gate *in addition*
/// to the domain's own receipt, grant and identity validation. Revocation
/// and readback never depend on the availability of an upstream service.
pub(crate) fn admit(state: &AppState, channel: Channel) -> Result<(), ConfigError> {
    use Channel::*;
    let active = |id| crate::plugin_host::features::active(state, id);
    providers::ensure_write_enabled(state)?;
    if matches!(channel, Fixed | Dynamic | Service | Bridge | Local | Member)
        && !active("builtin.agents")
    {
        return Err(ConfigError::new(
            "plugin_disabled",
            "Agent 接入已停用，原有记录仍保留",
        ));
    }
    if matches!(channel, Service | Local) && !active("builtin.model-services") {
        return Err(ConfigError::new(
            "plugin_disabled",
            "模型服务已停用，原有记录仍保留",
        ));
    }
    if channel == Lan && state.gateway.lan.config.is_none() {
        return Err(ConfigError::new("unsupported", "局域网网关未启用"));
    }
    Ok(())
}

/// A launcher changes only a child process. Team bindings use the member Messages gateway.
pub(crate) fn supports_team(agent: &str) -> bool {
    super::native(agent).is_ok_and(|a| a.supports_member())
}
pub(crate) fn launcher_protocol(agent: &str) -> Option<&'static str> {
    super::native(agent)
        .ok()
        .filter(|a| a.supports_launcher())?
        .protocol()
}
pub(crate) fn check_native(agent: &str) -> Result<(), ConfigError> {
    crate::providers::require_supported(agent)
}

fn unavailable() -> ConfigError {
    ConfigError::new("service_unavailable", "无法核对接入状态，请重新读取")
}
pub(crate) fn changed() -> ConfigError {
    ConfigError::new("conflict", "接入范围、配置或目标已改变，请重新选择服务")
}
fn needs_verification() -> ConfigError {
    ConfigError::new(
        "verification_required",
        "目标模型没有通过可用性验证，已保留原连接。请重新验证或选择其他服务。",
    )
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Intent {
    pub agent_id: String,
    pub store_id: String,
    pub service_id: String,
    pub expected_service_revision: u64,
    pub expected_revision: String,
    #[serde(default)]
    pub sync: bool,
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Approval {
    pub intent: Intent,
    digest: String,
    expires_at: i64,
}
#[derive(Serialize, PartialEq, Eq, Debug, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Effect {
    Unchanged,
    Route,
    Configure,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Plan {
    approval: Approval,
    effect: Effect,
    products: Vec<String>,
    protocol: &'static str,
    client_version: Option<String>,
    capabilities: Capabilities,
    limited_catalog: bool,
    binding_id: Option<String>,
    generation: Option<String>,
    verification: Vec<VerifyMemberRequest>,
    availability: Availability,
    warnings: Vec<String>,
}

mod availability;
use availability::{Availability, review};
pub(crate) use availability::{Recovery, catalog_availability, check_evidence, record_probe};

/// A hot switch from a direct slot does not install a service catalog. Its
/// static client limit can still be the original 32K even after a republish.
/// Only require a preview when the new window actually needs a file update.
pub(crate) fn alias_window_current(
    state: &AppState,
    manager: &ProviderManager,
    binding: &Binding,
    service: &ModelService,
) -> bool {
    let agent = binding.agent_id.as_str();
    let window = service.default_capabilities().context_window;
    if !matches!(agent, "claude" | "opencode" | "hermes" | "codex")
        || (window <= Capabilities::default().context_window
            && window == Capabilities::common(&service.models).context_window)
    {
        return true;
    }
    let slot = ServiceAttachment {
        binding_id: binding.id.clone(),
        service_id: service.id.clone(),
        installed: service.clone(),
        catalog_mode: "single_alias".into(),
        previous_endpoint: None,
        previous_codex_endpoints: vec![],
    };
    if agent == "codex" {
        return manager
            .codex_catalog_current(&crate::gateway::codex_catalog::service_catalog_bytes(&slot));
    }
    manager.service_window_current(agent, &dynamic::client(state, binding), &slot)
}

/// The published maximum is a routing ceiling. Admission must check the
/// capability floor actually installed in the client instead.
pub(crate) fn route_floor(
    attachment: Option<&ServiceAttachment>,
    default: &Capabilities,
) -> Capabilities {
    attachment.filter(|a| !a.is_single_alias()).map_or_else(
        || default.clone(),
        |a| Capabilities::common(&a.installed.models),
    )
}

fn compute(
    state: &AppState,
    store: &Store,
    manager: &ProviderManager,
    intent: &Intent,
    expires_at: i64,
) -> Result<Plan, ConfigError> {
    admit(state, Channel::Service)?;
    let agent = &intent.agent_id;
    let format = super::native(agent)?;
    let client_version = providers::supported_version(agent)?;
    let service = store.model_service(&intent.service_id)?;
    if store.database_id()? != intent.store_id
        || service.revision != intent.expected_service_revision
    {
        return Err(changed());
    }
    let status = manager.status()?;
    let config = status
        .configs
        .iter()
        .find(|c| c.agent_id == *agent)
        .ok_or_else(changed)?;
    if config.revision.as_ref() != Some(&intent.expected_revision) || config.error.is_some() {
        return Err(changed());
    }
    if status
        .transactions
        .iter()
        .any(|t| t.agent_id == *agent && t.state == "pending")
    {
        return Err(ConfigError::new("conflict", "请先继续或撤销上一次配置预览"));
    }
    let products = builtin_directory()
        .products()
        .iter()
        .filter(|p| p.config_id == *agent)
        .map(|p| p.id.clone())
        .collect::<Vec<_>>();
    if products.is_empty() {
        return Err(changed());
    }
    let bindings = store.dynamic_bindings()?;
    let active = bindings.iter().find(|b| {
        b.agent_id == *agent
            && b.scope == config.path
            && config.endpoint.as_deref() == Some(&dynamic::configured_endpoint(state, b))
    });
    let attachment = active
        .map(|b| store.model_service_attachment(&b.id))
        .transpose()?
        .flatten();
    let catalog = service.connection_catalog(agent);
    let mut caps = catalog.default_capabilities();
    let default = service
        .models
        .iter()
        .find(|m| m.id == service.default_model_id)
        .ok_or_else(unavailable)?;
    let mut effect = Effect::Configure;
    // Explicit sync can repair a changed catalog, or upgrade single-alias
    // clients. A byte-identical full installation needs no new token.
    let exact_install = intent.sync
        && attachment.as_ref().is_some_and(|a| {
            !a.is_single_alias()
                && status.transactions.iter().any(|t| {
                    t.agent_id == *agent
                        && t.routing.as_ref().is_some_and(|r| r.id == a.binding_id)
                        && manager.applied_preview_current(t)
                })
        });
    if let Some(binding) = active
        && (!intent.sync || exact_install)
    {
        let installed = attachment.as_ref().filter(|a| !a.is_single_alias());
        let required = installed.map(|a| Capabilities::common(&a.installed.models));
        if attachment.as_ref().is_some_and(|a| {
            a.service_id == service.id
                && if a.is_single_alias() {
                    alias_window_current(state, manager, binding, &service)
                } else {
                    a.installed.version_id == service.version_id
                        && a.installed.models.len() == catalog.models.len()
                        && manager.service_window_current(
                            agent,
                            &dynamic::client(state, binding),
                            a,
                        )
                        && (agent != "codex"
                            || manager.codex_catalog_current(
                                &crate::gateway::codex_catalog::service_catalog_bytes(a),
                            ))
                }
        }) {
            effect = Effect::Unchanged;
            if attachment.as_ref().is_some_and(|a| a.is_single_alias()) {
                caps = default.capabilities.clone();
                caps.context_window = service.default_capabilities().context_window;
            }
        } else if !intent.sync
            && required
                .as_ref()
                .is_none_or(|c| default.capabilities.covers(c))
            && attachment
                .as_ref()
                .is_none_or(|a| a.service_id != service.id)
            // A full catalog already has a checked compatibility floor.
            // Only direct and single-alias slots lack that contract.
            && (installed.is_some() || alias_window_current(state, manager, binding, &service))
        {
            effect = Effect::Route;
            caps = required.unwrap_or_else(|| default.capabilities.clone());
            caps.context_window = service.default_capabilities().context_window;
        }
    }
    let mut warnings = config.warnings.clone();
    if matches!(agent.as_str(), "claude" | "claude-desktop") && caps.context_window <= 32_000 {
        warnings.push(
            "当前服务的窗口较小，项目说明与工具可能占满首轮。请选用已发布的大窗口服务。".into(),
        );
    }
    if agent == "hermes" && caps.context_window < 64_000 {
        warnings.push("当前服务低于 64K，请核对该 Hermes 实例的实际容量。".into());
    }
    let binding_id = active.map(|b| b.id.clone());
    let generation = active.map(|b| b.generation.clone());
    let protocol = format.protocol().ok_or_else(unavailable)?;
    let (availability, verification) = {
        crate::model_services::verify_sources(
            store,
            &service,
            &store.providers().map_err(|_| unavailable())?,
        )?;
        let (target, floor) = if effect == Effect::Route {
            (
                &service,
                route_floor(attachment.as_ref(), &default.capabilities),
            )
        } else {
            (&catalog, Capabilities::common(&catalog.models))
        };
        let (availability, mut verify) = review(store, manager, target, &floor)?;
        if effect != Effect::Unchanged && !availability.usable() && verify.is_empty() {
            return Err(needs_verification());
        }
        if effect == Effect::Unchanged && (!availability.usable() || !verify.is_empty()) {
            warnings
                .push("原配置已保留，部分验证已过期或未通过。请在模型服务中核查可用性。".into());
            verify.clear();
        }
        (availability, verify)
    };
    let scope = manager.local_token_protocol(store)?;
    if scope.pending.iter().any(|op| op.request.agent_id == *agent) {
        return Err(ConfigError::new("conflict", "请先核查上一次本机入口操作"));
    }
    let digest = files::hash(
        &serde_json::to_vec(&(
            1u8,
            intent,
            &config.path,
            &products,
            &service.version_id,
            &scope.namespace_id,
            &client_version,
            protocol,
            effect,
            &binding_id,
            &generation,
            &caps,
            &warnings,
            expires_at,
        ))
        .map_err(|_| unavailable())?,
    );
    Ok(Plan {
        approval: Approval {
            intent: intent.clone(),
            digest,
            expires_at,
        },
        effect,
        products,
        protocol,
        client_version,
        capabilities: caps,
        limited_catalog: effect == Effect::Configure
            && service.models.len() != catalog.models.len(),
        binding_id,
        generation,
        verification,
        availability,
        warnings,
    })
}

pub(crate) fn confirm(
    state: &AppState,
    store: &Store,
    manager: &ProviderManager,
    approval: &Approval,
    target: (&str, u64),
    effect: Effect,
    binding: Option<(&str, &str)>,
) -> Result<(), ConfigError> {
    let now = chrono::Utc::now().timestamp();
    if approval.expires_at <= now
        || approval.expires_at > now + 300
        || approval.intent.service_id != target.0
        || approval.intent.expected_service_revision != target.1
    {
        return Err(changed());
    }
    let current = compute(state, store, manager, &approval.intent, approval.expires_at)?;
    if current.effect != effect
        || current.approval.digest != approval.digest
        || (effect == Effect::Route
            && current
                .binding_id
                .as_deref()
                .zip(current.generation.as_deref())
                != binding)
    {
        return Err(changed());
    }
    if !current.verification.is_empty() {
        return Err(needs_verification());
    }
    Ok(())
}

pub(crate) async fn plan(State(state): State<AppState>, Json(input): Json<Intent>) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state
            .providers
            .lock()
            .map_err(|_| providers::error(unavailable()))?;
        let store = state
            .store
            .lock()
            .map_err(|_| providers::error(unavailable()))?;
        crate::json_value(
            compute(
                &state,
                &store,
                &manager,
                &input,
                chrono::Utc::now().timestamp() + 300,
            )
            .map_err(providers::error)?,
        )
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))?
}
