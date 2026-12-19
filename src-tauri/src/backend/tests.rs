use super::{
    Backend, CommandEvent, existing, query_path, shutdown, wait_for_exit, wait_for_startup,
};
use local_agent_core::runtime::{self, ServiceGuard};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
};

#[test]
fn only_journal_runs_wait_for_the_full_generation_deadline() {
    let manage = "/api/plugins/platform/manage";
    let run = serde_json::json!({"operation":{"kind":"run-journal","cadence":"1h"}});
    let replay = serde_json::json!({"operation":{"kind":"regenerate-journal","noteId":"a"}});
    assert_eq!(
        super::plugin_request_timeout(manage, Some(&replay)).as_secs(),
        150
    );
    let authorize = serde_json::json!({"operation":{"kind":"authorize-journal"}});
    assert_eq!(
        super::plugin_request_timeout(manage, Some(&run)).as_secs(),
        150
    );
    assert_eq!(
        super::plugin_request_timeout(manage, Some(&authorize)).as_secs(),
        35
    );
    assert_eq!(
        super::plugin_request_timeout("/api/plugins/platform/slot", Some(&run)).as_secs(),
        35
    );
}
#[test]
fn unreadable_transport_replies_distinguish_read_failure_from_unknown_writes() {
    for (method, unknown) in [(reqwest::Method::GET, false), (reqwest::Method::PUT, true)] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope")
                .unwrap();
        });
        let backend = super::Backend::test_with_client(
            reqwest::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(2))
                .build()
                .unwrap(),
            format!("http://{address}"),
            "fixture-token".into(),
            false,
        );
        let result = tauri::async_runtime::block_on(backend.request(method, "/api/settings", None))
            .unwrap_err();
        let error: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(error["code"], "transport_invalid_response");
        assert_eq!(error["outcomeUnknown"], unknown);
        server.join().unwrap();
    }
}

struct Temp(PathBuf);

#[test]
fn stale_iam_replies_cannot_restore_a_session_after_logout() {
    let backend = Backend::test_connection("http://127.0.0.1:9".into());
    let signed_out = backend.context().unwrap();
    backend
        .set_iam_session(&signed_out, Some("owner-fixture".into()))
        .unwrap();
    let signed_in = backend.context().unwrap();
    backend.set_iam_session(&signed_in, None).unwrap();

    assert!(backend.set_iam_session(&signed_in, None).is_err());
    assert!(
        backend
            .set_iam_session(&signed_out, Some("late-fixture".into()))
            .is_err()
    );
    assert!(backend.connection().unwrap().iam_session.is_none());
}

