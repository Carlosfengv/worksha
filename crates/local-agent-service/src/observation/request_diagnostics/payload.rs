use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

pub(super) const BODY_BYTES: usize = 64 * 1024;
const HIDDEN: &str = "[已脱敏]";
const FIELD_BYTES: usize = 12 * 1024;
const MAX_DEPTH: usize = 28;
const SECRET_SCAN_NODES: usize = 8192;
const MAX_SECRETS: usize = 96;

struct Budget {
    remaining: usize,
    trimmed: bool,
}

impl Budget {
    fn take(&mut self, size: usize) -> bool {
        if size > self.remaining {
            self.trimmed = true;
            self.remaining = 0;
            return false;
        }
        self.remaining -= size;
        true
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Http {
    pub method: Option<String>,
    pub path: Option<String>,
    pub status: Option<u16>,
    pub headers: BTreeMap<String, Vec<String>>,
    pub context: Option<Value>,
    pub body_format: Option<BodyFormat>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum BodyFormat {
    Json,
    Sse,
}

#[derive(Default)]
pub(super) struct Redactor {
    values: Vec<Zeroizing<String>>,
}

impl Redactor {
    pub fn add_headers(&mut self, headers: &HeaderMap) {
        for (name, value) in headers {
            if hidden_header(name.as_str())
                && let Ok(value) = value.to_str()
            {
                self.add_secret(value);
                if let Some((scheme, value)) = value.split_once(' ')
                    && matches!(scheme.to_ascii_lowercase().as_str(), "bearer" | "basic")
                {
                    self.add_secret(value);
                }
                if matches!(name.as_str(), "cookie" | "set-cookie") {
                    for pair in value.split(';') {
                        if let Some((_, value)) = pair.split_once('=') {
                            self.add_secret(value.trim());
                        }
                    }
                }
            }
        }
    }

    pub fn add_secret(&mut self, value: &str) {
        if (4..=4096).contains(&value.len())
            && self.values.len() < MAX_SECRETS
            && !self
                .values
                .iter()
                .any(|previous| previous.as_str() == value)
        {
            self.values.push(Zeroizing::new(value.to_owned()));
        }
    }

    pub fn add_body_secrets(&mut self, value: &Value) {
        let mut remaining = SECRET_SCAN_NODES;
        self.collect_body_secrets(value, 0, &mut remaining);
    }

    fn collect_body_secrets(&mut self, value: &Value, depth: usize, remaining: &mut usize) {
        if *remaining == 0 || self.values.len() >= MAX_SECRETS {
            return;
        }
        *remaining -= 1;
        if depth >= MAX_DEPTH {
            return;
        }
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    if *remaining == 0 || self.values.len() >= MAX_SECRETS {
                        break;
                    }
                    if let Some(text) = value.as_str() {
                        if key.len() <= 1024 && credential_key(&normalized_key(key)) {
                            self.add_secret(text);
                        }
                        if embedded_json(key)
                            && text.len() <= FIELD_BYTES
                            && let Ok(parsed) = serde_json::from_str::<Value>(text)
                        {
                            self.collect_body_secrets(&parsed, depth + 1, remaining);
                        }
                    }
                    self.collect_body_secrets(value, depth + 1, remaining);
                }
            }
            Value::Array(items) => {
                for item in items {
                    if *remaining == 0 || self.values.len() >= MAX_SECRETS {
                        break;
                    }
                    self.collect_body_secrets(item, depth + 1, remaining);
                }
            }
            _ => {}
        }
    }

