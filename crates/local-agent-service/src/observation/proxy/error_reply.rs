use super::{Forward, Guard, ObservedHttpFailure, reject, upstream_call::UpstreamReply};
use crate::{AppState, observation::stream::decode};
use axum::{http::StatusCode, response::Response};
use futures_util::StreamExt;

pub(super) struct ErrorReplyFlags {
    pub codex_upstream_502: bool,
    pub service_access_error: bool,
    pub budget_credential: Option<String>,
    pub balance_target: Option<(crate::billing::BalanceProvider, String)>,
    pub observed_http_failure: bool,
}

impl ErrorReplyFlags {
    pub(super) fn should_intercept(&self, status: StatusCode, converted: bool) -> bool {
        !status.is_success()
            && (converted
                || self.codex_upstream_502
                || self.service_access_error
                || self.budget_credential.is_some()
                || self.balance_target.is_some()
                || self.observed_http_failure)
    }
}

pub(super) async fn handle_error_reply(
    state: &AppState,
    binding: &Forward,
    mut reply: UpstreamReply,
    flags: ErrorReplyFlags,
) -> Response {
    let status = reply.status;
    let id = reply.guard.id.clone();
    let deadline = tokio::time::Instant::now() + crate::observation::delivery::RECOVERY_LIMIT;
    let mut input = reply.response.bytes_stream();
    let mut bytes = Vec::new();
    let complete = loop {
        match tokio::time::timeout_at(deadline, input.next()).await {
            Ok(Some(Ok(chunk))) if bytes.len() + chunk.len() <= 64 * 1024 => {
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break true,
            _ => break false,
        }
    };
    if let Some(mut sample) = reply.diagnostic_body.take() {
        sample.feed(&bytes);
        sample.finish(complete);
    }
    // A bounded prefix can parse as JSON even when the response did not
    // finish. Only the complete error body is accounting evidence.
    if complete {
        let mut update = decode(&bytes, &binding.provider.protocol);
        update.generated = false;
        update.text = false;
        update.estimated_tokens = 0.0;
        state.observation.hub.update(&id, update);
        reply.guard.verified_usage = !reply.compressed;
    }
    if crate::observation::context_budget::is_context_error(&bytes) {
        use crate::observation::context_budget;
        finish_error_guard(&mut reply.guard, "上游上下文超限").await;
        let mut result = context_budget::upstream_rejection();
        if complete
            && !reply.compressed
            && !reply.sse
            && context_budget::confirmed_overflow(status, &bytes)
        {
            result
                .extensions_mut()
                .insert(context_budget::ConfirmedOverflow);
        }
        return result;
    }
    let budget = flags
        .budget_credential
        .filter(|_| complete && !reply.compressed)
        .and_then(|credential| {
            crate::observation::policy::openrouter_budget::parse(
                status,
                &bytes,
                reply.retry_after.as_ref(),
                credential,
                reply.observed_at,
            )
        });
    let balance = flags
        .balance_target
        .filter(|_| complete && !reply.compressed)
        .and_then(|target| {
            crate::observation::policy::balance_rejection::parse(
                target,
                status,
                &bytes,
                reply.observed_at,
            )
        });
    let issue = if balance.is_some() {
        "上游确认此凭据的余额或调用额度不可用"
    } else if let Some(budget) = &budget {
        budget.message()
    } else if status == StatusCode::UNAUTHORIZED {
        "上游拒绝鉴权，请检查账号凭据"
    } else if status == StatusCode::FORBIDDEN {
        "上游拒绝访问，请检查账号权限"
    } else if flags.codex_upstream_502 {
        "请求已到达 Worksha，但上游模型接口返回 502。请在 Worksha 的「请求」查看对应记录。"
    } else {
        upstream_rejection(&bytes)
    };
    let mut result = reject(status, issue);
    if flags.observed_http_failure {
        result.extensions_mut().insert(ObservedHttpFailure);
    }
    if let Some(balance) = balance {
        result
            .extensions_mut()
            .insert(crate::observation::policy::ConfirmedQuota::Balance(balance));
    } else {
        crate::observation::policy::mark_upstream_rejection(
            if complete {
                status
            } else {
                StatusCode::BAD_GATEWAY
            },
            &bytes,
            result.extensions_mut(),
        );
    }
    if let Some(budget) = budget {
        budget.mark(result.extensions_mut());
    }
    if let Some(access) = result
        .extensions()
        .get::<crate::observation::policy::AccessRejection>()
    {
        reply.guard.finish("error", Some(access.message()));
        return access.response();
    }
    finish_error_guard(&mut reply.guard, issue).await;
    if let Some(value) = reply.retry_after {
        result.headers_mut().insert("retry-after", value);
    }
    result
}

async fn finish_error_guard(guard: &mut Guard, issue: &str) {
    guard.finish("error", Some(issue));
    guard.wait_budget().await;
}

pub(super) fn upstream_rejection(bytes: &[u8]) -> &'static str {
    let value: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
    let message = value["error"]["message"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    // Return fixed diagnostics only, never upstream bodies that may echo prompts or secrets.
    if message.contains("reasoning_content") {
        "上游拒绝请求：助手历史缺少有效思考内容，请开启新会话或使用原连接"
    } else if message.contains("tool_choice") {
        "上游拒绝请求：工具选择与当前思考模式不兼容"
    } else if message.contains("messages") || message.contains("content") {
        "上游拒绝请求：对话角色或内容格式不符合接口要求"
    } else if message.contains("max_tokens") {
        "上游拒绝请求：输出 Token 上限不符合模型要求"
    } else if message.contains("tools") || message.contains("schema") {
        "上游拒绝请求：工具定义或参数格式不符合接口要求"
    } else {
        "上游拒绝跨协议请求；请检查权限、额度与模型能力"
    }
}
