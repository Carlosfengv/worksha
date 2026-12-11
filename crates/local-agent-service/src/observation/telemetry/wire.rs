//! Translate each producer's allowed log records. Raw messages and attributes are
//! discarded before opening the diagnostics database.
use local_agent_core::{
    observation::telemetry::{Event, EventKind, TelemetryAgent},
    providers::files,
};
use opentelemetry_proto::tonic::{
    collector::logs::v1::{
        ExportLogsPartialSuccess, ExportLogsServiceRequest, ExportLogsServiceResponse,
    },
    common::v1::{KeyValue, any_value::Value},
    logs::v1::LogRecord,
};
use prost::Message;
use sha2::{Digest, Sha256};

pub const BODY_LIMIT: usize = 4 * 1024 * 1024;
const RECORD_LIMIT: usize = 1024;
const DURATION_LIMIT_MS: u64 = 86_400_000;

pub struct Batch {
    pub digest: [u8; 32],
    pub events: Vec<Event>,
    pub rejected: u32,
}

pub fn parse(agent: TelemetryAgent, input: &[u8]) -> Result<Batch, &'static str> {
    let request = ExportLogsServiceRequest::decode(input).map_err(|_| "invalid_protobuf")?;
    let digest: [u8; 32] = Sha256::digest(input).into();
    let mut batch = Batch {
        digest,
        events: Vec::new(),
        rejected: 0,
    };
    let mut position = 0u32;
    for resource in request.resource_logs {
        let attrs = resource
            .resource
            .as_ref()
            .map(|r| r.attributes.as_slice())
            .unwrap_or_default();
        for scope in resource.scope_logs {
            for record in scope.log_records {
                position += 1;
                if position as usize > RECORD_LIMIT {
                    return Err("record_limit");
                }
                let event = match agent {
                    TelemetryAgent::Codex => normalize_codex(record, attrs, &digest, position),
                    TelemetryAgent::Claude => normalize_claude(record, attrs, &digest, position),
                };
                match event {
                    Ok(Some(event)) => batch.events.push(event),
                    Err(()) => batch.rejected += 1,
                    Ok(None) => {}
                }
            }
        }
    }
    Ok(batch)
}

pub fn encode_success(agent: TelemetryAgent, rejected: u32) -> Vec<u8> {
    ExportLogsServiceResponse {
        partial_success: (rejected != 0).then_some(ExportLogsPartialSuccess {
            rejected_log_records: i64::from(rejected),
            error_message: match agent {
                TelemetryAgent::Codex => "invalid_codex_records",
                TelemetryAgent::Claude => "invalid_claude_records",
            }
            .into(),
        }),
    }
    .encode_to_vec()
}

#[derive(Message)]
pub struct ProtocolError {
    #[prost(int32, tag = "1")]
    pub code: i32,
    #[prost(string, tag = "2")]
    pub message: String,
}