    fn text(&self, text: &str) -> String {
        let lower = text.to_ascii_lowercase();
        if lower.contains("bearer ")
            || lower.contains("-----begin ")
            || lower
                .split(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c))
                .any(|word| {
                    word.len() >= 12
                        && ["sk-", "sk_", "ghp_", "github_pat_", "eyj"]
                            .iter()
                            .any(|prefix| word.starts_with(prefix))
                })
            || [
                "authorization",
                "api_key",
                "api-key",
                "apikey",
                "cookie",
                "password",
                "client_secret",
                "access_token",
                "refresh_token",
            ]
            .iter()
            .any(|name| {
                lower.match_indices(name).any(|(at, _)| {
                    let tail = lower[at + name.len()..].trim_start_matches([' ', '\t', '\"', '\'']);
                    tail.starts_with([':', '='])
                })
            })
        {
            return HIDDEN.into();
        }
        let mut result = if text.contains("://") || text.starts_with("data:") {
            text.split_inclusive(char::is_whitespace)
                .map(|word| {
                    if word.contains("://") || word.starts_with("data:") {
                        "[链接已脱敏] "
                    } else {
                        word
                    }
                })
                .collect()
        } else {
            text.to_owned()
        };
        for known in &self.values {
            if result.contains(known.as_str()) {
                result = result.replace(known.as_str(), HIDDEN);
            }
        }
        result
    }

    pub fn headers(&self, headers: &HeaderMap) -> BTreeMap<String, Vec<String>> {
        let mut result: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for name in headers.keys() {
            let key = name.as_str();
            if hidden_header(key) {
                // Retain the fact that an authentication header was present.
                if matches!(
                    key,
                    "authorization"
                        | "proxy-authorization"
                        | "x-api-key"
                        | "api-key"
                        | "cookie"
                        | "set-cookie"
                ) {
                    result.insert(key.into(), vec![HIDDEN.into()]);
                }
            } else if matches!(
                key,
                "content-type"
                    | "content-length"
                    | "content-encoding"
                    | "accept"
                    | "accept-encoding"
                    | "cache-control"
                    | "retry-after"
                    | "request-id"
                    | "x-request-id"
                    | "x-client-request-id"
                    | "anthropic-version"
                    | "anthropic-beta"
                    | "openai-version"
                    | "x-accel-buffering"
            ) || key.starts_with("x-ratelimit-")
                || key.starts_with("anthropic-ratelimit-")
            {
                if result.len() >= 32 || self.text(key) != key {
                    continue;
                }
                let values = headers
                    .get_all(name)
                    .iter()
                    .take(4)
                    .map(|value| match value.to_str() {
                        Ok(value) if value.len() <= 512 => self.text(value),
                        _ => HIDDEN.into(),
                    })
                    .collect();
                result.insert(key.into(), values);
            }
        }
        result
    }

    fn value(&self, value: &Value, depth: usize, budget: &mut Budget) -> Value {
        if depth >= MAX_DEPTH || !budget.take(8) {
            budget.trimmed = true;
            return json!(HIDDEN);
        }
        match value {
            Value::Object(object) => {
                let private_content =
                    object
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| {
                            matches!(
                                kind,
                                "thinking"
                                    | "redacted_thinking"
                                    | "reasoning"
                                    | "thinking_delta"
                                    | "signature_delta"
                                    | "image"
                                    | "input_image"
                                    | "image_url"
                                    | "input_audio"
                                    | "input_file"
                                    | "document"
                            ) || kind.starts_with("response.reasoning")
                        });
                let mut fields = Map::new();
                for (key, value) in object {
                    if key.len() > 1024 {
                        budget.trimmed = true;
                        continue;
                    }
                    let safe_key = self.text(key);
                    if !budget.take(safe_key.len().saturating_mul(2) + 5) {
                        break;
                    }
                    let value = if (private_content && key != "type")
                        || hidden_key(key)
                        || safe_key != *key
                    {
                        json!(HIDDEN)
                    } else if embedded_json(key)
                        && let Some(text) = value.as_str()
                    {
                        if text.len() > FIELD_BYTES {
                            budget.trimmed = true;
                            json!(HIDDEN)
                        } else {
                            match serde_json::from_str::<Value>(text) {
                                Ok(parsed) => {
                                    // Use the sanitized value even when it compares equal:
                                    // the source text can include duplicate object keys.
                                    let content = Value::String(
                                        self.value(&parsed, depth + 1, budget).to_string(),
                                    );
                                    if budget.take(content.to_string().len()) {
                                        content
                                    } else {
                                        json!(HIDDEN)
                                    }
                                }
                                Err(_) => json!(HIDDEN),
                            }
                        }
                    } else {
                        self.value(value, depth + 1, budget)
                    };
                    fields.insert(safe_key, value);
                    if budget.remaining == 0 {
                        break;
                    }
                }
                Value::Object(fields)
            }
            Value::Array(values) => {
                let mut items = Vec::new();
                for value in values {
                    if budget.remaining == 0 {
                        break;
                    }
                    items.push(self.value(value, depth + 1, budget));
                }
                Value::Array(items)
            }
            Value::String(text) => {
                let limit = FIELD_BYTES.min(budget.remaining.saturating_sub(40) / 2);
                let text = if text.len() > limit {
                    budget.trimmed = true;
                    // End before the last token so truncation cannot expose the
                    // prefix of a credential that would otherwise be removed.
                    let prefix = &text[..text.floor_char_boundary(limit)];
                    format!("{}…", self.text(without_trailing_token(prefix)))
                } else {
                    self.text(text)
                };
                let value = Value::String(text);
                if budget.take(value.to_string().len()) {
                    value
                } else {
                    json!(HIDDEN)
                }
            }
            _ => value.clone(),
        }
    }

    pub fn json(&self, value: &Value) -> (Option<String>, bool) {
        let mut budget = Budget {
            remaining: BODY_BYTES - 4096,
            trimmed: false,
        };
        let text = self.value(value, 0, &mut budget).to_string();
        let fits = text.len() <= BODY_BYTES;
        (fits.then_some(text), budget.trimmed || !fits)
    }

    pub fn response(&mut self, bytes: &[u8], sse: bool, truncated: bool) -> (Option<String>, bool) {
        if !sse {
            return (!truncated)
                .then(|| serde_json::from_slice(bytes).ok())
                .flatten()
                .map_or((None, false), |value| {
                    self.add_body_secrets(&value);
                    self.json(&value)
                });
        }
        let mut events = Vec::new();
        let mut data = Vec::new();
        for line in bytes.split_inclusive(|b| *b == b'\n') {
            let Some(line) = line.strip_suffix(b"\n") else {
                break;
            };
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if let Some(field) = line.strip_prefix(b"data:") {
                if !data.is_empty() {
                    data.push(b'\n');
                }
                data.extend(field.strip_prefix(b" ").unwrap_or(field));
                continue;
            }
            if !line.is_empty() {
                continue;
            }
            if let Ok(event) = serde_json::from_slice::<Value>(&data) {
                events.push(event);
            }
            data.clear();
        }
        if events.is_empty() {
            return (None, false);
        }
        let mut remaining = SECRET_SCAN_NODES;
        for event in &events {
            self.collect_body_secrets(event, 0, &mut remaining);
        }
        // Check the concatenated text before persisting individual events. A
        // credential can straddle event boundaries even when each JSON is valid.
        let mut joined = Zeroizing::new(String::new());
        for event in &mut events {
            visit_text_deltas(event, |text| joined.push_str(text));
        }
        let contains_secret = self.text(&joined) != *joined;
        let safe_bytes = if truncated {
            without_trailing_token(&joined).len()
        } else {
            joined.len()
        };
        let mut offset = 0;
        for event in &mut events {
            visit_text_deltas(event, |text| {
                let end = offset + text.len();
                if contains_secret || (end > safe_bytes && offset >= safe_bytes) {
                    *text = HIDDEN.into();
                } else if end > safe_bytes {
                    text.truncate(safe_bytes - offset);
                    text.push('…');
                }
                offset = end;
            });
            // Arguments in streaming deltas are fragments rather than complete
            // JSON values. Keep the field and hide its fragment before storage.
            redact_argument_delta(event);
        }
        self.json(&Value::Array(events))
    }
}

