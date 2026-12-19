use super::{
    Actor, Connection, Failure, LocalScope, MODEL_PREFIX, PublishedService, busy, failure,
    local_scope,
};
use crate::{AppState, json_value, providers};
use axum::{
    Extension, Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use local_agent_core::{
    Provider,
    iam::Role,
    model_services::Capabilities,
    providers::{
        BindingDraft,
        credential_scope::IdentityV3,
        files::hash,
        local_tokens::{IAM_CLIENT_PROVIDER_PREFIX, Purpose},
    },
};
use serde::Deserialize;
use std::{sync::atomic::Ordering, time::Instant};
use tokio::sync::{OwnedMutexGuard, OwnedRwLockReadGuard};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Prepare {
    operation: IdentityV3,
    agent_id: Option<String>,
    expected_revision: String,
    binding_target_id: String,
    model: String,
}

fn disconnected() -> Failure {
    failure(
        StatusCode::UNAUTHORIZED,
        "iam_client_disconnected",
        "请登录此绑定对应的 Host 成员账号",
    )
}

fn changed() -> Failure {
    failure(
        StatusCode::CONFLICT,
        "iam_client_service_changed",
        "远端服务已更改或撤回授权，请刷新目录",
    )
}

impl Connection {
    pub(super) fn binding_target_id(&self, service_id: &str) -> String {
        let key = format!("{}\0{}\0{service_id}", self.origin, self.account_id);
        format!("{IAM_CLIENT_PROVIDER_PREFIX}{}", hash(key.as_bytes()))
    }

    fn matches(&self, provider: &Provider) -> bool {
        self.tokens.is_some()
            && Instant::now() < self.expires
            && provider
                .model
                .strip_prefix(MODEL_PREFIX)
                .is_some_and(|service| self.binding_target_id(service) == provider.id)
    }

    fn descriptor(&self, state: &AppState, service: PublishedService) -> (Provider, Capabilities) {
        (
            Provider {
                id: self.binding_target_id(&service.id),
                name: format!("IAM 网关 · {}", service.name),
                vendor: "custom".into(),
                protocol: "messages".into(),
                // Existing native config transactions use a credential-free source
                // snapshot. The actual origin is resolved from the member session.
                endpoint: format!("http://{}", state.gateway.host),
                model: service.model,
                models: vec![],
                disabled_models: vec![],
                model_catalog: None,
                configured: true,
                credential_ref: None,
                credential_label: None,
                revision: 1,
                category: "local".into(),
            },
            service.capabilities,
        )
    }
}

pub(crate) struct Approval {
    _connection: OwnedMutexGuard<Option<Connection>>,
}

async fn verify(
    state: &AppState,
    scope: LocalScope,
    target_id: &str,
    model: &str,
) -> Result<(Provider, Capabilities, Approval), Failure> {
    let mut active = state
        .iam
        .client
        .active
        .clone()
        .try_lock_owned()
        .map_err(|_| busy())?;
    let connection = active
        .as_mut()
        .filter(|connection| connection.scope == scope)
        .ok_or_else(disconnected)?;
    let catalog = connection.catalog().await.ok_or_else(|| {
        if connection.tokens.is_none() {
            disconnected()
        } else {
            failure(
                StatusCode::BAD_GATEWAY,
                "iam_client_unavailable",
                "暂时无法核查远端目录，请重试",
            )
        }
    })?;
    let service = catalog
        .services
        .into_iter()
        .find(|service| service.model == model)
        .ok_or_else(changed)?;
    let (provider, capabilities) = connection.descriptor(state, service);
    if provider.id != target_id {
        return Err(changed());
    }
    Ok((
        provider,
        capabilities,
        Approval {
            _connection: active,
        },
    ))
}

pub(crate) async fn verify_apply(
    state: &AppState,
    actor: Option<Extension<Actor>>,
    headers: &HeaderMap,
    provider: &Provider,
) -> Result<(Provider, Capabilities, Approval), Failure> {
    verify(
        state,
        local_scope(actor, headers)?,
        &provider.id,
        &provider.model,
    )
    .await
}

pub(crate) async fn prepare(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    headers: HeaderMap,
    Json(input): Json<Prepare>,
) -> crate::ApiResult {
    let agent_id = input.agent_id.unwrap_or_else(|| "claude".into());
    if !crate::agent_adapters::connection::supports_team(&agent_id) {
        return Err(failure(
            StatusCode::BAD_REQUEST,
            "iam_client_agent",
            "成员服务支持 Claude Code 和 OpenCode",
        ));
    }
    let (provider, capabilities, approval) = verify(
        &state,
        local_scope(actor, &headers)?,
        &input.binding_target_id,
        &input.model,
    )
    .await?;
    let draft = BindingDraft {
        operation: Some(input.operation),
        agent_id,
        expected_revision: input.expected_revision,
        provider_id: Some(provider.id.clone()),
        expected_provider_revision: Some(provider.revision),
        model: Some(provider.model.clone()),
    };
    crate::blocking::run(move || {
        let _approval = approval;
        let manager = state.providers.lock().map_err(|_| busy())?;
        let store = state.store.lock().map_err(|_| busy())?;
        use crate::agent_adapters::connection::{Channel, admit};
        admit(&state, Channel::Member).map_err(providers::error)?;
        if let Some(preview) =
            crate::local_tokens::replay_draft(&manager, &store, &draft, Purpose::IamClient)
                .map_err(providers::error)?
        {
            return json_value(preview);
        }
        crate::local_tokens::available(&manager, &draft.agent_id).map_err(providers::error)?;
        let request = manager
            .new_iam_client_request(&store, &draft, &provider, capabilities)
            .map_err(providers::error)?;
        let mut session = manager
            .begin_local_token(&store, request)
            .map_err(providers::error)?;
        json_value(
            crate::local_tokens::execute(&state, &manager, &store, &mut session)
                .map_err(providers::error)?,
        )
    })
    .await
    .map_err(|error| providers::error(crate::blocking::config_error(error)))?
}

#[derive(Clone)]
pub(crate) struct SendTarget {
    generation: Uuid,
    binding_id: String,
    agent_id: String,
}

impl SendTarget {
    pub(crate) async fn resolve(
        state: &AppState,
        provider: &mut Provider,
        binding_id: String,
        agent_id: &str,
    ) -> Result<Self, Failure> {
        let active = state.iam.client.active.lock().await;
        let connection = active
            .as_ref()
            .filter(|connection| connection.matches(provider))
            .ok_or_else(disconnected)?;
        provider.endpoint = connection.origin.to_string();
        Ok(Self {
            generation: connection.generation,
            binding_id,
            agent_id: agent_id.into(),
        })
    }

    pub(crate) async fn authorize(&self, state: &AppState) -> Result<SendAuthorization, Failure> {
        let gate = state
            .iam
            .gate
            .clone()
            .try_read_owned()
            .map_err(|_| busy())?;
        let active = state.iam.client.active.clone().lock_owned().await;
        let connection = active
            .as_ref()
            .filter(|connection| {
                connection.generation == self.generation && Instant::now() < connection.expires
            })
            .ok_or_else(disconnected)?;
        let tokens = connection.tokens.as_ref().ok_or_else(disconnected)?;
        let scope = connection.scope;
        let path_suffix = if self.agent_id == "opencode" {
            "/v1"
        } else {
            ""
        };
        let expected_endpoint = format!(
            "http://{}/gateway/{}{}",
            state.gateway.host, self.binding_id, path_suffix
        );
        let agent_id = self.agent_id.clone();
        let copy = state.clone();
        crate::blocking::run(move || {
            let manager = copy.providers.lock().map_err(|_| busy())?;
            if !manager.inspect_configs().iter().any(|config| {
                config.agent_id == agent_id
                    && config.error.is_none()
                    && config.endpoint.as_deref() == Some(expected_endpoint.as_str())
            }) {
                return Err(failure(
                    StatusCode::FORBIDDEN,
                    "iam_client_inactive",
                    "此绑定尚未应用或已恢复配置",
                ));
            }
            drop(manager);
            if copy.iam.enabled.load(Ordering::Acquire) {
                let store = copy.store.lock().map_err(|_| busy())?;
                if copy.iam.authenticate(&store, scope)?.role != Role::Owner {
                    return Err(disconnected());
                }
            } else if scope.is_some() {
                return Err(disconnected());
            }
            Ok(())
        })
        .await
        .map_err(|_| busy())??;
        Ok(SendAuthorization {
            http: connection.http.clone(),
            key: tokens.gateway.clone(),
            _connection: active,
            _gate: gate,
        })
    }
}

pub(crate) struct SendAuthorization {
    pub(crate) http: reqwest::Client,
    pub(crate) key: Zeroizing<String>,
    _connection: OwnedMutexGuard<Option<Connection>>,
    _gate: OwnedRwLockReadGuard<()>,
}
