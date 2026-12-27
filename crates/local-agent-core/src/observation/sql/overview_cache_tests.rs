use super::*;
use crate::observation::{AnalysisCost, AnalysisRow, OverviewQuery};
use chrono::Duration;

fn query() -> OverviewQuery {
    OverviewQuery {
        agent: Some("claude".into()),
        provider: None,
        range: 24,
        window: None,
        metric: "tokens".into(),
        dimension: "agent".into(),
        source: "native".into(),
    }
}
fn at() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-10-24T08:00:00Z")
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn custom_time_window_is_half_open_and_stays_fixed_across_reads_and_views() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    store
        .save_batch(&(0..5).map(row).collect::<Vec<_>>())
        .unwrap();
    let mut history = History::open(dir.path()).unwrap();
    history.refresh(&[]).unwrap();
    let window = Some(
        crate::time_window::TimeWindow::try_from(
            "2026-10-21T10:01:00+08:00/2026-10-21T10:03:00+08:00".to_owned(),
        )
        .unwrap(),
    );
    let mut q = OverviewQuery {
        source: "gateway".into(),
        range: 0,
        window,
        ..query()
    };
    for dimension in ["agent", "model", "provider"] {
        q.dimension = dimension.into();
        let first = history.analysis(&q, now()).unwrap();
        assert_eq!(first["samples"], 2, "{dimension}");
        assert_eq!(first["knownTokens"], 220.0);
        let latest = history.analysis(&q, now() + Duration::days(5)).unwrap();
        assert_eq!(first["buckets"], latest["buckets"]);
        assert_eq!(latest["windowStart"], "2026-10-21T02:01:00+00:00");
        assert_eq!(
            latest["buckets"].as_array().unwrap().last().unwrap()["end"],
            "2026-10-21T02:03:00+00:00"
        );
    }
    assert_eq!(history.timing_stats(&q, now()).unwrap()["success"], 2);
    let other = OverviewQuery {
        window: Some(
            crate::time_window::TimeWindow::try_from(
                "2026-10-21T02:03:00Z/2026-10-21T02:04:00.001Z".to_owned(),
            )
            .unwrap(),
        ),
        ..q.clone()
    };
    let other_result = history.analysis(&other, now()).unwrap();
    assert_eq!(
        other_result["buckets"].as_array().unwrap().last().unwrap()["end"],
        "2026-10-21T02:04:00.001+00:00"
    );
    for (period, expected) in [
        (window, 2),
        (
            Some(crate::time_window::TimeWindow {
                start: now() - Duration::minutes(60),
                end: now() - Duration::minutes(59),
            }),
            1,
        ),
    ] {
        let usage = history
            .model_usage(
                crate::model_usage::UsageQuery {
                    agent: "claude".into(),
                    source: "gateway".into(),
                    window: period,
                    days: None,
                    model: None,
                    provider: None,
                    cursor: None,
                },
                "asof".into(),
                "ready".into(),
                now(),
            )
            .unwrap();
        assert_eq!(usage["summary"]["attempts"], expected);
        let calls = history
            .provider_usage(
                provider_usage::Query {
                    source: "gateway".into(),
                    window: period,
                    provider_id: Some("_unknown".into()),
                    ..Default::default()
                },
                &[],
                "asof".into(),
                "ready".into(),
                now(),
            )
            .unwrap();
        assert_eq!(calls["totalCalls"], expected);
    }
}

