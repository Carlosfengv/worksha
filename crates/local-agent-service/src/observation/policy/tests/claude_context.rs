use super::*;
use axum::Json;
use local_agent_core::model_services::Capabilities;
use serde_json::Value;
use uuid::Uuid;

#[tokio::test]
async fn claude_desktop_sizes_tool_rounds_and_distinguishes_replay_from_overflow() {
    let (listener, client) = super::minimax::tls_upstream(
        "api.deepseek.com",
        include_bytes!("fixtures/provider-balance-fixture-cert.der"),
    )
    .await;
    let vault = Arc::new(MemoryVault::default());
    let mut fixture = Fixture::with_upstream(vault.clone(), Some(client)).await;
    let sent = Arc::new(Mutex::new(Vec::new()));
    let upstream = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post({
            let sent = sent.clone();
            move |Json(body): Json<Value>| {
                let refuse = body["messages"].to_string().contains("refuse-fixture");
                sent.lock().unwrap().push(body);
                async move {
                    if refuse {
                        return (StatusCode::BAD_REQUEST, Json(json!({"error":{"code":"context_length_exceeded","message":"fixture"}}))).into_response();
                    }
                    Json(json!({
                        "id":"chatcmpl-fixture","object":"chat.completion","model":"deepseek-flash",
                        "choices":[{"index":0,"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}],
                        "usage":{"prompt_tokens":51000,"completion_tokens":1}
                    })).into_response()
                }
            }
        }),
    );
    fixture.tasks.push(tokio::spawn(async move {
        axum::serve(listener, upstream).await.unwrap()
    }));

    let local = Uuid::new_v4().to_string();
    let remote = Uuid::new_v4().to_string();
    vault.set(&local, b"fixture-client").unwrap();
    vault.set(&remote, b"fixture-provider").unwrap();
    let mut provider = fixture.provider();
    provider.id = format!("custom-{}", Uuid::new_v4());
    provider.vendor = "deepseek".into();
    provider.endpoint = "https://api.deepseek.com/v1".into();
    provider.protocol = "chat-completions".into();
    let entries = [("deepseek-v4-pro", 32_000), ("deepseek-flash", 128_000)];
    provider.model = "deepseek-flash".into();
    provider.models = entries.iter().map(|(name, _)| name.to_string()).collect();
    provider.credential_ref = Some(remote);
    let (binding, attachment) = {
        let store = fixture.state.store.lock().unwrap();
        let models = entries.map(|(name, context_window)| {
            json!({
                "id": Uuid::new_v4().to_string(), "name": name,
                "providerId": provider.id, "model": name,
                "capabilities": Capabilities { context_window, ..Capabilities::default() }
            })
        });
        store.save_provider(provider.clone()).unwrap();
        let draft = json!({
            "id": Uuid::new_v4().to_string(), "revision": 0, "name": "Desktop fixture",
            "defaultModelId": models[0]["id"], "models": models, "routingPolicy":{"enabled":true}
        });
        let service = store
            .save_model_service(serde_json::from_value(draft).unwrap())
            .unwrap();
        store
            .create_model_service_binding("claude-desktop", "fixture", &local, &service)
            .unwrap()
    };
    let url = format!(
        "{}/v1/messages",
        crate::gateway::dynamic::endpoint(&fixture.state, &binding)
    );
    let send = |body: &Value, session: &str| {
        fixture
            .client
            .post(&url)
            .bearer_auth("fixture-client")
            .header("session_id", session)
            .json(body)
            .send()
    };
    let model = |alias: &str| attachment.client_model_id_for("claude-desktop", alias);
    let tools: Vec<_> = (0..37)
        .map(|i| {
            json!({
                "name":format!("tool_{i}"),"input_schema":{"type":"object"},
                "description":"Tool input format. ".repeat(115)
            })
        })
        .collect();
    // Claude Code 2.1.347 also sends system messages after the first user message.
    let mut body = json!({
        "model":model(local_agent_core::routing::ALIAS),"max_tokens":8192,
        "system":[{"type":"text","text":"Follow this instruction. ".repeat(2000)}],
        "tools":tools,"messages":[
            {"role":"user","content":[{"type":"text","text":"Find a file"}]},
            {"role":"system","content":"Project instructions. ".repeat(7000)}
        ]
    });
    let default = body["model"].clone();
    let session = Uuid::new_v4().to_string();
    let short =
        json!({"model":default,"max_tokens":8192,"messages":[{"role":"user","content":"hello"}]});
    assert_eq!(
        send(&short, &session).await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(
        sent.lock().unwrap().pop().unwrap()["model"],
        "deepseek-v4-pro"
    );
    let mut refused = short.clone();
    refused["messages"][0]["content"] = json!("refuse-fixture");
    let rejection = send(&refused, &Uuid::new_v4().to_string()).await.unwrap();
    assert_eq!(rejection.status(), StatusCode::CONFLICT);
    assert_eq!(rejection.headers()["x-should-retry"], "false");
    assert_eq!(
        rejection.json::<Value>().await.unwrap()["error"]["code"],
        "initial_prompt_over_budget"
    );
    {
        let mut log = sent.lock().unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0]["model"], "deepseek-v4-pro");
        assert_eq!(log[1]["model"], "deepseek-flash");
        log.clear();
    }
    assert_eq!(attachment.catalog()[0].2.context_window, 128_000);
    assert_eq!(attachment.catalog()[1].2.context_window, 32_000);

    // An explicit small model never silently changes, including the first turn.
    body["model"] = json!(model(&attachment.installed.models[0].alias()));
    let first = send(&body, &Uuid::new_v4().to_string()).await.unwrap();
    assert_eq!(first.status(), StatusCode::CONFLICT);
    assert_eq!(first.headers()["x-should-retry"], "false");
    let error = &first.json::<Value>().await.unwrap()["error"];
    assert_eq!(error["code"], "initial_prompt_over_budget");
    assert_eq!(error["budget"]["contextWindow"], 32_000);
    assert_eq!(error["budget"]["outputTokens"], 8192);
    let input = error["budget"]["inputTokens"].as_u64().unwrap();
    assert!((40_000..80_000).contains(&input), "{input}");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("32000") && message.contains(&(input + 8192).to_string()));
    assert!(message.contains("「deepseek-flash」（128000 Token）"));
    assert!(!message.contains("Find a file"));

    let mut history = body.clone();
    history["messages"].as_array_mut().unwrap().extend([
        json!({"role":"assistant","content":"OK"}),
        json!({"role":"user","content":"Continue"}),
    ]);
    let overflow = send(&history, &Uuid::new_v4().to_string()).await.unwrap();
    assert_eq!(overflow.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        overflow.json::<Value>().await.unwrap()["error"]["code"],
        "context_length_exceeded"
    );
    assert!(sent.lock().unwrap().is_empty());

    // The default alias exhausts all candidates locally. Correcting only the
    // system input must work immediately for the same user turn (no cooldown).
    body["model"] = default;
    let session = Uuid::new_v4().to_string();
    let mut oversized = body.clone();
    oversized["system"] = json!("long input ".repeat(70_000));
    let rejected = send(&oversized, &session).await.unwrap();
    assert_eq!(rejected.status(), StatusCode::CONFLICT);
    assert_eq!(rejected.headers()["x-should-retry"], "false");
    let error = rejected.json::<Value>().await.unwrap();
    assert_eq!(error["error"]["code"], "initial_prompt_over_budget");
    assert_eq!(error["error"]["budget"]["contextWindow"], 128_000);
    assert!(sent.lock().unwrap().is_empty());
    let mut automatic = body.clone();
    for call in 0..=3 {
        if call > 0 {
            let id = format!("call-{call}");
            automatic["messages"].as_array_mut().unwrap().extend([
                json!({"role":"assistant","content":[{"type":"tool_use","id":id,"name":"tool_0","input":{"path":"demo"}}]}),
                json!({"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"file data ".repeat(900)}]}),
            ]);
        }
        let response = send(&automatic, &session).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "round {call}");
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), call + 1);
        let upstream = &sent[call];
        assert_eq!(upstream["model"], "deepseek-flash");
        assert_eq!(upstream["tools"].as_array().unwrap().len(), 37);
        assert_eq!(upstream["max_tokens"], 8192);
        assert_eq!(
            upstream["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|m| m["role"] == "tool")
                .count(),
            call
        );
    }
    // Mutating a committed batch is a replay, even if the new value is huge.
    let mut changed = automatic.clone();
    changed["messages"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap()["content"][0]["content"] = json!("long result ".repeat(70_000));
    let replay = send(&changed, &session).await.unwrap();
    assert_eq!(replay.status(), StatusCode::CONFLICT);
    assert_eq!(replay.headers()["x-should-retry"], "false");
    assert_eq!(sent.lock().unwrap().len(), 4);

    // A new, complete batch still goes through the actual window check.
    automatic["messages"].as_array_mut().unwrap().extend([
        json!({"role":"assistant","content":[{"type":"tool_use","id":"call-4","name":"tool_0","input":{"path":"large"}}]}),
        json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"call-4","content":"long result ".repeat(70_000)}]}),
    ]);
    let overflow = send(&automatic, &session).await.unwrap();
    assert_eq!(overflow.status(), StatusCode::BAD_REQUEST);
    let problem = overflow.json::<Value>().await.unwrap();
    assert_eq!(problem["error"]["code"], "context_length_exceeded");
    assert_eq!(problem["error"]["budget"]["contextWindow"], 128_000);
    assert_eq!(sent.lock().unwrap().len(), 4);
    sent.lock().unwrap().clear();

    // A direct Claude Code binding should agree with its catalog even when the
    // request would exceed the legacy default window.
    let direct_key = Uuid::new_v4().to_string();
    vault.set(&direct_key, b"fixture-direct").unwrap();
    let direct = fixture
        .state
        .store
        .lock()
        .unwrap()
        .dynamic_create("claude", "fixture", &direct_key, &provider)
        .unwrap();
    let endpoint = crate::gateway::dynamic::endpoint(&fixture.state, &direct);
    let catalog = fixture
        .client
        .get(format!("{endpoint}/v1/models"))
        .bearer_auth("fixture-direct")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(catalog["data"][0]["input_token_limit"], 128_000);
    assert_eq!(catalog["data"][0]["max_tokens"], 8192);
    body["model"] = catalog["data"][0]["id"].clone();
    let reply = fixture
        .client
        .post(format!("{endpoint}/v1/messages"))
        .bearer_auth("fixture-direct")
        .header("session_id", Uuid::new_v4().to_string())
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), StatusCode::OK);

    let session = Uuid::new_v4().to_string();
    body["model"] = json!(model(&attachment.installed.models[1].alias()));
    let reply = send(&body, &session).await.unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    body["messages"].as_array_mut().unwrap().extend([
        json!({"role":"assistant","content":[{"type":"tool_use","id":"call","name":"tool_0","input":{}}]}),
        json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"call","content":"file"}]}),
    ]);
    assert_eq!(
        send(&body, &session).await.unwrap().status(),
        StatusCode::OK
    );
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 3);
    for request in sent.iter() {
        assert_eq!(request["model"], "deepseek-flash");
        assert_eq!(request["tools"].as_array().unwrap().len(), 37);
        assert_eq!(request["messages"][0]["content"], body["system"][0]["text"]);
        assert_eq!(
            request["messages"][2]["content"],
            body["messages"][1]["content"]
        );
    }
}
