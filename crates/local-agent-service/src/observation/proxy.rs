use super::{Observation, request_diagnostics::Recording};
use crate::AppState;
use axum::{
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use local_agent_core::{Provider, providers::ConfigError};
use std::sync::{Arc, OnceLock};
use zeroize::Zeroizing;

mod dynamic_route;
mod error_reply;
mod ingress;
mod send_gate;
mod stream_reply;
mod upstream_call;
mod wire_prep;

#[cfg(test)]
use axum::http::HeaderMap;
#[cfg(test)]
use error_reply::upstream_rejection;
pub use ingress::capture;
#[cfg(test)]
use ingress::native_session;

struct Guard {
    observation: Arc<Observation>,
    id: String,
    done: bool,
    mismatched_reply: bool,
    accounting: Option<super::budget::Accounting>,
    verified_usage: bool,
    confirmed_output: bool,
    settlement: Option<tokio::task::JoinHandle<()>>,
}

impl Guard {
    fn finish(&mut self, status: &str, issue: Option<&str>) {
        if !self.done {
            let (status, issue) = if self.mismatched_reply && status != "error" {
                ("interrupted", Some("上游响应的流式格式与请求不符"))
            } else {
                (status, issue)
            };
            let row = self
                .observation
                .hub
                .finish_evidence(&self.id, status, issue);
            if let Some(accounting) = &self.accounting {
                self.settlement =
                    accounting.finish(row.as_ref(), self.verified_usage && !self.mismatched_reply);
            }
            self.done = true;
        }
    }

    async fn wait_budget(&mut self) {
        if let Some(settlement) = self.settlement.take() {
            let _ = settlement.await;
        }
    }

    async fn confirm_output(&mut self) {
        if !self.confirmed_output
            && let Some(accounting) = &self.accounting
        {
            accounting.record(None, true).await;
            self.confirmed_output = true;
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.finish("cancelled", Some("客户端结束读取，未收到完整结束事件"));
    }
}

#[derive(Clone)]
pub(super) struct LocalCapacity;
#[derive(Clone)]
pub(super) struct UncertainSend;
#[derive(Clone)]
pub(super) struct ObservedHttpFailure;
#[derive(Clone, Default)]
pub(super) struct ConvertedStreamRejection(pub Arc<OnceLock<serde_json::Value>>);

fn reject(status: StatusCode, message: &str) -> Response {
    (
        status,
        axum::Json(
            serde_json::json!({"error":{"type":"local_observation_error","message":message}}),
        ),
    )
        .into_response()
}

pub(super) fn route_conflict(error: &ConfigError) -> Response {
    let mut response = (
        StatusCode::CONFLICT,
        axum::Json(serde_json::json!({
            "error":{"type":"local_observation_error","message":error.message,"code":error.code}
        })),
    )
        .into_response();
    response.headers_mut().insert(
        "x-should-retry",
        axum::http::HeaderValue::from_static("false"),
    );
    response
}

pub(super) fn uncertain_response(message: &str) -> Response {
    let mut response = super::policy::rejection(
        StatusCode::BAD_GATEWAY,
        &format!("{message}，上游结果未确认"),
    );
    response.headers_mut().insert(
        "x-should-retry",
        axum::http::HeaderValue::from_static("false"),
    );
    response.extensions_mut().insert(UncertainSend);
    response
}

#[derive(Clone)]
pub struct Forward {
    pub agent_product_id: Option<String>,
    pub diagnostic_connection: Option<String>,
    pub provider: Provider,
    pub agent: String,
    pub revision: u64,
    pub client_protocol: String,
    pub credential: Option<Zeroizing<Vec<u8>>>,
    pub managed: bool,
    pub models: Vec<String>,
}

pub async fn forward(state: AppState, mut binding: Forward, request: Request) -> Response {
    let mut ingress = match ingress::parse_ingress(&state, &mut binding, request).await {
        Ok(data) => data,
        Err(response) => return response,
    };
    let recording = (ingress.parts.extensions.get::<Recording>().is_none()
        && ingress
            .parts
            .extensions
            .get::<crate::task_memory::Organization>()
            .is_none())
    .then(|| {
        state.observation.diagnostics.begin(
            binding.diagnostic_connection.clone(),
            &ingress.parts,
            &ingress.parsed,
        )
    })
    .flatten();
    if let Some(recording) = &recording {
        ingress.parts.extensions.insert(recording.clone());
    }
    let response = forward_ingress(state, binding, ingress).await;
    match recording {
        Some(recording) => recording.downstream(response),
        None => response,
    }
}

pub(crate) fn record_member_ingress(
    state: &AppState,
    connection: String,
    parts: &mut axum::http::request::Parts,
    body: &serde_json::Value,
) -> impl FnOnce(Response) -> Response + use<> {
    let recording = state
        .observation
        .diagnostics
        .begin(Some(connection), parts, body);
    if let Some(recording) = &recording {
        parts.extensions.insert(recording.clone());
    }
    move |response| match recording {
        Some(recording) => recording.downstream(response),
        None => response,
    }
}

async fn forward_ingress(
    state: AppState,
    mut binding: Forward,
    mut ingress: ingress::IngressData,
) -> Response {
    let (mut routing, fallback_notice) =
        match dynamic_route::resolve_dynamic_route(&state, &mut binding, &mut ingress).await {
            dynamic_route::DynamicRouteOutcome::Continue {
                routing,
                fallback_notice,
            } => (*routing, *fallback_notice),
            dynamic_route::DynamicRouteOutcome::Respond(response) => return response,
        };
    let mut wire =
        match wire_prep::prepare_wire(&state, &binding, &mut ingress, routing.as_ref()).await {
            Ok(wire) => wire,
            Err(response) => return response,
        };
    // Only local authenticated model-service traffic. Never change router input,
    // classifier prompts, tool continuations, or member / LAN gateway requests.
    if binding.managed
        && !state.readonly.memory_automation.empty()
        && !ingress.chat
        && ingress.client.is_none()
        && ingress.classifier.is_none()
        && wire.external_protocol.is_none()
        && ingress
            .parts
            .extensions
            .get::<crate::iam::member_gateway::SendFence>()
            .is_none()
        && ingress
            .parts
            .extensions
            .get::<crate::iam::client::binding::SendTarget>()
            .is_none()
        && ingress
            .parts
            .extensions
            .get::<super::budget::Scope>()
            .is_some_and(|s| !s.continuation && s.quote_override.is_none())
        && !(ingress.agent == "opencode"
            && serde_json::from_slice(&ingress.body)
                .is_ok_and(|body| super::dynamic_turn::opencode_auxiliary_title(&body)))
        && let Some(session) = ingress.session_id.as_deref()
        && let Some(service) = routing.as_mut().and_then(|r| r.service.as_mut())
        && let Some(plan) = crate::task_memory::inject(
            &state,
            &ingress.agent,
            session,
            service,
            &binding.provider,
            &wire.outgoing,
        )
        .await
        && let Some(evaluation) = ingress
            .parts
            .extensions
            .get_mut::<super::context_budget::Evaluation>()
    {
        evaluation.budget.input_tokens += plan.extra;
        evaluation.budget.estimated = true;
        service.budget = Some(evaluation.budget.clone());
        wire.memory = Some(plan);
    }
    if let Some(internal) = ingress
        .parts
        .extensions
        .get::<crate::task_memory::Organization>()
        && !internal
            .authorized(
                &state,
                routing.as_ref().and_then(|r| r.service.as_ref()),
                &binding.provider,
            )
            .await
    {
        return reject(StatusCode::FORBIDDEN, "任务记忆授权已变化");
    }
    let gate = match send_gate::admit_send(
        &state,
        &binding,
        &mut ingress,
        routing.as_ref(),
        wire.classifier_size.take(),
    )
    .await
    {
        Ok(gate) => gate,
        Err(response) => return response,
    };
    let pinned_attempt = gate.pinned_attempt;
    if let Some(memory) = ingress
        .parts
        .extensions
        .get::<crate::task_memory::Organization>()
    {
        memory.mark_started();
    }
    let reply = match upstream_call::send_upstream(
        &state,
        &binding,
        &mut ingress,
        routing,
        &mut wire,
        gate,
    )
    .await
    {
        Ok(reply) => reply,
        Err(response) => return response,
    };

    let status = reply.status;
    let codex_upstream_502 = wire.codex_client && status == StatusCode::BAD_GATEWAY;
    let service_attempt = ingress
        .parts
        .extensions
        .get::<super::policy::Attempt>()
        .is_some();
    let classifier_attempt = ingress
        .parts
        .extensions
        .get::<super::policy::intent::ClassifyRequest>()
        .is_some();
    let quota_request = service_attempt || classifier_attempt;
    let error_flags = error_reply::ErrorReplyFlags {
        codex_upstream_502,
        service_access_error: quota_request
            && matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
        budget_credential: (quota_request
            && reply.openrouter_reply
            && matches!(status, StatusCode::FORBIDDEN | StatusCode::PAYMENT_REQUIRED))
        .then(|| crate::billing::openrouter_scope(&binding.provider))
        .flatten(),
        balance_target: (quota_request
            && reply.builtin_upstream
            && matches!(
                status,
                StatusCode::PAYMENT_REQUIRED | StatusCode::TOO_MANY_REQUESTS
            ))
        .then(|| crate::billing::balance_target(&binding.provider))
        .flatten()
        .filter(|(provider, _)| {
            super::policy::balance_rejection::matches_status(*provider, status)
        }),
        observed_http_failure: (pinned_attempt || classifier_attempt)
            && matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504 | 529),
    };
    if error_flags.should_intercept(status, wire.converted) {
        return error_reply::handle_error_reply(&state, &binding, reply, error_flags).await;
    }

    let permit = std::mem::take(&mut ingress.permit);
    if wire.converted {
        return stream_reply::deliver_converted(
            &state,
            &binding,
            wire,
            reply,
            permit,
            &fallback_notice,
            &ingress.body,
        )
        .await;
    }
    stream_reply::deliver_passthrough(
        &state,
        &binding,
        wire,
        reply,
        permit,
        service_attempt,
        &fallback_notice,
        &ingress.body,
    )
    .await
}

fn process_clock() -> &'static (String, std::time::Instant) {
    static CLOCK: OnceLock<(String, std::time::Instant)> = OnceLock::new();
    CLOCK.get_or_init(|| (uuid::Uuid::new_v4().to_string(), std::time::Instant::now()))
}

#[cfg(test)]
#[path = "proxy_tests.rs"]
mod session_tests;