#[test]
fn period_calls_keep_sessions_distinct_across_models_mcp_and_linked_gateway_requests() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut history = History::open(dir.path()).unwrap();
    let mut catalog = super::request_cells_tests::catalog(2, 3);
    for (i, c) in catalog.calls.iter_mut().enumerate() {
        c.agent_id = "claude".into();
        c.agent_product_id = Some("claude-code-cli".into());
        // Two model calls and one MCP in the first session. The second
        // contains just MCP, an ordinary tool and an undated execution.
        c.kind = ["model", "model", "mcp", "mcp", "tool", "mcp"][i].into();
        if i == 5 {
            c.timestamp = None;
        }
    }
    let mut gateway = row(0);
    gateway.response_id = catalog.calls[0].response_id.clone();
    gateway.session_id = Some(catalog.calls[0].session_id.clone());
    let mut separate = row(1);
    separate.session_id = Some("desktop-only".into());
    store.save_batch(&[gateway, separate]).unwrap();
    history.refresh(&[]).unwrap();
    history
        .sync_native_catalog("all".into(), &HashMap::new(), &catalog.calls)
        .unwrap();
    history.sync_native_analysis(&catalog).unwrap();
    let mut q = OverviewQuery {
        source: "unified".into(),
        ..query()
    };
    for dimension in ["model", "provider"] {
        q.dimension = dimension.into();
        let counts = history.analysis(&q, now()).unwrap();
        assert_eq!(counts["samples"], 3);
        assert_eq!(counts["sessionCount"], 3);
        assert_eq!(counts["mcpCalls"], 2);
    }
    q.provider = Some("saved".into());
    let filtered = history.analysis(&q, now()).unwrap();
    assert_eq!(filtered["sessionCount"], 2);
    assert!(filtered["mcpCalls"].is_null());
    q.provider = None;
    q.dimension = "agent".into();
    q.agent = Some("claude-code-desktop".into());
    let desktop = history.analysis(&q, now()).unwrap();
    assert_eq!(desktop["sessionCount"], 1);
    assert_eq!(desktop["mcpCalls"], 0);
    q.agent = None;
    q.source = "gateway".into();
    let gateway = history.analysis(&q, now()).unwrap();
    assert_eq!(gateway["sessionCount"], 2);
    assert!(gateway["mcpCalls"].is_null());
    q.source = "native".into();
    let native = history.analysis(&q, now()).unwrap();
    assert_eq!(native["sessionCount"], 2);
    assert_eq!(native["samples"], 2);
    assert_eq!(native["mcpCalls"], 2);
}

#[test]
fn mcp_only_changes_and_window_boundaries_invalidate_overview_without_model_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::open(dir.path()).unwrap();
    history.refresh(&[]).unwrap();
    let mut catalog = super::request_cells_tests::catalog(2, 1);
    let q = OverviewQuery {
        source: "unified".into(),
        agent: None,
        ..query()
    };
    let start = now() - Duration::hours(24);
    let future = now() + Duration::seconds(1);
    for (c, time) in catalog.calls.iter_mut().zip([start, future]) {
        c.kind = "mcp".into();
        c.timestamp = Some(time.to_rfc3339());
    }
    let read = |history: &History, time, count| {
        let result = history.analysis(&q, time).unwrap();
        assert_eq!(result["samples"], 0);
        assert_eq!(result["sessionCount"], count);
        assert_eq!(result["mcpCalls"], count);
    };
    history
        .sync_native_catalog("1".into(), &HashMap::new(), &catalog.calls)
        .unwrap();
    read(&history, now(), 1);
    read(&history, now() + Duration::milliseconds(1), 0);
    read(&history, future, 0);
    read(&history, future + Duration::milliseconds(1), 1);
    read(
        &history,
        future + Duration::hours(24) + Duration::milliseconds(1),
        0,
    );
    catalog.calls[1].timestamp = Some((now() - Duration::minutes(1)).to_rfc3339());
    read(&history, now(), 1);
    history
        .sync_native_catalog("2".into(), &HashMap::new(), &catalog.calls)
        .unwrap();
    read(&history, now(), 2);
    history
        .sync_native_catalog("revoked".into(), &HashMap::new(), &Default::default())
        .unwrap();
    read(&history, now(), 0);
}