fn normalize_codex(
    record: LogRecord,
    resource: &[KeyValue],
    batch: &[u8; 32],
    position: u32,
) -> Result<Option<Event>, ()> {
    let attrs = record.attributes.as_slice();
    // Exporter versions can represent this name as an attribute or EventName.
    // Use only a name in the published Codex event namespace.
    let name = [
        string(attrs, "event.name"),
        Some(record.event_name.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|name| supported_name(name));
    let Some(name) = name else { return Ok(None) };
    let item_kind = string(attrs, "event.kind");
    let failed =
        value(attrs, "error.message").is_some() || boolean(attrs, "success") == Some(false);
    let kind = match name {
        "codex.api_request" if string(attrs, "endpoint").is_some_and(responses_endpoint) => {
            EventKind::HttpAttempt
        }
        "codex.websocket_request" => EventKind::WebsocketRequest,
        "codex.websocket_event" if failed => EventKind::WebsocketFailed,
        "codex.sse_event" | "codex.websocket_event"
            if !failed && item_kind == Some("response.completed") =>
        {
            EventKind::StreamCompleted
        }
        "codex.sse_event"
            if failed
                || matches!(
                    item_kind,
                    Some("response.failed" | "response.incomplete" | "error")
                ) =>
        {
            EventKind::StreamFailed
        }
        "codex.tool_decision" => EventKind::ToolDecision,
        "codex.tool_result" => EventKind::ToolResult,
        _ => return Ok(None),
    };
    let Some(session) = string(attrs, "conversation.id") else {
        return Ok(None);
    };
    let session = uuid::Uuid::parse_str(session).map_err(|_| ())?;
    if session.is_nil() {
        return Err(());
    }
    let id = record_id("codex", &session, attrs, batch, position);
    let status_code = if matches!(kind, EventKind::HttpAttempt) {
        status_code(attrs, "http.response.status_code")
    } else {
        None
    };
    let success = match kind {
        EventKind::StreamCompleted => Some(true),
        EventKind::StreamFailed | EventKind::WebsocketFailed => Some(false),
        EventKind::ToolDecision => string(attrs, "decision").and_then(|decision| match decision {
            "approved" | "approved_with_amendment" | "approved_for_session" => Some(true),
            "denied" | "abort" => Some(false),
            _ => None,
        }),
        _ if failed => Some(false),
        _ => {
            boolean(attrs, "success").or_else(|| status_code.map(|code| (200..300).contains(&code)))
        }
    };
    Ok(Some(Event {
        id,
        session_id: session.to_string(),
        kind,
        event_ms: (record.time_unix_nano != 0)
            .then_some((record.time_unix_nano / 1_000_000) as i64),
        client_version: client_version(attrs, resource),
        status_code,
        attempt: matches!(kind, EventKind::HttpAttempt)
            .then(|| number(attrs, "attempt").and_then(|value| u32::try_from(value).ok()))
            .flatten(),
        duration_ms: number(attrs, "duration_ms").filter(|ms| *ms <= DURATION_LIMIT_MS),
        ttft_ms: matches!(kind, EventKind::StreamCompleted)
            .then(|| number(attrs, "ttft_ms").filter(|ms| *ms <= DURATION_LIMIT_MS))
            .flatten(),
        success,
        input_tokens: stream_tokens(attrs, kind, "input_token_count"),
        output_tokens: stream_tokens(attrs, kind, "output_token_count"),
        tool: matches!(kind, EventKind::ToolDecision | EventKind::ToolResult)
            .then(|| string(attrs, "tool_name").or_else(|| string(attrs, "tool.name")))
            .flatten()
            .filter(|name| identifier(name, 80))
            .map(str::to_owned),
    }))
}

fn normalize_claude(
    record: LogRecord,
    resource: &[KeyValue],
    batch: &[u8; 32],
    position: u32,
) -> Result<Option<Event>, ()> {
    let attrs = &record.attributes;
    let kind = [
        string(attrs, "event.name"),
        Some(record.event_name.as_str()),
    ]
    .into_iter()
    .flatten()
    .find_map(
        |name| match name.strip_prefix("claude_code.").unwrap_or(name) {
            "api_request" => Some(EventKind::ApiResponse),
            "api_error" => Some(EventKind::ApiError),
            "tool_result" => Some(EventKind::ToolResult),
            "tool_decision" => Some(EventKind::ToolDecision),
            _ => None,
        },
    );
    let Some(kind) = kind else { return Ok(None) };
    let Some(session) = string(attrs, "session.id") else {
        return Ok(None);
    };
    let session = uuid::Uuid::parse_str(session).map_err(|_| ())?;
    if session.is_nil() {
        return Err(());
    }
    let success = match kind {
        EventKind::ApiResponse => Some(true),
        EventKind::ApiError => Some(false),
        EventKind::ToolResult => boolean(attrs, "success"),
        EventKind::ToolDecision => match string(attrs, "decision") {
            Some("accept") => Some(true),
            Some("reject") => Some(false),
            _ => None,
        },
        _ => None,
    };
    let count = |key| number(attrs, key).and_then(|value| u32::try_from(value).ok());
    let api_event = matches!(kind, EventKind::ApiResponse | EventKind::ApiError);
    let finished = matches!(kind, EventKind::ApiResponse);
    Ok(Some(Event {
        id: record_id("claude", &session, attrs, batch, position),
        session_id: session.to_string(),
        kind,
        event_ms: (record.time_unix_nano != 0)
            .then_some((record.time_unix_nano / 1_000_000) as i64),
        client_version: client_version(attrs, resource),
        status_code: api_event
            .then(|| status_code(attrs, "status_code"))
            .flatten(),
        attempt: api_event.then(|| count("attempt")).flatten(),
        duration_ms: number(attrs, "duration_ms").filter(|ms| *ms <= DURATION_LIMIT_MS),
        ttft_ms: None,
        success,
        input_tokens: finished.then(|| count("input_tokens")).flatten(),
        output_tokens: finished.then(|| count("output_tokens")).flatten(),
        tool: matches!(kind, EventKind::ToolDecision | EventKind::ToolResult)
            .then(|| string(attrs, "tool_name"))
            .flatten()
            .filter(|name| identifier(name, 80))
            .map(str::to_owned),
    }))
}

fn status_code(attrs: &[KeyValue], key: &str) -> Option<u16> {
    number(attrs, key)
        .and_then(|value| u16::try_from(value).ok())
        .filter(|code| (100..=599).contains(code))
}

fn client_version(attrs: &[KeyValue], resource: &[KeyValue]) -> Option<String> {
    string(attrs, "app.version")
        .or_else(|| string(resource, "service.version"))
        .filter(|version| version.len() <= 64 && semver::Version::parse(version).is_ok())
        .map(str::to_owned)
}

fn record_id(
    agent: &str,
    session: &uuid::Uuid,
    attrs: &[KeyValue],
    batch: &[u8; 32],
    position: u32,
) -> String {
    string(attrs, "log.record.uid")
        .filter(|uid| identifier(uid, 128))
        .map_or_else(
            || {
                let mut bytes = [0; 36];
                bytes[..32].copy_from_slice(batch);
                bytes[32..].copy_from_slice(&position.to_be_bytes());
                files::hash(&bytes)
            },
            |uid| files::hash(format!("{agent}:{session}:{uid}").as_bytes()),
        )
}

fn supported_name(name: &str) -> bool {
    matches!(
        name,
        "codex.api_request"
            | "codex.websocket_request"
            | "codex.websocket_event"
            | "codex.sse_event"
            | "codex.tool_decision"
            | "codex.tool_result"
    )
}

fn responses_endpoint(endpoint: &str) -> bool {
    let path = endpoint.split_once('?').map_or(endpoint, |(path, _)| path);
    matches!(
        path.trim_end_matches('/').rsplit('/').next(),
        Some("responses")
    )
}

fn identifier(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn value<'a>(attrs: &'a [KeyValue], key: &str) -> Option<&'a Value> {
    attrs
        .iter()
        .find(|entry| entry.key == key)?
        .value
        .as_ref()?
        .value
        .as_ref()
}

fn string<'a>(attrs: &'a [KeyValue], key: &str) -> Option<&'a str> {
    match value(attrs, key)? {
        Value::StringValue(text) => Some(text),
        _ => None,
    }
}

fn number(attrs: &[KeyValue], key: &str) -> Option<u64> {
    match value(attrs, key)? {
        Value::IntValue(value) => u64::try_from(*value).ok(),
        Value::DoubleValue(value)
            if value.is_finite() && *value >= 0.0 && *value <= u64::MAX as f64 =>
        {
            Some(value.round() as u64)
        }
        Value::StringValue(value) if value.len() <= 20 => value.parse().ok(),
        _ => None,
    }
}

fn boolean(attrs: &[KeyValue], key: &str) -> Option<bool> {
    match value(attrs, key)? {
        Value::BoolValue(value) => Some(*value),
        Value::StringValue(value) if value.len() <= 5 => value.parse().ok(),
        _ => None,
    }
}

fn stream_tokens(attrs: &[KeyValue], kind: EventKind, key: &str) -> Option<u32> {
    if matches!(kind, EventKind::StreamCompleted) {
        number(attrs, key).and_then(|value| u32::try_from(value).ok())
    } else {
        None
    }
}