#[test]
fn only_verified_pre_iam_backends_allow_missing_iam_endpoints() {
    for supports_iam in [false, true] {
        let temp = Temp::new();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let guard = ServiceGuard::acquire(&temp.0).unwrap();
        let identity = guard
            .publish(
                listener.local_addr().unwrap().port(),
                uuid::Uuid::new_v4().to_string(),
                env!("CARGO_PKG_VERSION"),
            )
            .unwrap();
        let body = serde_json::to_string(&identity).unwrap();
        let header = if supports_iam {
            format!(
                "{}: {}\r\n",
                runtime::IAM_PROTOCOL_HEADER,
                runtime::IAM_PROTOCOL
            )
        } else {
            String::new()
        };
        let server = std::thread::spawn(move || {
            let responses = [
                (
                    "/api/runtime",
                    format!(
                        "HTTP/1.1 200 OK\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    ),
                ),
                (
                    "/api/iam/status",
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .into(),
                ),
                (
                    "/api/iam/admission",
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .into(),
                ),
            ];
            for (path, reply) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut request = std::io::BufReader::new(&mut stream);
                let mut line = String::new();
                std::io::BufRead::read_line(&mut request, &mut line).unwrap();
                assert_eq!(line, format!("GET {path} HTTP/1.1\r\n"));
                loop {
                    line.clear();
                    assert_ne!(
                        std::io::BufRead::read_line(&mut request, &mut line).unwrap(),
                        0
                    );
                    if line == "\r\n" {
                        break;
                    }
                }
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        tauri::async_runtime::block_on(async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(3))
                .build()
                .unwrap();
            let connection = existing(&temp.0, &client).await.unwrap().unwrap();
            let backend = Backend::new(client, Some(connection), None);
            for (path, fallback) in [
                (
                    "/api/iam/status",
                    serde_json::json!({"enabled":false,"account":null,"available":false}),
                ),
                ("/api/iam/admission", serde_json::json!({"allowed":true})),
            ] {
                let reply = backend.request(reqwest::Method::GET, path, None).await;
                if supports_iam {
                    let error: serde_json::Value =
                        serde_json::from_str(&reply.unwrap_err()).unwrap();
                    assert_eq!(error["code"], "iam_unavailable");
                } else {
                    assert_eq!(reply.unwrap(), fallback);
                }
            }
        });
        server.join().unwrap();
    }
}

#[test]
fn domain_uncertainty_is_preserved_across_http_error_responses() {
    let pending =
        r#"{"code":"credential_result_unknown","outcomeUnknown":true,"message":"fixture pending"}"#;
    for path in [
        "/api/provider-credential-operations/fixture-id",
        "/api/settings/scoped/operations/fixture-id?storeId=fixture",
    ] {
        for (method, status, body, code, unknown) in [
            (
                reqwest::Method::GET,
                "503 Service Unavailable",
                pending,
                "credential_result_unknown",
                true,
            ),
            (
                reqwest::Method::POST,
                "503 Service Unavailable",
                pending,
                "credential_result_unknown",
                true,
            ),
            (
                reqwest::Method::GET,
                "404 Not Found",
                "",
                "credential_protocol_unavailable",
                false,
            ),
            (
                reqwest::Method::GET,
                "404 Not Found",
                r#"{"message":"old router"}"#,
                "credential_protocol_unavailable",
                false,
            ),
            (
                reqwest::Method::GET,
                "404 Not Found",
                r#"{"code":"operation_not_found","message":"fixture missing"}"#,
                "operation_not_found",
                false,
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                    .unwrap();
                let mut request = [0; 4096];
                assert!(stream.read(&mut request).unwrap() > 0);
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            });
            let backend = super::Backend::test_with_client(
                reqwest::Client::builder()
                    .no_proxy()
                    .timeout(std::time::Duration::from_secs(2))
                    .build()
                    .unwrap(),
                format!("http://{address}"),
                "fixture-token".into(),
                false,
            );
            let error =
                tauri::async_runtime::block_on(backend.request(method, path, None)).unwrap_err();
            let value: serde_json::Value = serde_json::from_str(&error).unwrap();
            let expected_code = if path.starts_with("/api/settings/")
                && code == "credential_protocol_unavailable"
            {
                "settings_protocol_unavailable"
            } else {
                code
            };
            assert_eq!(value["code"], expected_code);
            assert_eq!(value["outcomeUnknown"], unknown);
            server.join().unwrap();
        }
    }
}
impl Temp {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("local-agent-reconnect-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn startup_reports_early_exit_with_safe_diagnostics_instead_of_timing_out() {
    let directory = Temp::new();
    let backend = Backend::new(reqwest::Client::new(), None, None);
    tauri::async_runtime::block_on(async {
        for (stderr, expected) in [
            ("private-sentinel", "退出码 7"),
            (
                "钥匙串助手初始化失败：private-sentinel",
                "无法初始化钥匙串助手",
            ),
        ] {
            let (tx, mut rx) = tokio::sync::mpsc::channel(2);
            tx.send(CommandEvent::Stderr(stderr.as_bytes().to_vec()))
                .await
                .unwrap();
            tx.send(CommandEvent::Terminated(
                tauri_plugin_shell::process::TerminatedPayload {
                    code: Some(7),
                    signal: None,
                },
            ))
            .await
            .unwrap();
            let error = tokio::time::timeout(
                std::time::Duration::from_secs(1),
                wait_for_startup(&directory.0, &backend, "fixture", &mut rx),
            )
            .await
            .expect("a terminated child must not wait for startup timeout")
            .err()
            .expect("there is no published service");
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("private-sentinel"));
        }
    });
    let report = serde_json::to_value(backend.diagnostics().unwrap()).unwrap();
    assert!(
        report["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| { event["category"] == "child_exited" && event["exitCode"] == 7 })
    );
    assert!(!report.to_string().contains("private-sentinel"));
}

#[test]
fn desktop_exit_leaves_a_persistent_service_untouched() {
    let temp = Temp::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let guard = ServiceGuard::acquire(&temp.0).unwrap();
    let token = uuid::Uuid::new_v4().to_string();
    guard
        .publish_mode(
            listener.local_addr().unwrap().port(),
            token.clone(),
            "test",
            true,
        )
        .unwrap();
    let backend = super::Backend::test_with_client(
        reqwest::Client::new(),
        format!("http://{}", listener.local_addr().unwrap()),
        token,
        true,
    );
    backend.stop(&temp.0);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(
        runtime::read_service(&temp.0)
            .unwrap()
            .unwrap()
            .identity
            .persistent
    );
}

#[test]
fn shutdown_waits_for_the_publication_after_the_listener_is_closed() {
    let temp = Temp::new();
    let guard = ServiceGuard::acquire(&temp.0).unwrap();
    let token = uuid::Uuid::new_v4().to_string();
    guard.publish(12345, token.clone(), "test").unwrap();
    assert!(!wait_for_exit(
        &temp.0,
        &token,
        std::time::Duration::from_millis(10)
    ));
    drop(guard);
    assert!(wait_for_exit(
        &temp.0,
        &token,
        std::time::Duration::from_millis(100)
    ));
}
#[test]
fn shutdown_uses_bounded_local_io_without_the_ui_async_runtime() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let token = uuid::Uuid::new_v4().to_string();
    let expected = token.clone();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        let mut bytes = [0; 4096];
        let mut length = 0;
        // TCP may split the formatted request across several writes / reads.
        while length < bytes.len() && !bytes[..length].ends_with(b"\r\n\r\n") {
            let count = stream.read(&mut bytes[length..]).unwrap();
            assert!(count > 0, "request ended before its headers");
            length += count;
        }
        assert!(bytes[..length].ends_with(b"\r\n\r\n"));
        let request = String::from_utf8_lossy(&bytes[..length]);
        assert!(request.starts_with("POST /api/runtime/shutdown HTTP/1.1\r\n"));
        assert!(request.contains(&format!("Host: {address}\r\n")));
        assert!(request.contains(&format!("Authorization: Bearer {expected}\r\n")));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
            .unwrap();
    });
    shutdown(&format!("http://{address}"), &token).unwrap();
    server.join().unwrap();
    assert!(shutdown("http://192.0.2.1:8080", &token).is_err());
    assert!(shutdown(&format!("http://{address}"), "bad\r\nheader").is_err());
}

