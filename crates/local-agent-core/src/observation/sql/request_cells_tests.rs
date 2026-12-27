use super::*;
use crate::sessions::CallCatalog;
use std::sync::Arc;

#[test]
fn opencode_managed_usage_folds_only_unique_pairs_in_the_selected_scope() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut history = History::open(dir.path()).unwrap();
    let mut data = catalog(1, 1);
    let session = "opencode:ses_Atlas";
    let call = &mut Arc::make_mut(&mut data.calls.chunks[0])[0];
    call.agent_id = "opencode".into();
    call.agent_product_id = None;
    call.session_id = session.into();
    call.status = "recorded".into();
    call.response_id = None;
    call.model = Some(crate::routing::ALIAS.into());
    call.provider = Some(crate::providers::opencode_group("dynamic-atlas"));
    call.result_at = Some(now() - chrono::Duration::minutes(59));
    let mut gateway = row(0);
    gateway.session_id = Some(session.into());
    gateway.agent_id = "opencode".into();
    gateway.agent_product_id = None;
    gateway.requested_model = call.model.clone();
    gateway.response_id = Some("upstream-only".into());
    call.usage.as_mut().unwrap().reasoning_output_tokens = Some(0);
    gateway.usage = call.usage.clone().unwrap();
    gateway.routing = Some(crate::observation::RouteEvidence {
        binding_id: "atlas".into(),
        route_version_id: "v1".into(),
        provider_revision: 1,
        boundary: "test".into(),
        service: None,
        trace: None,
    });
    let page = |h: &mut History, source: &str, model: Option<&str>, session: Option<&str>| {
        let q = requests::Query {
            source: Some(source.into()),
            model: model.map(str::to_owned),
            session: session.map(str::to_owned),
            ..Default::default()
        };
        let report = h.source_report(&q, now(), vec![], None).unwrap();
        h.request_page(&q, now(), report, None).unwrap()
    };
    let sync = |h: &mut History, rev: &str, data: &crate::projects::ProjectCatalog| {
        h.sync_native_catalog(rev.into(), &HashMap::new(), &data.calls)
            .unwrap();
    };
    history.refresh(&[]).unwrap();
    sync(&mut history, "native", &data);
    assert_eq!(page(&mut history, "unified", None, None)["total"], 1);
    store.save(&gateway).unwrap();
    history.refresh(&[]).unwrap();
    history.refresh_native().unwrap();
    for filter in [None, Some(session)] {
        let both = page(&mut history, "unified", None, filter);
        assert_eq!(both["total"], 1);
        assert_eq!(both["summary"]["usage"]["totalTokens"], 12);
        assert_eq!(both["sourceReport"]["unified"]["foldedOpenCodeUsage"], 1);
        assert_eq!(both["sourceReport"]["matchedNative"], 0);
        assert_eq!(both["items"][0]["source"], "gateway");
        assert_eq!(page(&mut history, "native", None, filter)["total"], 1);
        assert_eq!(page(&mut history, "linked", None, filter)["total"], 0);
        let native = page(&mut history, "unified", Some(crate::routing::ALIAS), filter);
        assert_eq!(native["items"][0]["source"], "native");
        assert_eq!(native["sourceReport"]["unified"]["foldedNative"], 0);
    }
    history.sync_native_analysis(&data).unwrap();
    let overview = crate::observation::OverviewQuery {
        source: "unified".into(),
        agent: Some("opencode".into()),
        metric: "tokens".into(),
        range: 24,
        window: None,
        dimension: "agent".into(),
        provider: None,
    };
    assert_eq!(history.analysis(&overview, now()).unwrap()["total"], 12.0);
    for variant in [
        "another_route",
        "different_usage",
        "reasoning_conflict",
        "pending",
        "outside",
        "conflict",
        "other_session",
        "duplicate",
    ] {
        let mut changed = data.clone();
        let calls = Arc::make_mut(&mut changed.calls.chunks[0]);
        match variant {
            "another_route" => {
                calls[0].provider = Some(crate::providers::opencode_group("dynamic-other"))
            }
            "different_usage" => calls[0].usage.as_mut().unwrap().input_tokens = Some(1),
            "reasoning_conflict" => {
                calls[0].usage.as_mut().unwrap().reasoning_output_tokens = Some(1)
            }
            "pending" => calls[0].result_at = None,
            "outside" => calls[0].timestamp = Some("2026-10-21T02:00:05Z".into()),
            "conflict" => calls[0].model = Some("other".into()),
            "other_session" => calls[0].session_id = "opencode:ses_Other".into(),
            _ => {
                let mut other = calls[0].clone();
                other.id.push('2');
                calls.push(other);
            }
        }
        let count = 1 + calls.len();
        sync(&mut history, variant, &changed);
        assert_eq!(
            page(&mut history, "unified", None, None)["total"],
            count,
            "{variant}"
        );
    }
    sync(&mut history, "restored", &data);
    assert_eq!(page(&mut history, "unified", None, None)["total"], 1);
    gateway.id = "second".into();
    store.save(&gateway).unwrap();
    history.refresh(&[]).unwrap();
    history.refresh_native().unwrap();
    assert_eq!(page(&mut history, "unified", None, None)["total"], 3);
}

pub(super) fn catalog(files: usize, calls: usize) -> crate::projects::ProjectCatalog {
    let mut c = crate::associated_cost_tests::catalog();
    let prototype = c.calls[0].clone();
    c.calls = CallCatalog::shared((0..files).map(|file| {
        Arc::new(
            (0..calls)
                .map(|n| {
                    let mut call = prototype.clone();
                    call.id = format!("cells-{file}-{n:05}");
                    call.response_id = Some(format!("response-{file}-{n}"));
                    call.session_id = format!("session-{file}");
                    call.model = Some(format!("model-{}", n % 7));
                    call.timestamp = Some((now() - chrono::Duration::hours(1)).to_rfc3339());
                    call.usage = Some(Usage {
                        input_tokens: Some(10),
                        output_tokens: Some(2),
                        total_tokens: Some(12),
                        ..Default::default()
                    });
                    call
                })
                .collect(),
        )
    }));
    c.revision += 1;
    c
}

#[test]
fn client_profiles_group_one_frozen_family_after_response_matching() {
    for (gateway_product, native_product) in
        [(Some("codex-desktop"), None), (None, Some("codex-desktop"))]
    {
        let dir = tempfile::tempdir().unwrap();
        let store = ObservationStore::open(dir.path()).unwrap();
        let mut history = History::open(dir.path()).unwrap();
        let mut catalog = catalog(1, 1);
        let at = DateTime::parse_from_rfc3339("2026-10-21T03:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let call = &mut Arc::make_mut(&mut catalog.calls.chunks[0])[0];
        call.agent_id = "codex".into();
        call.agent_product_id = native_product.map(str::to_owned);
        call.timestamp = Some("2026-10-21T02:00:01Z".into());
        let mut gateway = row(0);
        gateway.agent_id = "codex".into();
        gateway.agent_product_id = gateway_product.map(str::to_owned);
        gateway.response_id = call.response_id.clone();
        gateway.session_id = Some(call.session_id.clone());
        gateway.usage = call.usage.clone().unwrap();
        store.save(&gateway).unwrap();
        history.refresh(&[]).unwrap();
        history
            .sync_native_catalog("paired".into(), &HashMap::new(), &catalog.calls)
            .unwrap();
        let q = requests::Query {
            source: Some("unified".into()),
            agent: Some("codex".into()),
            client_profiles: Some(true),
            start: Some("2026-10-15T16:00:00Z".into()),
            end: Some(at.to_rfc3339()),
            ..Default::default()
        };
        let page = |history: &mut History| {
            let report = history.source_report(&q, at, vec![], None).unwrap();
            history.request_page(&q, at, report, None).unwrap()
        };
        let paired = page(&mut history);
        let profiles = paired["clientProfiles"].as_array().unwrap();
        assert_eq!(paired["summary"]["requests"], 1);
        assert_eq!(paired["summary"]["usage"]["totalTokens"], 12);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0]["id"], "codex-desktop");
        assert_eq!(profiles[0]["summary"]["requests"], 1);
        assert_eq!(profiles[0]["meanTtftMs"], 200.0);
        assert_eq!(
            profiles[0]["models"],
            json!([
                {"id":"deepseek-flash","label":"deepseek-flash","value":12}
            ])
        );

        let mut independent = catalog.calls[0].clone();
        independent.id = "independent".into();
        independent.response_id = None;
        independent.agent_product_id = None;
        Arc::make_mut(&mut catalog.calls.chunks[0]).push(independent);
        history
            .sync_native_catalog("independent".into(), &HashMap::new(), &catalog.calls)
            .unwrap();
        let mixed = page(&mut history);
        let profiles = mixed["clientProfiles"].as_array().unwrap();
        assert_eq!(mixed["summary"]["requests"], 2);
        assert_eq!(mixed["summary"]["usage"]["totalTokens"], 24);
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0]["id"], "codex-desktop");
        assert_eq!(profiles[0]["summary"]["requests"], 1);
        assert_eq!(profiles[1]["id"], "codex-unknown");
        assert_eq!(profiles[1]["summary"]["requests"], 1);
        assert_eq!(profiles[1]["nativeResponses"], 1);
    }
}

