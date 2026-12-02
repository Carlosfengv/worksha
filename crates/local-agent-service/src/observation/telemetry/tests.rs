use super::*;
use local_agent_core::observation::telemetry::token_digest;
use opentelemetry_proto::tonic::{
    collector::logs::v1::{ExportLogsServiceRequest, ExportLogsServiceResponse},
    common::v1::{AnyValue, KeyValue, any_value::Value},
    logs::v1::{LogRecord, ResourceLogs, ScopeLogs},
};

const TOKEN: &str = concat!(
    "worksha-otlp-",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
);
const SESSION: &str = "2a2ddb1a-6063-4abc-937f-297c53424065";
const CODEX: TelemetryAgent = TelemetryAgent::Codex;
const CLAUDE: TelemetryAgent = TelemetryAgent::Claude;

#[tokio::test]
async fn activation_does_not_commit_after_admission_closes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap();
    let runtime = crate::plugin_host::ReadonlyRuntime::builtin().unwrap();
    let receiver = Telemetry::new(&path, CODEX);
    let config = receiver.prepare(0).unwrap();
    let scope = runtime.telemetry_scope().unwrap();

    let transition = runtime.intake.transition(Duration::from_secs(1)).unwrap();
    assert_eq!(
        receiver.enable(0, config.port, token_digest(TOKEN), scope),
        Err(ChangeError::Unavailable)
    );
    let status = receiver.status().unwrap();
    assert_eq!(status.revision, 0);
    assert!(!status.enabled);
    assert!(status.endpoint.is_none());
    drop(transition);
}

fn attr(key: &str, value: &str) -> KeyValue {
    KeyValue {
        key: key.into(),
        value: Some(AnyValue {
            value: Some(Value::StringValue(value.into())),
        }),
        ..Default::default()
    }
}

fn event(name: &str, session: &str, attrs: Vec<KeyValue>) -> LogRecord {
    LogRecord {
        event_name: name.into(),
        attributes: [
            vec![
                attr("conversation.id", session),
                attr("app.version", "0.150.0"),
            ],
            attrs,
        ]
        .concat(),
        time_unix_nano: 1_783_000_000_000_000_000,
        ..Default::default()
    }
}

fn batch() -> Vec<u8> {
    ExportLogsServiceRequest {
        resource_logs: vec![ResourceLogs {
            scope_logs: vec![ScopeLogs {
                log_records: vec![
                    event(
                        "codex.api_request",
                        SESSION,
                        vec![
                            attr("endpoint", "https://provider.example/v1/responses"),
                            attr("attempt", "2"),
                            attr("http.response.status_code", "429"),
                            attr("duration_ms", "27"),
                            attr("error.message", "PRIVATE_OUTPUT"),
                        ],
                    ),
                    event(
                        "codex.api_request",
                        SESSION,
                        vec![attr("endpoint", "/v1/models")],
                    ),
                    event(
                        "codex.sse_event",
                        SESSION,
                        vec![
                            attr("event.kind", "response.completed"),
                            attr("input_token_count", "102"),
                            attr("output_token_count", "14"),
                            attr("ttft_ms", "42"),
                        ],
                    ),
                    event(
                        "codex.tool_result",
                        SESSION,
                        vec![
                            attr("tool_name", "read_file"),
                            attr("duration_ms", "13"),
                            attr("output", "PRIVATE_OUTPUT"),
                            attr("success", "true"),
                        ],
                    ),
                    event("codex.tool_result", "invalid-id", vec![]),
                ],
                ..Default::default()
            }],
            ..Default::default()
        }],
    }
    .encode_to_vec()
}

#[test]
fn replays_only_session_diagnostics_from_published_codex_fields() {
    let batch = wire::parse(CODEX, &batch()).unwrap();
    assert_eq!(batch.events.len(), 3);
    assert_eq!(batch.rejected, 1);
    let records = serde_json::to_value(&batch.events).unwrap();
    assert_eq!(records[0]["statusCode"], 429);
    assert_eq!(records[0]["attempt"], 2);
    assert_eq!(records[1]["ttftMs"], 42);
    assert_eq!(records[1]["outputTokens"], 14);
    assert_eq!(records[2]["tool"], "read_file");
    let serialized = records.to_string();
    assert!(!serialized.contains("PRIVATE_OUTPUT"));
    assert!(!serialized.contains("provider.example"));
    assert!(!serialized.contains("responseId"));
}

