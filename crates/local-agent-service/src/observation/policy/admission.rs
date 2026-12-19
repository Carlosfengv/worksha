use super::{CheckAccountQuota, CooldownProbe, OpenRouterReply, Selected, openrouter_budget};
use crate::AppState;
use axum::{
    body::{Body, Bytes},
    extract::Request,
    http::{Extensions, HeaderMap, HeaderValue, StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use local_agent_core::{
    Store,
    model_services::policy::{
        BalanceRejection, FailedAttemptAdmission, OpenRouterBudgetRejection,
        RouteDecisionReason as Reason,
    },
    providers::ConfigError,
    routing::Selection,
};
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct PermanentReject;
#[derive(Clone)]
pub(super) struct AccountQuotaBlocked(pub(super) &'static str);

#[derive(Clone)]
pub(in crate::observation) enum ConfirmedQuota {
    OpenRouter(OpenRouterBudgetRejection),
    Balance(BalanceRejection),
}

impl ConfirmedQuota {
    pub(super) fn admission(&self) -> FailedAttemptAdmission<'_> {
        match self {
            Self::OpenRouter(rejection) => FailedAttemptAdmission::OpenRouterBudget(rejection),
            Self::Balance(rejection) => FailedAttemptAdmission::Balance(rejection),
        }
    }

    pub(super) fn record(&self, store: &Store) -> Result<(), ConfigError> {
        match self {
            Self::OpenRouter(rejection) => store.record_openrouter_budget_rejection(rejection),
            Self::Balance(rejection) => {
                store.record_upstream_balance(&rejection.credential, rejection.observed_at, false)
            }
        }
    }
}

pub(super) fn admission_reason(response: &Response) -> Reason {
    if let Some(reason) = response.extensions().get::<Reason>() {
        return *reason;
    }
    if let Some(access) = response.extensions().get::<AccessRejection>() {
        return access.trace_reason();
    }
    match response
        .extensions()
        .get::<AccountQuotaBlocked>()
        .map(|blocked| blocked.0)
    {
        Some("account_quota_exhausted") => Reason::AccountQuotaExhausted,
        Some("recovery_probe_in_progress") => Reason::RecoveryInProgress,
        Some("rate_limit_cooldown") => Reason::RateLimitCooldown,
        _ => Reason::AdmissionFailed,
    }
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
pub(in crate::observation) enum AccessRejection {
    Credential,
    Model,
}

impl AccessRejection {
    pub(super) fn trace_reason(self) -> Reason {
        match self {
            Self::Credential => Reason::AccessCredentialRejected,
            Self::Model => Reason::AccessModelDenied,
        }
    }

    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::Credential => "upstream_credential_rejected",
            Self::Model => "upstream_model_access_denied",
        }
    }

    pub(in crate::observation) fn message(self) -> &'static str {
        match self {
            Self::Credential => "上游拒绝了此账号的 API Key",
            Self::Model => "上游拒绝此账号访问选定模型",
        }
    }

    pub(in crate::observation) fn response(self) -> Response {
        let status = match self {
            Self::Credential => StatusCode::UNAUTHORIZED,
            Self::Model => StatusCode::FORBIDDEN,
        };
        let mut response = rejection(status, self.message());
        response.extensions_mut().insert(self);
        response
    }

    pub(super) fn active(
        store: &local_agent_core::Store,
        account: &str,
        model: &str,
    ) -> Result<Option<Self>, local_agent_core::providers::ConfigError> {
        if store.service_cooldown(account)?.is_some() {
            return Ok(Some(Self::Credential));
        }
        Ok(store.service_cooldown(model)?.map(|_| Self::Model))
    }

    pub(super) fn scope(self, account: String, model: String) -> String {
        match self {
            Self::Credential => account,
            Self::Model => model,
        }
    }

    pub(super) async fn record(
        self,
        state: &AppState,
        scope: String,
        cooldown: u64,
    ) -> Result<(), local_agent_core::providers::ConfigError> {
        state
            .route_store()
            .write(move |store| {
                store.service_set_cooldown(
                    &scope,
                    chrono::Utc::now().timestamp_millis() + (cooldown * 1000) as i64,
                    self.reason(),
                )
            })
            .await
    }
}

