use super::{Forward, LocalCapacity, forward, process_clock, reject};
use crate::AppState;
use axum::{
    body::{Bytes, to_bytes},
    extract::{Path, Request, State},
    http::{HeaderMap, StatusCode, request::Parts},
    response::Response,
};
use std::time::Duration;

pub(super) type Permit = (
    Option<tokio::sync::OwnedSemaphorePermit>,
    Option<crate::lan::Admission>,
);

pub(super) struct IngressData {
    pub agent: String,
    pub client: Option<local_agent_core::observation::GatewayClient>,
    pub permit: Permit,
    pub parts: Parts,
    pub body: Bytes,
    pub parsed: serde_json::Value,
    pub classifier: Option<crate::observation::policy::intent::ClassifyRequest>,
    pub agent_product_id: Option<String>,
    pub clock: std::time::Instant,
    pub started_at: String,
    pub user_input: Option<local_agent_core::sessions::activity_input::UserInput>,
    pub requested_model: Option<String>,
    pub chat: bool,
    pub session_id: Option<String>,
}

fn secret_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

#[derive(serde::Deserialize)]
struct ClaudeSessionMetadata {
    session_id: String,
}

pub(super) fn native_session(
    agent: &str,
    headers: &HeaderMap,
    body: &serde_json::Value,
) -> Option<String> {
    let names: &[&str] = match agent {
        "opencode" => &[
            "x-opencode-session",
            "x-session-id",
            "x-session-affinity",
            "session_id",
            "x-local-agent-session-id",
        ],
        "claude" => &["session_id", "x-local-agent-session-id"],
        "codex" => &[
            // Codex uses session-id (with a hyphen) for cache affinity. Its
            // thread-id names the actual conversation, including for forks.
            "thread-id",
            "session_id",
            "x-codex-session-id",
            "x-local-agent-session-id",
        ],
        "hermes" => &[
            "x-hermes-session-id",
            "x-session-id",
            "session_id",
            "x-local-agent-session-id",
        ],
        // An authenticated plugin bridge can carry its own explicit session
        // header. Never synthesize one from the prompt or a request id.
        id if [crate::agent_connections::DSH_DESKTOP, crate::grok::PRODUCT]
            .iter()
            .any(|product| {
                product
                    .split_once(':')
                    .is_some_and(|(family, _)| family == id)
            }) =>
        {
            &["x-local-agent-session-id", "session_id", "x-session-id"]
        }
        _ => return None,
    };
    let normalize = |raw: &str| -> Option<String> {
        if agent == "opencode" {
            let suffix = raw.strip_prefix("ses_")?;
            (!suffix.is_empty()
                && suffix.len() <= 128
                && suffix.bytes().all(|b| b.is_ascii_alphanumeric()))
            .then(|| format!("opencode:{raw}"))
        } else if !matches!(agent, "claude" | "codex") {
            (!raw.is_empty()
                && raw.len() <= 128
                && raw
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
            .then(|| format!("{agent}:{raw}"))
        } else {
            uuid::Uuid::parse_str(raw)
                .ok()
                .map(|id| format!("{agent}:{id}"))
        }
    };
    // OpenCode 2.x sends the real session separately from cache affinity,
    // which can refer to a parent when the request is made in a fork.
    if agent == "opencode" && headers.contains_key("x-opencode-session-id") {
        let mut values = headers.get_all("x-opencode-session-id").iter();
        let session = normalize(values.next()?.to_str().ok()?)?;
        return values.next().is_none().then_some(session);
    }
    let mut session = None;
    for name in names {
        if headers.get_all(*name).iter().count() > 1 {
            return None;
        }
        if let Some(raw) = headers.get(*name) {
            let candidate = normalize(raw.to_str().ok()?)?;
            if session.as_ref().is_some_and(|old| old != &candidate) {
                return None;
            }
            session = Some(candidate);
        }
    }
    // Claude's structured metadata is a second explicit candidate, never a
    // fallback that overrides a conflicting header. Other families' metadata
    // and OpenCode parent / request IDs are not Session evidence.
    if agent == "claude"
        && let Some(user) = body["metadata"]["user_id"].as_str()
    {
        if user.len() > 4096 {
            return None;
        }
        if user.trim_start().starts_with('{') {
            let metadata = serde_json::from_str::<serde_json::Value>(user).ok()?;
            if metadata.get("session_id").is_none() {
                return session;
            }
            // Deriving a struct rejects duplicate Session fields in the embedded
            // JSON; a Value alone would silently select the final occurrence.
            let metadata = serde_json::from_str::<ClaudeSessionMetadata>(user).ok()?;
            let candidate = normalize(&metadata.session_id)?;
            if session.as_ref().is_some_and(|old| old != &candidate) {
                return None;
            }
            session = Some(candidate);
        }
    }
    session
}

pub async fn capture(
    State(state): State<AppState>,
    Path((agent, secret, path)): Path<(String, String, String)>,
    request: Request,
) -> Response {
    // Claude Code adds this exact flag to Messages. As in the managed gateway,
    // accept the flag locally without forwarding any client query string.
    if request.headers().get_all("host").iter().count() != 1
        || request.headers().get("host").and_then(|v| v.to_str().ok()) != Some(state.host.as_str())
        || request.headers().contains_key("origin")
        || request
            .uri()
            .query()
            .is_some_and(|q| agent != "claude" || path != "v1/messages" || q != "beta=true")
    {
        return reject(StatusCode::UNAUTHORIZED, "未授权的本地观测请求");
    }
    let binding = state
        .observation
        .bindings
        .lock()
        .ok()
        .and_then(|b| b.get(&agent).cloned())
        .filter(|b| b.enabled && secret_eq(&b.secret, &secret));
    let Some(binding) = binding else {
        return reject(
            StatusCode::UNAUTHORIZED,
            "观测入口未启用或已更新，请使用最新启动入口",
        );
    };
    let expected = if binding.provider.protocol == "messages" {
        "v1/messages"
    } else {
        "v1/responses"
    };
    if path != expected || request.method() != axum::http::Method::POST {
        return reject(StatusCode::NOT_FOUND, "此入口仅支持对应协议的模型请求");
    }
    let protocol = binding.provider.protocol.clone();
    forward(
        state,
        Forward {
            diagnostic_connection: Some(format!("legacy:{agent}:{}", binding.revision)),
            agent_product_id: Some(
                if agent == "claude" {
                    "claude-code-cli"
                } else {
                    "codex-cli"
                }
                .into(),
            ),
            provider: binding.provider,
            agent,
            revision: binding.revision,
            client_protocol: protocol,
            credential: None,
            managed: false,
            models: vec![],
        },
        request,
    )
    .await
}

pub(super) async fn parse_ingress(
    state: &AppState,
    binding: &mut Forward,
    request: Request,
) -> Result<IngressData, Response> {
    let agent = binding.agent.clone();
    let admission = request.extensions().get::<crate::lan::Admission>().cloned();
    let local_permit = if admission.is_none() {
        match state.observation.capacity.clone().try_acquire_owned() {
            Ok(permit) => Some(permit),
            Err(_) => {
                let mut response = reject(
                    StatusCode::TOO_MANY_REQUESTS,
                    "当前本机请求过多，请稍后重试",
                );
                response.extensions_mut().insert(LocalCapacity);
                return Err(response);
            }
        }
    } else {
        None
    };
    let client = admission.as_ref().map(|a| a.client.clone());
    let permit = (local_permit, admission);
    let (mut parts, body) = request.into_parts();
    let classifier = parts
        .extensions
        .get::<crate::observation::policy::intent::ClassifyRequest>()
        .cloned();
    let agent_product_id = if agent == "codex" {
        if ["originator", "user-agent"].into_iter().any(|name| {
            parts.headers.get_all(name).iter().count() > 1
                || parts.headers.get(name).is_some_and(|v| v.to_str().is_err())
        }) {
            None
        } else {
            local_agent_core::agents::codex_request_product(
                binding.agent_product_id.as_deref(),
                parts
                    .headers
                    .get("originator")
                    .and_then(|v| v.to_str().ok()),
                parts
                    .headers
                    .get("user-agent")
                    .and_then(|v| v.to_str().ok()),
            )
        }
    } else if agent == "opencode" {
        crate::plugin_host::opencode::request_product(&state.readonly.host, &parts.headers)
    } else {
        binding.agent_product_id.clone()
    };
    if parts.headers.get("content-encoding").is_some() {
        return Err(reject(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "暂不支持压缩请求体",
        ));
    }
    let body = match tokio::time::timeout(Duration::from_secs(30), to_bytes(body, 32 * 1024 * 1024))
        .await
    {
        Ok(Ok(bytes)) => bytes,
        Err(_) => {
            return Err(reject(
                StatusCode::REQUEST_TIMEOUT,
                "请求体读取超时，请重新发起请求",
            ));
        }
        Ok(Err(_)) => {
            return Err(reject(
                StatusCode::PAYLOAD_TOO_LARGE,
                "模型请求超出 32 MiB 读取限制",
            ));
        }
    };
    let _ = process_clock();
    let clock = std::time::Instant::now();
    let started_at = chrono::Utc::now().to_rfc3339();
    let parsed: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return Err(reject(StatusCode::BAD_REQUEST, "模型请求必须为 JSON")),
    };
    if parsed["background"] == true {
        return Err(reject(
            StatusCode::BAD_REQUEST,
            "当前观测入口不支持后台响应模式",
        ));
    }
    let organization = parts.extensions.get::<crate::task_memory::Organization>();
    let user_input = (classifier.is_none() && organization.is_none())
        .then(|| local_agent_core::sessions::activity_input::request(&parsed))
        .flatten()
        .map(
            |text| local_agent_core::sessions::activity_input::UserInput {
                text,
                at: started_at.clone(),
            },
        );
    let requested_model = parsed["model"].as_str().map(crate::observation::label);
    if binding.managed && !binding.models.is_empty() {
        let Some(model) = parsed["model"].as_str().and_then(|requested| {
            binding.models.iter().find(|model| {
                if binding.agent_product_id.as_deref() == Some("claude-code-desktop") {
                    local_agent_core::providers::claude_desktop_model_id(
                        &binding.provider.id,
                        model,
                    ) == requested
                } else {
                    model.as_str() == requested
                }
            })
        }) else {
            return Err(reject(
                StatusCode::BAD_REQUEST,
                "请选择此 Provider 分组已发布的模型；未知或未启用模型不会转发",
            ));
        };
        binding.provider.model = model.into();
    }
    let chat = binding.client_protocol == "chat-completions"
        && parts
            .extensions
            .get::<local_agent_core::routing::chat::SendFence>()
            .is_some();
    let session = if let Some(internal) = organization {
        Some(internal.session.clone())
    } else if chat {
        match crate::observation::dynamic_turn::chat_session(&parts.headers) {
            Ok(session) => session,
            Err(message) => return Err(reject(StatusCode::BAD_REQUEST, message)),
        }
    } else {
        native_session(&agent, &parts.headers, &parsed)
    };
    let session_id = session.map(|session| {
        client
            .as_ref()
            .map_or_else(|| session.clone(), |c| format!("lan:{}:{session}", c.id))
    });
    if parts
        .extensions
        .get::<crate::workbench::Delivery>()
        .is_none()
        && let Some(d) = crate::workbench::delivery(
            state,
            &agent,
            session_id.as_deref(),
            requested_model.as_deref(),
        )
        .map_err(|e| reject(StatusCode::CONFLICT, e))?
    {
        parts.extensions.insert(d);
    }
    Ok(IngressData {
        agent,
        client,
        permit,
        parts,
        body,
        parsed,
        classifier,
        agent_product_id,
        clock,
        started_at,
        user_input,
        requested_model,
        chat,
        session_id,
    })
}
