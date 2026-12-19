//! Text tokenization and protocol framing estimates; transport byte limits are separate.
use local_agent_core::{
    Provider,
    model_services::{Capabilities, ContextBudget, ServiceAttachment, ServiceSelection},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use tokenizers::Tokenizer;

fn tokenizer(flash: bool) -> Result<&'static Tokenizer, &'static str> {
    static PRO: OnceLock<Result<Tokenizer, String>> = OnceLock::new();
    static FLASH: OnceLock<Result<Tokenizer, String>> = OnceLock::new();
    let slot = if flash { &FLASH } else { &PRO };
    slot.get_or_init(|| {
        use std::io::Read;
        let bytes = include_bytes!("../../assets/tokenizers/tokenizers.zip");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice()))
            .map_err(|e| e.to_string())?;
        let mut file = archive
            .by_name(if flash {
                "deepseek-v4-flash.json"
            } else {
                "deepseek-v4-pro.json"
            })
            .map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        file.by_ref()
            .take(8 * 1024 * 1024)
            .read_to_end(&mut raw)
            .map_err(|e| e.to_string())?;
        Tokenizer::from_bytes(&raw).map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|_| "入口分词数据无法读取，未向上游发送请求")
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(super) enum Counter {
    Portable,
    DeepSeekFlash,
    DeepSeekPro,
}

impl Counter {
    pub fn for_provider(provider: Option<&Provider>) -> Self {
        let Some(provider) = provider.filter(|p| {
            url::Url::parse(&p.endpoint).is_ok_and(|u| u.host_str() == Some("api.deepseek.com"))
        }) else {
            return Self::Portable;
        };
        if provider.model.starts_with("deepseek-v4-pro") {
            Self::DeepSeekPro
        } else if provider.model.starts_with("deepseek-flash")
            || provider.model.starts_with("deepseek-v4-flash")
        {
            Self::DeepSeekFlash
        } else {
            Self::Portable
        }
    }
}

pub(super) fn inspect(
    body: &Value,
    caps: &Capabilities,
    provider: Option<&Provider>,
) -> Result<ContextBudget, &'static str> {
    let input = json!({"system":body.get("system"),"messages":body.get("messages"),"tools":body.get("tools"),"tool_choice":body.get("tool_choice")});
    let text = serde_json::to_string(&input).map_err(|_| "请求输入无法计数")?;
    let counter = Counter::for_provider(provider);
    let deepseek = counter != Counter::Portable;
    let count = if deepseek {
        tokenizer(counter == Counter::DeepSeekFlash)?
            .encode(text.as_str(), false)
            .map_err(|_| "请求输入无法分词")?
            .len() as u64
    } else {
        // Portable estimate only, never presented as an exact model token count.
        let ascii = text.chars().filter(char::is_ascii).count() as u64;
        let other = text.chars().filter(|c| !c.is_ascii()).count() as u64;
        ascii.div_ceil(3) + other * 2
    };
    let messages = body["messages"].as_array().map_or(0, Vec::len) as u64;
    Ok(ContextBudget {
        input_tokens: count + count.div_ceil(10) + 256 + messages * 16,
        output_tokens: body["max_tokens"].as_u64().unwrap_or(0),
        context_window: caps.context_window,
        method: if deepseek {
            "deepseek-v4-tokenizer-with-framing-margin"
        } else {
            "portable-text-estimate-with-framing-margin"
        }
        .into(),
        estimated: true,
    })
}
// Carried only in this request's extensions through policy admission/rebuilds.
// Include all inputs so a different attempt cannot reuse a stale token budget.
#[derive(Clone)]
pub(super) struct Evaluation {
    fingerprint: [u8; 32],
    pub budget: ContextBudget,
}

fn evaluate_once(
    body: &Value,
    caps: &Capabilities,
    provider: &Provider,
    previous: Option<Evaluation>,
) -> Result<Evaluation, &'static str> {
    let input = serde_json::to_vec(&(body, caps, provider)).map_err(|_| "请求输入无法计数")?;
    let fingerprint = Sha256::digest(input).into();
    if let Some(previous) = previous
        && previous.fingerprint == fingerprint
    {
        return Ok(previous);
    }
    Ok(Evaluation {
        fingerprint,
        budget: inspect(body, caps, Some(provider))?,
    })
}