pub(super) fn permanent_error(code: &str) -> bool {
    matches!(
        code,
        "insufficient_quota"
            | "insufficient_balance"
            | "exceeded_current_quota_error"
            | "billing_hard_limit_reached"
            | "content_policy_violation"
    )
}

pub(in crate::observation) fn mark_upstream_rejection(
    status: StatusCode,
    bytes: &[u8],
    extensions: &mut Extensions,
) {
    // The typed envelope rejects duplicate evidence fields instead of choosing
    // whichever conflicting code happened to be last.
    #[derive(serde::Deserialize)]
    struct Envelope {
        error: Evidence,
    }
    #[derive(serde::Deserialize)]
    struct Evidence {
        code: Option<serde_json::Value>,
        #[serde(rename = "type")]
        kind: Option<serde_json::Value>,
    }
    let Ok(Envelope { error }) = serde_json::from_slice(bytes) else {
        return;
    };
    let code = error.code.as_ref().and_then(serde_json::Value::as_str);
    let kind = error.kind.as_ref().and_then(serde_json::Value::as_str);
    if code.is_some_and(permanent_error) || kind.is_some_and(permanent_error) {
        extensions.insert(PermanentReject);
    } else {
        if error.kind.is_some() && kind.is_none() {
            return;
        }
        // An optional error type must agree with the wire status and exact code.
        let access = match (status, code, kind) {
            (
                StatusCode::UNAUTHORIZED,
                Some("invalid_api_key"),
                None | Some("authentication_error" | "invalid_api_key" | "invalid_request_error"),
            ) => AccessRejection::Credential,
            (
                StatusCode::FORBIDDEN,
                Some("model_access_denied" | "model_not_found"),
                None
                | Some(
                    "permission_error"
                    | "permission_denied"
                    | "not_found_error"
                    | "invalid_request_error"
                    | "model_access_denied"
                    | "model_not_found",
                ),
            ) => AccessRejection::Model,
            _ => return,
        };
        extensions.insert(access);
    }
}
pub(in crate::observation) fn rejection(status: StatusCode, message: &str) -> Response {
    let kind = match status {
        StatusCode::BAD_REQUEST => "invalid_request_error",
        StatusCode::TOO_MANY_REQUESTS => "rate_limit_error",
        StatusCode::UNAUTHORIZED => "authentication_error",
        StatusCode::FORBIDDEN => "permission_error",
        _ => "api_error",
    };
    let mut r = (
        status,
        axum::Json(serde_json::json!({"type":"error","error":{"type":kind,"message":message}})),
    )
        .into_response();
    if status == StatusCode::TOO_MANY_REQUESTS {
        r.headers_mut()
            .insert("retry-after", axum::http::HeaderValue::from_static("30"));
    } else if status == StatusCode::CONFLICT {
        r.headers_mut().insert(
            "x-should-retry",
            axum::http::HeaderValue::from_static("false"),
        );
    }
    r
}

pub(super) fn http_cooling(until_ms: i64, cause: &str) -> Response {
    let reason = if matches!(cause, "upstream_rate_limit" | "verification_rate_limit") {
        Reason::RateLimitCooldown
    } else {
        Reason::FailureCooldown
    };
    let remaining = until_ms.saturating_sub(chrono::Utc::now().timestamp_millis());
    let seconds = (remaining.saturating_add(999) / 1000).clamp(1, 3600);
    let mut response = rejection(
        StatusCode::TOO_MANY_REQUESTS,
        "此上游连接正在冷却，请稍后重试",
    );
    response.extensions_mut().insert(reason);
    response
        .headers_mut()
        .insert("retry-after", HeaderValue::from(seconds));
    response
}

pub(super) fn http_recovery_wait() -> Response {
    let mut response = rejection(
        StatusCode::TOO_MANY_REQUESTS,
        "此上游连接需要恢复探测，请稍后重试",
    );
    response.extensions_mut().insert(Reason::RecoveryInProgress);
    response
        .headers_mut()
        .insert("retry-after", HeaderValue::from_static("1"));
    response
}

pub(super) fn http_recovery_timeout(sent: bool) -> Response {
    let mut response = rejection(
        StatusCode::GATEWAY_TIMEOUT,
        if sent {
            "账号恢复探测等待超时，上游结果未确认"
        } else {
            "账号恢复探测准备超时，本次候选未发送"
        },
    );
    if sent {
        response
            .extensions_mut()
            .insert(crate::observation::proxy::UncertainSend);
    } else {
        response
            .extensions_mut()
            .insert(crate::observation::proxy::LocalCapacity);
        response.extensions_mut().insert(Reason::Deadline);
    }
    response
}