fn visit_text_deltas(event: &mut Value, mut visit: impl FnMut(&mut String)) {
    if matches!(
        event["type"].as_str(),
        Some("response.output_text.delta" | "response.refusal.delta")
    ) && let Some(Value::String(text)) = event.get_mut("delta")
    {
        visit(text);
    } else if event["delta"]["type"] == "text_delta"
        && let Some(Value::String(text)) = event.pointer_mut("/delta/text")
    {
        visit(text);
    } else if let Some(choices) = event.get_mut("choices").and_then(Value::as_array_mut) {
        for choice in choices {
            for path in ["/delta/content", "/delta/refusal"] {
                if let Some(Value::String(text)) = choice.pointer_mut(path) {
                    visit(text);
                }
            }
        }
    }
}

fn redact_argument_delta(event: &mut Value) {
    if matches!(
        event["type"].as_str(),
        Some("response.function_call_arguments.delta" | "response.custom_tool_call_input.delta")
    ) && let Some(Value::String(fragment)) = event.get_mut("delta")
    {
        *fragment = HIDDEN.into();
    }
    if let Some(Value::String(fragment)) = event.pointer_mut("/delta/partial_json") {
        *fragment = HIDDEN.into();
    }
    if let Some(choices) = event.get_mut("choices").and_then(Value::as_array_mut) {
        for choice in choices {
            if let Some(Value::String(fragment)) =
                choice.pointer_mut("/delta/function_call/arguments")
            {
                *fragment = HIDDEN.into();
            }
            if let Some(calls) = choice
                .pointer_mut("/delta/tool_calls")
                .and_then(Value::as_array_mut)
            {
                for call in calls {
                    if let Some(Value::String(fragment)) = call.pointer_mut("/function/arguments") {
                        *fragment = HIDDEN.into();
                    }
                }
            }
        }
    }
}