static CAPACITY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[cfg(test)]
pub(super) async fn hold_budget_for_test() -> tokio::sync::SemaphorePermit<'static> {
    CAPACITY.acquire_many(4).await.unwrap()
}

pub(super) async fn evaluate(
    body: Value,
    caps: Capabilities,
    provider: Provider,
    previous: Option<Evaluation>,
) -> Result<Evaluation, &'static str> {
    let permit = CAPACITY.acquire().await.map_err(|_| "上下文计数暂不可用")?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        evaluate_once(&body, &caps, &provider, previous)
    })
    .await
    .map_err(|_| "上下文计数未完成")?
}
/// Only an unambiguous, completed HTTP refusal can authorize a second send.
/// SSE errors, truncated replies, generic text and generated content never do.
#[derive(Clone)]
pub(super) struct RawClientError;
#[derive(Clone)]
pub(super) struct ConfirmedOverflow;

pub(super) fn confirmed_overflow(status: axum::http::StatusCode, bytes: &[u8]) -> bool {
    if !matches!(status.as_u16(), 400 | 413 | 422) {
        return false;
    }
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    // An unfamiliar envelope might carry output or metering under a
    // provider-specific key. Only replay a plain API error.
    let error = &value["error"];
    (error["code"] == "context_length_exceeded" || error["type"] == "context_length_exceeded")
        && (value["type"].is_null() || value["type"] == "error")
        && value.as_object().is_some_and(|outer| {
            outer.iter().all(|(key, field)| {
                key == "error"
                    || field.is_null()
                    || (matches!(key.as_str(), "type" | "request_id") && field.is_string())
            })
        })
        && error.as_object().is_some_and(|fields| {
            fields.iter().all(|(key, field)| {
                field.is_null()
                    || (matches!(
                        key.as_str(),
                        "code" | "type" | "param" | "message" | "request_id"
                    ) && field.is_string())
            })
        })
}

pub(super) fn is_context_error(bytes: &[u8]) -> bool {
    let v: Value = serde_json::from_slice(bytes).unwrap_or_default();
    is_context_rejection(&v["error"])
}
pub(super) fn is_context_rejection(error: &Value) -> bool {
    let code = error["code"].as_str().unwrap_or("");
    let message = error["message"].as_str().unwrap_or("").to_ascii_lowercase();
    code == "context_length_exceeded"
        || error["type"] == "context_length_exceeded"
        || message.contains("maximum context length")
        || message.contains("context window")
        || message.contains("prompt is too long")
}
pub(super) fn upstream_rejection() -> axum::response::Response {
    use axum::response::IntoResponse;
    (axum::http::StatusCode::BAD_REQUEST,axum::Json(json!({"type":"error","error":{"type":"invalid_request_error","code":"context_length_exceeded","message":"Input exceeds the context window of this model. 上游拒绝上下文长度，请压缩历史或开启新会话。"}}))).into_response()
}

pub(super) fn over_limit(budget: &ContextBudget) -> bool {
    budget.input_tokens.saturating_add(budget.output_tokens) > u64::from(budget.context_window)
}

pub(super) fn initial_prompt_conflict(
    budget: &ContextBudget,
    service: Option<(&ServiceAttachment, &ServiceSelection)>,
) -> axum::response::Response {
    // Claude Code auto-compacts context_length_exceeded and retries generic 400s
    // with fewer features. Neither can resolve a conflict with the installed limit.
    let required = budget.input_tokens.saturating_add(budget.output_tokens);
    let alternative = service.and_then(|(attachment, selection)| {
        let catalog = &attachment.installed;
        if attachment.is_single_alias() || catalog.version_id != selection.service_version_id {
            return None;
        }
        catalog.models.iter().find(|model| {
            !catalog.routing_policy.disabled_models.contains(&model.id)
                && model.capabilities.covers(&selection.capabilities)
                && u64::from(model.capabilities.context_window) >= required
        })
    });
    let action = match alternative {
        Some(model) => format!(
            "可在 Claude Code 选择「{}」（{} Token）重试，或精简输入和工具。",
            model.name, model.capabilities.context_window
        ),
        None => "请选用更大窗口的模型，或精简输入和工具。调整路由组窗口后请同步模型目录。".into(),
    };
    let message = format!(
        "Worksha 首轮输入约 {} Token，预留输出 {}，合计约 {}，超过当前入口的 {} Token 上限。\
         暂无历史可压缩。{action}",
        budget.input_tokens, budget.output_tokens, required, budget.context_window,
    );
    initial_conflict(&message, Some(budget))
}

