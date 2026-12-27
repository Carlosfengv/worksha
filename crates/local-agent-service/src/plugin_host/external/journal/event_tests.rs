use super::*;

fn consent_for_tests(excerpts: bool) -> Consent {
    Consent {
        target: "offline".into(),
        excerpts,
        diagnostics: false,
    }
}

#[test]
fn journal_counts_final_outcomes_but_keeps_usage_and_attempts_across_retries() {
    let attempt = |n, session: &str, status: &str| ModelObservation {
        id: format!("send-{n}"),
        logical_id: Some("same-request".into()),
        agent_id: "opencode".into(),
        session_id: Some(session.into()),
        started_at: format!("2026-12-21T01:00:0{n}Z"),
        status: status.into(),
        usage: local_agent_core::sessions::Usage {
            input_tokens: Some(10),
            output_tokens: Some(1),
            total_tokens: Some(11),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut success = attempt(2, "recovered", "success");
    success.revision = 2;
    let (rows, attempts) = journal_requests(vec![
        attempt(7, "cancelled", "cancelled"),
        attempt(6, "interrupted", "interrupted"),
        attempt(5, "pending", "in_progress"),
        attempt(4, "failed", "error"),
        attempt(3, "failed", "error"),
        success,
        attempt(2, "recovered", "in_progress"),
        attempt(1, "recovered", "error"),
    ]);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0].status, "recovered");
    assert_eq!(rows[0].id, "send-2");
    assert_eq!(rows[0].usage.total_tokens, Some(22));
    assert_eq!(rows[0].started_at, "2026-12-21T01:00:01Z");
    let insights = journal_insights(&[], &rows, attempts, false);
    assert_eq!(insights.attempt_count, Some(7));
    assert_eq!(insights.successful_requests, 1);
    assert_eq!(insights.recovered_requests, Some(1));
    assert_eq!(insights.failed_requests, 1);
    assert_eq!(insights.interrupted_requests, 2);
    let prompt = writing::prompt(
        &writing::instructions(JournalCadence::Daily, None).unwrap(),
        Utc::now()..Utc::now(),
        false,
        &[],
        &rows[..1],
        &BTreeMap::from([("recovered".into(), "验证备用模型".into())]),
        &BTreeMap::new(),
    )
    .unwrap();
    assert!(!prompt.text.contains("网关请求报错"));
}