fn probe(
    status: &str,
    version: &str,
    alter: impl FnOnce(&mut runtime::Identity),
) -> Result<bool, String> {
    let temp = Temp::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let guard = ServiceGuard::acquire(&temp.0).unwrap();
    let token = uuid::Uuid::new_v4().to_string();
    let mut identity = guard
        .publish(
            listener.local_addr().unwrap().port(),
            token.clone(),
            version,
        )
        .unwrap();
    alter(&mut identity);
    let body = serde_json::to_string(&identity).unwrap();
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut bytes = [0; 4096];
        let length = stream.read(&mut bytes).unwrap();
        let request = String::from_utf8_lossy(&bytes[..length]).to_ascii_lowercase();
        assert!(request.contains(&format!("authorization: bearer {token}")));
        stream.write_all(reply.as_bytes()).unwrap();
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let result =
        tauri::async_runtime::block_on(existing(&temp.0, &client)).map(|record| record.is_some());
    server.join().unwrap();
    result
}

#[test]
fn reconnects_only_to_the_published_authenticated_identity() {
    assert!(probe("200 OK", env!("CARGO_PKG_VERSION"), |_| {}).unwrap());
    assert!(
        probe("401 Unauthorized", env!("CARGO_PKG_VERSION"), |_| {})
            .unwrap_err()
            .contains("身份")
    );
    assert!(
        probe("200 OK", env!("CARGO_PKG_VERSION"), |identity| identity
            .instance_id =
            uuid::Uuid::new_v4().to_string())
        .unwrap_err()
        .contains("不匹配")
    );
    assert!(
        probe("302 Found", env!("CARGO_PKG_VERSION"), |_| {})
            .unwrap_err()
            .contains("身份")
    );
}