#[tokio::test]
async fn tls_replay_restart_and_revoke_are_scoped_to_the_grant() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap();
    let host = crate::plugin_host::ReadonlyRuntime::builtin().unwrap();
    let telemetry = Telemetry::new(&path, CODEX);
    assert_eq!(telemetry.status().unwrap().state, "disabled");
    assert!(!CODEX.directory(&path).exists());
    let config = telemetry.prepare(0).unwrap();
    telemetry
        .enable(
            0,
            config.port,
            token_digest(TOKEN),
            host.telemetry_scope().unwrap(),
        )
        .unwrap();
    let address = endpoint(config.port);
    let pem = std::fs::read(config.ca_path).unwrap();
    let new_client = || {
        reqwest::Client::builder()
            .no_proxy()
            .add_root_certificate(reqwest::Certificate::from_pem(&pem).unwrap())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
    };
    let client = new_client();
    let body = batch();
    let request = || {
        client
            .post(&address)
            .header(header::CONTENT_TYPE, PROTOBUF)
            .body(body.clone())
    };
    let unauthorized = request().send().await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let origin = request()
        .header(TOKEN_HEADER, TOKEN)
        .header(header::ORIGIN, "https://example.invalid")
        .send()
        .await
        .unwrap();
    assert_eq!(origin.status(), StatusCode::UNAUTHORIZED);
    let management_request = request()
        .header(TOKEN_HEADER, TOKEN)
        .header(header::HOST, "example.invalid")
        .send()
        .await
        .unwrap();
    assert_eq!(management_request.status(), StatusCode::UNAUTHORIZED);

    for _ in 0..2 {
        let response = request().header(TOKEN_HEADER, TOKEN).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let receipt = ExportLogsServiceResponse::decode(response.bytes().await.unwrap()).unwrap();
        assert_eq!(receipt.partial_success.unwrap().rejected_log_records, 1);
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut encoder, &body).unwrap();
    let gzip = request()
        .header(TOKEN_HEADER, TOKEN)
        .header(header::CONTENT_ENCODING, "gzip")
        .body(encoder.finish().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(gzip.status(), StatusCode::OK);
    let status = telemetry.status().unwrap();
    assert_eq!(status.summary.records, 3);
    assert_eq!(status.state, "receiving");

    let store = Store::existing(&CODEX.directory(&path)).unwrap().unwrap();
    let grant = store.grant().unwrap();
    assert_eq!(
        store
            .samples(&grant, SESSION, Utc::now().timestamp_millis())
            .unwrap()
            .len(),
        3
    );
    assert!(
        store
            .samples(&grant, "other", Utc::now().timestamp_millis())
            .unwrap()
            .is_empty()
    );

    telemetry.drain(Duration::from_secs(3)).await;
    drop(telemetry);
    let restored = Arc::new(Telemetry::new(&path, CODEX));
    restored.restore(host.telemetry_scope().unwrap());
    let status = restored.status().unwrap();
    assert_eq!(status.endpoint, Some(address.clone()));
    assert_eq!(status.state, "receiving");
    // Model a reconnect. A pooled connection from before shutdown can still
    // observe EOF on its first write even when the new listener is ready.
    assert_eq!(
        new_client()
            .post(&address)
            .header(header::CONTENT_TYPE, PROTOBUF)
            .header(TOKEN_HEADER, TOKEN)
            .body(body.clone())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    restored.revoke(1).unwrap();
    let mut old_store = Store::existing(&CODEX.directory(&path)).unwrap().unwrap();
    let old = wire::parse(CODEX, &body).unwrap();
    assert_eq!(
        old_store.ingest(
            &grant,
            &old.digest,
            &old.events,
            old.rejected,
            Utc::now().timestamp_millis()
        ),
        Err(ChangeError::Changed)
    );
    assert_eq!(restored.status().unwrap().state, "disabled");
    assert_eq!(restored.status().unwrap().summary.records, 0);
    restored.drain(Duration::from_secs(3)).await;
    let restarted = Arc::new(Telemetry::new(&path, CODEX));
    restarted.restore(host.telemetry_scope().unwrap());
    assert_eq!(restarted.status().unwrap().revision, 2);
    assert_eq!(restarted.status().unwrap().state, "disabled");
}

#[tokio::test]
async fn claude_logs_keep_an_independent_grant_and_exclude_content() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap();
    let runtime = crate::plugin_host::ReadonlyRuntime::builtin().unwrap();
    let receivers = Receivers::new(&path);
    let codex = receivers.get(CODEX);
    let claude = receivers.get(CLAUDE);
    let codex_config = codex.prepare(0).unwrap();
    codex
        .enable(
            0,
            codex_config.port,
            token_digest(TOKEN),
            runtime.telemetry_scope().unwrap(),
        )
        .unwrap();
    let claude_token = format!("worksha-otlp-{}", "b".repeat(64));
    let claude_config = claude.prepare(0).unwrap();
    claude
        .enable(
            0,
            claude_config.port,
            token_digest(&claude_token),
            runtime.telemetry_scope().unwrap(),
        )
        .unwrap();
    assert_ne!(claude_config.port, codex_config.port);
    let event = |name, attrs: Vec<KeyValue>| LogRecord {
        event_name: name,
        attributes: [
            vec![attr("session.id", SESSION), attr("app.version", "2.1.310")],
            attrs,
        ]
        .concat(),
        ..Default::default()
    };
    let logs = ExportLogsServiceRequest {
        resource_logs: vec![ResourceLogs {
            scope_logs: vec![ScopeLogs {
                log_records: vec![
                    event(
                        "".into(),
                        vec![
                            attr("event.name", "api_request"),
                            attr("duration_ms", "51"),
                            attr("input_tokens", "10"),
                            attr("output_tokens", "5"),
                        ],
                    ),
                    event(
                        "claude_code.api_error".into(),
                        vec![
                            attr("status_code", "429"),
                            attr("attempt", "2"),
                            attr("error", "PRIVATE_CLAUDE_CONTENT"),
                        ],
                    ),
                    event(
                        "claude_code.tool_result".into(),
                        vec![
                            attr("tool_name", "Read"),
                            attr("tool_input", "PRIVATE_CLAUDE_CONTENT"),
                            attr("success", "true"),
                        ],
                    ),
                    event(
                        "claude_code.user_prompt".into(),
                        vec![attr("prompt", "PRIVATE_CLAUDE_CONTENT")],
                    ),
                ],
                ..Default::default()
            }],
            ..Default::default()
        }],
    }
    .encode_to_vec();
    let client = reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(
            reqwest::Certificate::from_pem(&std::fs::read(&claude_config.ca_path).unwrap())
                .unwrap(),
        )
        .add_root_certificate(
            reqwest::Certificate::from_pem(&std::fs::read(&codex_config.ca_path).unwrap()).unwrap(),
        )
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let send = |config: &Config, token: &str, logs: Vec<u8>| {
        client
            .post(endpoint(config.port))
            .header(header::CONTENT_TYPE, PROTOBUF)
            .header(TOKEN_HEADER, token)
            .body(logs)
            .send()
    };
    assert_eq!(
        send(&claude_config, TOKEN, logs.clone())
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&codex_config, TOKEN, logs.clone())
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(codex.status().unwrap().summary.records, 0);
    assert_eq!(
        send(&claude_config, &claude_token, logs)
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let store = Store::existing(&CLAUDE.directory(&path)).unwrap().unwrap();
    let records = store
        .samples(
            &store.grant().unwrap(),
            SESSION,
            Utc::now().timestamp_millis(),
        )
        .unwrap();
    let values = serde_json::to_value(records).unwrap();
    assert_eq!(values.as_array().unwrap().len(), 3);
    assert!(
        values
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["inputTokens"] == 10 && item["durationMs"] == 51)
    );
    assert!(
        values
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["statusCode"] == 429 && item["attempt"] == 2)
    );
    assert!(
        values
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["tool"] == "Read" && item["success"] == true)
    );
    assert!(!values.to_string().contains("PRIVATE_CLAUDE_CONTENT"));
    claude.revoke(1).unwrap();
    assert_eq!(
        send(&codex_config, TOKEN, batch()).await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(codex.status().unwrap().summary.records, 3);
    assert_eq!(claude.status().unwrap().state, "disabled");
    receivers.drain(Duration::from_secs(3)).await;
}