#[tokio::test]
async fn indexed_events_cross_the_session_boundary_without_sending_bodies_or_paths() {
    let fixture = crate::domain::Fixture::new().await;
    let state = &fixture.state;
    let home = state.sessions.home();
    let log = home.join(".claude/projects/fixture/fixture.jsonl");
    // The native parser persists ISO timestamps at millisecond precision.
    let start = DateTime::from_timestamp_millis(Utc::now().timestamp_millis()).unwrap()
        - chrono::Duration::minutes(20);
    let at = |n| (start + chrono::Duration::seconds(n)).to_rfc3339();
    for (id, failed, result_at) in [
        ("saved", false, 8),
        ("failed", true, 8),
        ("later", false, 10),
        ("later-error", true, 10),
    ] {
        let mut lines = String::new();
        let write = json!({"type":"tool_use","name":"Write","id":id,
            "input":{"file_path":home.join("private-file.txt"),"content":"private contents"}});
        let result = json!({"type":"tool_result","tool_use_id":id,"is_error":failed,
            "content":if failed { "private failure" } else { "success" }});
        for (i, (ts, role, content)) in [
            (-60, "user", json!(format!("处理相册 {id}"))),
            (0, "user", json!("private request")),
            (4, "assistant", json!([write])),
            (result_at, "user", json!([result])),
            (11, "user", json!("future request")),
        ]
        .into_iter()
        .enumerate()
        {
            let row = json!({"type":role, "sessionId":id, "cwd":home, "uuid":format!("{id}-{i}"),
                "timestamp":at(ts), "message":{"id":format!("r-{id}-{i}"),"role":role,
                "model":"fixture","content":content}});
            lines.push_str(&format!("{row}\n"));
        }
        let name = if id == "saved" { "fixture" } else { id };
        std::fs::write(log.with_file_name(format!("{name}.jsonl")), lines).unwrap();
    }
    state.sessions.refresh().unwrap();
    let mut scope = Scope::capture(state).unwrap();
    let collect = |scope: &Scope, excerpts| {
        collect_gateway_window(
            state,
            start,
            start + chrono::Duration::seconds(10),
            JournalCadence::Hourly1,
            scope,
            Some(&consent_for_tests(excerpts)),
            None,
        )
        .unwrap()
    };
    let window = collect(&scope, false);
    assert_eq!((window.request_count, window.session_count), (0, 4));
    assert_eq!(window.insights.sessions_with_writes, 1);
    assert_eq!(window.insights.sessions_with_issues, 1);
    assert_eq!(window.insights.projects[0].sessions, 4);
    let facts = serde_json::to_string(&collect(&scope, true).insights).unwrap();
    assert!(!facts.contains("private request") && !facts.contains("处理相册"));
    assert_eq!(facts, serde_json::to_string(&window.insights).unwrap());
    let prompt = window.prompt.unwrap().text;
    for term in ["private", "future", "fixture.jsonl", "Write"] {
        assert!(!prompt.contains(term), "unexpected {term}");
    }
    let records: Vec<Value> = prompt
        .split_once("\n---\n")
        .unwrap()
        .1
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records.len(), 4);
    for row in &records {
        let events = row["本时段事件"].as_array().unwrap();
        assert!(events.contains(&json!("有新提问或补充")));
        assert_eq!(
            events.contains(&json!("有文件写入成功记录")),
            row["标题"] == "处理相册 saved",
            "{row}"
        );
        assert_eq!(
            events.contains(&json!("工具调用报错")),
            row["标题"] == "处理相册 failed",
            "{row}"
        );
    }
    let authorized = collect(&scope, true).prompt.unwrap().text;
    assert!(authorized.contains("private request"));
    assert!(!authorized.contains("private contents"));
    assert!(!authorized.contains("private failure"));
    assert!(!authorized.contains("future request"));

    let following = collect_gateway_window(
        state,
        start + chrono::Duration::seconds(10),
        start + chrono::Duration::seconds(11),
        JournalCadence::Hourly1,
        &scope,
        Some(&consent_for_tests(false)),
        None,
    )
    .unwrap();
    assert_eq!(following.session_count, 2);
    let prompt = following.prompt.unwrap().text;
    let results: BTreeMap<_, _> = prompt
        .split_once("\n---\n")
        .unwrap()
        .1
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            (
                row["标题"].as_str().unwrap().to_owned(),
                row["本时段事件"].clone(),
            )
        })
        .collect();
    assert_eq!(results["处理相册 later"], json!(["有文件写入成功记录"]));
    assert_eq!(results["处理相册 later-error"], json!(["工具调用报错"]));

    scope.native.clear();
    assert!(collect(&scope, false).prompt.is_none());
}

#[tokio::test]
async fn recent_gateway_failure_is_not_lost_to_older_requests_or_repeated_session_titles() {
    let fixture = crate::domain::Fixture::new().await;
    let state = &fixture.state;
    let start = Utc::now() - chrono::Duration::minutes(10);
    let session = state
        .sessions
        .query(SessionQuery::default())
        .unwrap()
        .items
        .remove(0);
    let db_path = state
        .plugins
        .root
        .parent()
        .unwrap()
        .join("observation/observations.sqlite3");
    let mut db = Connection::open(db_path).unwrap();
    let tx = db.transaction().unwrap();
    for n in 0..405 {
        let request = ModelObservation {
            id: format!("fixture-request-{n}"),
            agent_id: "claude".into(),
            started_at: (start + chrono::Duration::seconds(n)).to_rfc3339(),
            session_id: Some(session.id.clone()),
            status: match n {
                0 => "interrupted",
                404 => "error",
                _ => "success",
            }
            .into(),
            ..Default::default()
        };
        tx.execute(
            "INSERT INTO model_observations(id,started_at,revision,value) VALUES(?1,?2,1,?3)",
            params![
                request.id,
                request.started_at,
                serde_json::to_string(&request).unwrap()
            ],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let window = collect_gateway_window(
        state,
        start,
        Utc::now(),
        JournalCadence::Hourly1,
        &Scope::capture(state).unwrap(),
        Some(&consent_for_tests(false)),
        None,
    )
    .unwrap();
    assert!(window.partial);
    assert_eq!(window.request_count, 400);
    let prompt = window.prompt.unwrap().text;
    assert_eq!(prompt.matches("网关请求报错").count(), 1);
    assert!(!prompt.contains("网关请求中断"));
    assert!(!prompt.contains("fixture-request-"));
}