pub(super) fn initial_upstream_conflict() -> axum::response::Response {
    initial_conflict(
        "上游明确拒绝首轮输入长度，当前路由没有可用的更大窗口。暂无历史可压缩，请精简项目说明或工具，或选择更大窗口的服务。",
        None,
    )
}

fn initial_conflict(message: &str, budget: Option<&ContextBudget>) -> axum::response::Response {
    use axum::{Json, http::StatusCode, response::IntoResponse};
    (
        StatusCode::CONFLICT,
        [("x-should-retry", "false")],
        Json(json!({
            "type": "error",
            "error": {
                "type": "invalid_request_error",
                "code": "initial_prompt_over_budget",
                "message": message,
                "budget": budget,
            }
        })),
    )
        .into_response()
}

pub(super) fn rejection(budget: &ContextBudget) -> axum::response::Response {
    use axum::response::IntoResponse;
    (axum::http::StatusCode::BAD_REQUEST,axum::Json(json!({"type":"error","error":{"type":"invalid_request_error","code":"context_length_exceeded","message":"Input exceeds the context window of this model. 输入与输出预留超过入口上下文，请压缩历史或开启新会话。","budget":budget}}))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_synthetic_first_turn_keeps_one_margin_and_reserves_output() {
        let mut body = json!({"system":"","messages":[{"role":"user","content":"OK"}],"tools":[{"name":"read","input_schema":{"type":"object"}}],"tool_choice":null});
        let size = serde_json::to_vec(&body).unwrap().len();
        body["system"] = json!("s".repeat(47_014 * 3 - size));
        body["max_tokens"] = json!(8192);
        assert!(super::super::dynamic_turn::claude_initial_prompt(&body));
        for (window, denied) in [
            (32_000, true),
            (60_179, true),
            (60_180, false),
            (128_000, false),
        ] {
            let caps = Capabilities {
                context_window: window,
                ..Capabilities::default()
            };
            let b = inspect(&body, &caps, None).unwrap();
            assert_eq!((b.input_tokens, b.output_tokens), (51_988, 8192));
            assert_eq!(over_limit(&b), denied);
            if denied {
                let response = initial_prompt_conflict(&b, None);
                assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);
                assert_eq!(response.headers()["x-should-retry"], "false");
            }
        }
    }
    #[test]
    fn replay_requires_a_complete_structured_client_error_without_output() {
        use axum::http::StatusCode;
        let status = StatusCode::BAD_REQUEST;
        let code = json!({"code":"context_length_exceeded"});
        let plain = serde_json::to_vec(&json!({"error":code})).unwrap();
        assert!(confirmed_overflow(status, &plain));
        assert!(!confirmed_overflow(StatusCode::OK, &plain));
        assert!(!confirmed_overflow(StatusCode::BAD_GATEWAY, &plain));
        assert!(!confirmed_overflow(status, &plain[..plain.len() - 1]));
        for value in [
            json!({"error":{"message":"context window"}}),
            json!({"error":code,"usage":{"output_tokens":1}}),
            json!({"error":code,"choices":[{"text":"generated"}]}),
            json!({"error":code,"content":[{"type":"tool_use"}]}),
            json!({"error":code,"output_text":"generated"}),
            json!({"error":code,"type":"message"}),
            json!({"error":{"code":"context_length_exceeded","data":{"usage":1}}}),
            json!({"error":{"code":"context_length_exceeded","message":{"output":"partial"}}}),
        ] {
            assert!(!confirmed_overflow(
                status,
                &serde_json::to_vec(&value).unwrap()
            ));
        }
    }

    fn deepseek_provider() -> Provider {
        serde_json::from_value(json!({
            "id":"deepseek-test", "name":"DeepSeek", "configured":true,
            "endpoint":"https://api.deepseek.com", "protocol":"chat-completions",
            "model":"deepseek-v4-pro"
        }))
        .unwrap()
    }

    #[test]
    fn request_budget_is_reused_only_for_identical_input_capabilities_and_provider() {
        let body = json!({"max_tokens":160,"messages":[{"role":"user","content":"hello"}]});
        let caps = Capabilities::default();
        let provider = deepseek_provider();
        let mut cached = evaluate_once(&body, &caps, &provider, None).unwrap();
        // Mark the private memo to distinguish reuse from another successful count.
        cached.budget.method = "reused-in-this-request".into();
        assert_eq!(
            evaluate_once(&body, &caps, &provider, Some(cached.clone()))
                .unwrap()
                .budget
                .method,
            "reused-in-this-request"
        );
        for (pointer, value) in [
            ("/messages/0/content", json!("different input")),
            ("/max_tokens", json!(40_000)),
            ("/tools", json!([{"name":"new_tool"}])),
            ("/system", json!("different instructions")),
            ("/tool_choice", json!({"type":"auto"})),
        ] {
            let mut changed = body.clone();
            if pointer.matches('/').count() == 1 {
                changed[&pointer[1..]] = value;
            } else {
                *changed.pointer_mut(pointer).unwrap() = value;
            }
            let budget = evaluate_once(&changed, &caps, &provider, Some(cached.clone()))
                .unwrap()
                .budget;
            assert_ne!(budget.method, "reused-in-this-request", "{pointer}");
            if pointer == "/max_tokens" {
                assert_eq!(budget.output_tokens, 40_000);
                assert!(
                    budget.input_tokens + budget.output_tokens > u64::from(caps.context_window)
                );
            }
        }
        let changed_caps = Capabilities {
            context_window: 64_000,
            ..caps.clone()
        };
        let budget = evaluate_once(&body, &changed_caps, &provider, Some(cached.clone()))
            .unwrap()
            .budget;
        assert_eq!(budget.context_window, 64_000);
        assert_ne!(budget.method, "reused-in-this-request");
        for (endpoint, model) in [
            ("https://api.deepseek.com", "deepseek-v4-flash"),
            ("https://example.test", "deepseek-v4-pro"),
        ] {
            let mut changed = provider.clone();
            changed.endpoint = endpoint.into();
            changed.model = model.into();
            assert_ne!(
                evaluate_once(&body, &caps, &changed, Some(cached.clone()))
                    .unwrap()
                    .budget
                    .method,
                "reused-in-this-request"
            );
        }
    }

    #[test]
    #[ignore = "manual CPU benchmark; no timing assertions"]
    fn compare_repeated_counting_with_request_memo() {
        let body = json!({"max_tokens":160,"messages":[{"role":"user","content":"Benchmark context: preserve all facts, avoid tools. ".repeat(700)}]});
        let caps = Capabilities::default();
        let provider = deepseek_provider();
        let expected = inspect(&body, &caps, Some(&provider)).unwrap();
        let iterations = 10;
        let start = std::time::Instant::now();
        for _ in 0..iterations {
            for _ in 0..2 {
                std::hint::black_box(inspect(&body, &caps, Some(&provider)).unwrap());
            }
        }
        let original = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..iterations {
            let first = evaluate_once(&body, &caps, &provider, None).unwrap();
            let next = evaluate_once(&body, &caps, &provider, Some(first)).unwrap();
            assert_eq!(next.budget.input_tokens, expected.input_tokens);
            assert_eq!(next.budget.output_tokens, expected.output_tokens);
            std::hint::black_box(next);
        }
        eprintln!(
            "context budget: input={} output={} iterations={} original_ms={:.3} memo_ms={:.3}",
            expected.input_tokens,
            expected.output_tokens,
            iterations,
            original.as_secs_f64() * 1000.0,
            start.elapsed().as_secs_f64() * 1000.0
        );
    }

    #[test]
    fn large_utf8_json_is_not_equivalent_to_tokens_and_output_is_reserved() {
        let body = json!({"max_tokens":8192,"system":"tool documentation ".repeat(2000),"messages":[{"role":"user","content":"请分析上下文问题。".repeat(100)}]});
        let b = inspect(&body, &Capabilities::default(), None).unwrap();
        assert!(serde_json::to_vec(&body).unwrap().len() > 32000);
        assert!(b.input_tokens + b.output_tokens < 32000);
        let huge = json!({"max_tokens":8192,"messages":[{"role":"user","content":"中文数据".repeat(20000)}]});
        let b = inspect(&huge, &Capabilities::default(), None).unwrap();
        assert!(b.input_tokens + b.output_tokens > 32000);
        assert!(
            tokenizer(false)
                .unwrap()
                .encode("测试 tools", false)
                .is_ok()
        );
        assert!(tokenizer(true).unwrap().encode("测试 tools", false).is_ok());
    }
}