#[test]
fn provider_filter_measures_its_attempts_and_freezes_the_complete_retry_chain() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut history = History::open(dir.path()).unwrap();
    let mut a = row(0);
    a.logical_id = Some("model-service-retry".into());
    a.routing = Some(serde_json::from_value(json!({"bindingId":"binding","routeVersionId":"route-a","providerRevision":1,"boundary":"new_user_turn","service":{"serviceId":"service","serviceVersionId":"version","serviceName":"Fixture","modelId":"model-a","modelName":"A","requestedAlias":"local-agent-default","mode":"default","capabilities":{"contextWindow":32000,"maxOutputTokens":8192,"tools":true,"thinking":false,"inputModalities":["text"]}}})).unwrap());
    a.provider = "Provider A".into();
    a.provider_id = Some("a".into());
    a.model = Some("model-a".into());
    a.status = "error".into();
    a.usage = Usage {
        input_tokens: Some(8),
        cached_input_tokens: Some(2),
        output_tokens: Some(2),
        total_tokens: Some(10),
        ..Default::default()
    };
    let mut b = row(1);
    b.logical_id = a.logical_id.clone();
    b.routing = a.routing.clone();
    b.agent_product_id.clone_from(&a.agent_product_id);
    b.provider_id = Some("b".into());
    b.provider = "Provider B".into();
    b.model = Some("model-b".into());
    b.usage = Usage {
        input_tokens: Some(80),
        cached_input_tokens: Some(40),
        output_tokens: Some(10),
        total_tokens: Some(90),
        ..Default::default()
    };
    store.save_batch(&[a.clone(), b.clone()]).unwrap();
    history.refresh(&[]).unwrap();
    let mut q = requests::Query {
        source: Some("unified".into()),
        metric: Some("tokens".into()),
        dimension: Some("provider".into()),
        ..Default::default()
    };
    let initial = history.request_page(&q, now(), Value::Null, None).unwrap();
    assert_eq!(initial["summary"]["usage"]["totalTokens"], 100);
    assert_eq!(initial["groups"][0]["value"], 90.0);
    assert_eq!(initial["groups"][1]["value"], 10.0);
    let overview_query = crate::observation::OverviewQuery {
        source: "unified".into(),
        agent: None,
        provider: None,
        dimension: "provider".into(),
        metric: "tokens".into(),
        range: 720,
        window: None,
    };
    let overview = history.analysis(&overview_query, now()).unwrap();
    assert_eq!(overview["knownTokens"], 100);
    assert_eq!(overview["knownInputTokens"], 88);
    assert_eq!(overview["knownOutputTokens"], 12);
    assert_eq!(overview["knownCachedInputTokens"], 42);
    assert_eq!(overview["cacheRatio"], 42.0 / 88.0);
    assert_eq!(overview["buckets"].as_array().unwrap().len(), 30);
    assert_eq!(overview["providers"][1]["value"], 10.0);
    let split = json!([{"id":"model-b","tokens":90.0},{"id":"model-a","tokens":10.0}]);
    assert_eq!(overview["modelTokens"], split);
    for source in ["gateway", "unified"] {
        for metric in ["calls", "tokens", "cost"] {
            let result = history
                .analysis(
                    &crate::observation::OverviewQuery {
                        dimension: "agent".into(),
                        metric: metric.into(),
                        source: source.into(),
                        ..overview_query.clone()
                    },
                    now(),
                )
                .unwrap();
            assert_eq!(result["samples"], 1);
            assert_eq!(result["modelTokens"], split);
        }
    }
    let filtered_overview = history
        .analysis(
            &crate::observation::OverviewQuery {
                provider: Some("a".into()),
                ..overview_query
            },
            now(),
        )
        .unwrap();
    assert_eq!(filtered_overview["knownTokens"], 10);
    assert_eq!(
        filtered_overview["modelTokens"],
        json!([{"id":"model-a","tokens":10.0}])
    );
    assert_eq!(filtered_overview["knownInputTokens"], 8);
    assert_eq!(filtered_overview["knownOutputTokens"], 2);
    assert_eq!(filtered_overview["knownCachedInputTokens"], 2);
    assert_eq!(filtered_overview["cacheRatio"], 0.25);
    for (provider, tokens, cache) in [(&a, 10, 0.25), (&b, 90, 0.5)] {
        q.provider = Some(requests::provider_key(provider));
        let report = history.source_report(&q, now(), vec![], None).unwrap();
        let page = history.request_page(&q, now(), report, None).unwrap();
        assert_eq!(page["total"], 1);
        assert_eq!(page["summary"]["usage"]["totalTokens"], tokens);
        assert_eq!(page["summary"]["cacheRatio"], cache);
        assert_eq!(page["groups"][0]["label"], provider.provider);
        assert_eq!(page["groups"][0]["value"], tokens as f64);
        assert_eq!(page["groups"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["attempts"].as_array().unwrap().len(), 2);
        assert_eq!(page["items"][0]["usage"]["totalTokens"], 100);
    }
    q.provider = Some(requests::provider_key(&a));
    let extra = (10..50)
        .map(|i| {
            let mut entry = a.clone();
            entry.id = format!("extra-{i}");
            entry.logical_id = None;
            entry
        })
        .collect::<Vec<_>>();
    store.save_batch(&extra).unwrap();
    history.refresh(&[]).unwrap();
    let page = history.request_page(&q, now(), Value::Null, None).unwrap();
    assert_eq!(page["total"], 41);
    assert_eq!(page["summary"]["usage"]["totalTokens"], 410);
    q.snapshot = page["snapshot"].as_str().map(str::to_owned);
    q.cursor = page["nextCursor"].as_str().map(str::to_owned);
    let mut newer = a.clone();
    newer.id = "late".into();
    newer.logical_id = None;
    store.save(&newer).unwrap();
    history.refresh(&[]).unwrap();
    let next = history.request_page(&q, now(), Value::Null, None).unwrap();
    assert_eq!(next["total"], 41);
    assert_eq!(next["items"].as_array().unwrap().len(), 1);
    assert_eq!(next["summary"], page["summary"]);
    let mut timeless = b.clone();
    timeless.id = "timeless-b".into();
    timeless.logical_id = None;
    timeless.started_at = String::new();
    store.save(&timeless).unwrap();
    history.refresh(&[]).unwrap();
    let missing_a = history
        .analysis(
            &crate::observation::OverviewQuery {
                source: "gateway".into(),
                agent: None,
                provider: Some("a".into()),
                dimension: "provider".into(),
                metric: "tokens".into(),
                range: 720,
                window: None,
            },
            now(),
        )
        .unwrap();
    assert_eq!(missing_a["missingTime"], 0);
    let missing_b = history
        .analysis(
            &crate::observation::OverviewQuery {
                source: "gateway".into(),
                agent: None,
                provider: Some("b".into()),
                dimension: "provider".into(),
                metric: "tokens".into(),
                range: 720,
                window: None,
            },
            now(),
        )
        .unwrap();
    assert_eq!(missing_b["missingTime"], 1);
}