pub(in crate::observation) fn quota_blocked() -> Response {
    let mut response = rejection(
        StatusCode::TOO_MANY_REQUESTS,
        "此上游账号的已知预算已用尽，请刷新账户额度或等待重置",
    );
    response
        .extensions_mut()
        .insert(AccountQuotaBlocked("account_quota_exhausted"));
    response
}
pub(super) fn held(response: Response, guard: impl Send + 'static) -> Response {
    let (parts, body) = response.into_parts();
    let mut stream = body.into_data_stream();
    let stream = async_stream::stream! {let _guard=guard;while let Some(item)=stream.next().await {yield item;}};
    Response::from_parts(parts, Body::from_stream(stream))
}
#[derive(Default)]
pub(super) struct StreamHealth {
    pub(super) probe: Option<Arc<CooldownProbe>>,
    pub(super) quota: Option<CheckAccountQuota>,
    pub(super) attempt: Option<i64>,
}
pub(super) fn monitor(
    response: Response,
    state: AppState,
    protocol: &str,
    model_scope: String,
    cooldown: u64,
    StreamHealth {
        mut probe,
        mut quota,
        mut attempt,
    }: StreamHealth,
) -> Response {
    let mut decoder = crate::observation::stream::is_event_stream(response.headers())
        .then(|| crate::observation::stream::StreamDecoder::new(protocol));
    let (parts, body) = response.into_parts();
    let mut input = body.into_data_stream();
    let stream = async_stream::stream! {
        let mut complete = false;
        let mut successful = false;
        let mut marked = false;
        loop {
            let next = input.next().await;
            let mut failed = matches!(&next, Some(Err(_)));
            if !marked && let Some(decoder) = decoder.as_mut() {
                let updates = match &next {
                    Some(Ok(bytes)) => decoder.feed(bytes),
                    Some(Err(_)) => Vec::new(),
                    None => decoder.end(),
                };
                for update in updates {
                    failed |= update.issue || matches!(update.terminal, Some("error" | "interrupted"));
                    complete |= matches!(update.terminal, Some("success" | "incomplete"));
                    successful |= update.terminal == Some("success");
                }
                // Only an observed upstream EOF proves truncation. A downstream drop
                // stops this stream without reaching this check.
                failed |= next.is_none() && !complete;
            }
            if failed && !marked {
                marked = true;
                if let Some(quota) = quota.take() {
                    quota.settle(false, cooldown).await;
                }
                let scope = model_scope.clone();
                let failed_probe = probe.take();
                let _ = state.route_store().write(move |store| {
                    store.service_set_cooldown(&scope, chrono::Utc::now().timestamp_millis() + (cooldown * 1000) as i64, "stream_interrupted_after_commit")?;
                    if let Some(probe) = failed_probe {
                        probe.clear(store)?;
                    }
                    Ok(())
                }).await;
            }
            if complete && !marked {
                if let Some(quota) = quota.take() {
                    quota.settle(true, 0).await;
                }
                if let Some(probe) = probe.take() {
                    probe.recovered(&state).await;
                }
            }
            let Some(chunk) = next else {
                if successful && !marked && let Some(id) = attempt.take() {
                    let _ = state.route_store().write(move |store| {
                        store.service_attempt_completed(id)
                    }).await;
                }
                break;
            };
            yield chunk;
        }
    };
    Response::from_parts(parts, Body::from_stream(stream))
}
pub(super) fn rebuild(parts: &Parts, body: &Bytes, selected: &Selection) -> Request {
    let mut request = Request::new(Body::from(body.clone()));
    *request.method_mut() = parts.method.clone();
    *request.uri_mut() = parts.uri.clone();
    *request.version_mut() = parts.version;
    *request.headers_mut() = parts.headers.clone();
    *request.extensions_mut() = parts.extensions.clone();
    request.extensions_mut().insert(Selected(selected.clone()));

    request
}
#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
pub(super) enum QuotaFailure {
    Exhausted,
    UpstreamExhausted,
    RecoveryInProgress,
    Cooling,
}