fn without_trailing_token(text: &str) -> &str {
    text.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "-_./+=%".contains(c))
}

fn hidden_header(name: &str) -> bool {
    hidden_key(name)
        || matches!(
            name,
            "proxy-authorization"
                | "x-amz-security-token"
                | "x-local-agent-session"
                | "x-local-agent-admin"
        )
}

fn embedded_json(key: &str) -> bool {
    matches!(key, "arguments" | "input_json" | "partial_json")
}

fn normalized_key(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn hidden_key(name: &str) -> bool {
    let key = normalized_key(name);
    matches!(
        key.as_str(),
        "data"
            | "source"
            | "imageurl"
            | "fileurl"
            | "filedata"
            | "reasoningcontent"
            | "thinking"
            | "encryptedcontent"
    ) || credential_key(&key)
}

fn credential_key(key: &str) -> bool {
    matches!(key, "token" | "key")
        || [
            "authorization",
            "credential",
            "password",
            "apikey",
            "secret",
            "cookie",
            "privatekey",
            "accesskey",
            "accesstoken",
            "authtoken",
            "refreshtoken",
            "sessiontoken",
            "signature",
        ]
        .iter()
        .any(|sensitive| key.contains(sensitive))
}

pub(super) fn path(path: &str) -> Option<String> {
    [
        "/v1/messages",
        "/v1/responses",
        "/v1/chat/completions",
        "/v1/embeddings",
        "/messages",
        "/responses",
        "/chat/completions",
    ]
    .into_iter()
    .find(|suffix| path.ends_with(suffix))
    .map(|suffix| {
        if path == suffix {
            suffix.into()
        } else {
            format!("…{suffix}")
        }
    })
}

pub(super) fn context(value: &Value) -> Value {
    let parameters: Map<String, Value> = [
        "stream",
        "temperature",
        "top_p",
        "top_k",
        "max_tokens",
        "max_completion_tokens",
        "max_output_tokens",
        "seed",
    ]
    .into_iter()
    .filter_map(|name| {
        let v = value.get(name)?;
        (v.is_number() || v.is_boolean()).then(|| (name.into(), v.clone()))
    })
    .collect();
    let messages = value.get("messages").or_else(|| value.get("input"));
    json!({
        "messageCount": messages.and_then(|v| v.as_array().map(Vec::len).or_else(|| v.is_string().then_some(1))),
        "toolCount": value["tools"].as_array().map(Vec::len),
        "hasSystem": value.get("system").or_else(|| value.get("instructions")).is_some_and(|v| !v.is_null())
            || messages.and_then(Value::as_array).is_some_and(|items| items.iter().any(|message| matches!(message["role"].as_str(), Some("system" | "developer")))),
        "parameters": parameters,
    })
}
