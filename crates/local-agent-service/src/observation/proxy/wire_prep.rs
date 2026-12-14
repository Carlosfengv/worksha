use super::{Forward, ingress::IngressData, reject};
use crate::AppState;
use axum::{http::StatusCode, response::Response};
use local_agent_core::domain::protocol::{Open, Opened, ProtocolAdapter};

pub(super) struct PreparedWire {
    pub minimax_plan: bool,
    pub codex_client: bool,
    pub converted: bool,
    pub activity_message: Option<local_agent_core::observation::ActivityMessage>,
    pub native_protocol: crate::gateway::adapter::Native,
    pub streamed: bool,
    pub model: Option<String>,
    pub logical_id: Option<String>,
    pub diagnostic_context: Option<serde_json::Value>,
    pub outgoing: Vec<u8>,
    pub memory: Option<crate::task_memory::Injection>,
    pub classifier_size: Option<local_agent_core::model_services::ContextBudget>,
    pub upstream_wire: &'static dyn crate::gateway::capabilities::WireProtocol,
    pub client_wire: &'static dyn crate::gateway::capabilities::WireProtocol,
    pub upstream: String,
    pub external_protocol: Option<crate::plugin_host::external::advanced::protocol::Prepared>,
}

pub(super) async fn prepare_wire(
    state: &AppState,
    binding: &Forward,
    ingress: &mut IngressData,
    routing: Option<&local_agent_core::observation::RouteEvidence>,
) -> Result<PreparedWire, Response> {
    let minimax_plan = binding.managed
        && local_agent_core::providers::subscription::minimax_plan(&binding.provider);
    if minimax_plan {
        if ingress.client.is_some() {
            return Err(reject(
                StatusCode::FORBIDDEN,
                "MiniMax M Plan 订阅连接仅供本机 Agent 使用",
            ));
        }
        if let Err(error) = local_agent_core::providers::subscription::validate_key(
            &binding.provider,
            binding.credential.as_deref().map(Vec::as_slice),
        ) {
            return Err(reject(StatusCode::UNAUTHORIZED, &error.message));
        }
    }
    let tool_calls_allowed = ingress.classifier.is_none()
        && routing
            .and_then(|route| route.service.as_ref())
            .is_none_or(|service| service.capabilities.tools);
    let codex_client = ingress.agent == "codex";
    let messages_thinking_off = binding.client_protocol == "messages"
        && binding.provider.protocol != "messages"
        && match ingress.parsed.get("thinking") {
            Some(thinking) if !thinking.is_null() => thinking["type"].as_str() == Some("disabled"),
            _ => binding.provider.protocol == "responses" && binding.provider.category == "local",
        };
    let thinking_disabled = ingress.classifier.is_some()
        || routing
            .and_then(|route| route.service.as_ref())
            .is_some_and(|service| !service.capabilities.thinking)
        || messages_thinking_off;
    let hide_intrinsic_reasoning = (ingress.classifier.is_some()
        || routing.is_some_and(|route| route.service.is_some()))
        && local_agent_core::providers::subscription::intrinsic_reasoning(&binding.provider);
    let suppress_response_reasoning = binding.client_protocol != binding.provider.protocol
        && thinking_disabled
        && crate::gateway::deepseek::scope(&binding.provider).is_none();
    // Decode text-only replies even on the same protocol: a client can still
    // have tools registered, so unexpected upstream tool calls must not reach it.
    let public_model = ingress
        .parts
        .extensions
        .get::<crate::iam::member_gateway::SendFence>()
        .map(|member| member.public_model.clone());
    let converted = binding.client_protocol != binding.provider.protocol
        || !tool_calls_allowed
        || hide_intrinsic_reasoning
        || public_model.is_some();
    let activity_message = ingress
        .classifier
        .is_none()
        .then(|| {
            state
                .observation
                .hub
                .message_identity(
                    &ingress.parsed,
                    ingress.session_id.as_deref(),
                    ingress.agent_product_id.as_deref(),
                )
                .map(|id| local_agent_core::observation::ActivityMessage {
                    id,
                    started_at: ingress.started_at.clone(),
                })
        })
        .flatten();
    let parsed_value = std::mem::take(&mut ingress.parsed);
    let (tools, parsed_value) = if converted {
        match crate::gateway::tools::Tools::prepare(&binding.client_protocol, &parsed_value) {
            Ok(v) => v,
            Err(message) => return Err(reject(StatusCode::BAD_REQUEST, message)),
        }
    } else {
        (crate::gateway::tools::Tools::default(), parsed_value)
    };
    let mut native_protocol = crate::gateway::adapter::Native::new(
        &binding.provider,
        &binding.client_protocol,
        tools,
        tool_calls_allowed,
        binding.managed,
    )
    .hide_intrinsic_reasoning(hide_intrinsic_reasoning)
    .suppress_response_reasoning(suppress_response_reasoning)
    .response_model(public_model);
    let parsed_value = match native_protocol
        .open(Open {
            stream: parsed_value["stream"] == true,
            request: parsed_value,
        })
        .await
    {
        Ok(Opened::Json(v)) => v,
        Ok(Opened::Bytes(_)) => {
            return Err(reject(
                StatusCode::BAD_REQUEST,
                "协议转换返回了不匹配的请求",
            ));
        }
        Err(message) => return Err(reject(StatusCode::BAD_REQUEST, message)),
    };
    let streamed = parsed_value["stream"] == true;
    let model = parsed_value["model"]
        .as_str()
        .map(crate::observation::label);
    let logical_id = ingress
        .parts
        .extensions
        .get::<crate::observation::policy::Attempt>()
        .map(|a| a.logical_id.clone())
        .or_else(|| {
            ingress
                .parts
                .headers
                .get("x-local-agent-logical-request-id")
                .or_else(|| ingress.parts.headers.get("idempotency-key"))
                .and_then(|v| v.to_str().ok())
                .filter(|v| {
                    !v.is_empty()
                        && v.len() <= 128
                        && v.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
                })
                .map(|id| {
                    ingress
                        .client
                        .as_ref()
                        .map_or_else(|| id.to_owned(), |c| format!("lan:{}:{id}", c.id))
                })
        });
    let mut outgoing = if binding.managed {
        serde_json::to_vec(&parsed_value).unwrap_or_default()
    } else {
        ingress.body.to_vec()
    };
    let classifier_size = if ingress.classifier.is_some()
        && ingress
            .parts
            .extensions
            .get::<crate::observation::budget::Scope>()
            .is_some()
    {
        match crate::observation::context_budget::inspect(
            &parsed_value,
            &Default::default(),
            Some(&binding.provider),
        ) {
            Ok(size) => Some(size),
            Err(message) => return Err(reject(StatusCode::BAD_REQUEST, message)),
        }
    } else {
        None
    };
    let mut diagnostic_context = ingress
        .parts
        .extensions
        .get::<crate::observation::request_diagnostics::Recording>()
        .map(|_| crate::observation::request_diagnostics::summarize(&parsed_value));
    drop(parsed_value);
    let upstream_wire =
        match crate::gateway::capabilities::builtin().resolve(&binding.provider.protocol) {
            Ok(wire) => wire,
            Err(message) => return Err(reject(StatusCode::BAD_REQUEST, message)),
        };
    let client_wire =
        match crate::gateway::capabilities::builtin().resolve(&binding.client_protocol) {
            Ok(wire) => wire,
            Err(message) => return Err(reject(StatusCode::BAD_REQUEST, message)),
        };
    let mut upstream = upstream_wire.endpoint(&binding.provider.endpoint);
    let mut external_protocol = if binding.managed {
        match crate::plugin_host::external::advanced::protocol::prepare(
            state.plugins.clone(),
            &binding.provider,
            &outgoing,
        )
        .await
        {
            Ok(p) => p,
            Err(_) => {
                return Err(reject(
                    StatusCode::BAD_GATEWAY,
                    "外部协议未获授权、版本已变化或初始化失败；未向上游发送请求",
                ));
            }
        }
    } else {
        None
    };
    if let Some(protocol) = &mut external_protocol {
        upstream = protocol.url.to_string();
        outgoing = std::mem::take(&mut protocol.body);
        if diagnostic_context.is_some() {
            diagnostic_context = (outgoing.len() <= 64 * 1024)
                .then(|| serde_json::from_slice(&outgoing).ok())
                .flatten()
                .map(|body| crate::observation::request_diagnostics::summarize(&body));
        }
    }
    Ok(PreparedWire {
        minimax_plan,
        codex_client,
        converted,
        activity_message,
        native_protocol,
        streamed,
        model,
        logical_id,
        diagnostic_context,
        outgoing,
        memory: None,
        classifier_size,
        upstream_wire,
        client_wire,
        upstream,
        external_protocol,
    })
}
