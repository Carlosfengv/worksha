use crate::{
    ApiResult, AppState,
    plugin_host::external::{self, ConnectionAccess},
};
use axum::{Json, extract::State};
use local_agent_core::{
    Provider,
    model_services::{Capabilities, ModelService},
    providers::{fingerprint, select_model},
    routing::{self, Binding},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};
use uuid::Uuid;

mod bridge;
mod journal;
use bridge::{Profile, Selection, Status};
pub(crate) use journal::Journal;

type Result<T> = external::Result<T>;
use external::fail;

const REVIEW_TTL_MS: i64 = 5 * 60 * 1_000;
const SOURCE_GATE_WAIT: Duration = Duration::from_secs(2);
pub(crate) const DSH_DESKTOP: &str = "net.worksha.dsh-desktop:desktop";
const ACCOUNT_PROVIDER: &str = "deepseek-account";
const ACCOUNT_NAME: &str = "DeepSeek 官方账号";

pub(crate) fn binding_authorized(plugins: &external::Manager, binding: &Binding) -> bool {
    routing::agent_connection_digest(&binding.agent_id, &binding.scope).is_some_and(|digest| {
        plugins
            .agent_connection_access(&binding.agent_id, None)
            .is_ok_and(|access| access.digest == digest && access.grant.is_some())
    })
}

pub(crate) fn publish_bundled_dsh(agents: &mut Vec<Value>) {
    use local_agent_core::plugin::full::{AGENT_CONNECTION, Manifest};
    let manifest: Manifest = serde_json::from_str(include_str!(
        "../../../sdk/plugins/examples/dsh-desktop/package/manifest.json"
    ))
    .expect("bundled DSH manifest");
    if let Some(agent) = agents.iter_mut().find(|agent| agent["id"] == DSH_DESKTOP) {
        agent["connectionAdapter"] = json!(AGENT_CONNECTION);
        return;
    }
    let source_id = manifest.source_id();
    let name = &manifest
        .source
        .as_ref()
        .expect("DSH source manifest")
        .products[0]
        .display_name;
    agents.push(json!({
        "id":DSH_DESKTOP,"configId":DSH_DESKTOP,"family":manifest.id,"name":name,
        "pluginId":manifest.id,"sourceId":source_id,"connectionAdapter":AGENT_CONNECTION,
        "capabilities":manifest.capabilities,"readonly":true,"found":false,
        "connected":false,"location":null,
    }));
}

pub(crate) async fn dsh_snapshot(state: &AppState) -> crate::connections::Connection {
    snapshot(state, DSH_DESKTOP).await
}

pub(crate) async fn grok_snapshot(state: &AppState) -> Option<crate::connections::Connection> {
    let id = crate::grok::PRODUCT;
    state
        .plugins
        .agent_connection_access(id, None)
        .ok()
        .filter(|access| access.grok && access.grant.is_some())?;
    Some(snapshot(state, id).await)
}