#[test]
fn request_groups_project_and_session_keep_distinct_records_in_one_bucket() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::open(dir.path()).unwrap();
    let mut c = catalog(2, 1);
    let mut contexts = HashMap::new();
    for i in 0..2 {
        let call = &mut Arc::make_mut(&mut c.calls.chunks[i])[0];
        call.model = Some("model".into());
        call.usage = Some(Usage {
            total_tokens: Some((i + 1) as u64 * 10),
            ..Default::default()
        });
        contexts.insert(
            call.session_id.clone(),
            requests::Context {
                session_id: call.session_id.clone(),
                title: format!("Session {i}"),
                project_id: Some(format!("project:{i}")),
                project_name: Some(format!("Project {i}")),
            },
        );
    }
    history
        .sync_native_catalog("two-projects".into(), &contexts, &c.calls)
        .unwrap();
    for source in ["native", "unified"] {
        for (dimension, ids) in [
            ("project", ["project:0", "project:1"]),
            ("session", ["session-0", "session-1"]),
        ] {
            let q = requests::Query {
                source: Some(source.into()),
                metric: Some("tokens".into()),
                dimension: Some(dimension.into()),
                ..Default::default()
            };
            let page = history.request_page(&q, now(), Value::Null, None).unwrap();
            assert_eq!(page["summary"]["usage"]["totalTokens"], 30);
            assert_eq!(page["groups"].as_array().unwrap().len(), 2);
            assert_eq!(page["groups"][0]["id"], ids[1]);
            assert_eq!(page["groups"][0]["value"], 20.0);
            let bucket = page["buckets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|b| b["samples"] == 2)
                .unwrap();
            assert_eq!(bucket["groups"], page["groups"]);
            for (id, tokens) in ids.into_iter().zip([10, 20]) {
                let mut scoped = q.clone();
                if dimension == "project" {
                    scoped.project = Some(id.into());
                } else {
                    scoped.session = Some(id.into());
                }
                let drill = history
                    .request_page(&scoped, now(), Value::Null, None)
                    .unwrap();
                assert_eq!(drill["total"], 1);
                assert_eq!(drill["summary"]["usage"]["totalTokens"], tokens);
            }
        }
    }
}

#[test]
fn unified_provider_usage_folds_only_the_exact_attempt_in_scope() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut history = History::open(dir.path()).unwrap();
    let mut native = catalog(1, 2);
    let calls = Arc::make_mut(&mut native.calls.chunks[0]);
    for call in calls.iter_mut() {
        call.agent_id = "codex".into();
        call.timestamp = Some("2026-10-21T02:00:01Z".into());
    }
    calls[1].usage.as_mut().unwrap().total_tokens = Some(8);
    let mut attempt = row(0);
    attempt.agent_id = "codex".into();
    attempt.agent_product_id = None;
    attempt.response_id = calls[0].response_id.clone();
    attempt.session_id = Some(calls[0].session_id.clone());
    attempt.usage = calls[0].usage.clone().unwrap();
    store.save(&attempt).unwrap();
    history.refresh(&[]).unwrap();
    history
        .sync_native_catalog("paired".into(), &HashMap::new(), &native.calls)
        .unwrap();
    history.sync_native_provider(&native, &[]).unwrap();
    let q = provider_usage::Query {
        source: "unified".into(),
        agent: Some("codex".into()),
        days: Some(7),
        ..Default::default()
    };
    let page = history
        .provider_usage(q.clone(), &[], "asof".into(), "ready".into(), now())
        .unwrap();
    assert_eq!(page["summary"]["calls"], 2);
    assert_eq!(page["summary"]["usage"]["totalTokens"], 20);
    let detail = history
        .provider_usage(
            provider_usage::Query {
                provider_id: Some("_unknown".into()),
                ..q.clone()
            },
            &[],
            "asof".into(),
            "ready".into(),
            now(),
        )
        .unwrap();
    assert_eq!(detail["totalCalls"], 2);
    assert_eq!(detail["calls"][0]["source"], "native");
    assert_eq!(detail["calls"][1]["source"], "gateway");
    let configured: crate::Provider = serde_json::from_value(json!({
        "id": attempt.provider_id.as_deref().unwrap(),
        "name": "Configured Gateway",
        "vendor": "openai",
        "endpoint": "https://api.openai.com/v1",
        "protocol": "responses",
        "model": "gpt-5",
        "configured": true
    }))
    .unwrap();
    let configured_page = history
        .provider_usage(
            q.clone(),
            std::slice::from_ref(&configured),
            "asof".into(),
            "ready".into(),
            now(),
        )
        .unwrap();
    assert_eq!(configured_page["summary"]["calls"], 2);
    assert_eq!(configured_page["summary"]["usage"]["totalTokens"], 20);
    assert_eq!(configured_page["providers"][0]["totals"]["calls"], 1);
    assert_eq!(
        configured_page["providers"][0]["totals"]["usage"]["totalTokens"],
        12
    );
    assert_eq!(configured_page["unattributed"]["calls"], 1);
    assert_eq!(configured_page["unattributed"]["usage"]["totalTokens"], 8);
    let unknown_detail = history
        .provider_usage(
            provider_usage::Query {
                provider_id: Some("_unknown".into()),
                ..q.clone()
            },
            std::slice::from_ref(&configured),
            "asof".into(),
            "ready".into(),
            now(),
        )
        .unwrap();
    assert_eq!(unknown_detail["totalCalls"], 1);
    assert_eq!(unknown_detail["selected"]["calls"], 1);
    assert_eq!(unknown_detail["selected"]["usage"]["totalTokens"], 8);
    assert_eq!(unknown_detail["calls"][0]["source"], "native");
    let mut duplicate = attempt;
    duplicate.id = "duplicate-response".into();
    store.save(&duplicate).unwrap();
    history.refresh(&[]).unwrap();
    history.refresh_native().unwrap();
    let ambiguous = history
        .provider_usage(q, &[], "asof".into(), "ready".into(), now())
        .unwrap();
    assert_eq!(ambiguous["summary"]["calls"], 4);
    assert_eq!(ambiguous["summary"]["usage"]["totalTokens"], 44);
}

