use super::*;
use axum::{Json, Router, extract::Request};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

const MODEL: &str = "local_agent_fixture/selected";
const MODELS: &str = "/api/model";
const PROVIDER: &str = "/api/provider/local_agent_fixture";
const ENDPOINT: &str = "http://127.0.0.1:5000/gateway/00000000-0000-4000-8000-000000000001/v1";

fn response(data: Value) -> Value {
    json!({"location":{"directory":"/project"}, "data":data})
}

fn selected() -> Value {
    json!({"id":"selected", "providerID":"local_agent_fixture", "enabled":true, "settings":{"baseURL":ENDPOINT}})
}

fn provider() -> Value {
    json!({"id":"local_agent_fixture", "settings":{"baseURL":ENDPOINT}})
}

// Only synthetic metadata is served. Record even unexpected writes or reads
// so an error return cannot hide a fallback or a retry of the wrong request.
async fn fixture(responses: Vec<Value>) -> (Server, Arc<Mutex<Vec<String>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    let responses = Arc::new(responses);
    let app = Router::new().fallback(move |req: Request| {
        let mut log = log.lock().unwrap();
        let reply = responses.get(log.len()).cloned().unwrap_or(Value::Null);
        log.push(format!("{} {}", req.method(), req.uri().path()));
        async move { Json(reply) }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let server = Server {
        client: Server::client().unwrap(),
        base: format!("http://{addr}"),
        directory: Some("/project".into()),
        user: "fixture".into(),
        password: Zeroizing::new("fixture".into()),
        v2: None,
    };
    (server, requests)
}

#[tokio::test]
async fn selected_model_ignores_transient_default_and_waits_for_its_own_provider() {
    let builtin = json!({"id":"selected","providerID":"opencode","enabled":true});
    let (server, log) = fixture(vec![
        response(json!([])),
        response(json!([builtin])),
        response(json!([builtin, selected()])),
        response(provider()),
    ])
    .await;
    let ready = load(&server, Some(MODEL.into()), || Ok(())).await.unwrap();
    assert_eq!(ready.model, MODEL);
    assert_eq!(ready.provider_info, provider());
    assert_eq!(ready.settings["baseURL"], ENDPOINT);
    assert_eq!(
        *log.lock().unwrap(),
        [MODELS, MODELS, MODELS, PROVIDER].map(|p| format!("GET {p}"))
    );
}

#[tokio::test]
async fn original_model_survives_incomplete_provider_snapshot_without_switching() {
    let (server, log) = fixture(vec![
        response(json!([selected()])),
        response(Value::Null),
        response(json!([selected()])),
        response(provider()),
    ])
    .await;
    let ready = load(&server, Some(MODEL.into()), || Ok(())).await.unwrap();
    assert_eq!(ready.model, MODEL);
    assert_eq!(
        *log.lock().unwrap(),
        [MODELS, PROVIDER, MODELS, PROVIDER].map(|p| format!("GET {p}"))
    );
}

#[tokio::test]
async fn permanently_missing_model_does_not_fall_back_or_retry_forever() {
    let other = response(json!([{"id":"other","providerID":"local_agent_fixture","enabled":true}]));
    let (server, log) = fixture(vec![other; POLL_MS.len()]).await;
    let (_, body) = load(&server, Some(MODEL.into()), || Ok(()))
        .await
        .err()
        .unwrap();
    assert_eq!(body.0["message"], NOT_READY);
    assert_eq!(
        *log.lock().unwrap(),
        vec![format!("GET {MODELS}"); POLL_MS.len()]
    );
}

#[tokio::test]
async fn revocation_during_initialization_aborts_before_the_next_query() {
    let (server, log) = fixture(vec![response(json!([])), response(json!([selected()]))]).await;
    let result = load(&server, Some(MODEL.into()), || {
        if log.lock().unwrap().is_empty() {
            Ok(())
        } else {
            Err(conflict("revoked"))
        }
    })
    .await;
    assert_eq!(result.err().unwrap().1.0["message"], "revoked");
    assert_eq!(*log.lock().unwrap(), ["GET /api/model"]);
}

#[tokio::test]
async fn invalid_or_ambiguous_data_is_not_a_loading_state() {
    let mut disabled = selected();
    disabled["enabled"] = false.into();
    let mut other = provider();
    other["settings"]["baseURL"] = "https://other.invalid".into();
    for replies in [
        vec![response(json!([disabled]))],
        vec![response(json!([selected(), selected()]))],
        vec![response(json!({"models":[]}))],
        vec![json!({"location":{"directory":"/other"},"data":[selected()]})],
        vec![response(json!([selected()])), response(other)],
        vec![
            response(json!([selected()])),
            response(json!({"id":"different"})),
        ],
    ] {
        let length = replies.len();
        let (server, log) = fixture(replies).await;
        assert!(load(&server, Some(MODEL.into()), || Ok(())).await.is_err());
        assert_eq!(log.lock().unwrap().len(), length);
    }
}

#[tokio::test]
async fn only_a_session_without_a_selection_reads_the_default() {
    let (server, log) = fixture(vec![
        response(Value::Null),
        response(selected()),
        response(json!([selected()])),
        response(provider()),
    ])
    .await;
    assert_eq!(load(&server, None, || Ok(())).await.unwrap().model, MODEL);
    assert_eq!(
        *log.lock().unwrap(),
        ["/api/model/default", "/api/model/default", MODELS, PROVIDER].map(|p| format!("GET {p}"))
    );
}

#[tokio::test]
async fn unsafe_provider_paths_are_rejected_without_requests() {
    let (server, log) = fixture(vec![]).await;
    for id in ["../model", "./model", "/model", "p?x/model", "group/"] {
        assert!(load(&server, Some(id.into()), || Ok(())).await.is_err());
    }
    assert!(log.lock().unwrap().is_empty());
}