#[test]
fn today_cost_uses_beijing_attempt_dates_and_separates_unknowns_from_zero() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut history = History::open(dir.path()).unwrap();
    let now = DateTime::parse_from_rfc3339("2026-12-15T15:26:17+08:00")
        .unwrap()
        .to_utc();
    let attempt = |n, at: &str| ModelObservation {
        started_at: at.into(),
        ended_at: Some(at.into()),
        agent_product_id: None,
        logical_id: Some("retry".into()),
        ..row(n)
    };
    let previous = attempt(0, "2026-12-14T15:59:59.999Z");
    let midnight = attempt(1, "2026-12-15T00:00:00+08:00");
    let mut zero = attempt(2, "2026-12-15T01:00:00Z");
    zero.endpoint = "https://openrouter.ai/api/v1".into();
    zero.reported_cost = Some(crate::provider_cost::ReportedCost {
        source: "openrouter.usage.cost".into(),
        currency: "USD".into(),
        amount: 0.0,
    });
    let mut missing = attempt(3, "2026-12-15T02:00:00Z");
    missing.usage.cached_input_tokens = None;
    let mut subscription = attempt(4, "2026-12-15T03:00:00Z");
    subscription.subscription_usage_scope = Some("quota".into());
    let later = attempt(5, "2026-12-15T07:26:17Z");
    store
        .save_batch(&[
            previous,
            midnight,
            zero,
            missing.clone(),
            subscription,
            later,
        ])
        .unwrap();
    history.refresh(&[]).unwrap();
    let cost = history.today_gateway_cost(now).unwrap();
    assert_eq!(
        cost,
        json!({
            "windowStart":"2026-12-14T16:00:00+00:00", "actualUsd":0.0,
            "estimatedUsd":0.00001806, "unknownAttempts":1,
            "unknownReasons":{"missing_cache_usage":1}, "subscriptionAttempts":1,
        })
    );
    missing.usage.cached_input_tokens = Some(20);
    missing.revision += 1;
    store.save(&missing).unwrap();
    history.refresh(&[]).unwrap();
    let updated = history.today_gateway_cost(now).unwrap();
    assert_eq!(updated["unknownAttempts"], 0);
    assert!((updated["estimatedUsd"].as_f64().unwrap() - 0.00005418).abs() < 1e-12);
    let tomorrow = history.today_gateway_cost(now + Duration::days(1)).unwrap();
    assert_eq!(tomorrow["unknownAttempts"], 0);
    assert!(tomorrow["actualUsd"].is_null() && tomorrow["estimatedUsd"].is_null());
}

fn native(time: Option<DateTime<Utc>>, i: usize) -> AnalysisRow {
    AnalysisRow {
        cost: AnalysisCost {
            actual_usd: i.is_multiple_of(3).then_some(0.0),
            estimated_usd: (i % 3 == 1).then_some(0.000001),
            unknown_attempts: usize::from(i % 3 == 2),
        },
        agent: if i.is_multiple_of(2) {
            "claude"
        } else {
            "codex"
        }
        .into(),
        model: (i % 3 != 2).then(|| format!("model-{}", i % 2)),
        time: time.map(|t| t.to_rfc3339()),
        usage: Usage {
            total_tokens: (i % 3 != 2).then_some(12),
            ..Default::default()
        },
        provisional: i % 2 == 1,
        partial: i % 3 == 2,
    }
}

#[test]
fn overview_tracks_native_cache_corrections_without_a_change_in_total_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let mut catalog = super::request_cells_tests::catalog(1, 1);
    let q = OverviewQuery {
        metric: "calls".into(),
        ..query()
    };
    let empty = h.analysis(&q, now()).unwrap();
    assert_eq!(empty["knownCachedInputTokens"], 0.0);
    assert!(empty["cacheRatio"].is_null());
    for (input, cached, ratio) in [
        (10, None, None),
        (10, Some(0), Some(0.0)),
        (10, Some(7), Some(0.7)),
        (10, None, None),
        (0, Some(0), None),
    ] {
        let call = &mut std::sync::Arc::make_mut(&mut catalog.calls.chunks[0])[0];
        call.usage.as_mut().unwrap().input_tokens = Some(input);
        call.usage.as_mut().unwrap().cached_input_tokens = cached;
        catalog.revision += 1;
        assert_eq!(h.sync_native_analysis(&catalog).unwrap(), 1);
        let result = h.analysis(&q, now()).unwrap();
        assert_eq!(result["knownTokens"], 12.0);
        assert_eq!(result["knownInputTokens"], input as f64);
        assert_eq!(result["knownOutputTokens"], 2.0);
        assert_eq!(
            result["knownCachedInputTokens"],
            json!(cached.map(|v| v as f64))
        );
        assert_eq!(result["cacheRatio"], json!(ratio));
    }
}