#[test]
fn incompatible_live_service_is_rejected_after_identity_verification() {
    for version in ["0.1.0", "0.1.1", "0.1.2"] {
        assert!(
            probe("200 OK", version, |_| {})
                .unwrap_err()
                .contains("不兼容"),
            "the audit release must not adopt an old service without the reviewed fixes"
        );
    }
    // An untrusted reply cannot change the protocol advertised on disk.
    assert!(
        probe("200 OK", env!("CARGO_PKG_VERSION"), |identity| identity
            .protocol +=
            1)
        .unwrap_err()
        .contains("不匹配")
    );
    assert!(
        probe("200 OK", "old-version", |_| {})
            .unwrap_err()
            .contains("不兼容")
    );
    let temp = Temp::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let guard = ServiceGuard::acquire(&temp.0).unwrap();
    guard
        .publish(
            listener.local_addr().unwrap().port(),
            uuid::Uuid::new_v4().to_string(),
            "old-version",
        )
        .unwrap();
    drop(listener);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    assert!(
        tauri::async_runtime::block_on(existing(&temp.0, &client))
            .unwrap()
            .is_none(),
        "a stale incompatible publication must not block a fresh service"
    );
}

#[test]
fn adopted_legacy_service_reports_plugin_unavailability_without_breaking_old_requests() {
    use std::io::{Read, Write};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for (status, body) in [("404 Not Found", ""), ("200 OK", r#"{"stillUsable":true}"#)] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            let mut bytes = [0u8; 2048];
            let _ = stream.read(&mut bytes).unwrap();
            write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    let backend = super::Backend::test_with_client(
        reqwest::Client::builder().no_proxy().build().unwrap(),
        endpoint,
        "offline-fixture".into(),
        true,
    );
    tauri::async_runtime::block_on(async {
        let error = backend
            .request(reqwest::Method::GET, "/api/plugins", None)
            .await
            .unwrap_err();
        assert!(error.contains("当前后台尚未提供外部插件"));
        assert_eq!(
            backend
                .request(reqwest::Method::GET, "/api/snapshot", None)
                .await
                .unwrap()["stillUsable"],
            true
        );
    });
    server.join().unwrap();
}

#[test]
fn query_preserves_optional_null_and_reserved_character_semantics() {
    let path = query_path(
        "/api/sessions",
        serde_json::json!({
            "agent":"claude", "query":"项目 & model=a/b?#", "cursor":null, "days":7,
        }),
    )
    .unwrap();
    let url = reqwest::Url::parse(&format!("http://localhost{path}")).unwrap();
    let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(url.path(), "/api/sessions");
    assert_eq!(
        query.get("query").map(String::as_str),
        Some("项目 & model=a/b?#")
    );
    assert_eq!(query.get("days").map(String::as_str), Some("7"));
    assert!(!query.contains_key("cursor"));
}
