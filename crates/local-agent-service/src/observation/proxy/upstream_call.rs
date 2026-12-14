use super::{
    Forward, Guard, LocalCapacity, ingress::IngressData, process_clock, reject,
    send_gate::SendGateOutcome, uncertain_response, wire_prep::PreparedWire,
};
use crate::{
    AppState,
    observation::request_diagnostics::{Recording, ResponseSample},
};
use axum::{
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use local_agent_core::{observation::ModelObservation, sessions::Usage};
use std::time::Duration;

pub(super) struct UpstreamReply {
    pub guard: Guard,
    pub response: reqwest::Response,
    pub status: StatusCode,
    pub observed_at: chrono::DateTime<chrono::Utc>,
    pub retry_after: Option<HeaderValue>,
    pub builtin_upstream: bool,
    pub openrouter_reply: bool,
    pub compressed: bool,
    pub sse: bool,
    pub diagnostic_body: Option<ResponseSample>,
}

pub(super) async fn send_upstream(
    state: &AppState,
    binding: &Forward,
    ingress: &mut IngressData,
    routing: Option<local_agent_core::observation::RouteEvidence>,
    wire: &mut PreparedWire,
    gate: SendGateOutcome,
) -> Result<UpstreamReply, Response> {
    let remote = if let Some(target) = ingress
        .parts
        .extensions
        .get::<crate::iam::client::binding::SendTarget>()
    {
        Some(
            target
                .authorize(state)
                .await
                .map_err(IntoResponse::into_response)?,
        )
    } else {
        None
    };
    let remote_session = remote.as_ref().and(ingress.session_id.clone());
    let id = gate.id;
    let recording = ingress.parts.extensions.get::<Recording>().cloned();
    let subscription_usage_scope = binding.credential.as_ref().and_then(|_| {
        let account = routing
            .as_ref()
            .and_then(|route| route.service.as_ref())
            .and_then(|selected| selected.upstream_account.as_ref());
        local_agent_core::providers::subscription::usage_scope(&binding.provider, account)
    });
    let row = ModelObservation {
        subscription_usage_scope,
        last_rate_sample: None,
        routing,
        activity_message: wire.activity_message.take(),
        client: ingress.client.take(),
        sent_ms: None,
        upstream_request_id: None,
        response_id: None,
        client_response_id: None,
        upstream_response_id: None,
        stop_reason: None,
        downstream_status: None,
        requested_model: ingress.requested_model.take(),
        routed_model: wire.model.clone(),
        reported_model: None,
        first_output_kind: None,
        clock_id: Some(process_clock().0.clone()),
        start_tick_ms: Some(
            ingress
                .clock
                .saturating_duration_since(process_clock().1)
                .as_secs_f64()
                * 1000.0,
        ),
        reported_cost: None,
        provider_id: Some(binding.provider.id.clone()),
        agent_product_id: ingress.agent_product_id.take(),
        id: id.clone(),
        logical_id: wire.logical_id.take(),
        agent_id: ingress.agent.clone(),
        session_id: ingress.session_id.take(),
        model: wire.model.take(),
        provider: crate::observation::label(&binding.provider.name),
        endpoint: binding.provider.endpoint.clone(),
        binding_revision: binding.revision,
        started_at: ingress.started_at.clone(),
        ended_at: None,
        status: "in_progress".into(),
        http_status: None,
        ttft_ms: None,
        first_text_ms: None,
        last_text_ms: None,
        estimated_text_tokens: None,
        duration_ms: None,
        usage: Usage::default(),
        protocol: binding.provider.protocol.clone(),
        client_protocol: Some(binding.client_protocol.clone()),
        timing_issue: (!wire.streamed)
            .then(|| "非流式响应不测 TTFT；仅保留端到端耗时与已报告用量".into()),
        revision: 0,
    };
    let request_id = recording.as_ref().map(|recording| {
        let key = local_agent_core::requests::logical_request_key(&row);
        recording.track(&key);
        key
    });
    state
        .observation
        .hub
        .start(row, ingress.clock, ingress.user_input.take());
    let mut guard = Guard {
        observation: state.observation.clone(),
        id: id.clone(),
        done: false,
        mismatched_reply: false,
        accounting: gate.accounting,
        verified_usage: false,
        confirmed_output: false,
        settlement: None,
    };
    let request_client = remote
        .as_ref()
        .map(|auth| &auth.http)
        .or_else(|| wire.external_protocol.as_ref().map(|p| &p.client))
        .unwrap_or(&state.observation.client)
        .clone();
    let builtin_upstream = wire.external_protocol.is_none();
    let openrouter_reply =
        builtin_upstream && local_agent_core::provider_cost::openrouter_endpoint(&wire.upstream);
    let mut call = request_client
        .post(&wire.upstream)
        .header("content-type", "application/json")
        .header("accept-encoding", "identity")
        .body(std::mem::take(&mut wire.outgoing));
    for name in [
        "authorization",
        "x-api-key",
        "anthropic-version",
        "anthropic-beta",
        "openai-organization",
        "openai-project",
        "user-agent",
        "session_id",
        "x-codex-turn-metadata",
        "x-client-request-id",
        "idempotency-key",
        "traceparent",
        "tracestate",
    ] {
        if !binding.managed
            && let Some(value) = ingress.parts.headers.get(name)
        {
            call = call.header(name, value);
        }
    }
    if binding.managed {
        if let Some(auth) = &remote {
            call = call.bearer_auth(auth.key.as_str());
            if let Some(session) = remote_session {
                call = call.header("x-local-agent-session-id", session);
            }
        } else if let Some(key) = binding.credential.as_deref() {
            let Ok(key) = std::str::from_utf8(key) else {
                return Err(reject(StatusCode::BAD_GATEWAY, "上游凭据不可读取"));
            };
            call = call.bearer_auth(key);
            if wire.upstream_wire.api_key_header() && !wire.minimax_plan {
                call = call.header("x-api-key", key);
            }
        }
        for (name, value) in wire.upstream_wire.headers() {
            call = call.header(*name, *value);
        }
    }
    if let Some(slots) = ingress
        .parts
        .extensions
        .get::<crate::observation::policy::SendSlots>()
        && let Err(error) = slots.mark_sent()
    {
        let mut response = reject(StatusCode::SERVICE_UNAVAILABLE, error);
        response.extensions_mut().insert(LocalCapacity);
        return Err(response);
    }
    state.observation.hub.sent(&id);
    if let Some(evidence) = ingress
        .parts
        .extensions
        .get::<crate::observation::policy::trace::SendEvidence>()
    {
        evidence.mark_sent();
    }
    drop(remote);
    let send = async {
        let mut call = call.build()?;
        if let Some((recording, request_id)) = recording.as_ref().zip(request_id.as_deref()) {
            recording.sent(request_id, &id, &call, wire.diagnostic_context.take());
        }
        // Local diagnostics retain the original input, never the recalled excerpts.
        if let Some(plan) = wire.memory.take()
            && let Some(bytes) = plan.release(state).await
        {
            *call.body_mut() = Some(bytes.into());
        }
        request_client.execute(call).await
    };
    let response = match tokio::time::timeout(Duration::from_secs(120), send).await {
        Ok(Ok(r)) => r,
        Ok(Err(reason)) => {
            guard.finish(
                "error",
                Some(if reason.is_timeout() {
                    "上游连接或首包等待超时"
                } else {
                    "上游连接失败，未收到 HTTP 响应"
                }),
            );
            if reason.is_connect() {
                return Err(reject(
                    StatusCode::BAD_GATEWAY,
                    "目标模型服务连接失败或超时",
                ));
            }
            return Err(uncertain_response("未收到目标模型服务响应"));
        }
        Err(_) => {
            guard.finish("error", Some("上游响应头等待超时"));
            return Err(uncertain_response("目标模型服务响应超时"));
        }
    };
    let status = response.status();
    let diagnostic_body = recording
        .zip(request_id)
        .and_then(|(recording, request_id)| {
            recording.upstream(
                &request_id,
                &id,
                status,
                response.headers(),
                !builtin_upstream,
            )
        });
    let observed_at = chrono::Utc::now();
    let retry_after = crate::observation::policy::single_retry_after(response.headers()).cloned();
    let upstream_id = response
        .headers()
        .get("x-request-id")
        .or_else(|| response.headers().get("request-id"))
        .and_then(|v| v.to_str().ok());
    state.observation.hub.upstream_id(&id, upstream_id);
    if let Some(accounting) = &guard.accounting
        && let Some(request_id) = upstream_id
    {
        accounting.record(Some(request_id.to_owned()), false).await;
    }
    state.observation.hub.status(&id, status.as_u16());
    let response = if let Some(protocol) = wire.external_protocol.take() {
        match protocol
            .response(response, binding.credential.as_deref().map(Vec::as_slice))
            .await
        {
            Ok(response) => response,
            Err(_) => {
                let issue = "外部协议适配失败";
                guard.finish("error", Some(issue));
                return Err(uncertain_response(issue));
            }
        }
    } else {
        response
    };
    let compressed = response
        .headers()
        .get("content-encoding")
        .is_some_and(|h| h != "identity");
    let sse = !compressed && crate::observation::stream::is_event_stream(response.headers());
    Ok(UpstreamReply {
        guard,
        response,
        status,
        observed_at,
        retry_after,
        builtin_upstream,
        openrouter_reply,
        compressed,
        sse,
        diagnostic_body,
    })
}