#[test]
fn overview_cache_ratio_only_counts_paired_tokens_before_combining_retries() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = row(0);
    first.logical_id = Some("retry".into());
    let mut missing = first.clone();
    missing.id = "missing".into();
    missing.usage.cached_input_tokens = None;
    let mut invalid = first.clone();
    invalid.id = "invalid".into();
    invalid.usage.cached_input_tokens = Some(101);
    let mut miss = first.clone();
    miss.id = "miss".into();
    miss.usage.input_tokens = Some(300);
    miss.usage.cached_input_tokens = Some(0);
    miss.usage.total_tokens = Some(310);
    ObservationStore::open(dir.path())
        .unwrap()
        .save_batch(&[first, missing, invalid, miss])
        .unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let q = OverviewQuery {
        source: "gateway".into(),
        metric: "calls".into(),
        ..query()
    };
    let result = h.analysis(&q, now()).unwrap();
    assert_eq!(result["samples"], 1);
    assert_eq!(result["knownInputTokens"], 600.0);
    assert_eq!(result["cacheRatio"], 0.05);
}

#[test]
fn compact_native_overview_matches_raw_queries_for_unknowns_large_integers_and_money_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let original: Vec<_> = (0..250)
        .map(|i| {
            let mut row = native(Some(at() - Duration::minutes((i * 23 + 1) as i64)), i);
            row.usage.total_tokens = (!i.is_multiple_of(5)).then_some((i * 31) as u64);
            row.cost.actual_usd = Some(if i == 0 { 1e16 } else { 1.0 });
            row
        })
        .collect();
    for phase in ["safe", "large", "unknown", "empty"] {
        let mut rows = original.clone();
        match phase {
            "large" => {
                rows[1].usage.total_tokens = Some(9_007_199_254_740_993);
            }
            "unknown" => {
                for row in &mut rows {
                    row.usage.total_tokens = None;
                }
            }
            "empty" => rows.clear(),
            _ => {}
        }
        h.set_native_analysis(1, &rows).unwrap();
        h.db.execute_batch("DELETE FROM analyses WHERE kind='gateway';
            INSERT INTO analyses SELECT id||'-reference','gateway',agent,model,time,tokens,partial,
            provisional,cost,attempts,input_tokens,output_tokens,cached_input_tokens,cache_in,cache_read FROM analyses WHERE kind='native';").unwrap();
        for range in [6, 12, 24, 168] {
            for metric in ["calls", "tokens", "cost"] {
                for dimension in ["agent", "model"] {
                    for agent in [None, Some("claude".into())] {
                        let q = OverviewQuery {
                            range,
                            window: None,
                            metric: metric.into(),
                            dimension: dimension.into(),
                            agent,
                            source: "native".into(),
                            provider: None,
                        };
                        let actual = h.analysis(&q, at()).unwrap();
                        let raw = OverviewQuery {
                            source: "gateway".into(),
                            ..q.clone()
                        };
                        let mut expected = h.analysis(&raw, at()).unwrap();
                        expected["query"] = json!(q);
                        assert_eq!(actual, expected, "{phase}/{range}/{metric}/{dimension}");
                    }
                }
            }
        }
    }
}