impl QuotaFailure {
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::Exhausted | Self::UpstreamExhausted => "account_quota_exhausted",
            Self::RecoveryInProgress => "recovery_probe_in_progress",
            Self::Cooling => "rate_limit_cooldown",
        }
    }
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
pub(super) enum Failure {
    Rate,
    Quota(QuotaFailure),
    Access(AccessRejection),
    Transient,
    Context,
    Stop,
    Uncertain,
}
pub(super) fn failure(status: StatusCode, response: &Response) -> Failure {
    if response
        .extensions()
        .get::<crate::observation::proxy::UncertainSend>()
        .is_some()
    {
        Failure::Uncertain
    } else if response.extensions().get::<PermanentReject>().is_some() {
        Failure::Stop
    } else if let Some(access) = response.extensions().get::<AccessRejection>() {
        Failure::Access(*access)
    } else if response.extensions().get::<ConfirmedQuota>().is_some() {
        Failure::Quota(QuotaFailure::UpstreamExhausted)
    } else if response
        .extensions()
        .get::<openrouter_budget::InFlightBudget>()
        .is_some()
    {
        Failure::Rate
    } else if let Some(blocked) = response.extensions().get::<AccountQuotaBlocked>() {
        Failure::Quota(match blocked.0 {
            "recovery_probe_in_progress" => QuotaFailure::RecoveryInProgress,
            "rate_limit_cooldown" => QuotaFailure::Cooling,
            _ => QuotaFailure::Exhausted,
        })
    } else if response.extensions().get::<Reason>() == Some(&Reason::RateLimitCooldown) {
        Failure::Rate
    } else if matches!(
        response.extensions().get::<Reason>(),
        Some(Reason::FailureCooldown | Reason::RecoveryInProgress)
    ) {
        Failure::Transient
    } else if status == StatusCode::TOO_MANY_REQUESTS
        && response
            .extensions()
            .get::<crate::observation::proxy::LocalCapacity>()
            .is_none()
    {
        Failure::Rate
    } else if [500, 502, 503, 504, 529].contains(&status.as_u16())
        && response
            .extensions()
            .get::<crate::observation::proxy::LocalCapacity>()
            .is_none()
    {
        Failure::Transient
    } else {
        Failure::Stop
    }
}
pub(super) fn retry_seconds(response: &Response, fallback: u64) -> u64 {
    single_retry_after(response.headers())
        .and_then(|v| retry_after_seconds(v, chrono::Utc::now()))
        .unwrap_or(fallback)
        .clamp(1, 3600)
}

