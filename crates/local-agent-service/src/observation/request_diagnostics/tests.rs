use super::*;
use axum::response::IntoResponse;
use serde_json::json;
use std::time::Duration;

async fn observed(store: &Store, request: &str, attempt: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let value =
                serde_json::to_value(store.detail(request, Some(attempt), true).unwrap()).unwrap();
            if value["clientResponse"].is_object()
                && value["clientResponse"]["bodyState"] != "pending"
            {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

async fn record(
    diagnostics: &Diagnostics,
    connection: &str,
    request: &str,
    attempt: &str,
) -> Value {
    let (parts, _) = axum::http::Request::post("/gateway/private-route-segment/v1/messages")
        .header("authorization", "Bearer fixture-client-credential")
        .header("anthropic-version", "2023-06-01")
        .body(())
        .unwrap()
        .into_parts();
    let value = json!({
        "model": "fixture",
        "max_tokens": 30,
        "tool_call_id": 9_007_199_254_740_993_u64,
        "api_key": "fixture-request-field-secret",
        "messages": [{"role":"user","content":"review this"}],
        "metadata": {"echo": "fixture-request-field-secret"},
        "arguments": "{\"password\":\"fixture-duplicate-field\",\"password\":\"[已脱敏]\"}"
    });
    let recording = diagnostics
        .begin(Some(connection.into()), &parts, &value)
        .unwrap();
    let call = reqwest::Client::new()
        .post("http://localhost/private-segment/v1/chat/completions?key=fixture-url-secret")
        .header("x-api-key", "fixture-upstream-credential")
        .json(&value)
        .build()
        .unwrap();
    recording.sent(request, attempt, &call, Some(context(&value)));
    let headers = [
        ("content-type", "application/json"),
        ("retry-after", "7"),
        ("set-cookie", "fixture=fixture-private-cookie"),
    ]
    .into_iter()
    .map(|(key, value)| {
        (
            axum::http::HeaderName::from_static(key),
            axum::http::HeaderValue::from_static(value),
        )
    })
    .collect();
    if let Some(mut body) = recording.upstream(
        request,
        attempt,
        StatusCode::TOO_MANY_REQUESTS,
        &headers,
        false,
    ) {
        body.feed(br#"{"error":{"message":"refused fixture-upstream-credential, fixture-response-field-secret","password":"fixture-response-field-secret"}}"#);
        body.finish(true);
    }
    let response = recording.downstream(
        Json(json!({
            "content": [{"type":"text","text":"offline reply"}],
            "metadata": {"echo": "fixture-request-field-secret"}
        }))
        .into_response(),
    );
    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    assert!(
        std::str::from_utf8(&bytes)
            .unwrap()
            .contains("offline reply")
    );
    observed(diagnostics.0.as_deref().unwrap(), request, attempt).await
}

fn configure(store: &Store, enabled: bool, max_mib: u32, max_requests: u32) -> Value {
    let status = serde_json::to_value(store.settings().unwrap()).unwrap();
    let update = settings::Update {
        store_id: status["storeId"].as_str().unwrap().into(),
        expected_revision: status["revision"].as_i64().unwrap(),
        value: settings::CaptureSettings {
            enabled,
            max_mib,
            max_requests,
        },
    };
    serde_json::to_value(store.save_settings(update).unwrap()).unwrap()
}

#[tokio::test]
async fn capture_is_connection_scoped_and_redacted_before_sqlite() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap();
    let diagnostics = Diagnostics::open(&path);
    let store = diagnostics.0.as_deref().unwrap();
    configure(store, false, 32, 1000);
    let off = record(&diagnostics, "connection-a", "off", "first").await;
    assert_eq!(off["capture"]["enabledUntil"], Value::Null);
    assert_eq!(
        off["clientRequest"]["headers"]["authorization"][0],
        "[已脱敏]"
    );
    assert_eq!(off["clientRequest"]["path"], "…/v1/messages");
    assert_eq!(off["clientRequest"]["context"]["messageCount"], 1);
    assert_eq!(off["clientResponse"]["status"], 200);
    assert_eq!(off["upstreamResponse"]["status"], 429);
    assert_eq!(off["upstreamResponse"]["headers"]["retry-after"][0], "7");
    assert_eq!(off["clientRequest"]["bodyState"], "disabled");
    assert_eq!(off["upstreamResponse"]["body"], Value::Null);
    assert!(
        store
            .set_capture("off", Some("wrong-attempt"), true)
            .is_err()
    );
    store.set_capture("off", Some("first"), true).unwrap();

    let on = record(&diagnostics, "connection-a", "on", "second").await;
    assert_eq!(
        on["clientRequest"]["body"]["messages"][0]["content"],
        "review this"
    );
    assert_eq!(on["upstreamRequest"]["body"]["api_key"], "[已脱敏]");
    assert_eq!(on["clientRequest"]["body"]["metadata"]["echo"], "[已脱敏]");
    assert_eq!(on["clientResponse"]["body"]["metadata"]["echo"], "[已脱敏]");
    assert_eq!(
        on["upstreamResponse"]["body"]["error"]["message"],
        "refused [已脱敏], [已脱敏]"
    );
    assert_eq!(
        on["upstreamResponse"]["body"]["error"]["password"],
        "[已脱敏]"
    );
    assert_eq!(
        on["upstreamResponse"]["headers"]["set-cookie"][0],
        "[已脱敏]"
    );
    assert_eq!(
        on["clientResponse"]["body"]["content"][0]["text"],
        "offline reply"
    );
    assert_eq!(on["clientRequest"]["bodyFormat"], "json");
    assert!(
        on["clientRequest"]["bodyJson"]
            .as_str()
            .unwrap()
            .contains("\"tool_call_id\": 9007199254740993")
    );
    let metadata_only =
        serde_json::to_value(store.detail("on", Some("second"), false).unwrap()).unwrap();
    assert!(metadata_only["clientResponse"]["body"].is_null());
    assert!(metadata_only["clientRequest"].get("bodyJson").is_none());

    let other = record(&diagnostics, "connection-b", "other", "third").await;
    assert_eq!(other["clientRequest"]["bodyState"], "disabled");
    store.set_capture("on", Some("second"), false).unwrap();
    let stopped = record(&diagnostics, "connection-a", "stopped", "fourth").await;
    assert_eq!(stopped["clientResponse"]["bodyState"], "disabled");
    assert!(serde_json::to_value(store.detail("off", Some("second"), true).unwrap()).unwrap()["clientRequest"].is_null());

    let db = rusqlite::Connection::open(path.join("request-diagnostics.sqlite3")).unwrap();
    let persisted: String = db
        .query_row(
            "SELECT group_concat(http || coalesce(body,'')) FROM exchange",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for secret in [
        "fixture-client-credential",
        "fixture-upstream-credential",
        "fixture-private-cookie",
        "fixture-response-field-secret",
        "fixture-request-field-secret",
        "fixture-duplicate-field",
        "fixture-url-secret",
        "private-route-segment",
    ] {
        assert!(
            !persisted.contains(secret),
            "credential or private path was persisted: {secret}"
        );
    }
    db.execute(
        "UPDATE exchange SET expires_at=0 WHERE body IS NOT NULL",
        [],
    )
    .unwrap();
    let expired = serde_json::to_value(store.detail("on", Some("second"), true).unwrap()).unwrap();
    assert_eq!(expired["upstreamRequest"]["bodyState"], "expired");
    assert!(expired["upstreamRequest"]["body"].is_null());
}

#[tokio::test]
async fn capture_defaults_to_on_and_keeps_connection_exclusions_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap();
    let diagnostics = Diagnostics::open(&path);
    let store = diagnostics.0.as_deref().unwrap();
    let defaults = serde_json::to_value(store.settings().unwrap()).unwrap();
    assert_eq!(
        defaults["value"],
        json!({"enabled":true,"maxMib":32,"maxRequests":1000})
    );
    let before = record(&diagnostics, "connection-a", "first", "attempt-1").await;
    assert_eq!(before["capture"]["enabled"], true);
    assert_eq!(before["capture"]["enabledUntil"], Value::Null);
    assert_eq!(before["clientRequest"]["body"]["api_key"], "[已脱敏]");
    let in_flight = store.lease("connection-a").unwrap();
    store.set_capture("first", None, false).unwrap();
    assert!(!in_flight.active());
    assert!(store.lease("connection-b").is_some());
    drop(diagnostics);

    let diagnostics = Diagnostics::open(&path);
    let store = diagnostics.0.as_deref().unwrap();
    assert!(store.lease("connection-a").is_none());
    assert!(store.lease("connection-b").is_some());
    store.set_capture("first", None, true).unwrap();
    let in_flight = store.lease("connection-a").unwrap();
    configure(store, false, 32, 1000);
    assert!(!in_flight.active());
    assert!(store.lease("connection-a").is_none());
    assert!(store.lease("connection-b").is_none());
    store.set_capture("first", None, true).unwrap();
    assert!(store.lease("connection-a").is_some());
    assert!(store.lease("connection-b").is_none());
    drop(diagnostics);

    let diagnostics = Diagnostics::open(&path);
    let store = diagnostics.0.as_deref().unwrap();
    assert!(store.lease("connection-a").is_none());
    let status = serde_json::to_value(store.settings().unwrap()).unwrap();
    assert_eq!(status["storeId"], defaults["storeId"]);
    assert_eq!(status["value"]["enabled"], false);
}

#[tokio::test]
async fn retention_counts_logical_requests_and_reclaims_body_without_removing_http() {
    let directory = tempfile::tempdir().unwrap();
    let diagnostics = Diagnostics::open(&directory.path().canonicalize().unwrap());
    let store = diagnostics.0.as_deref().unwrap();
    record(&diagnostics, "connection", "old", "attempt-1").await;
    record(&diagnostics, "connection", "recent", "attempt-2").await;
    record(&diagnostics, "connection", "recent", "attempt-3").await;
    let status = serde_json::to_value(store.settings().unwrap()).unwrap();
    assert_eq!(status["usedRequests"], 2);

    let status = configure(store, true, 32, 1);
    assert_eq!(status["usedRequests"], 1);
    let old = observed(store, "old", "attempt-1").await;
    assert_eq!(old["upstreamResponse"]["bodyState"], "capacity");
    assert!(old["upstreamResponse"]["body"].is_null());
    assert_eq!(old["upstreamResponse"]["headers"]["retry-after"][0], "7");
    for attempt in ["attempt-2", "attempt-3"] {
        let recent = observed(store, "recent", attempt).await;
        assert_eq!(recent["upstreamResponse"]["bodyState"], "ready");
    }

    record(&diagnostics, "connection", "latest", "attempt-4").await;
    let recent = observed(store, "recent", "attempt-3").await;
    assert_eq!(recent["clientRequest"]["bodyState"], "capacity");
    let status = serde_json::to_value(store.settings().unwrap()).unwrap();
    assert_eq!(status["usedRequests"], 1);
    assert_eq!(status["value"]["maxRequests"], 1);
}

#[test]
fn byte_budget_uses_utf8_and_keeps_the_newest_request_with_all_its_bodies() {
    let directory = tempfile::tempdir().unwrap();
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE exchange(id TEXT,request_id TEXT,body TEXT,body_state TEXT,expires_at INTEGER);",
    )
    .unwrap();
    settings::initialize(&db).unwrap();
    // Each serialized body is about 54 KiB but has only about 18,000 characters.
    let body = json!({"content":"界".repeat(18_000)}).to_string();
    assert!(body.len() < BODY_BYTES);
    for request in ["old", "new"] {
        for i in 0..10 {
            db.execute(
                "INSERT INTO exchange VALUES(?1,?2,?3,'ready',200)",
                rusqlite::params![format!("{request}-{i}"), request, body],
            )
            .unwrap();
        }
    }
    settings::enforce(
        &db,
        settings::CaptureSettings {
            enabled: true,
            max_mib: 1,
            max_requests: 1000,
        },
        100,
    )
    .unwrap();
    let status = serde_json::to_value(settings::status(&db, 100).unwrap()).unwrap();
    assert_eq!(status["usedBytes"], body.len() * 10);
    assert_eq!(status["usedRequests"], 1);
    let oldest: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM exchange
             WHERE request_id='old' AND body IS NULL AND body_state='capacity'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(oldest, 10);

    let diagnostics = Diagnostics::open(&directory.path().canonicalize().unwrap());
    let store = diagnostics.0.as_deref().unwrap();
    let status = serde_json::to_value(store.settings().unwrap()).unwrap();
    let id = status["storeId"].as_str().unwrap();
    let update = |max_mib, max_requests| settings::Update {
        store_id: id.into(),
        expected_revision: 0,
        value: settings::CaptureSettings {
            enabled: true,
            max_mib,
            max_requests,
        },
    };
    assert!(store.save_settings(update(0, 1000)).is_err());
    assert!(store.save_settings(update(1, 5001)).is_err());
    store.save_settings(update(1, 1000)).unwrap();
    store.save_settings(update(1, 1000)).unwrap();
    assert!(store.save_settings(update(2, 1000)).is_err());
}

#[test]
fn content_samples_are_bounded_and_scrub_stream_tokens_before_saving() {
    let mut redactor = Redactor::default();
    redactor.add_body_secrets(&json!({
        "tool_calls": [{"function":{"arguments":"{\"api_key\":\"fixture-split-credential\"}"}}]
    }));
    let stream = b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"Answer fixture-split-\"}\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"credential\"}\n\n";
    let (preview, _) = redactor.response(stream, true, false);
    let result: Value = serde_json::from_str(&preview.unwrap()).unwrap();
    assert_eq!(
        result,
        json!([
            {"type":"response.output_text.delta","delta":"[已脱敏]"},
            {"type":"response.output_text.delta","delta":"[已脱敏]"}
        ])
    );
    let events = [
        json!({"type":"message_start","message":{"content":[],"id":"msg_demo"}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}),
    ];
    let stream = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        events[0], events[1]
    );
    let (preview, clipped) = redactor.response(stream.as_bytes(), true, false);
    assert!(!clipped);
    assert_eq!(
        serde_json::from_str::<Value>(&preview.unwrap()).unwrap(),
        json!(events)
    );

    let (preview, _) = redactor.json(&json!({"tool_calls":[{"function":{"arguments":"{\"password\":\"fixture-nested\",\"limit\":7}"}}]}));
    let body: Value = serde_json::from_str(&preview.unwrap()).unwrap();
    let arguments = body["tool_calls"][0]["function"]["arguments"]
        .as_str()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(arguments).unwrap(),
        json!({"limit":7,"password":"[已脱敏]"})
    );

    let (preview, truncated) = redactor.json(&json!({"input": "历史消息 ".repeat(100_000)}));
    let preview = preview.unwrap();
    assert!(preview.len() < BODY_BYTES);
    assert!(truncated);
    assert!(preview.contains("历史消息"));
}