async fn snapshot(state: &AppState, id: &str) -> crate::connections::Connection {
    let active = state.observation.fresh_active_counts();
    let mut connection = crate::connections::Connection {
        agent_id: id.into(),
        mode: "unknown",
        config_state: "unavailable".into(),
        config_override: None,
        provider_name: String::new(),
        model: None,
        endpoint: None,
        reason: None,
        active_requests: active.get(id).copied().unwrap_or(0),
        active_by_product: active,
        provider_id: None,
        binding_id: None,
    };
    let response = tokio::time::timeout(Duration::from_millis(350), read_status(state, id)).await;
    match response {
        Ok(Ok(value)) if value["state"] == "authorized" && value["readError"].is_null() => {
            let target = &value["currentTarget"];
            let selected = &value["selected"];
            connection.mode = match target["kind"].as_str() {
                Some("provider" | "service") => "gateway",
                Some("account") => "official_login",
                _ if selected["provider"]
                    .as_str()
                    .is_some_and(|provider| !provider.starts_with("local-agent-")) =>
                {
                    "direct"
                }
                _ => "unknown",
            };
            connection.config_state = if selected.is_null() {
                "absent"
            } else {
                "ready"
            }
            .into();
            connection.provider_name = target["name"]
                .as_str()
                .or(selected["provider"].as_str())
                .unwrap_or_default()
                .into();
            connection.model = target["model"]
                .as_str()
                .or(selected["model"].as_str())
                .map(String::from);
            connection.provider_id = value["providerId"].as_str().map(String::from);
            connection.binding_id = value["bindingId"].as_str().map(String::from);
        }
        Ok(Ok(value)) => {
            connection.reason = Some(
                value["readError"]
                    .as_str()
                    .unwrap_or(if value["bridgePresent"] == false {
                        if id == DSH_DESKTOP {
                            "请启动 DeepSeek Harness 并启用模型连接桥接。"
                        } else {
                            "未找到本机客户端配置目录。"
                        }
                    } else {
                        "切换模型时授权访问客户端配置。"
                    })
                    .into(),
            );
        }
        Ok(Err(error)) => connection.reason = Some(external::message(error.code).into()),
        Err(_) => connection.reason = Some("模型连接回读超时。".into()),
    }
    connection
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    agent_id: String,
    action: Action,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Action {
    Status,
    Authorize {
        #[serde(default)]
        remember: bool,
    },
    Revoke,
    Preview {
        target: Target,
    },
    AccountModels,
    PreviewAccount {
        model: String,
    },
    Apply {
        review_id: String,
    },
    Check {
        review_id: String,
    },
    Restore {
        review_id: String,
    },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Target {
    Provider {
        id: String,
        model: String,
        expected_revision: Option<u64>,
    },
    Service {
        id: String,
        expected_revision: Option<u64>,
    },
}

#[derive(Clone)]
struct Destination {
    provider: Provider,
    service: Option<ModelService>,
}
impl Destination {
    fn version(&self) -> String {
        self.service
            .as_ref()
            .map_or_else(|| fingerprint(&self.provider), |s| s.version_id.clone())
    }

    fn display_target(&self, selected_model: &str) -> Option<Value> {
        if let Some(service) = &self.service {
            let model = service.models.iter().find(|model| {
                if selected_model == routing::ALIAS {
                    model.id == service.default_model_id
                } else {
                    model.alias() == selected_model
                }
            })?;
            Some(json!({"kind":"service","name":service.name,"model":model.name}))
        } else if selected_model == routing::ALIAS {
            Some(json!({"kind":"provider","name":self.provider.name,"model":self.provider.model}))
        } else {
            None
        }
    }

    fn profile(&self, id: Uuid, endpoint: String) -> Profile {
        let (name, default_model, models) = if let Some(service) = &self.service {
            (
                service.name.clone(),
                routing::ALIAS.to_owned(),
                std::iter::once({
                    let common = service.default_capabilities();
                    bridge::Model {
                        id: routing::ALIAS.to_owned(),
                        name: format!("{} · 默认", service.name),
                        context_window: common.context_window,
                        max_output_tokens: common.max_output_tokens,
                    }
                })
                .chain(service.models.iter().map(|model| bridge::Model {
                    id: model.alias(),
                    name: model.name.clone(),
                    context_window: model.capabilities.context_window,
                    max_output_tokens: model.capabilities.max_output_tokens,
                }))
                .collect(),
            )
        } else {
            let model = routing::ALIAS.to_owned();
            let defaults = Capabilities::default();
            (
                self.provider.name.clone(),
                model.clone(),
                vec![bridge::Model {
                    id: model,
                    name: self.provider.model.clone(),
                    context_window: defaults.context_window,
                    max_output_tokens: defaults.max_output_tokens,
                }],
            )
        };
        Profile {
            route: format!("local-agent-{}", id.simple()),
            endpoint,
            name,
            default_model,
            models,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Review {
    created: i64,
    agent: String,
    access: ConnectionAccess,
    before: Status,
    change: ReviewChange,
    stage: Stage,
}
#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Stage {
    Preview,
    Applying,
    Applied,
    Restoring,
    Restored,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum ReviewChange {
    Gateway {
        target: Target,
        target_version: String,
        profile: Profile,
    },
    Account {
        model: String,
        version: String,
    },
}
pub(crate) type Reviews = BTreeMap<String, Review>;

impl Review {
    fn reviewable(&self) -> bool {
        matches!(
            self.stage,
            Stage::Applying | Stage::Applied | Stage::Restoring
        ) || (0..REVIEW_TTL_MS).contains(
            &chrono::Utc::now()
                .timestamp_millis()
                .saturating_sub(self.created),
        )
    }

    fn pending(&self) -> bool {
        matches!(self.stage, Stage::Applying | Stage::Restoring)
    }

    fn recovery(&self, id: &str) -> Value {
        let mut value = json!({"reviewId":id,"before":self.before.selected});
        if matches!(self.change, ReviewChange::Account { .. }) {
            value["kind"] = json!("account");
        }
        value
    }
}

fn access(state: &AppState, agent: &str, change: Option<bool>) -> Result<ConnectionAccess> {
    state.plugins.agent_connection_access(agent, change)
}

fn authorized(state: &AppState, agent: &str) -> Result<ConnectionAccess> {
    let access = access(state, agent, None)?;
    if access.grant.is_none() {
        return Err(fail("permission_denied"));
    }
    Ok(access)
}

fn destination(state: &AppState, target: &Target) -> Result<Destination> {
    use crate::agent_adapters::connection::{Channel, admit};
    admit(
        state,
        if matches!(target, Target::Service { .. }) {
            Channel::Service
        } else {
            Channel::Bridge
        },
    )
    .map_err(|_| fail("plugin_disabled"))?;
    let manager = state.providers.lock().map_err(|_| fail("unavailable"))?;
    let store = state.store.lock().map_err(|_| fail("unavailable"))?;
    let (provider, service) = match target {
        Target::Provider {
            id,
            model,
            expected_revision,
        } => {
            let source = store
                .providers()
                .map_err(|_| fail("unavailable"))?
                .into_iter()
                .find(|p| &p.id == id)
                .ok_or(fail("not_found"))?;
            if expected_revision.is_some_and(|revision| revision != source.revision) {
                return Err(fail("stale_snapshot"));
            }
            let selected = select_model(&source, Some(model)).map_err(|_| fail("invalid_input"))?;
            manager
                .require_verification(&selected)
                .map_err(|_| fail("connection_unverified"))?;
            (selected, None)
        }
        Target::Service {
            id,
            expected_revision,
        } => {
            let service = store.model_service(id).map_err(|_| fail("not_found"))?;
            if expected_revision.is_some_and(|revision| revision != service.revision) {
                return Err(fail("stale_snapshot"));
            }
            crate::model_services::verify_snapshot(&store, &manager, &service)
                .map_err(|_| fail("connection_unverified"))?;
            let model = service
                .models
                .iter()
                .find(|m| m.id == service.default_model_id)
                .ok_or(fail("invalid_record"))?;
            (model.provider.clone(), Some(service))
        }
    };
    Ok(Destination { provider, service })
}

fn reply(status: &Status, profile: Option<&Profile>) -> Value {
    json!({
        "state": "authorized",
        "selected": status.selected,
        "configured": profile.is_some_and(|p| status.matches(p)),
        "selectedTarget": profile.is_some_and(|p| status.selected.as_ref() == Some(&p.selection())),
    })
}

fn account_selected(status: &Status, model: &str) -> bool {
    status.selected.as_ref().is_some_and(|selection| {
        selection.provider == ACCOUNT_PROVIDER
            && selection.model == model
            && selection.reasoning_effort.is_none()
    })
}

fn account_reply(status: &Status, model: &str) -> Value {
    let mut value = reply(status, None);
    let selected = account_selected(status, model);
    value["configured"] = json!(selected);
    value["selectedTarget"] = json!(selected);
    value
}

async fn describe(
    state: &AppState,
    agent: &str,
    grant: &ConnectionAccess,
    status: &Status,
) -> Result<Value> {
    let mut value = reply(status, None);
    value["remembered"] = json!(grant.remembered);
    let reviews = matching_reviews(state, agent, grant)?;
    publish_pending(&mut value, &reviews);
    let Some(selected) = &status.selected else {
        return Ok(value);
    };
    if agent == DSH_DESKTOP && selected.provider == ACCOUNT_PROVIDER {
        value["currentTarget"] =
            json!({"kind":"account","name":ACCOUNT_NAME,"model":selected.model});
        if let Some((id, review)) = reviews.iter().filter(|(_, review)| {
            review.stage == Stage::Applied
                && review.before.instance == status.instance
                && review.before.selected.as_ref() != Some(selected)
                && matches!(&review.change, ReviewChange::Account { model, .. } if account_selected(status, model))
        }).max_by_key(|(_, review)| review.created)
            && review.before.selected.is_some()
        {
            value["recovery"] = review.recovery(id);
        }
        return Ok(value);
    }
    let Some(id) = selected
        .provider
        .strip_prefix("local-agent-")
        .and_then(|route| Uuid::parse_str(route).ok())
    else {
        return Ok(value);
    };
    let target = {
        let store = state.store.lock().map_err(|_| fail("unavailable"))?;
        let Some(binding) = store
            .dynamic_binding(&id.to_string())
            .map_err(|_| fail("unavailable"))?
        else {
            return Ok(value);
        };
        if binding.agent_id != agent
            || routing::agent_connection_digest(agent, &binding.scope)
                != Some(grant.digest.as_str())
        {
            return Ok(value);
        }
        let service = store
            .model_service_attachment(&binding.id)
            .map_err(|_| fail("unavailable"))?
            .map(|attachment| attachment.installed);
        Destination {
            provider: binding.target.provider,
            service,
        }
    };
    let profile = target.profile(id, format!("http://{}/gateway/{id}", state.gateway.host));
    if selected.provider != profile.route {
        return Ok(value);
    }
    let current = bridge::read(grant, Some(&profile.route)).await?;
    if &access(state, agent, None)? != grant
        || current.instance != status.instance
        || current.selected != status.selected
    {
        return Err(fail("stale_snapshot"));
    }
    if !current.matches(&profile) {
        return Ok(value);
    }
    value["configured"] = json!(true);
    if let Some(display) = target.display_target(&selected.model) {
        value["currentTarget"] = display;
        if target.service.is_none() {
            value["providerId"] = json!(target.provider.id);
        }
        value["bindingId"] = json!(id.to_string());
    }
    if let Some(review) = reviews.get(&id.to_string())
        && review.stage == Stage::Applied
        && review.before.selected.is_some()
    {
        value["recovery"] = review.recovery(&id.to_string());
    }
    Ok(value)
}

fn publish_pending(value: &mut Value, reviews: &Reviews) {
    if let Some((id, review)) = reviews
        .iter()
        .filter(|(_, review)| review.pending())
        .max_by_key(|(_, review)| review.created)
    {
        value["pending"] = review.recovery(id);
        value["pending"]["operation"] = json!(if review.stage == Stage::Restoring {
            "restore"
        } else {
            "apply"
        });
    }
}

fn get_review(
    state: &AppState,
    id: Uuid,
    agent: &str,
    current: &ConnectionAccess,
) -> Result<Review> {
    matching_reviews(state, agent, current)?
        .remove(&id.to_string())
        .ok_or(fail("stale_snapshot"))
}

pub(crate) fn visit_reviews(
    state: &AppState,
    mut visit: impl FnMut(&str, &str, &str),
) -> Result<()> {
    let mut collect = |reviews: &Reviews| {
        for (id, review) in reviews {
            let status = match review.stage {
                Stage::Preview if review.reviewable() => "pending",
                Stage::Applying | Stage::Restoring => "needsReview",
                Stage::Applied => "managed",
                Stage::Preview | Stage::Restored => "historical",
            };
            visit(id, &review.agent, status);
        }
    };
    {
        let reviews = state
            .plugins
            .connection_reviews
            .lock()
            .map_err(|_| fail("unavailable"))?;
        collect(&reviews);
    }
    state.plugins.dsh_connection_journal()?.visit(collect)
}

fn matching_reviews(state: &AppState, agent: &str, access: &ConnectionAccess) -> Result<Reviews> {
    let mut reviews = if access.remembered {
        state
            .plugins
            .dsh_connection_journal()?
            .reviews(access.grant.as_deref())?
    } else {
        state
            .plugins
            .connection_reviews
            .lock()
            .map_err(|_| fail("unavailable"))?
            .clone()
    };
    reviews.retain(|_, review| {
        review.agent == agent && &review.access == access && review.reviewable()
    });
    Ok(reviews)
}

fn edit_reviews<T>(
    state: &AppState,
    access: &ConnectionAccess,
    edit: impl FnOnce(&mut Reviews) -> Result<T>,
) -> Result<T> {
    if access.remembered {
        state
            .plugins
            .dsh_connection_journal()?
            .edit_reviews(access.grant.as_deref(), edit)
    } else {
        let mut reviews = state
            .plugins
            .connection_reviews
            .lock()
            .map_err(|_| fail("unavailable"))?;
        edit(&mut reviews)
    }
}

fn connection_binding(state: &AppState, id: Uuid) -> Result<Option<Binding>> {
    state
        .store
        .lock()
        .map_err(|_| fail("unavailable"))?
        .dynamic_binding(&id.to_string())
        .map_err(|_| fail("unavailable"))
}

fn store_binding(
    state: &AppState,
    id: Uuid,
    review: &Review,
    target: &Destination,
) -> Result<Binding> {
    let id = id.to_string();
    let token = zeroize::Zeroizing::new(format!(
        "{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    ));
    state
        .credentials
        .set(&id, token.as_bytes())
        .map_err(|_| fail("credential_unavailable"))?;
    let binding = state
        .store
        .lock()
        .map_err(|_| fail("unavailable"))
        .and_then(|store| {
            store
                .create_agent_connection(
                    &id,
                    &review.agent,
                    &format!(
                        "{}{}",
                        routing::AGENT_CONNECTION_SCOPE,
                        review.access.digest
                    ),
                    &target.provider,
                    target.service.as_ref(),
                )
                .map_err(|_| fail("conflict"))
        });
    if binding.is_err() {
        let _ = state.credentials.delete(&id);
    }
    binding
}

fn discard(state: &AppState, binding: &Binding) -> bool {
    let removed = state
        .store
        .lock()
        .ok()
        .is_some_and(|s| s.discard_agent_connection(binding).is_ok());
    if removed {
        let _ = state.credentials.delete(&binding.credential_ref);
    }
    removed
}

fn retire(state: &AppState, binding: &Binding) -> Result<()> {
    state
        .store
        .lock()
        .map_err(|_| fail("unavailable"))?
        .revoke_agent_connection(binding)
        .map_err(|_| fail("conflict"))?;
    let _ = state.credentials.delete(&binding.credential_ref);
    Ok(())
}

fn remember_review(
    state: &AppState,
    id: Uuid,
    access: &ConnectionAccess,
    stage: Stage,
) -> Result<()> {
    edit_reviews(state, access, |reviews| {
        let review = reviews
            .get_mut(&id.to_string())
            .ok_or(fail("stale_snapshot"))?;
        if &review.access != access {
            return Err(fail("grant_revoked"));
        }
        review.stage = stage;
        review.created = chrono::Utc::now().timestamp_millis();
        Ok(())
    })
}

fn save_review(state: &AppState, id: Uuid, review: Review) -> Result<()> {
    edit_reviews(state, &review.access.clone(), |reviews| {
        reviews.retain(|_, review| review.reviewable());
        if reviews.len() >= 64 {
            let oldest = reviews
                .iter()
                .filter(|(_, review)| matches!(review.stage, Stage::Applied | Stage::Restored))
                .min_by_key(|(_, review)| review.created)
                .map(|(id, _)| id.clone())
                .ok_or(fail("resource_limit"))?;
            reviews.remove(&oldest);
        }
        reviews.insert(id.to_string(), review);
        Ok(())
    })
}

async fn wait_for_source(
    state: &AppState,
    agent: &str,
) -> Result<tokio::sync::OwnedMutexGuard<()>> {
    let gate = state.plugins.agent_connection_source_gate(agent)?;
    tokio::time::timeout(SOURCE_GATE_WAIT, gate.lock_owned())
        .await
        .map_err(|_| fail("busy"))
}

async fn apply(state: &AppState, id: Uuid, review: &Review) -> Result<Value> {
    if review.stage != Stage::Preview {
        return Err(fail("connection_result_unknown"));
    }
    let (target, target_version, profile) = match &review.change {
        ReviewChange::Gateway {
            target,
            target_version,
            profile,
        } => (target, target_version, profile),
        ReviewChange::Account { model, version } => {
            remember_review(state, id, &review.access, Stage::Applying)?;
            let after = match bridge::select_account(&review.access, &review.before, model, version)
                .await
            {
                Ok(after) => after,
                Err(error) => {
                    if known_rejection(&error) {
                        remember_review(state, id, &review.access, Stage::Preview)?;
                    }
                    return Err(error);
                }
            };
            if authorized(state, &review.agent)? != review.access {
                return Err(fail("grant_revoked"));
            }
            if !account_selected(&after, model) || after.instance != review.before.instance {
                return Err(fail("connection_result_unknown"));
            }
            remember_review(state, id, &review.access, Stage::Applied)?;
            return Ok(account_reply(&after, model));
        }
    };
    if connection_binding(state, id)?.is_some() {
        return Err(fail("connection_result_unknown"));
    }
    let current = bridge::read(&review.access, Some(&profile.route)).await?;
    if current.instance != review.before.instance
        || current.revision != review.before.revision
        || current.selected != review.before.selected
        || current.route.is_some()
    {
        return Err(fail("stale_snapshot"));
    }
    let target = destination(state, target)?;
    if target.version() != *target_version || authorized(state, &review.agent)? != review.access {
        return Err(fail("stale_snapshot"));
    }
    remember_review(state, id, &review.access, Stage::Applying)?;
    let binding = match store_binding(state, id, review, &target) {
        Ok(binding) => binding,
        Err(error) => {
            remember_review(state, id, &review.access, Stage::Preview)?;
            return Err(error);
        }
    };
    let token = match state.credentials.get(&binding.credential_ref) {
        Ok(token) => token,
        Err(_) => {
            if discard(state, &binding) {
                remember_review(state, id, &review.access, Stage::Preview)?;
            }
            return Err(fail("credential_unavailable"));
        }
    };
    let token = std::str::from_utf8(&token).map_err(|_| fail("credential_unavailable"))?;
    let lock_dir = state.plugins.gateway_lock_dir();
    let result = bridge::apply(&review.access, &lock_dir, &review.before, profile, token).await;
    if let Err(error) = result {
        if known_rejection(&error) && discard(state, &binding) {
            remember_review(state, id, &review.access, Stage::Preview)?;
        }
        return Err(error);
    }
    let after = result?;
    if authorized(state, &review.agent)? != review.access {
        return Err(fail("grant_revoked"));
    }
    if !after.matches(profile) || after.selected.as_ref() != Some(&profile.selection()) {
        return Err(fail("connection_result_unknown"));
    }
    remember_review(state, id, &review.access, Stage::Applied)?;
    Ok(reply(&after, Some(profile)))
}

fn known_rejection(error: &external::Error) -> bool {
    matches!(
        error.code,
        "stale_snapshot"
            | "invalid_input"
            | "permission_denied"
            | "bridge_unavailable"
            | "busy"
            | "account_unsupported"
    )
}

async fn operation(state: &AppState, request: Request) -> Result<Value> {
    if matches!(
        &request.action,
        Action::Authorize { .. }
            | Action::Preview { .. }
            | Action::PreviewAccount { .. }
            | Action::Apply { .. }
    ) {
        use crate::agent_adapters::connection::{Channel, admit};
        admit(state, Channel::Bridge).map_err(|_| fail("permission_denied"))?;
    }
    let agent = request.agent_id;
    let gate = state.plugins.agent_connection_gate(&agent)?;
    let _guard = gate.try_lock_owned().map_err(|_| fail("busy"))?;
    match request.action {
        Action::Status => read_status(state, &agent).await,
        Action::Authorize { remember } => {
            let available = access(state, &agent, None)?;
            let status = bridge::read(&available, None).await?;
            let _source = wait_for_source(state, &agent).await?;
            if access(state, &agent, None)? != available {
                return Err(fail("grant_revoked"));
            }
            if remember && agent == DSH_DESKTOP {
                state
                    .plugins
                    .dsh_connection_journal()?
                    .authorize(&available)?;
            } else {
                access(state, &agent, Some(true))?;
            }
            Ok(reply(&status, None))
        }
        Action::Revoke => {
            let _source = wait_for_source(state, &agent).await?;
            access(state, &agent, None)?;
            let retired = state
                .store
                .lock()
                .map_err(|_| fail("unavailable"))?
                .revoke_agent_connections(&agent)
                .map_err(|_| fail("unavailable"))?;
            access(state, &agent, Some(false))?;
            for reference in retired {
                let _ = state.credentials.delete(&reference);
            }
            if let Ok(mut reviews) = state.plugins.connection_reviews.lock() {
                reviews.retain(|_, review| review.agent != agent);
            }
            Ok(json!({"state":"authorization-required"}))
        }
        Action::Preview { target } => {
            let access = authorized(state, &agent)?;
            let id = Uuid::new_v4();
            let selected = destination(state, &target)?;
            let profile =
                selected.profile(id, format!("http://{}/gateway/{id}", state.gateway.host));
            let before = bridge::read(&access, Some(&profile.route)).await?;
            if before.route.is_some() || authorized(state, &agent)? != access {
                return Err(fail("stale_snapshot"));
            }
            let response = json!({
                "reviewId": id.to_string(),
                "before": before.selected,
                "targetName": profile.name,
                "models": profile.models.iter().map(|m| &m.name).collect::<Vec<_>>(),
                "scope": "new-sessions",
            });
            save_review(
                state,
                id,
                Review {
                    created: chrono::Utc::now().timestamp_millis(),
                    agent,
                    access,
                    before,
                    change: ReviewChange::Gateway {
                        target,
                        target_version: selected.version(),
                        profile,
                    },
                    stage: Stage::Preview,
                },
            )?;
            Ok(response)
        }
        Action::AccountModels | Action::PreviewAccount { .. } => {
            if agent != DSH_DESKTOP {
                return Err(fail("unsupported"));
            }
            let access = authorized(state, &agent)?;
            let mut before = bridge::account_models(&access).await?;
            if authorized(state, &agent)? != access {
                return Err(fail("grant_revoked"));
            }
            let catalog = before.account.take().ok_or(fail("account_unsupported"))?;
            let Action::PreviewAccount { model } = request.action else {
                return Ok(json!({"signedIn":catalog.signed_in,"models":catalog.models}));
            };
            if !catalog.signed_in {
                return Err(fail("account_signed_out"));
            }
            let entry = catalog
                .models
                .iter()
                .find(|entry| entry.id == model)
                .ok_or(fail("stale_snapshot"))?;
            let id = Uuid::new_v4();
            let response = json!({"reviewId":id.to_string(),"before":before.selected,
                "targetName":ACCOUNT_NAME,"models":[entry.name],"scope":"new-sessions"});
            let version = catalog.version;
            save_review(
                state,
                id,
                Review {
                    created: chrono::Utc::now().timestamp_millis(),
                    agent,
                    access,
                    before,
                    change: ReviewChange::Account { model, version },
                    stage: Stage::Preview,
                },
            )?;
            Ok(response)
        }
        Action::Apply { review_id } => {
            let review_id = Uuid::parse_str(&review_id).map_err(|_| fail("invalid_input"))?;
            let _source = wait_for_source(state, &agent).await?;
            let review = get_review(state, review_id, &agent, &authorized(state, &agent)?)?;
            apply(state, review_id, &review).await
        }
        Action::Check { review_id } => {
            let review_id = Uuid::parse_str(&review_id).map_err(|_| fail("invalid_input"))?;
            let _source = wait_for_source(state, &agent).await?;
            let review = get_review(state, review_id, &agent, &authorized(state, &agent)?)?;
            let profile = match &review.change {
                ReviewChange::Gateway { profile, .. } => Some(profile),
                ReviewChange::Account { .. } => None,
            };
            let status = bridge::read(
                &review.access,
                profile.map(|profile| profile.route.as_str()),
            )
            .await?;
            if authorized(state, &agent)? != review.access {
                return Err(fail("grant_revoked"));
            }
            if let ReviewChange::Account { model, .. } = &review.change {
                if status.instance != review.before.instance {
                    return Err(fail("stale_snapshot"));
                }
                let stage = if account_selected(&status, model) {
                    Stage::Applied
                } else if status.selected == review.before.selected {
                    Stage::Restored
                } else {
                    return Err(fail("connection_result_unknown"));
                };
                if stage != review.stage {
                    remember_review(state, review_id, &review.access, stage)?;
                }
                return Ok(account_reply(&status, model));
            }
            let profile = profile.ok_or(fail("invalid_record"))?;
            if status.route.is_none()
                && let Some(binding) = connection_binding(state, review_id)?
                && routing::agent_connection_digest(&binding.agent_id, &binding.scope).is_some()
                && (review.stage == Stage::Applied || !discard(state, &binding))
            {
                retire(state, &binding)?;
            }
            if status.route.is_none() && status.selected == review.before.selected {
                if review.stage != Stage::Restored {
                    remember_review(state, review_id, &review.access, Stage::Restored)?;
                }
            } else if status.matches(profile)
                && status.selected.as_ref() == Some(&profile.selection())
                && review.stage != Stage::Applied
            {
                remember_review(state, review_id, &review.access, Stage::Applied)?;
            }
            Ok(reply(&status, Some(profile)))
        }
        Action::Restore { review_id } => {
            let review_id = Uuid::parse_str(&review_id).map_err(|_| fail("invalid_input"))?;
            let _source = wait_for_source(state, &agent).await?;
            let review = get_review(state, review_id, &agent, &authorized(state, &agent)?)?;
            let previous: &Selection =
                review.before.selected.as_ref().ok_or(fail("unsupported"))?;
            if !matches!(
                review.stage,
                Stage::Applied | Stage::Applying | Stage::Restoring
            ) {
                return Err(fail("stale_snapshot"));
            }
            let profile = match &review.change {
                ReviewChange::Gateway { profile, .. } => profile,
                ReviewChange::Account { model, .. } => {
                    remember_review(state, review_id, &review.access, Stage::Restoring)?;
                    let result = bridge::restore_account(
                        &review.access,
                        &review.before.instance,
                        model,
                        previous,
                    )
                    .await;
                    let status = restore_result(state, review_id, &review, result)?;
                    if status.selected.as_ref() != Some(previous)
                        || status.instance != review.before.instance
                    {
                        return Err(fail("connection_result_unknown"));
                    }
                    remember_review(state, review_id, &review.access, Stage::Restored)?;
                    return Ok(reply(&status, None));
                }
            };
            let binding = connection_binding(state, review_id)?.ok_or(fail("not_found"))?;
            if routing::agent_connection_digest(&binding.agent_id, &binding.scope)
                != Some(review.access.digest.as_str())
            {
                return Err(fail("stale_snapshot"));
            }
            remember_review(state, review_id, &review.access, Stage::Restoring)?;
            let lock_dir = state.plugins.gateway_lock_dir();
            let result = bridge::restore(&review.access, &lock_dir, profile, previous).await;
            let status = restore_result(state, review_id, &review, result)?;
            if status.route.is_some() || status.selected.as_ref() != Some(previous) {
                return Err(fail("connection_result_unknown"));
            }
            retire(state, &binding)?;
            remember_review(state, review_id, &review.access, Stage::Restored)?;
            Ok(reply(&status, None))
        }
    }
}

async fn read_status(state: &AppState, agent: &str) -> Result<Value> {
    let access = access(state, agent, None)?;
    if access.grant.is_none() {
        return Ok(json!({
            "state":"authorization-required",
            "bridgePresent": bridge::is_present(&access),
            "canRemember": agent == DSH_DESKTOP
        }));
    }
    let status = bridge::read(&access, None).await;
    if access != state.plugins.agent_connection_access(agent, None)? {
        return Err(fail("grant_revoked"));
    }
    match status {
        Ok(status) => describe(state, agent, &access, &status).await,
        Err(error) => {
            let mut value = json!({
                "state":"authorized","selected":null,"configured":false,"selectedTarget":false,
                "remembered":access.remembered,"readError":external::message(error.code),
            });
            publish_pending(&mut value, &matching_reviews(state, agent, &access)?);
            Ok(value)
        }
    }
}

fn restore_result(
    state: &AppState,
    id: Uuid,
    review: &Review,
    result: Result<Status>,
) -> Result<Status> {
    if let Err(error) = &result
        && known_rejection(error)
        && review.stage != Stage::Restoring
    {
        remember_review(state, id, &review.access, review.stage)?;
    }
    result
}

pub(crate) async fn handle(
    State(state): State<AppState>,
    Json(request): Json<Request>,
) -> ApiResult {
    if request.agent_id.len() > 200 {
        return external::api::response(Err(fail("invalid_input")));
    }
    // Do not cancel a confirmed mutation when the UI leaves the page.
    let result = tokio::spawn(async move { operation(&state, request).await })
        .await
        .unwrap_or_else(|_| Err(fail("connection_result_unknown")));
    external::api::response(result)
}

pub(crate) fn gateway_routes() -> crate::routes::Routes {
    use crate::routes::Routes;
    Routes::gateway("builtin.agents", &[])
        .route("/api/agents/model-connection", axum::routing::post(handle))
}

pub(crate) fn routes() -> crate::routes::Routes {
    use crate::routes::Routes;
    use crate::{gateway, sessions};
    use axum::routing::get;
    Routes::owned("builtin.agents", &["/api/agents/"])
        .route(
            "/api/agents/budget-warnings",
            get(gateway::budget::warnings).post(gateway::budget::notified),
        )
        .route(
            "/api/agents/connections",
            get(crate::agent_adapters::connection::get)
                .post(crate::agent_adapters::connection::lifecycle::preview_archive),
        )
        .route("/api/agents/budgets", get(gateway::budget::bindings))
        .route(
            "/api/agents/budgets/{binding}",
            get(gateway::budget::view).put(gateway::budget::save),
        )
        .route(
            "/api/agents/budget-review",
            axum::routing::post(gateway::budget::review),
        )
        .route(
            "/api/agents/budget-attempt/{id}",
            get(gateway::budget::attempt),
        )
        .route("/api/agents/local-connections", get(gateway::chat::list))
        .route(
            "/api/agents/local-connections/prepare",
            axum::routing::post(gateway::chat::prepare),
        )
        .route(
            "/api/agents/local-connections/operation",
            axum::routing::post(gateway::chat::operation),
        )
        .route(
            "/api/agents/local-connections/finish",
            axum::routing::post(gateway::chat::finish),
        )
        .route("/api/agents/{id}/memory", get(sessions::memory))
}
