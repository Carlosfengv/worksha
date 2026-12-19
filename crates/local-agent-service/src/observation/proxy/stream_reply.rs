use super::{
    ConvertedStreamRejection, Forward, dynamic_route::FallbackNotice, ingress::Permit,
    uncertain_response, upstream_call::UpstreamReply, wire_prep::PreparedWire,
};
use crate::{AppState, observation::stream::decode};
use axum::{
    body::{Body, Bytes},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use local_agent_core::domain::protocol::{Finished, Output, ProtocolAdapter};
use std::{sync::Arc, time::Duration};

fn annotate_response(
    response: Response,
    state: &AppState,
    fallback_notice: &Option<FallbackNotice>,
    body: &Bytes,
) -> Response {
    if let Some((binding_id, turn, selected)) = fallback_notice {
        crate::observation::route_notices::apply(
            response,
            state.clone(),
            binding_id.clone(),
            turn.clone(),
            selected.clone(),
            body,
        )
    } else {
        response
    }
}

pub(super) async fn deliver_converted(
    state: &AppState,
    binding: &Forward,
    mut wire: PreparedWire,
    mut reply: UpstreamReply,
    permit: Permit,
    fallback_notice: &Option<FallbackNotice>,
    request_body: &Bytes,
) -> Response {
    let id = reply.guard.id.clone();
    if reply.compressed || (wire.streamed && !reply.sse) || (!wire.streamed && reply.sse) {
        reply
            .guard
            .finish("error", Some("上游流式 / 编码类型与请求不符"));
        return uncertain_response("上游返回的流式或编码类型无法转换");
    }
    if !wire.streamed {
        let mut sample = reply.diagnostic_body.take();
        let mut response = reply.response;
        let deadline = tokio::time::Instant::now() + crate::observation::delivery::REQUEST_LIMIT;
        loop {
            match tokio::time::timeout_at(
                deadline.min(tokio::time::Instant::now() + Duration::from_secs(120)),
                response.chunk(),
            )
            .await
            {
                Ok(Ok(Some(chunk)))
                    if wire.native_protocol.json_bytes().len() + chunk.len() <= 8 * 1024 * 1024 =>
                {
                    if let Some(sample) = &mut sample {
                        sample.feed(&chunk);
                    }
                    if wire.native_protocol.feed(&chunk).await.is_err() {
                        reply
                            .guard
                            .finish("interrupted", Some("转换响应超限、中断或超时"));
                        return uncertain_response("上游响应超限、中断或超时");
                    }
                }
                Ok(Ok(None)) => break,
                _ => {
                    reply
                        .guard
                        .finish("interrupted", Some("转换响应超限、中断或超时"));
                    return uncertain_response("上游响应超限、中断或超时");
                }
            }
        }
        if let Some(sample) = sample {
            sample.finish(true);
        }
        // Accounting is independent of rendering: even an unsupported answer
        // can contain authoritative final usage that must survive the failure.
        let mut update = decode(
            wire.native_protocol.json_bytes(),
            &binding.provider.protocol,
        );
        update.generated = false;
        update.text = false;
        update.estimated_tokens = 0.0;
        let upstream_status = update.terminal;
        state.observation.hub.update(&id, update);
        let result = wire.native_protocol.finish().await;
        reply.guard.verified_usage = true;
        return match result {
            Ok(Finished::Json(v)) => {
                if let Some(client_response_id) = wire.native_protocol.response_id() {
                    state
                        .observation
                        .hub
                        .client_response_id(&id, client_response_id);
                }
                reply.guard.finish(
                    if upstream_status == Some("incomplete")
                        || wire.native_protocol.end_status() == "incomplete"
                    {
                        "incomplete"
                    } else {
                        "success"
                    },
                    None,
                );
                reply.guard.wait_budget().await;
                annotate_response(
                    axum::Json(v).into_response(),
                    state,
                    fallback_notice,
                    request_body,
                )
            }
            Ok(Finished::Stream(_)) => {
                reply
                    .guard
                    .finish("error", Some("协议转换返回了不匹配的结果"));
                uncertain_response("协议转换返回了不匹配的结果")
            }
            Err(message) => {
                reply.guard.finish("error", Some(message));
                reply.guard.wait_budget().await;
                serde_json::from_slice(wire.native_protocol.json_bytes())
                    .ok()
                    .as_ref()
                    .and_then(|value| {
                        crate::observation::policy::reply_rejection(
                            value,
                            reply.openrouter_reply,
                            reply.retry_after.as_ref(),
                        )
                    })
                    .unwrap_or_else(|| uncertain_response(message))
            }
        };
    }

    let observation = state.observation.clone();
    let recovery = Arc::new(crate::observation::delivery::Recovery::default());
    let delivery_recovery = recovery.clone();
    let start = match wire
        .native_protocol
        .start_stream(wire.upstream_wire, wire.client_wire)
    {
        Ok(start) => start,
        Err(message) => {
            reply.guard.finish("error", Some(message));
            return uncertain_response(message);
        }
    };
    let delivery_id = id.clone();
    let delivery_observation = observation.clone();
    let stream_rejection = ConvertedStreamRejection::default();
    let recorded_rejection = stream_rejection.clone();
    let mut native_protocol = wire.native_protocol;
    let upstream_wire = wire.upstream_wire;
    let mut guard = reply.guard;
    let response = reply.response;
    let mut sample = reply.diagnostic_body;
    let stream = async_stream::stream! {
        let _permit = permit;
        let deadline = tokio::time::Instant::now() + crate::observation::delivery::REQUEST_LIMIT;
        let mut metrics = upstream_wire.metric_stream();
        let mut input = response.bytes_stream();
        if let Some(response_id) = native_protocol.response_id() {
            observation.hub.client_response_id(&id, response_id);
        }
        yield Ok::<_, std::io::Error>(Bytes::from(start));
        loop {
            let wait = Duration::from_secs(120)
                .min(deadline.saturating_duration_since(tokio::time::Instant::now()));
            match tokio::time::timeout(wait, input.next()).await {
                Ok(Some(Ok(chunk))) => {
                    if !recovery.allows(chunk.len()) {
                        break;
                    }
                    if let Some(sample) = &mut sample {
                        sample.feed(&chunk);
                    }
                    let received_at = std::time::Instant::now();
                    observation.hub.touch(&id);
                    let mut generated = false;
                    for update in metrics.feed(&chunk) {
                        generated |= update.generated;
                        observation.hub.update_at(&id, update, received_at);
                    }
                    let mut output = Output::default();
                    let converted = native_protocol.feed_stream(&chunk, &mut output);
                    if let Err(message) = converted {
                        guard.finish("error", Some(message));
                        if let Some(rejection) = native_protocol.take_rejection() {
                            let _ = recorded_rejection.0.set(rejection);
                        }
                    } else if output.complete {
                        if let Some(sample) = sample.take() {
                            sample.finish(true);
                        }
                        // A client may close as soon as it receives the terminal event.
                        guard.verified_usage = true;
                        guard.finish(native_protocol.end_status(), None);
                        guard.wait_budget().await;
                    } else if generated {
                        guard.confirm_output().await;
                    }
                    for part in output.chunks {
                        if !part.is_empty() {
                            yield Ok(Bytes::from(part));
                        }
                    }
                    if output.complete {
                        break;
                    }
                    if converted.is_err() {
                        yield Ok(Bytes::from(native_protocol.error()));
                        let recovery_deadline = deadline
                            .min(tokio::time::Instant::now() + crate::observation::delivery::RECOVERY_LIMIT);
                        let mut bytes = 0usize;
                        loop {
                            match tokio::time::timeout_at(recovery_deadline, input.next()).await {
                                Ok(Some(Ok(chunk))) => {
                                    bytes = bytes.saturating_add(chunk.len());
                                    if bytes > crate::observation::delivery::RECOVERY_BYTES {
                                        break;
                                    }
                                    for update in metrics.feed(&chunk) {
                                        observation.hub.update(&id, update);
                                    }
                                }
                                Ok(None) => {
                                    for update in metrics.end() {
                                        observation.hub.update(&id, update);
                                    }
                                    break;
                                }
                                _ => break,
                            }
                        }
                        break;
                    }
                }
                Ok(None) => {
                    for update in metrics.end() {
                        observation.hub.update(&id, update);
                    }
                    let output = native_protocol.finish().await;
                    match output {
                        Ok(Finished::Stream(output)) if output.complete => {
                            if let Some(sample) = sample.take() {
                                sample.finish(true);
                            }
                            guard.verified_usage = true;
                            guard.finish(native_protocol.end_status(), None);
                            guard.wait_budget().await;
                            for part in output.chunks {
                                if !part.is_empty() {
                                    yield Ok(Bytes::from(part));
                                }
                            }
                        }
                        _ => {
                            guard.finish("interrupted", Some("上游在完整结束事件前断开"));
                            yield Ok(Bytes::from(native_protocol.error()));
                        }
                    }
                    break;
                }
                _ => {
                    guard.finish("interrupted", Some("转换流中断或等待超时"));
                    yield Ok(Bytes::from(native_protocol.error()));
                    break;
                }
            }
        }
    };
    let mut result = (
        [
            ("content-type", "text/event-stream"),
            ("cache-control", "no-cache"),
            ("x-accel-buffering", "no"),
        ],
        crate::observation::delivery::body(
            stream,
            delivery_observation,
            delivery_id,
            delivery_recovery,
        ),
    )
        .into_response();
    result.extensions_mut().insert(stream_rejection);
    if reply.openrouter_reply {
        result
            .extensions_mut()
            .insert(crate::observation::policy::OpenRouterReply);
    }
    if let Some(value) = reply.retry_after {
        result.headers_mut().insert("retry-after", value);
    }
    annotate_response(result, state, fallback_notice, request_body)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn deliver_passthrough(
    state: &AppState,
    binding: &Forward,
    wire: PreparedWire,
    mut reply: UpstreamReply,
    permit: Permit,
    service_attempt: bool,
    fallback_notice: &Option<FallbackNotice>,
    request_body: &Bytes,
) -> Response {
    let status = reply.status;
    let sse = reply.sse;
    let compressed = reply.compressed;
    let mismatched_reply = service_attempt && status.is_success() && wire.streamed != sse;
    reply.guard.mismatched_reply = mismatched_reply;
    let mut headers = HeaderMap::new();
    for (name, value) in reply.response.headers() {
        let key = name.as_str();
        if [
            "content-type",
            "content-encoding",
            "cache-control",
            "request-id",
            "x-request-id",
            "retry-after",
        ]
        .contains(&key)
            || key.starts_with("x-ratelimit-")
        {
            headers.append(name, value.clone());
        }
    }
    headers.insert(
        "x-accel-buffering",
        axum::http::HeaderValue::from_static("no"),
    );
    let protocol = binding.provider.protocol.clone();
    let observation = state.observation.clone();
    let id = reply.guard.id.clone();
    let delivery_id = id.clone();
    let delivery_observation = observation.clone();
    let recovery = Arc::new(crate::observation::delivery::Recovery::default());
    let delivery_recovery = recovery.clone();
    let mut guard = reply.guard;
    let response = reply.response;
    let mut sample = reply.diagnostic_body;
    let upstream_wire = wire.upstream_wire;
    let stream = async_stream::try_stream! {
        let _permit = permit;
        let mut decoder = upstream_wire.metric_stream();
        let mut input = response.bytes_stream();
        let mut terminal = None;
        let mut json = Vec::new();
        let mut total = 0usize;
        let deadline = tokio::time::Instant::now() + crate::observation::delivery::REQUEST_LIMIT;
        loop {
            let wait = Duration::from_secs(120)
                .min(deadline.saturating_duration_since(tokio::time::Instant::now()));
            let next = tokio::time::timeout(wait, input.next()).await;
            match next {
                Ok(Some(Ok(chunk))) => {
                    if !recovery.allows(chunk.len()) {
                        break;
                    }
                    if let Some(sample) = &mut sample {
                        sample.feed(&chunk);
                    }
                    observation.hub.touch(&id);
                    if sse && status.is_success() {
                        let received_at = std::time::Instant::now();
                        let mut generated = false;
                        for update in decoder.feed(&chunk) {
                            generated |= update.generated;
                            if let Some(state) = update.terminal {
                                terminal = Some(state);
                            }
                            observation.hub.update_at(&id, update, received_at);
                        }
                        if let Some(state) = terminal {
                            if let Some(sample) = sample.take() {
                                sample.finish(true);
                            }
                            guard.verified_usage = true;
                            guard.finish(state, None);
                            guard.wait_budget().await;
                        } else if generated {
                            guard.confirm_output().await;
                        }
                    } else if !sse && !compressed {
                        total = total.saturating_add(chunk.len());
                        if total <= 8 * 1024 * 1024 {
                            json.extend_from_slice(&chunk);
                        } else {
                            json.clear();
                        }
                    }
                    yield chunk;
                    if sse && terminal.is_some() {
                        break;
                    }
                }
                Ok(None) => {
                    if sse && status.is_success() {
                        for update in decoder.end() {
                            if let Some(state) = update.terminal {
                                terminal = Some(state);
                            }
                            observation.hub.update(&id, update);
                        }
                    }
                    if !sse && !compressed {
                        let mut update = decode(&json, &protocol);
                        update.generated = false;
                        update.text = false;
                        update.estimated_tokens = 0.0;
                        if let Some(state) = update.terminal {
                            terminal = Some(state);
                        }
                        observation.hub.update(&id, update);
                    }
                    let final_status = if !status.is_success() {
                        "error"
                    } else {
                        terminal.unwrap_or("interrupted")
                    };
                    if let Some(sample) = sample.take() {
                        sample.finish(!sse || terminal.is_some());
                    }
                    guard.verified_usage = !compressed
                        && ((!sse && total <= 8 * 1024 * 1024) || terminal.is_some());
                    guard.finish(
                        final_status,
                        if compressed {
                            Some("上游返回压缩内容，已原样转发；流式计时和用量不可测")
                        } else if sse && terminal.is_none() {
                            Some("连接在协议结束事件前关闭，计时样本不进入成功分布")
                        } else {
                            None
                        },
                    );
                    guard.wait_budget().await;
                    break;
                }
                Ok(Some(Err(_))) => {
                    guard.finish("interrupted", Some("上游流读取中断"));
                    Err(std::io::Error::other("上游流读取中断"))?;
                }
                Err(_) => {
                    guard.finish("interrupted", Some("上游流超过 120 秒没有数据"));
                    Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "上游流等待超时",
                    ))?;
                }
            }
        }
    };
    let stream = stream.map(|item: Result<Bytes, std::io::Error>| item);
    let mut result = Response::new(if mismatched_reply {
        // Nothing from this wire format can be delivered as a successful reply.
        // Preflight reads a bounded prefix directly for errors and accounting.
        Body::from_stream(stream)
    } else {
        crate::observation::delivery::body(
            stream,
            delivery_observation,
            delivery_id,
            delivery_recovery,
        )
    });
    *result.status_mut() = status;
    *result.headers_mut() = headers;
    if service_attempt && !compressed && !sse && matches!(status.as_u16(), 400 | 413 | 422) {
        result
            .extensions_mut()
            .insert(crate::observation::context_budget::RawClientError);
    }
    if reply.openrouter_reply {
        result
            .extensions_mut()
            .insert(crate::observation::policy::OpenRouterReply);
    }
    if mismatched_reply {
        match crate::observation::policy::preflight(result, &binding.client_protocol, wire.streamed)
            .await
        {
            Ok(response) | Err(response) => response,
        }
    } else {
        annotate_response(result, state, fallback_notice, request_body)
    }
}