#[test]
fn unchanged_gateway_timing_reuses_percentiles_and_gateway_updates_invalidate() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let rows: Vec<_> = (0..5005)
        .map(|n| {
            let mut r = row(n);
            r.agent_id = if n.is_multiple_of(2) {
                "claude"
            } else {
                "codex"
            }
            .into();
            r.agent_product_id = None;
            r.started_at = (at() - Duration::seconds(60)).to_rfc3339();
            r.status = if n % 13 == 1 { "error" } else { "success" }.into();
            r.ttft_ms = (!n.is_multiple_of(5)).then_some(100.0 + (n % 3) as f64);
            r.duration_ms = Some(if n.is_multiple_of(7) { 0.0 } else { 1000.0 });
            r
        })
        .collect();
    store.save_batch(&rows).unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let q = query();
    let initial = h.timing_stats(&q, at()).unwrap();
    assert!(initial["success"].as_u64().unwrap() > 1000);
    h.db.create_scalar_function(
        "agent_matches",
        3,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |_| -> rusqlite::Result<bool> { Err(rusqlite::Error::InvalidQuery) },
    )
    .unwrap();
    let mut same = q.clone();
    same.source = "gateway".into();
    same.metric = "cost".into();
    same.dimension = "model".into();
    assert_eq!(
        h.timing_stats(&same, at() + Duration::seconds(1)).unwrap(),
        initial
    );
    assert_eq!(
        h.timing_stats(&same, at() + Duration::hours(24)).unwrap()["success"],
        0
    );
    aggregates::register_directory(&h.db, h.directory.clone()).unwrap();
    let mut changed = rows[0].clone();
    changed.status = "error".into();
    changed.revision += 1;
    store.save(&changed).unwrap();
    h.refresh(&[]).unwrap();
    assert_eq!(
        h.timing_stats(&q, at() + Duration::seconds(1)).unwrap()["success"].as_u64(),
        Some(initial["success"].as_u64().unwrap() - 1)
    );
    for range in [6, 12, 24, 168] {
        for agent in [None, Some("claude"), Some("codex")] {
            let mut q = q.clone();
            q.range = range;
            q.agent = agent.map(str::to_owned);
            h.timing_stats(&q, at() + Duration::seconds(2)).unwrap();
            assert!(h.timing_cache.borrow().len() <= 8);
        }
    }
    h.release_native_snapshots();
    assert!(h.timing_cache.borrow().is_empty());
}

#[test]
fn cached_timing_matches_fresh_percentiles_at_future_departure_and_clock_edges() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut rows = vec![];
    for (n, hours) in [6, 12, 24, 168].into_iter().enumerate() {
        for millis in [-1, 0, 1] {
            let mut r = row(rows.len());
            r.agent_id = if n.is_multiple_of(2) {
                "claude"
            } else {
                "codex"
            }
            .into();
            r.agent_product_id = None;
            r.started_at =
                (at() - Duration::hours(hours) + Duration::milliseconds(millis)).to_rfc3339();
            r.ttft_ms = Some((rows.len() + 1) as f64);
            r.duration_ms = Some(1000.0);
            rows.push(r);
        }
    }
    let mut future = row(rows.len());
    future.started_at = (at() + Duration::milliseconds(1)).to_rfc3339();
    rows.push(future);
    store.save_batch(&rows).unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    for range in [6, 12, 24, 168] {
        for agent in [None, Some("claude"), Some("codex")] {
            h.timing_cache.borrow_mut().clear();
            let mut q = query();
            q.range = range;
            q.agent = agent.map(str::to_owned);
            for millis in [-2, -1, 0, 1, 2, 1000, -1] {
                let now = at() + Duration::milliseconds(millis);
                let actual = h.timing_stats(&q, now).unwrap();
                h.timing_cache.borrow_mut().clear();
                let expected = h.timing_stats(&q, now).unwrap();
                assert_eq!(
                    actual, expected,
                    "range={range} agent={agent:?} offset={millis}"
                );
            }
        }
    }
}

