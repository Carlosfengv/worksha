use super::{
    Audience, Failure, SESSION_LIFETIME, busy, denied, failure, hold_response, login_required,
    model_unavailable, plugin_error, require_plugin, verified_account, verify_login, with_store,
};
use crate::{
    AppState,
    gateway::dynamic::Context,
    observation::proxy::{Forward, forward},
};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use local_agent_core::{
    Store,
    iam::{Account, PLUGIN_ID, Role, member_gateway::MODEL_PREFIX},
    observation::GatewayClient,
    routing::ALIAS,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, time::Duration};

pub(crate) const MODEL_KEY_PREFIX: &str = "iam_model_";
const MODEL_SERVICES: &str = "builtin.model-services";

pub(crate) fn routes() -> crate::routes::Routes {
    crate::routes::Routes::gateway(PLUGIN_ID, &["/iam/v1/"])
        .route(
            "/iam/v1/auth/login",
            post(login).layer(DefaultBodyLimit::max(8192)),
        )
        .route("/iam/v1/catalog", get(catalog))
}

fn require_transport(
    state: &AppState,
    headers: &HeaderMap,
    peer: SocketAddr,
) -> Result<(), Failure> {
    let lan = &state.gateway.lan;
    if !lan.member_enabled() || !peer.ip().is_loopback() {
        return Err(failure(
            StatusCode::NOT_FOUND,
            "not_found",
            "成员网关入口未启用",
        ));
    }
    let host = lan.config.as_ref().map(|config| config.listen.to_string());
    if headers.contains_key(header::ORIGIN)
        || headers.get_all(header::HOST).iter().count() != 1
        || headers.get(header::HOST).and_then(|v| v.to_str().ok()) != host.as_deref()
    {
        return Err(denied());
    }
    require_plugin(state)
}

fn digest(headers: &HeaderMap, audience: Audience) -> Result<[u8; 32], Failure> {
    if audience == Audience::MemberCatalog && !headers.contains_key(header::AUTHORIZATION) {
        return Err(login_required());
    }
    let token = crate::gateway::chat::token(headers).ok_or_else(login_required)?;
    let valid = token
        .strip_prefix(audience.prefix())
        .is_some_and(|secret| secret.len() == 64 && secret.bytes().all(|b| b.is_ascii_hexdigit()));
    if valid {
        Ok(Sha256::digest(token.as_bytes()).into())
    } else {
        Err(login_required())
    }
}

fn as_member(account: Account) -> Result<Account, Failure> {
    if account.role == Role::Member {
        Ok(account)
    } else {
        Err(denied())
    }
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    username: String,
    password: String,
}

async fn login(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(input): Json<Login>,
) -> Result<Response, Failure> {
    require_transport(&state, &headers, peer)?;
    let (id, revision) = verify_login(&state, input.username, input.password).await?;
    let _gate = state.iam.write_gate().await?;
    let iam = state.iam.clone();
    with_store(&state, move |store| {
        let account = as_member(verified_account(store, &id, revision)?)?;
        let [session, gateway_key] = iam.create_sessions(&account, [Audience::MemberCatalog, Audience::MemberMessages])?;
        Ok(no_store(Json(json!({
            "account": {"id":account.id,"displayName":account.display_name},
            "session":session.as_str(),"gatewayKey":gateway_key.as_str(),"expiresIn":SESSION_LIFETIME.as_secs(),
        })).into_response()))
    }).await
}

async fn catalog(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    require_transport(&state, &headers, peer)?;
    let session = digest(&headers, Audience::MemberCatalog)?;
    let gate = state
        .iam
        .gate
        .clone()
        .try_read_owned()
        .map_err(|_| busy())?;
    let permit = model_intake(&state)?;
    let iam = state.iam.clone();
    let services = with_store(&state, move |store| {
        let account =
            as_member(iam.authenticate_for(store, Some(session), Audience::MemberCatalog)?)?;
        store
            .iam_member_catalog(&account.id, chrono::Utc::now())
            .map_err(plugin_error)
    })
    .await?;
    Ok(no_store(hold_response(
        Json(json!({"services":services})),
        (gate, permit),
    )))
}

fn model_intake(state: &AppState) -> Result<crate::plugin_host::intake::Permit, Failure> {
    if !crate::plugin_host::features::active(state, MODEL_SERVICES) {
        return Err(model_unavailable());
    }
    state
        .readonly
        .intake
        .acquire_for(Some(MODEL_SERVICES))
        .ok_or_else(model_unavailable)
}

fn route_error(error: local_agent_core::plugin::PluginError) -> Failure {
    if error.code == "not_found" {
        denied()
    } else {
        plugin_error(error)
    }
}

/// Rechecked under the same StoreWriter lock as the budget reservation and
/// send transition. Expiry, relogin, account changes and grants can be updated
/// while an earlier response body is streaming.
#[derive(Clone)]
pub(crate) struct SendFence {
    credential: [u8; 32],
    service_id: String,
    binding_id: String,
    pub(crate) public_model: String,
}

impl SendFence {
    pub(crate) fn check(&self, state: &AppState, store: &Store) -> Result<(), Failure> {
        let account = as_member(state.iam.authenticate_for(
            store,
            Some(self.credential),
            Audience::MemberMessages,
        )?)?;
        let (binding, _) = store
            .iam_member_route(&account.id, &self.service_id)
            .map_err(route_error)?;
        if binding.id != self.binding_id {
            return Err(denied());
        }
        Ok(())
    }
}