pub(in crate::observation) fn single_retry_after(headers: &HeaderMap) -> Option<&HeaderValue> {
    let mut values = headers.get_all("retry-after").iter();
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

pub(in crate::observation) fn retry_after_seconds(
    value: &HeaderValue,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<u64> {
    let value = value.to_str().ok()?;
    value.parse::<u64>().ok().or_else(|| {
        chrono::DateTime::parse_from_rfc2822(value)
            .ok()
            .map(|time| time.timestamp().saturating_sub(now.timestamp()).max(0) as u64)
    })
}
fn openrouter_reply_status(error: &serde_json::Value, kind: Option<&str>) -> Option<StatusCode> {
    let wire = error["code"]
        .as_u64()
        .and_then(|code| u16::try_from(code).ok())
        .and_then(|code| StatusCode::from_u16(code).ok())
        .filter(|status| status.is_client_error() || status.is_server_error());
    let status = match kind {
        Some("authentication") => StatusCode::UNAUTHORIZED,
        Some("payment_required") => StatusCode::PAYMENT_REQUIRED,
        Some("permission_denied" | "content_policy_violation" | "refusal") => StatusCode::FORBIDDEN,
        Some("not_found" | "image_not_found") => StatusCode::NOT_FOUND,
        Some("rate_limit_exceeded") => StatusCode::TOO_MANY_REQUESTS,
        Some("precondition_failed") => StatusCode::PRECONDITION_FAILED,
        Some("payload_too_large") => StatusCode::PAYLOAD_TOO_LARGE,
        Some("unprocessable") => StatusCode::UNPROCESSABLE_ENTITY,
        Some(
            "invalid_request"
            | "invalid_prompt"
            | "max_tokens_exceeded"
            | "token_limit_exceeded"
            | "string_too_long"
            | "invalid_image"
            | "image_too_large"
            | "unsupported_image_format"
            | "image_download_failed",
        ) => StatusCode::BAD_REQUEST,
        Some("provider_overloaded") => StatusCode::SERVICE_UNAVAILABLE,
        Some("provider_unavailable") => StatusCode::BAD_GATEWAY,
        Some("server") => StatusCode::INTERNAL_SERVER_ERROR,
        Some("timeout") => StatusCode::GATEWAY_TIMEOUT,
        _ => return wire,
    };
    // Conflicting wire evidence cannot promote a permanent rejection to a retry.
    if let Some(wire) = wire
        && wire.is_client_error()
        && wire != StatusCode::TOO_MANY_REQUESTS
        && (status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS)
    {
        return Some(wire);
    }
    Some(status)
}

pub(in crate::observation) fn reply_rejection(
    value: &serde_json::Value,
    openrouter: bool,
    retry_after: Option<&HeaderValue>,
) -> Option<Response> {
    let error = crate::gateway::protocol::reply_error(value)?;
    let code = error["code"].as_str();
    let kind = error["type"].as_str().filter(|kind| *kind != "error");
    let provider_kind = openrouter
        .then(|| {
            error["metadata"]["error_type"]
                .as_str()
                .or_else(|| error["error_type"].as_str())
                .or_else(|| {
                    if value["type"] == "response.failed" {
                        value["response"]["error_type"].as_str()
                    } else {
                        value["error_type"].as_str()
                    }
                })
        })
        .flatten();
    if !error.is_object() {
        return None;
    }
    if provider_kind == Some("context_length_exceeded")
        || crate::observation::context_budget::is_context_rejection(error)
    {
        return Some(crate::observation::context_budget::upstream_rejection());
    }
    let official_status = openrouter
        .then(|| openrouter_reply_status(error, provider_kind))
        .flatten();
    if official_status.is_none()
        && kind.is_none()
        && code.is_none()
        && !error["message"].is_string()
    {
        return None;
    }
    let kind = kind.or(code).unwrap_or("");
    let permanent = code.is_some_and(permanent_error) || permanent_error(kind);
    // An access error embedded in HTTP 200 cannot authorize a second send.
    let native_status = match (kind, code) {
        (_, Some("invalid_api_key")) => StatusCode::UNAUTHORIZED,
        (_, Some("model_access_denied" | "model_not_found")) => StatusCode::FORBIDDEN,
        ("rate_limit_error" | "rate_limit_exceeded", _) => StatusCode::TOO_MANY_REQUESTS,
        ("invalid_request_error", _) => StatusCode::BAD_REQUEST,
        ("authentication_error", _) => StatusCode::UNAUTHORIZED,
        ("permission_error", _) => StatusCode::FORBIDDEN,
        ("not_found_error", _) => StatusCode::NOT_FOUND,
        _ if permanent => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::BAD_GATEWAY,
    };
    let status = match official_status {
        Some(status)
            if native_status.is_client_error()
                && native_status != StatusCode::TOO_MANY_REQUESTS
                && (status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS) =>
        {
            native_status
        }
        Some(status) => status,
        None => native_status,
    };
    let mut response = rejection(status, "上游在模型输出前返回协议错误");
    if let Some(value) = retry_after {
        response.headers_mut().insert("retry-after", value.clone());
    } else {
        response.headers_mut().remove("retry-after");
    }
    if permanent {
        response.extensions_mut().insert(PermanentReject);
    }
    Some(response)
}
/// Consume only a bounded protocol prelude before committing headers/events.
pub(in crate::observation) async fn preflight(
    response: Response,
    protocol: &str,
    streamed: bool,
) -> Result<Response, Response> {
    if !response.status().is_success() {
        let (mut parts, body) = response.into_parts();
        let bytes = match axum::body::to_bytes(body, 64 * 1024).await {
            Ok(b) => b,
            Err(_) => {
                let mut response = rejection(parts.status, "上游错误响应超限或读取失败");
                response.headers_mut().remove("retry-after");
                if let Some(retry) = single_retry_after(&parts.headers) {
                    response.headers_mut().insert("retry-after", retry.clone());
                }
                response.extensions_mut().extend(parts.extensions);
                return Err(response);
            }
        };
        use crate::observation::context_budget;
        if parts
            .extensions
            .get::<context_budget::RawClientError>()
            .is_some()
            && context_budget::confirmed_overflow(parts.status, &bytes)
        {
            let mut result = context_budget::upstream_rejection();
            result
                .extensions_mut()
                .insert(context_budget::ConfirmedOverflow);
            return Err(result);
        }
        mark_upstream_rejection(parts.status, &bytes, &mut parts.extensions);
        if let Some(access) = parts.extensions.get::<AccessRejection>() {
            return Err(access.response());
        }
        return Err(Response::from_parts(parts, Body::from(bytes)));
    }
    let sse = crate::observation::stream::is_event_stream(response.headers());
    let (parts, body) = response.into_parts();
    let openrouter = parts.extensions.get::<OpenRouterReply>().is_some();
    let classify = |value| reply_rejection(value, openrouter, single_retry_after(&parts.headers));
    let mut input = body.into_data_stream();
    let mut chunks = vec![];
    let mut bytes = 0usize;
    let limit = if sse { 256 * 1024 } else { 8 * 1024 * 1024 };
    let mut decoder = crate::gateway::stream::Decoder::new(protocol);
    loop {
        match input.next().await {
            Some(Ok(chunk)) => {
                let mut ready = false;
                if sse {
                    use crate::gateway::stream::Delta;
                    let prefix = &chunk[..chunk.len().min(limit - bytes)];
                    let decoded = decoder.feed_each(prefix, |delta| {
                        ready |= match delta {
                            Delta::Text(text) | Delta::Refusal(text) => !text.is_empty(),
                            Delta::Tool(..) | Delta::End => true,
                            _ => false,
                        };
                        Ok(())
                    });
                    if decoded.is_err() && !ready {
                        // A converted stream may contain a synthetic error event.
                        // Only the original upstream event can authorize another send.
                        let response = match parts
                            .extensions
                            .get::<crate::observation::proxy::ConvertedStreamRejection>(
                        ) {
                            Some(rejection) => rejection.0.get().and_then(classify),
                            None => decoder.take_rejection().as_ref().and_then(classify),
                        };
                        return Err(response.unwrap_or_else(|| {
                            crate::observation::proxy::uncertain_response(
                                "上游在模型输出前返回无效事件",
                            )
                        }));
                    }
                }
                bytes = bytes.saturating_add(chunk.len());
                if !ready && bytes > limit {
                    return Err(crate::observation::proxy::uncertain_response(
                        "响应预检超过大小限制；未拼接其他模型输出",
                    ));
                }
                chunks.push(chunk);
                if ready {
                    break;
                }
            }
            Some(Err(_)) => {
                return Err(crate::observation::proxy::uncertain_response(
                    "上游在模型输出前中断",
                ));
            }
            None => {
                if sse {
                    return Err(crate::observation::proxy::uncertain_response(
                        "上游未产生完整模型响应",
                    ));
                }
                let raw = chunks
                    .iter()
                    .flat_map(|b| b.iter().copied())
                    .collect::<Vec<_>>();
                let value = serde_json::from_slice::<serde_json::Value>(&raw).ok();
                if let Some(error) = value.as_ref().and_then(classify) {
                    return Err(error);
                }
                if !value.is_some_and(|v| {
                    if protocol == "responses" {
                        v.get("error").is_none_or(|error| error.is_null())
                            && v["object"] == "response"
                            && matches!(v["status"].as_str(), Some("completed" | "incomplete"))
                            && v["output"].is_array()
                    } else if protocol == "chat-completions" {
                        v.get("error").is_none_or(|error| error.is_null())
                            && v["object"] == "chat.completion"
                            && v["choices"].as_array().is_some_and(|choices| {
                                choices.len() == 1 && choices[0]["message"]["role"] == "assistant"
                            })
                    } else {
                        v.get("error").is_none() && v["type"] == "message"
                    }
                }) {
                    return Err(crate::observation::proxy::uncertain_response(
                        "上游未返回有效模型响应",
                    ));
                }
                break;
            }
        }
    }
    if sse != streamed {
        return Err(crate::observation::proxy::uncertain_response(
            "上游响应的流式格式与请求不符",
        ));
    }
    let stream = async_stream::stream! {for chunk in chunks {yield Ok::<_,axum::Error>(chunk);}while let Some(chunk)=input.next().await {yield chunk;}};
    Ok(Response::from_parts(parts, Body::from_stream(stream)))
}