#[test]
fn unchanged_overview_reuses_aggregates_and_mutations_invalidate_bounded_cache() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    let mut r = native(Some(at() - Duration::seconds(65)), 0);
    h.set_native_analysis(1, &[r.clone()]).unwrap();
    let q = query();
    assert_eq!(h.analysis(&q, at()).unwrap()["total"], 12.0);
    h.db.create_scalar_function(
        "agent_group_matches",
        2,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |_| -> rusqlite::Result<bool> { Err(rusqlite::Error::InvalidQuery) },
    )
    .unwrap();
    let next = at() + Duration::seconds(1);
    let hit = h.analysis(&q, next).unwrap();
    assert_eq!(hit["total"], 12.0);
    assert_eq!(hit["asOf"], next.to_rfc3339());
    assert!(
        h.analysis(&q, at() + Duration::hours(1)).is_err(),
        "bucket changes must rebuild even when source data is unchanged"
    );
    aggregates::register_directory(&h.db, h.directory.clone()).unwrap();
    r.usage.total_tokens = Some(24);
    h.set_native_analysis(1, &[r]).unwrap();
    assert_eq!(h.analysis(&q, next).unwrap()["total"], 24.0);
    let mut gateway = q.clone();
    gateway.source = "gateway".into();
    assert_eq!(h.analysis(&gateway, at()).unwrap()["samples"], 0);
    let store = ObservationStore::open(dir.path()).unwrap();
    let mut raw = row(0);
    raw.started_at = (at() - Duration::seconds(60)).to_rfc3339();
    raw.ended_at = Some(raw.started_at.clone());
    raw.agent_id = "claude".into();
    raw.agent_product_id = None;
    raw.usage.total_tokens = Some(19);
    store.save(&raw).unwrap();
    h.refresh(&[]).unwrap();
    assert_eq!(h.analysis(&gateway, at()).unwrap()["total"], 19.0);
    raw.usage.total_tokens = Some(20);
    store.save(&raw).unwrap();
    h.refresh(&[]).unwrap();
    assert_eq!(h.analysis(&gateway, at()).unwrap()["total"], 20.0);
    for range in [6, 12, 24, 168] {
        for metric in ["calls", "tokens", "cost"] {
            for dimension in ["agent", "model"] {
                let mut scope = q.clone();
                scope.range = range;
                scope.metric = metric.into();
                scope.dimension = dimension.into();
                h.analysis(&scope, at()).unwrap();
                assert!(h.analysis_cache.borrow().len() <= 8);
            }
        }
    }
    h.release_native_snapshots();
    assert!(h.analysis_cache.borrow().is_empty());
}

#[test]
fn overview_cached_windows_match_rebuilt_results_at_bucket_future_and_departure_edges() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History::open(dir.path()).unwrap();
    h.refresh(&[]).unwrap();
    for range in [6, 12, 24, 168] {
        let step = if range == 6 || range == 12 {
            1800
        } else if range == 24 {
            3600
        } else {
            21600
        };
        for edges in [false, true] {
            let times = if edges {
                vec![
                    None,
                    Some(at() - Duration::hours(range.into()) - Duration::milliseconds(1)),
                    Some(at() - Duration::hours(range.into())),
                    Some(at() - Duration::hours(range.into()) + Duration::milliseconds(1)),
                    Some(at() - Duration::seconds(step) - Duration::milliseconds(1)),
                    Some(at() - Duration::seconds(step)),
                    Some(at() - Duration::seconds(step) + Duration::milliseconds(1)),
                    Some(at() - Duration::milliseconds(1)),
                    Some(at()),
                    Some(at() + Duration::milliseconds(1)),
                ]
            } else {
                vec![
                    None,
                    Some(at() - Duration::seconds(65)),
                    Some(at() - Duration::hours(i64::from(range) - 1) - Duration::seconds(123)),
                ]
            };
            let rows: Vec<_> = times
                .into_iter()
                .enumerate()
                .map(|(i, t)| native(t, i))
                .collect();
            h.set_native_analysis(1, &rows).unwrap();
            for metric in ["calls", "tokens", "cost"] {
                for dimension in ["agent", "model"] {
                    for agent in [None, Some("claude".into())] {
                        let q = OverviewQuery {
                            range,
                            window: None,
                            metric: metric.into(),
                            dimension: dimension.into(),
                            agent,
                            source: "native".into(),
                            provider: None,
                        };
                        for delta in [
                            Duration::nanoseconds(-1),
                            Duration::nanoseconds(1),
                            Duration::milliseconds(1),
                            Duration::seconds(2),
                            Duration::seconds(step - 65),
                            Duration::seconds(step - 65) + Duration::milliseconds(1),
                            Duration::hours(range.into()) + Duration::milliseconds(1),
                        ] {
                            h.analysis_cache.borrow_mut().clear();
                            h.analysis(&q, at()).unwrap();
                            let actual = h.analysis(&q, at() + delta).unwrap();
                            h.analysis_cache.borrow_mut().clear();
                            let expected = h.analysis(&q, at() + delta).unwrap();
                            assert_eq!(
                                actual, expected,
                                "range={range}, edges={edges}, metric={metric}, dimension={dimension}, delta={delta}"
                            );
                        }
                    }
                }
            }
        }
    }
}