fn bad_request(message: &str) -> Failure {
    failure(StatusCode::BAD_REQUEST, "invalid_request", message)
}

pub(crate) async fn messages(state: AppState, peer: SocketAddr, request: Request) -> Response {
    match forward_messages(state, peer, request).await {
        Ok(reply) => reply,
        Err(error) => no_store(error.into_response()),
    }
}

async fn forward_messages(
    state: AppState,
    peer: SocketAddr,
    request: Request,
) -> Result<Response, Failure> {
    require_transport(&state, request.headers(), peer)?;
    if request
        .uri()
        .query()
        .is_some_and(|query| query != "beta=true")
    {
        return Err(bad_request("成员 Messages 入口的查询参数无效"));
    }
    if request.headers().contains_key(header::CONTENT_ENCODING) {
        return Err(failure(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "invalid_encoding",
            "请选择未压缩的 JSON 请求体",
        ));
    }
    let credential = digest(request.headers(), Audience::MemberMessages)?;
    let iam = state.iam.clone();
    let account = with_store(&state, move |store| {
        as_member(iam.authenticate_for(store, Some(credential), Audience::MemberMessages)?)
    })
    .await?;
    let model_permit = model_intake(&state)?;
    let iam_permit = state
        .readonly
        .intake
        .acquire_for(Some(PLUGIN_ID))
        .ok_or_else(busy)?;
    let admission = state
        .gateway
        .lan
        .member_admit(GatewayClient {
            id: format!("iam:{}", account.id),
            name: account.display_name,
            peer: peer.ip().to_string(),
        })
        .ok_or_else(|| {
            failure(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "成员网关并发已满",
            )
        })?;
    let (mut parts, body) = request.into_parts();
    let body = tokio::time::timeout(Duration::from_secs(30), to_bytes(body, 32 * 1024 * 1024))
        .await
        .map_err(|_| {
            failure(
                StatusCode::REQUEST_TIMEOUT,
                "request_timeout",
                "请求体读取超时",
            )
        })?
        .map_err(|_| {
            failure(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_too_large",
                "请求体超过 32 MiB",
            )
        })?;
    let mut parsed: Value =
        serde_json::from_slice(&body).map_err(|_| bad_request("模型请求必须为 JSON"))?;
    let public_model = parsed["model"]
        .as_str()
        .ok_or_else(|| bad_request("请选择成员目录中的模型服务"))?
        .to_owned();
    let service_id = public_model
        .strip_prefix(MODEL_PREFIX)
        .filter(|id| uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == *id))
        .ok_or_else(|| bad_request("请选择成员目录中的模型服务"))?
        .to_owned();
    let service_lookup = service_id.clone();
    let iam = state.iam.clone();
    let (binding, service) = with_store(&state, move |store| {
        let account =
            as_member(iam.authenticate_for(store, Some(credential), Audience::MemberMessages)?)?;
        store
            .iam_member_route(&account.id, &service_lookup)
            .map_err(route_error)
    })
    .await?;
    let archive = state
        .gateway
        .route_archive
        .clone()
        .try_read_owned()
        .map_err(|_| busy())?;
    let record_reply = crate::observation::proxy::record_member_ingress(
        &state,
        format!("member:{}:{}", admission.client.id, binding.id),
        &mut parts,
        &parsed,
    );
    parsed["model"] = json!(ALIAS);
    parts.headers.remove(header::AUTHORIZATION);
    parts.headers.remove("x-api-key");
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.extensions.insert(admission);
    parts.extensions.insert(SendFence {
        credential,
        service_id,
        binding_id: binding.id.clone(),
        public_model,
    });
    let provider = binding.target.provider.clone();
    parts.extensions.insert(Context {
        binding,
        service: Some(service),
    });
    let request = Request::from_parts(
        parts,
        Body::from(serde_json::to_vec(&parsed).map_err(|_| bad_request("模型请求编码失败"))?),
    );
    let mut reply = forward(
        state,
        Forward {
            diagnostic_connection: None,
            agent_product_id: None,
            provider,
            agent: "claude".into(),
            revision: 1,
            client_protocol: "messages".into(),
            credential: None,
            managed: true,
            models: vec![],
        },
        request,
    )
    .await;
    let status = reply.status();
    if !status.is_success() {
        let (kind, message) = match status {
            StatusCode::TOO_MANY_REQUESTS => ("rate_limit_error", "已达到模型服务额度或容量上限"),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                ("permission_error", "当前凭据或模型服务授权无效")
            }
            code if code.is_client_error() => ("invalid_request_error", "模型服务无法接受此请求"),
            _ => ("api_error", "模型服务暂未能完成请求"),
        };
        return Ok(record_reply(no_store(
            (
                status,
                Json(json!({"type":"error","error":{"type":kind,"message":message}})),
            )
                .into_response(),
        )));
    }
    let content_type = reply.headers().get(header::CONTENT_TYPE).cloned();
    reply.headers_mut().clear();
    if let Some(content_type) = content_type {
        reply
            .headers_mut()
            .insert(header::CONTENT_TYPE, content_type);
    }
    Ok(record_reply(no_store(hold_response(
        reply,
        (archive, iam_permit, model_permit),
    ))))
}