#[test]
fn subscription_tokens_require_attempt_time_account_evidence() {
    use crate::providers::{subscription, upstream_accounts::AccountRef};
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut history = History::open(dir.path()).unwrap();
    let mut provider: crate::Provider = serde_json::from_value(json!({
        "id":"minimax-fixture","name":"MiniMax Fixture","vendor":"minimax-plan",
        "endpoint":"https://api.minimax.io/v1","protocol":"chat-completions","model":"fixture",
        "configured":true,"credentialRef":"fixture-reference"
    }))
    .unwrap();
    let mut rows = Vec::new();
    let mut scopes = Vec::new();
    for (index, id, tokens) in [(0, "a", 10), (1, "b", 90)] {
        provider.credential_ref = Some(format!("credential-ref-{id}"));
        let account = AccountRef {
            id: id.into(),
            revision: 1,
        };
        let key = subscription::usage_scope(&provider, Some(&account)).unwrap();
        let mut attempt = row(index);
        attempt.provider_id = Some(provider.id.clone());
        attempt.subscription_usage_scope = Some(key.clone());
        attempt.usage.total_tokens = Some(tokens);
        rows.push(attempt);
        scopes.push(provider_usage::SubscriptionScope {
            account_id: id.into(),
            provider_id: provider.id.clone(),
            key,
        });
    }
    let at = DateTime::parse_from_rfc3339("2026-10-21T03:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let providers = [provider];
    let read = |history: &mut History, rows: &[ModelObservation]| {
        store.save_batch(rows).unwrap();
        history.refresh(&[]).unwrap();
        history
            .subscription_token_usage(&providers, &scopes, None, at)
            .unwrap()
    };
    let both = read(&mut history, &rows);
    assert_eq!(both["connections"].as_array().unwrap().len(), 1);
    assert_eq!(
        both["connections"][0]["totals"]["usage"]["totalTokens"],
        100
    );
    for (id, tokens) in [("a", 10), ("b", 90)] {
        let account = both["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|value| value["accountId"] == id)
            .unwrap();
        assert_eq!(account["totals"]["usage"]["totalTokens"], tokens);
    }
    rows[1].subscription_usage_scope = None;
    rows[1].revision += 1;
    let partial = read(&mut history, &rows);
    assert_eq!(partial["connections"], both["connections"]);
    assert_eq!(partial["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(partial["accounts"][0]["accountId"], "a");
    rows[0].subscription_usage_scope = None;
    rows[0].revision += 1;
    let unknown = read(&mut history, &rows);
    assert_eq!(unknown["connections"], both["connections"]);
    assert_eq!(unknown["accounts"], json!([]));
}

#[test]
fn unified_requests_filter_each_side_before_folding_and_freeze_the_result() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut history = History::open(dir.path()).unwrap();
    let mut catalog = catalog(1, 2);
    let calls = Arc::make_mut(&mut catalog.calls.chunks[0]);
    let before = "2026-10-01T23:59:00Z";
    let after = "2026-10-02T00:01:00Z";
    calls[0].timestamp = Some(after.into());
    calls[0].model = Some("native-model".into());
    calls[0].usage.as_mut().unwrap().cached_input_tokens = Some(6);
    calls[1].timestamp = Some(after.into());
    calls[1].model = Some("other-model".into());
    calls[1].response_id = None;
    let native_id = calls[0].id.clone();
    let other_id = calls[1].id.clone();
    let mut gateway = row(0);
    gateway.agent_id = calls[0].agent_id.clone();
    gateway.agent_product_id = calls[0].agent_product_id.clone();
    gateway.session_id = Some(calls[0].session_id.clone());
    gateway.response_id = calls[0].response_id.clone();
    gateway.model = Some("gateway-model".into());
    gateway.started_at = before.into();
    gateway.ended_at = Some("2026-10-01T23:59:01Z".into());
    gateway.usage = Usage {
        input_tokens: Some(8),
        output_tokens: Some(2),
        total_tokens: Some(10),
        ..Default::default()
    };
    store.save(&gateway).unwrap();
    history.refresh(&[]).unwrap();
    history
        .sync_native_catalog("both".into(), &HashMap::new(), &catalog.calls)
        .unwrap();

    let at = DateTime::parse_from_rfc3339("2026-10-02T03:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let q = requests::Query {
        source: Some("unified".into()),
        start: Some("2026-10-01T00:00:00Z".into()),
        end: Some(at.to_rfc3339()),
        ..Default::default()
    };
    let page = |h: &mut History, q: &requests::Query| {
        let report = h.source_report(q, at, vec![], None).unwrap();
        h.request_page(q, at, report, None).unwrap()
    };
    let both = page(&mut history, &q);
    assert_eq!(both["total"], 2);
    assert_eq!(both["summary"]["usage"]["totalTokens"], 22);
    assert_eq!(both["summary"]["ttft"]["samples"], 1);
    assert_eq!(both["sourceReport"]["unified"]["foldedNative"], 1);
    assert_eq!(both["sourceReport"]["unified"]["missingResponseId"], 1);
    assert_eq!(both["sourceReport"]["usageConflicts"], 1);
    assert_eq!(both["items"][0]["id"], other_id);
    assert_eq!(both["items"][1]["id"], gateway.id);
    let snapshot = both["snapshot"].as_str().unwrap();
    let csv = history.frozen_csv(snapshot, at).unwrap();
    assert_eq!(csv["count"], 2);
    assert_eq!(
        both["buckets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|bucket| bucket["samples"].as_u64().unwrap())
            .sum::<u64>(),
        2
    );

    let next_day = page(
        &mut history,
        &requests::Query {
            start: Some("2026-10-02T00:00:00Z".into()),
            ..q.clone()
        },
    );
    assert_eq!(next_day["total"], 2);
    assert_eq!(next_day["summary"]["usage"]["totalTokens"], 24);
    assert_eq!(next_day["summary"]["ttft"]["samples"], 0);
    assert_eq!(next_day["sourceReport"]["unified"]["nativeOnlyExact"], 1);
    assert_eq!(next_day["items"][0]["native"]["association"], "response_id");
    let by_model = requests::Query {
        model: Some("native-model".into()),
        metric: Some("ttft".into()),
        dimension: Some("model".into()),
        ..q.clone()
    };
    let native_model = page(&mut history, &by_model);
    assert_eq!(native_model["total"], 1);
    assert_eq!(native_model["items"][0]["id"], native_id);
    assert_eq!(native_model["groups"][0]["value"], Value::Null);
    assert_eq!(native_model["groups"][0]["missing"], 1);

    let legacy_gateway = page(
        &mut history,
        &requests::Query {
            source: None,
            ..q.clone()
        },
    );
    assert_eq!(legacy_gateway["total"], 1);
    let native = page(
        &mut history,
        &requests::Query {
            source: Some("native".into()),
            ..q.clone()
        },
    );
    assert_eq!(native["total"], 2);
    let linked = page(
        &mut history,
        &requests::Query {
            source: Some("linked".into()),
            ..q.clone()
        },
    );
    assert_eq!(linked["total"], 1);

    let analysis = super::super::super::OverviewQuery {
        agent: None,
        provider: None,
        range: 6,
        window: None,
        source: "unified".into(),
        dimension: "model".into(),
        metric: "tokens".into(),
    };
    let overview = history.analysis(&analysis, at).unwrap();
    assert_eq!(overview["total"], 22.0);
    assert_eq!(
        overview["modelTokens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["tokens"].as_f64().unwrap())
            .sum::<f64>(),
        22.0
    );
    assert_eq!(overview["knownInputTokens"], 18.0);
    assert_eq!(overview["knownOutputTokens"], 4.0);
    assert!(overview["knownCachedInputTokens"].is_null());
    assert!(overview["cacheRatio"].is_null());
    assert_eq!(overview["sourceCounts"], json!({"gateway": 1, "native": 1}));
    let overview = history
        .analysis(&analysis, at + chrono::Duration::hours(3))
        .unwrap();
    assert_eq!(overview["total"], 24.0);
    assert_eq!(overview["knownInputTokens"], 20.0);
    assert_eq!(overview["knownOutputTokens"], 4.0);
    assert_eq!(overview["knownCachedInputTokens"], 6.0);
    assert_eq!(overview["cacheRatio"], 0.6);
    assert_eq!(overview["sourceCounts"], json!({"gateway": 0, "native": 2}));

    history
        .sync_native_models(&catalog, &gateway.agent_id)
        .unwrap();
    let usage = crate::model_usage::UsageQuery {
        agent: gateway.agent_id.clone(),
        source: "unified".into(),
        days: None,
        window: None,
        provider: None,
        model: None,
        cursor: None,
    };
    let models = history
        .model_usage(usage.clone(), at.to_rfc3339(), "ready".into(), at)
        .unwrap();
    assert_eq!(models["summary"]["usage"]["totalTokens"], 22);
    assert_eq!(models["items"][0]["source"], "native");
    assert_eq!(models["items"][1]["source"], "gateway");
    let model_usage = |h: &mut History| {
        h.model_usage(
            crate::model_usage::UsageQuery {
                model: Some("native-model".into()),
                ..usage.clone()
            },
            at.to_rfc3339(),
            "ready".into(),
            at,
        )
        .unwrap()
    };
    let models = model_usage(&mut history);
    assert_eq!(models["total"], 1);
    assert_eq!(models["summary"]["usage"]["totalTokens"], 12);
    assert_eq!(models["items"][0]["totals"]["cost"]["unknownCalls"], 1);

    // The ID stays exact while the gateway starts/stops matching the scope.
    // Both native statistics caches must invalidate even if the linked row
    // and its cost do not change.
    let mut updated = gateway.clone();
    updated.model = Some("native-model".into());
    updated.revision += 1;
    store.save(&updated).unwrap();
    history.refresh(&[]).unwrap();
    history.refresh_native().unwrap();
    let changed = page(&mut history, &by_model);
    assert_eq!(changed["total"], 1);
    assert_eq!(changed["items"][0]["id"], gateway.id);
    assert_eq!(changed["summary"]["usage"]["totalTokens"], 10);
    assert_eq!(
        model_usage(&mut history)["summary"]["usage"]["totalTokens"],
        10
    );
    let mut restored = gateway.clone();
    restored.revision = updated.revision + 1;
    store.save(&restored).unwrap();
    history.refresh(&[]).unwrap();
    history.refresh_native().unwrap();
    assert_eq!(page(&mut history, &by_model)["items"][0]["id"], native_id);
    assert_eq!(
        model_usage(&mut history)["summary"]["usage"]["totalTokens"],
        12
    );
    assert_eq!(history.frozen_csv(snapshot, at).unwrap(), csv);

    let mut duplicate = gateway.clone();
    duplicate.id = "other-gateway".into();
    store.save(&duplicate).unwrap();
    history.refresh(&[]).unwrap();
    history.refresh_native().unwrap();
    let ambiguous = page(&mut history, &q);
    assert_eq!(ambiguous["total"], 4);
    assert_eq!(ambiguous["sourceReport"]["unified"]["ambiguous"], 1);
    assert_eq!(ambiguous["sourceReport"]["unified"]["foldedNative"], 0);

    // An unrestricted window still includes native responses with no timestamp.
    let mut undated = (*catalog.calls.chunks[0]).clone();
    undated[1].timestamp = None;
    catalog.calls.chunks[0] = Arc::new(undated);
    history
        .sync_native_catalog("undated".into(), &HashMap::new(), &catalog.calls)
        .unwrap();
    let all = page(
        &mut history,
        &requests::Query {
            source: Some("unified".into()),
            ..Default::default()
        },
    );
    assert_eq!(all["total"], 4);
    assert_eq!(all["missingTime"], 1);
}

#[test]
fn native_request_cells_reuse_untouched_blocks_recover_saturation_and_keep_public_freezes() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let mut c = catalog(3, 4096);
    Arc::make_mut(&mut c.calls.chunks[2])[0]
        .usage
        .as_mut()
        .unwrap()
        .total_tokens = Some(u64::MAX);
    let q = requests::Query {
        source: Some("native".into()),
        ..Default::default()
    };
    h.sync_native_catalog("first".into(), &HashMap::new(), &c.calls)
        .unwrap();
    let report = h.source_report(&q, now(), vec![], None).unwrap();
    let first = h.request_page(&q, now(), report, None).unwrap();
    assert_eq!(first["summary"]["usage"]["totalTokens"], u64::MAX);
    h.db.execute_batch("CREATE TEMP TRIGGER untouched_request_block BEFORE DELETE ON native_request_cells WHEN old.bucket=0 BEGIN SELECT RAISE(ABORT,'unchanged request block rebuilt');END;").unwrap();
    Arc::make_mut(&mut c.calls.chunks[2])[0]
        .usage
        .as_mut()
        .unwrap()
        .total_tokens = Some(0);
    for (phase, total, tokens) in [("rewrite", 12288, 12287 * 12), ("delete", 8192, 8192 * 12)] {
        if phase == "delete" {
            c.calls.chunks.remove(2);
        }
        h.sync_native_catalog(phase.into(), &HashMap::new(), &c.calls)
            .unwrap();
        let report = h.source_report(&q, now(), vec![], None).unwrap();
        let page = h.request_page(&q, now(), report, None).unwrap();
        assert_eq!(page["total"], total);
        assert_eq!(page["summary"]["usage"]["totalTokens"], tokens);
        let old = requests::Query {
            snapshot: first["snapshot"].as_str().map(str::to_owned),
            ..q.clone()
        };
        assert_eq!(
            h.request_page(&old, now(), Value::Null, None).unwrap(),
            first
        );
    }
}
#[test]
fn compact_request_bins_match_canonical_at_nanosecond_edges_before_unix_epoch() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let c = catalog(1, 4);
    let mut native = requests::sources::native_records(c.calls.clone(), &HashMap::new());
    for (n, time) in [
        "1969-12-31T23:59:59.999999999Z",
        "1970-01-01T00:00:00.000000499Z",
        "1970-01-01T00:00:00.000000500Z",
        "",
    ]
    .into_iter()
    .enumerate()
    {
        native[n].started_at = time.into();
    }
    native[1].usage = Usage::default();
    native[1].usage_missing = 1;
    h.sync_native("edge".into(), &HashMap::new(), native.clone())
        .unwrap();
    for metric in ["calls", "tokens", "cost"] {
        for dimension in ["agent", "model", "provider"] {
            let q = requests::Query {
                source: Some("native".into()),
                start: Some("1969-12-31T23:00:00.000000500Z".into()),
                end: Some("1970-01-01T02:00:00.000000500Z".into()),
                metric: Some(metric.into()),
                dimension: Some(dimension.into()),
                ..Default::default()
            };
            let got = h.request_page(&q, now(), Value::Null, None).unwrap();
            let snapshot = requests::Snapshot::new(
                q.clone(),
                native.clone(),
                now(),
                got["snapshot"].as_str().unwrap().into(),
                None,
            )
            .unwrap();
            let mut expected = value(&snapshot.page(&q).unwrap()).unwrap();
            expected["sourceReport"] = Value::Null;
            expected["coverage"] = got["coverage"].clone();
            assert_close(&got, &expected, "fractional compact request bins");
        }
    }
}
#[test]
fn native_cells_fall_back_for_confirmed_zero_money_and_observed_timing() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let c = catalog(1, 3);
    let mut native = requests::sources::native_records(c.calls.clone(), &HashMap::new());
    native[0].usage.cached_input_tokens = Some(1);
    let q = requests::Query {
        source: Some("native".into()),
        ..Default::default()
    };
    // A native price field is not confirmed cost evidence. Only an explicit
    // gateway attempt can make this summary money-bearing.
    native[0].cost = serde_json::from_value(
        json!({"actual":[{"currency":"USD","amount":0,"calls":1}],"estimated":[],"unknownCalls":0}),
    )
    .unwrap();
    h.sync_native("unconfirmed".into(), &HashMap::new(), native.clone())
        .unwrap();
    assert!(h.native_request_cells(&q, now()).unwrap().is_some());
    for timing in [false, true] {
        if timing {
            native[0].attempts.clear();
            native[0].status = "success".into();
            native[0].ttft_ms = Some(0.0);
            native[0].duration_ms = Some(1000.0);
        } else {
            let mut gateway = row(1);
            gateway.endpoint = "https://openrouter.ai/api/v1".into();
            gateway.reported_cost = Some(
                serde_json::from_value(
                    json!({"amount":0,"currency":"USD","source":"openrouter.usage.cost"}),
                )
                .unwrap(),
            );
            native[0].attempts = requests::logical_requests(vec![gateway], &HashMap::new())
                .remove(0)
                .attempts;
        }
        h.sync_native(timing.to_string(), &HashMap::new(), native.clone())
            .unwrap();
        assert!(h.native_request_cells(&q, now()).unwrap().is_none());
        let report = h.source_report(&q, now(), vec![], None).unwrap();
        assert_close(
            &report["native"],
            &value(&requests::Summary::of(native.iter())).unwrap(),
            "nonassociative request fallback",
        );
    }
}
#[test]
fn canonical_native_versions_survive_pruning_until_source_release() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let c = catalog(1, 1);
    let id = c.calls[0].id.clone();
    h.sync_native_catalog("first".into(), &HashMap::new(), &c.calls)
        .unwrap();
    let original = h.request_detail(&id).unwrap().unwrap();
    let version: i64 =
        h.db.query_row("SELECT v FROM native_base WHERE id=?1", [&id], |r| r.get(0))
            .unwrap();
    let mut gateway = row(1);
    gateway.response_id = c.calls[0].response_id.clone();
    gateway.agent_product_id = c.calls[0].agent_product_id.clone();
    gateway.session_id = None;
    store.save(&gateway).unwrap();
    h.refresh(&[]).unwrap();
    h.refresh_native().unwrap();
    h.prune().unwrap();
    assert_eq!(
        h.request_detail(&id).unwrap().unwrap()["native"]["association"],
        "response_id"
    );
    assert_eq!(
        h.db.query_row("SELECT count(*) FROM records WHERE v=?1", [version], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        1
    );
    store
        .0
        .execute("DELETE FROM model_observations", [])
        .unwrap();
    h.refresh(&[]).unwrap();
    h.refresh_native().unwrap();
    h.prune().unwrap();
    assert_eq!(h.request_detail(&id).unwrap().unwrap(), original);
    h.sync_native_catalog("revoked".into(), &HashMap::new(), &CallCatalog::default())
        .unwrap();
    h.prune().unwrap();
    assert_eq!(
        h.db.query_row("SELECT count(*) FROM records WHERE v=?1", [version], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        0
    );
}
#[test]
fn cold_native_usage_has_no_unneeded_change_log_and_rebuilds_then_tracks_deltas() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let mut c = catalog(1, 150);
    h.sync_native_provider(&c, &[]).unwrap();
    h.sync_native_models(&c, "claude").unwrap();
    assert_eq!(
        h.db.query_row("SELECT count(*) FROM native_usage_changes", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let q = provider_usage::Query {
        source: "native".into(),
        provider_id: Some("_unknown".into()),
        ..Default::default()
    };
    assert_eq!(
        h.provider_usage(q.clone(), &[], "asof".into(), "ready".into(), now())
            .unwrap()["totalCalls"],
        150
    );
    Arc::make_mut(&mut c.calls.chunks[0])[0]
        .usage
        .as_mut()
        .unwrap()
        .total_tokens = Some(0);
    c.revision += 1;
    h.sync_native_provider(&c, &[]).unwrap();
    assert!(
        h.db.query_row(
            "SELECT count(*) FROM native_usage_changes WHERE kind='provider'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap()
            > 0
    );
    assert_eq!(
        h.provider_usage(q, &[], "asof".into(), "ready".into(), now())
            .unwrap()["summary"]["usage"]["totalTokens"],
        149 * 12
    );
}

#[test]
fn request_cell_failure_is_atomic_and_same_bucket_upserts_remain_retryable() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let mut c = catalog(1, 30);
    let q = requests::Query {
        source: Some("native".into()),
        ..Default::default()
    };
    h.sync_native_catalog("first".into(), &HashMap::new(), &c.calls)
        .unwrap();
    h.native_request_cells(&q, now()).unwrap();
    let previous: String =
        h.db.query_row(
            "SELECT group_concat(stats) FROM native_request_cells",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for n in 0..5 {
        Arc::make_mut(&mut c.calls.chunks[0])[n]
            .usage
            .as_mut()
            .unwrap()
            .total_tokens = Some(0);
    }
    h.sync_native_catalog("changed".into(), &HashMap::new(), &c.calls)
        .unwrap();
    h.db.execute_batch("CREATE TEMP TRIGGER failed_cells BEFORE INSERT ON native_request_cells BEGIN SELECT RAISE(ABORT,'fixture');END;").unwrap();
    assert!(h.native_request_cells(&q, now()).is_err());
    assert_eq!(
        h.db.query_row(
            "SELECT group_concat(stats) FROM native_request_cells",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        previous
    );
    assert!(
        h.db.query_row("SELECT count(*) FROM native_request_dirty", [], |r| r
            .get::<_, i64>(0))
            .unwrap()
            > 0
    );
    h.db.execute_batch("DROP TRIGGER failed_cells").unwrap();
    let report = h.source_report(&q, now(), vec![], None).unwrap();
    assert_eq!(report["native"]["requests"], 30);
    assert_eq!(report["native"]["usage"]["totalTokens"], 25 * 12);
}
#[test]
fn high_cardinality_cells_fall_back_without_loss_and_recover_when_history_shrinks() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let mut c = catalog(1, 70_000);
    for (n, call) in Arc::make_mut(&mut c.calls.chunks[0]).iter_mut().enumerate() {
        call.model = Some(format!("unique-{n}"));
    }
    let q = requests::Query {
        source: Some("native".into()),
        ..Default::default()
    };
    h.sync_native_catalog("large".into(), &HashMap::new(), &c.calls)
        .unwrap();
    assert!(h.native_request_cells(&q, now()).unwrap().is_none());
    assert_eq!(
        h.db.query_row("SELECT count(*) FROM native_request_cells", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let report = h.source_report(&q, now(), vec![], None).unwrap();
    assert_eq!(report["native"]["requests"], 70_000);
    assert_eq!(report["native"]["usage"]["totalTokens"], 70_000 * 12);
    Arc::make_mut(&mut c.calls.chunks[0]).truncate(50);
    h.sync_native_catalog("small".into(), &HashMap::new(), &c.calls)
        .unwrap();
    assert!(h.native_request_cells(&q, now()).unwrap().is_some());
    for n in 0..12 {
        let filtered = requests::Query {
            search: Some(format!("filter-{n}")),
            ..q.clone()
        };
        h.native_request_cells(&filtered, now()).unwrap();
        assert!(
            h.db.query_row("SELECT count(*) FROM native_request_clock", [], |r| r
                .get::<_, i64>(0))
                .unwrap()
                <= 8
        );
    }
    assert_eq!(h.db.query_row("SELECT count(*) FROM native_request_cells c WHERE NOT EXISTS(SELECT 1 FROM native_request_clock k WHERE k.scope=c.scope)",[],|r|r.get::<_,i64>(0)).unwrap(),0);
}

#[test]
fn deferred_cold_indexes_roll_back_and_preserve_gateway_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    store.save(&row(1)).unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let indexes = |h: &History| -> Vec<(String, String)> {
        let mut s = h.db.prepare("SELECT name,sql FROM sqlite_temp_master WHERE type='index' AND tbl_name IN ('record_meta','native_base') AND sql IS NOT NULL ORDER BY name").unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let before = indexes(&h);
    let q = requests::Query::default();
    let frozen = h.request_page(&q, now(), Value::Null, None).unwrap();
    let c = catalog(1, 5);
    let native = requests::sources::native_records(c.calls.clone(), &HashMap::new());
    let mut duplicate = native.clone();
    duplicate.push(native[0].clone());
    assert!(
        h.sync_native("failed".into(), &HashMap::new(), duplicate)
            .is_err()
    );
    assert_eq!(indexes(&h), before);
    assert!(h.native_revision.is_none());
    h.sync_native("retry".into(), &HashMap::new(), native)
        .unwrap();
    assert_eq!(indexes(&h), before);
    let q = requests::Query {
        snapshot: frozen["snapshot"].as_str().map(str::to_owned),
        ..q
    };
    assert_eq!(
        h.request_page(&q, now(), Value::Null, None).unwrap(),
        frozen
    );
    assert_eq!(
        h.source_report(&requests::Query::default(), now(), vec![], None)
            .unwrap()["native"]["requests"],
        5
    );
}

#[test]
fn narrow_statistics_skip_wide_payloads_but_pages_and_exports_keep_exact_records() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let c = catalog(1, 2000);
    let mut native = requests::sources::native_records(c.calls.clone(), &HashMap::new());
    for row in &mut native {
        row.project_name = Some("large project metadata 你好 ".repeat(400));
    }
    h.sync_native("wide".into(), &HashMap::new(), native.clone())
        .unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    let counted = reads.clone();
    h.db.create_scalar_function(
        "read_payload",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        move |c| {
            counted.fetch_add(1, Ordering::Relaxed);
            c.get::<String>(0)
        },
    )
    .unwrap();
    h.db.execute_batch("DROP VIEW records;ALTER TABLE record_payloads RENAME TO record_bytes;
      CREATE TEMP VIEW record_payloads AS SELECT v,read_payload(value) value FROM record_bytes;
      CREATE TEMP TRIGGER delete_test_payload INSTEAD OF DELETE ON record_payloads BEGIN DELETE FROM record_bytes WHERE v=old.v;END;
      CREATE TEMP VIEW records AS SELECT m.*,(SELECT p.value FROM record_payloads p WHERE p.v=m.v) value FROM record_meta m;").unwrap();
    let q = requests::Query {
        source: Some("native".into()),
        model: Some("model-0".into()),
        ..Default::default()
    };
    let report = h.source_report(&q, now(), vec![], None).unwrap();
    let expected: Vec<_> = native
        .iter()
        .filter(|r| r.model.as_deref() == Some("model-0"))
        .cloned()
        .collect();
    assert_eq!(report["native"]["requests"], expected.len());
    assert_eq!(
        reads.load(Ordering::Relaxed),
        0,
        "statistics and nonmatching filters must not fetch request JSON"
    );
    let page = h.request_page(&q, now(), report, None).unwrap();
    assert_eq!(page["total"], expected.len());
    assert_eq!(
        reads.load(Ordering::Relaxed),
        40,
        "only this page's payloads are read"
    );
    assert!(page["items"][0]["projectName"].as_str().unwrap().len() > 8000);
    reads.store(0, Ordering::Relaxed);
    let csv = h
        .frozen_csv(page["snapshot"].as_str().unwrap(), now())
        .unwrap();
    assert_eq!(reads.load(Ordering::Relaxed), expected.len());
    let canonical =
        requests::Snapshot::new(q.clone(), native, now(), "canonical".into(), None).unwrap();
    assert_eq!(csv["csv"], canonical.csv());
}

#[test]
fn native_file_append_only_mutates_changed_response_rows_and_preserves_progress_caches() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let mut c = catalog(2, 8);
    let time = now() + chrono::Duration::seconds(19);
    h.sync_native_provider(&c, &[]).unwrap();
    h.sync_native_models(&c, "claude").unwrap();
    h.sync_native_analysis(&c).unwrap();
    h.sync_native_catalog("first".into(), &HashMap::new(), &c.calls)
        .unwrap();
    let q = requests::Query {
        source: Some("native".into()),
        end: Some(time.to_rfc3339()),
        ..Default::default()
    };
    let frozen = h.request_page(&q, time, Value::Null, None).unwrap();
    let token = frozen["snapshot"].as_str().unwrap();
    let csv = h.frozen_csv(token, time).unwrap();
    let changed = c.calls.chunks[0][1].id.clone();
    let mut appended = c.calls.chunks[0][2].clone();
    appended.id = "new-appended-row".into();
    appended.response_id = Some("new-appended-response".into());
    let allow = format!(
        "({},{})",
        aggregates::quote(&changed),
        aggregates::quote(&appended.id)
    );
    for table in ["native_provider_usage", "native_model_usage", "fee_native"] {
        for operation in ["DELETE", "UPDATE"] {
            h.db.execute_batch(&format!("CREATE TEMP TRIGGER guard_{table}_{operation} BEFORE {operation} ON {table} WHEN old.id NOT IN {allow} BEGIN SELECT RAISE(ABORT,'unchanged native row rewritten');END;")).unwrap();
        }
    }
    h.db.execute_batch(&format!("CREATE TEMP TRIGGER guard_current BEFORE DELETE ON current WHEN old.kind='native' AND old.id NOT IN {allow} BEGIN SELECT RAISE(ABORT,'unchanged request retired');END;")).unwrap();
    let batch = Arc::make_mut(&mut c.calls.chunks[0]);
    batch[1].usage = Some(Usage {
        input_tokens: Some(20),
        output_tokens: Some(4),
        total_tokens: Some(24),
        ..Default::default()
    });
    batch.push(appended);
    c.revision += 1;
    assert_eq!(h.sync_native_provider(&c, &[]).unwrap(), 2);
    assert_eq!(h.sync_native_models(&c, "claude").unwrap(), 2);
    assert_eq!(h.sync_native_analysis(&c).unwrap(), 2);
    h.sync_native_catalog("changed".into(), &HashMap::new(), &c.calls)
        .unwrap();
    let report = h.source_report(&q, time, vec![], None).unwrap();
    assert_eq!(report["native"]["requests"], 17);
    assert_eq!(report["native"]["usage"]["totalTokens"], 216);
    assert_eq!(h.frozen_csv(token, time).unwrap(), csv);
    let p = provider_usage::Query {
        source: "native".into(),
        provider_id: Some("_unknown".into()),
        ..Default::default()
    };
    let m = crate::model_usage::UsageQuery {
        source: "native".into(),
        agent: "claude".into(),
        days: None,
        window: None,
        provider: None,
        model: None,
        cursor: None,
    };
    let a = crate::observation::OverviewQuery {
        source: "native".into(),
        provider: None,
        agent: Some("claude".into()),
        range: 24,
        window: None,
        metric: "tokens".into(),
        dimension: "agent".into(),
    };
    assert_eq!(
        h.provider_usage(p.clone(), &[], "first".into(), "ready".into(), time)
            .unwrap()["summary"]["calls"],
        17
    );
    assert_eq!(
        h.model_usage(m.clone(), "first".into(), "ready".into(), time)
            .unwrap()["summary"]["usage"]["totalTokens"],
        216
    );
    assert_eq!(h.analysis(&a, time).unwrap()["total"], 216.0);
    let ids: Vec<_> = c.calls.iter().map(|c| c.session_id.clone()).collect();
    let fees = h.fee_summary(&ids, None, false).unwrap();
    assert_eq!(fees["nativeResponses"], 17);
    let epoch = h.request_epoch().unwrap();
    c.calls.chunks[0] = Arc::new(c.calls.chunks[0].as_ref().clone());
    c.revision += 1;
    assert_eq!(h.sync_native_provider(&c, &[]).unwrap(), 0);
    assert_eq!(h.sync_native_models(&c, "claude").unwrap(), 0);
    assert_eq!(h.sync_native_analysis(&c).unwrap(), 0);
    h.sync_native_catalog("progress".into(), &HashMap::new(), &c.calls)
        .unwrap();
    assert_eq!(h.request_epoch().unwrap(), epoch);
    h.db.create_scalar_function(
        "stats_sum",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |_| -> rusqlite::Result<String> { Err(rusqlite::Error::InvalidQuery) },
    )
    .unwrap();
    h.db.execute_batch("CREATE TEMP TRIGGER guard_analysis BEFORE INSERT ON analysis_cells BEGIN SELECT RAISE(ABORT,'unchanged overview rebuilt');END;").unwrap();
    assert_eq!(
        h.provider_usage(p, &[], "progress".into(), "partial".into(), time)
            .unwrap()["summary"]["calls"],
        17
    );
    assert_eq!(
        h.model_usage(m, "progress".into(), "scanning".into(), time)
            .unwrap()["summary"]["usage"]["totalTokens"],
        216
    );
    assert_eq!(h.analysis(&a, time).unwrap()["total"], 216.0);
    let mut reordered = ids.clone();
    reordered.reverse();
    reordered.push(ids[0].clone());
    assert_eq!(h.fee_summary(&reordered, None, false).unwrap(), fees);
}

#[test]
fn progress_only_native_catalog_does_not_scan_all_responses_with_gateway_history() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    store.save(&row(0)).unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let c = catalog(4, 4096);
    h.sync_native_catalog("initial".into(), &HashMap::new(), &c.calls)
        .unwrap();
    let instructions = Arc::new(AtomicUsize::new(0));
    let counted = instructions.clone();
    h.db.progress_handler(
        1000,
        Some(move || counted.fetch_add(1000, Ordering::Relaxed) > 10_000),
    )
    .unwrap();
    h.sync_native_catalog("progress".into(), &HashMap::new(), &c.calls)
        .unwrap();
    h.db.progress_handler(0, None::<fn() -> bool>).unwrap();
    assert!(instructions.load(Ordering::Relaxed) <= 11_000);
}

#[test]
fn native_file_delta_retains_other_gateway_links_and_retires_changed_response_links() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut c = catalog(2, 1);
    let mut gateway = row(0);
    gateway.session_id = Some(c.calls.chunks[0][0].session_id.clone());
    gateway.response_id = c.calls.chunks[0][0].response_id.clone();
    gateway.agent_product_id = c.calls.chunks[0][0].agent_product_id.clone();
    gateway.model = c.calls.chunks[0][0].model.clone();
    gateway.usage = c.calls.chunks[0][0].usage.clone().unwrap();
    store.save(&gateway).unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    h.sync_native_catalog("first".into(), &HashMap::new(), &c.calls)
        .unwrap();
    let before = h.request_detail(&gateway.id).unwrap().unwrap();
    assert_eq!(before["nativeLinks"].as_array().unwrap().len(), 1);
    let version: i64 =
        h.db.query_row(
            "SELECT v FROM current WHERE kind='gateway' AND id=?1",
            [&gateway.id],
            |r| r.get(0),
        )
        .unwrap();
    let q = requests::Query {
        source: Some("native".into()),
        end: Some(now().to_rfc3339()),
        ..Default::default()
    };
    let frozen = h.request_page(&q, now(), Value::Null, None).unwrap();
    let token = frozen["snapshot"].as_str().unwrap();
    let csv = h.frozen_csv(token, now()).unwrap();
    Arc::make_mut(&mut c.calls.chunks[1])[0].model = Some("unrelated rewrite".into());
    h.sync_native_catalog("unrelated".into(), &HashMap::new(), &c.calls)
        .unwrap();
    assert_eq!(h.request_detail(&gateway.id).unwrap().unwrap(), before);
    assert_eq!(
        h.db.query_row(
            "SELECT v FROM current WHERE kind='gateway' AND id=?1",
            [&gateway.id],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        version
    );
    Arc::make_mut(&mut c.calls.chunks[0])[0].response_id = Some("new-response".into());
    h.sync_native_catalog("changed-response".into(), &HashMap::new(), &c.calls)
        .unwrap();
    assert!(
        h.request_detail(&gateway.id).unwrap().unwrap()["nativeLinks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    Arc::make_mut(&mut c.calls.chunks[0])[0].response_id = gateway.response_id.clone();
    h.sync_native_catalog("restored-response".into(), &HashMap::new(), &c.calls)
        .unwrap();
    assert_eq!(
        h.request_detail(&gateway.id).unwrap().unwrap()["nativeLinks"],
        before["nativeLinks"]
    );
    c.calls.chunks.remove(0);
    h.sync_native_catalog("removed".into(), &HashMap::new(), &c.calls)
        .unwrap();
    assert!(
        h.request_detail(&gateway.id).unwrap().unwrap()["nativeLinks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(h.frozen_csv(token, now()).unwrap(), csv);
}

#[test]
fn request_positions_ignore_fee_only_changes_but_invalidate_actual_request_mutations() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let first = catalog(1, 80);
    h.sync_native_catalog("first".into(), &HashMap::new(), &first.calls)
        .unwrap();
    let q = requests::Query {
        source: Some("native".into()),
        end: Some(now().to_rfc3339()),
        ..Default::default()
    };
    let report = h.source_report(&q, now(), vec![], None).unwrap();
    let page = h.request_page(&q, now(), report, None).unwrap();
    let token = page["snapshot"].as_str().unwrap();
    let csv = h.frozen_csv(token, now()).unwrap();
    let epoch = h.request_epoch().unwrap();
    let clock: i64 =
        h.db.query_row("SELECT seq FROM query_clock", [], |r| r.get(0))
            .unwrap();
    h.db.execute_batch("CREATE TEMP TRIGGER no_position_rebuild BEFORE INSERT ON positions BEGIN SELECT RAISE(ABORT,'unexpected position rebuild');END;").unwrap();
    let next = catalog(1, 82);
    h.prepare_fees(&next).unwrap();
    assert!(
        h.db.query_row("SELECT seq FROM query_clock", [], |r| r.get::<_, i64>(0))
            .unwrap()
            > clock
    );
    assert_eq!(h.request_epoch().unwrap(), epoch);
    // A collector-only revision also leaves the same indexed request set.
    h.sync_native_catalog("progress-only".into(), &HashMap::new(), &first.calls)
        .unwrap();
    assert_eq!(h.request_epoch().unwrap(), epoch);
    let report = h.source_report(&q, now(), vec![], None).unwrap();
    assert_eq!(report["native"]["requests"], 80);
    let reused = h.request_page(&q, now(), report, None).unwrap();
    assert_eq!(reused["total"], 80);
    h.sync_native_catalog("actual-append".into(), &HashMap::new(), &next.calls)
        .unwrap();
    assert_ne!(h.request_epoch().unwrap(), epoch);
    assert!(h.request_page(&q, now(), Value::Null, None).is_err());
    h.db.execute_batch("DROP TRIGGER no_position_rebuild")
        .unwrap();
    let report = h.source_report(&q, now(), vec![], None).unwrap();
    let changed = h.request_page(&q, now(), report, None).unwrap();
    assert_eq!(changed["total"], 82);
    assert_eq!(changed["summary"]["usage"]["totalTokens"], 82 * 12);
    assert_eq!(h.frozen_csv(token, now()).unwrap(), csv);
    h.sync_native_catalog(
        "delete-only".into(),
        &HashMap::new(),
        &CallCatalog::default(),
    )
    .unwrap();
    let empty = h.request_page(&q, now(), Value::Null, None).unwrap();
    assert_eq!(empty["total"], 0);
    assert_eq!(h.frozen_csv(token, now()).unwrap(), csv);
}

#[test]
fn payload_insert_failure_rolls_back_metadata_and_preserves_frozen_exports() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let first = catalog(1, 3);
    h.sync_native_catalog("first".into(), &HashMap::new(), &first.calls)
        .unwrap();
    let q = requests::Query {
        source: Some("native".into()),
        ..Default::default()
    };
    let frozen = h.request_page(&q, now(), Value::Null, None).unwrap();
    let token = frozen["snapshot"].as_str().unwrap();
    let old_csv = h.frozen_csv(token, now()).unwrap();
    let epoch = h.request_epoch().unwrap();
    h.db.execute_batch("CREATE TEMP TRIGGER fail_payload BEFORE INSERT ON record_payloads BEGIN SELECT RAISE(ABORT,'payload failure');END;").unwrap();
    let next = catalog(1, 4);
    assert!(
        h.sync_native_catalog("failed".into(), &HashMap::new(), &next.calls)
            .is_err()
    );
    assert_eq!(
        h.source_report(&q, now(), vec![], None).unwrap()["native"]["requests"],
        3
    );
    assert_eq!(h.frozen_csv(token, now()).unwrap(), old_csv);
    assert_eq!(h.request_epoch().unwrap(), epoch);
    assert_eq!(h.db.query_row("SELECT count(*) FROM record_meta m WHERE NOT EXISTS(SELECT 1 FROM record_payloads p WHERE p.v=m.v)",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    h.db.execute_batch("DROP TRIGGER fail_payload").unwrap();
    h.sync_native_catalog("retry".into(), &HashMap::new(), &next.calls)
        .unwrap();
    assert_eq!(
        h.source_report(&q, now(), vec![], None).unwrap()["native"]["requests"],
        4
    );
    assert_eq!(h.frozen_csv(token, now()).unwrap(), old_csv);
    h.sync_native_catalog("removed".into(), &HashMap::new(), &CallCatalog::default())
        .unwrap();
    h.request_page(&q, now() + chrono::Duration::minutes(16), Value::Null, None)
        .unwrap();
    h.prune().unwrap();
    assert_eq!(
        h.db.query_row("SELECT count(*) FROM record_payloads", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        h.db.query_row("SELECT count(*) FROM record_meta", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn request_blocks_seek_record_ranges_instead_of_revisiting_the_entire_current_catalog() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let c = catalog(32, 4096);
    h.sync_native_catalog("budget".into(), &HashMap::new(), &c.calls)
        .unwrap();
    let instructions = Arc::new(AtomicUsize::new(0));
    let counted = instructions.clone();
    h.db.progress_handler(
        1000,
        Some(move || counted.fetch_add(1000, Ordering::Relaxed) > 80_000_000),
    )
    .unwrap();
    let q = requests::Query {
        source: Some("native".into()),
        ..Default::default()
    };
    let cells = h.native_request_cells(&q, now()).unwrap().unwrap();
    h.db.progress_handler(0, None::<fn() -> bool>).unwrap();
    let summary = aggregates::summary_base(&h.db, &cells).unwrap();
    assert_eq!(summary.requests, 32 * 4096);
    assert_eq!(summary.usage.total_tokens, Some(32 * 4096 * 12));
    assert!(instructions.load(Ordering::Relaxed) < 80_000_000);
}
