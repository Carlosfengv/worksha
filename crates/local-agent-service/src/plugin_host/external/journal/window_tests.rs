use super::super::authorization_tests::{JOURNAL, install, register_receiver};
use super::*;
use axum::{Json, Router, routing::post};

#[test]
fn journal_review_tracks_receiver_not_catalog_refresh() {
    let provider = json!({
        "id":"test","endpoint":"https://example.invalid","protocol":"responses",
        "model":"demo","credentialRef":"ref","name":"Display","revision":2
    });
    let review = |target: &Value, grants: &str| {
        TargetReview::new(JournalTargetKind::Provider, "test", target, grants)
    };
    let approved = review(&provider, "scope");
    let old = local_agent_core::projects::hash(
        &json!(["provider", "test", provider, "scope"]).to_string(),
    );
    assert!(approved.matches(&old));
    let mut changed = provider.clone();
    changed["modelCatalog"] = json!({"fetchedAt":"later"});
    changed["revision"] = json!(3);
    changed["name"] = json!("Renamed");
    assert!(review(&changed, "scope").matches(&approved.current));
    assert!(!review(&changed, "scope").matches(&old));
    for field in ["id", "endpoint", "protocol", "model", "credentialRef"] {
        let mut other = provider.clone();
        other[field] = json!("changed");
        assert!(!review(&other, "scope").matches(&approved.current));
    }
    assert!(!review(&provider, "regranted").matches(&approved.current));
}

#[tokio::test]
async fn journal_grants_survive_scans_but_not_source_revocation() {
    let mut fixture = crate::domain::Fixture::new().await;
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude/projects")).unwrap();
    fixture.state.sessions = std::sync::Arc::new(local_agent_core::sessions::NativeSessions::new(
        home.path().into(),
        &["claude".into()],
    ));
    let state = &fixture.state;
    let unread = Scope::capture(state).unwrap();
    assert!(unread.journal_sources.iter().any(|s| s == "claude"));
    assert!(!unread.native.contains("claude"));
    state.sessions.refresh().unwrap();
    let ready = Scope::capture(state).unwrap();
    assert!(ready.native.contains("claude"));
    assert_eq!(unread.source_grants, ready.source_grants);
    assert_eq!(unread.journal_access, ready.journal_access);
    state.sessions.set_enabled("claude", false).unwrap();
    let revoked = Scope::capture(state).unwrap();
    assert_ne!(ready.source_grants, revoked.source_grants);
    assert_ne!(ready.journal_access, revoked.journal_access);
    state.sessions.set_enabled("claude", true).unwrap();
    let renewed = Scope::capture(state).unwrap();
    assert_ne!(ready.source_grants, renewed.source_grants);
}

#[tokio::test]
async fn calendar_config_is_opt_in_and_existing_notes_are_reused_without_a_second_call() {
    use JournalCadence::*;
    use chrono::Datelike;
    let mut fixture = crate::domain::Fixture::new().await;
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join(".claude/projects/photos");
    std::fs::create_dir_all(&project).unwrap();
    fixture.state.sessions = std::sync::Arc::new(local_agent_core::sessions::NativeSessions::new(
        home.path().into(),
        &["claude".into()],
    ));
    let state = &fixture.state;
    state.sessions.refresh().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = register_receiver(state, format!("http://{}", listener.local_addr().unwrap()));
    let (tx, mut sent) = tokio::sync::mpsc::unbounded_channel();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| async move {
            tx.send(body.to_string()).unwrap();
            Json(
                json!({"choices":[{"message":{"content":"相册改为按拍摄时间排序，本机已验证。"}}]}),
            )
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let manifest = JOURNAL.replace("test-journal", "calendar-fixture").replace(
        "{defaultCadence: manual}",
        "{defaultCadence: 1h, cadences: [1h, 2h, 4h, daily, weekly, monthly, manual], defaultSchedules: [1h, daily, weekly, monthly]}",
    );
    let plugin = install(state, &manifest).await;
    let id = &plugin.manifest.id;
    let (selection, platform) = state.plugins.active_platform(id, &plugin.digest).unwrap();
    let def = platform.journal.unwrap();
    let db = open_store(state).unwrap();
    let status = || status_summary(state, &db.0, id, &selection, &def).unwrap();
    assert_eq!(
        status().schedules,
        Some(vec![Hourly1, Daily, Weekly, Monthly])
    );
    let save = |periods: Vec<JournalCadence>| {
        configure_schedules(
            &db.0,
            id,
            &selection,
            &def,
            (periods.first().copied().unwrap_or(Manual), Some(periods)),
            Some(JournalTargetKind::Provider),
            Some(target.clone()),
        )
    };
    assert!(save(vec![Hourly1, Hourly2]).is_err());
    assert!(save(vec![Manual]).is_err());
    assert!(save(vec![Daily, Daily]).is_err());
    save(vec![Daily, Monthly]).unwrap();
    assert_eq!(status().schedules, Some(vec![Daily, Monthly]));
    let window = schedule::completed(Utc::now(), Monthly, false);
    let custom = |start, end| {
        run_period(
            state.clone(),
            id.clone(),
            plugin.digest.clone(),
            None,
            Period::Custom(local_agent_core::time_window::TimeWindow { start, end }),
        )
    };
    assert!(custom(window.start, window.end).await.is_err());
    let review = slot_status(state, &db.0, id, &selection, &def, None)
        .unwrap()
        .send_review
        .unwrap();
    authorize(state, &db.0, id, &selection, &def, &review, (true, false)).unwrap();
    let run = || {
        run_period(
            state.clone(),
            id.clone(),
            plugin.digest.clone(),
            None,
            Period::Previous(Some(Monthly)),
        )
    };
    let empty = run().await.unwrap();
    assert!(empty.skipped.is_some());
    assert!(empty.selected_note.is_none());
    assert_eq!(status().note_count, 0);
    assert!(sent.try_recv().is_err());

    // A source indexed later must be eligible for a manual retry. Both ends
    // of the previous month belong in the prompt, not the new month's reply.
    let mut rows = String::new();
    for (i, (at, role, text)) in [
        (window.start, "user", "相册原先按导入时间排序"),
        (
            window.end - chrono::Duration::minutes(1),
            "assistant",
            "改用拍摄时间排序，本机已验证",
        ),
        (window.end, "assistant", "下个月才完成发布"),
    ]
    .into_iter()
    .enumerate()
    {
        let row = json!({"type":role,"sessionId":"photos","uuid":format!("u{i}"),
            "timestamp":at.to_rfc3339(),"message":{"role":role,"content":text}});
        rows.push_str(&format!("{row}\n"));
    }
    std::fs::write(project.join("photos.jsonl"), rows).unwrap();
    state.sessions.refresh().unwrap();
    let result = run().await.unwrap();
    let prompt = sent.try_recv().unwrap();
    assert!(prompt.contains("导入时间排序") && prompt.contains("拍摄时间排序"));
    assert!(!prompt.contains("下个月才完成发布"));
    let note = &result.notes[0];
    assert_eq!(note.cadence, Monthly);
    assert_eq!(
        note.date_key,
        (Utc::now()
            .with_timezone(&Local)
            .date_naive()
            .with_day(1)
            .unwrap()
            .pred_opt()
            .unwrap())
        .to_string()
    );
    assert_eq!(
        run().await.unwrap().selected_note.unwrap().note_id,
        note.note_id
    );
    assert_eq!(status().note_count, 1);
    assert!(
        custom(window.start, Utc::now() + chrono::Duration::hours(1))
            .await
            .is_err()
    );
    assert!(sent.try_recv().is_err());

    let end = window.end - chrono::Duration::minutes(1);
    let manual = custom(window.start, end).await.unwrap();
    let selected = manual.selected_note.unwrap();
    let saved = manual
        .notes
        .iter()
        .find(|n| n.note_id == selected.note_id)
        .unwrap();
    assert_eq!(saved.cadence, Manual);
    assert_eq!(saved.window_start, window.start.to_rfc3339());
    assert_eq!(saved.window_end, end.to_rfc3339());
    let prompt = sent.try_recv().unwrap();
    assert!(prompt.contains("导入时间排序"));
    assert!(!prompt.contains("拍摄时间排序") && !prompt.contains("下个月才完成发布"));
    assert_eq!(status().schedules, Some(vec![Daily, Monthly]));
    assert!(
        db.0.query_row(
            "SELECT COUNT(last_window_end) FROM ext_journal_schedules",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap()
            == 0
    );
    // Resume after sleep with no hourly schedule. The most recent day, week
    // and month must each advance once. Each interval has its own evidence.
    save(vec![Daily, Weekly, Monthly]).unwrap();
    db.0.execute(
        "UPDATE ext_journal_schedules SET enabled_at='2001-01-01T00:00:00Z' WHERE plugin_id=?1",
        [id],
    )
    .unwrap();
    let now = Utc::now();
    for cadence in [Daily, Weekly, Monthly] {
        let period = schedule::completed(now, cadence, true);
        let name = cadence.as_str();
        let row = json!({"type":"user","sessionId":name,"uuid":name,
            "timestamp":(period.end - chrono::Duration::hours(1)).to_rfc3339(),
            "message":{"role":"user","content":format!("查看相册的第一个版本 {name}")}});
        std::fs::write(project.join(format!("{name}.jsonl")), format!("{row}\n")).unwrap();
    }
    state.sessions.refresh().unwrap();
    for cadence in [Daily, Weekly, Monthly] {
        let result = run_period(
            state.clone(),
            id.clone(),
            plugin.digest.clone(),
            None,
            Period::Scheduled,
        )
        .await
        .unwrap();
        let selected = result.selected_note.unwrap();
        let saved = result
            .notes
            .iter()
            .find(|n| n.note_id == selected.note_id)
            .unwrap();
        assert_eq!(saved.cadence, cadence);
        if selected.note_id != note.note_id {
            assert!(sent.try_recv().unwrap().contains(cadence.as_str()));
        }
    }
    assert!(schedule::due(&schedule::load(&db.0, id).unwrap(), now).is_none());
    assert!(sent.try_recv().is_err());
    server.abort();
    save(vec![]).unwrap();
    assert_eq!(status().schedules, Some(vec![]));
    assert_eq!(status().cadence, Manual);
}

#[tokio::test]
async fn failed_requests_keep_authorization_and_only_the_successful_retry_is_published() {
    use axum::http::StatusCode;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let fixture = crate::domain::Fixture::new().await;
    let state = &fixture.state;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = register_receiver(state, format!("http://{}", listener.local_addr().unwrap()));
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let n = count.fetch_add(1, Ordering::SeqCst);
            async move {
                match n {
                    0 => (StatusCode::TOO_MANY_REQUESTS, "private-response"),
                    1 => (StatusCode::OK, "invalid reply"),
                    2 => (StatusCode::OK, r#"{"choices":[]}"#),
                    _ => (
                        StatusCode::OK,
                        r#"{"choices":[{"message":{"content":"整理成功"}}]}"#,
                    ),
                }
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let plugin = install(state, &JOURNAL.replace("test-journal", "retry-fixture")).await;
    let pid = &plugin.manifest.id;
    let (selection, def) = state.plugins.active_platform(pid, &plugin.digest).unwrap();
    let def = def.journal.unwrap();
    let db = open_store(state).unwrap();
    configure(
        &db.0,
        pid,
        &selection,
        &def,
        JournalCadence::Hourly1,
        Some(JournalTargetKind::Provider),
        Some(target),
    )
    .unwrap();
    let status = || slot_status(state, &db.0, pid, &selection, &def, None).unwrap();
    let run = |scheduled| {
        run_now(
            state.clone(),
            pid.clone(),
            plugin.digest.clone(),
            None,
            None,
            scheduled,
        )
    };
    let review = status().send_review.unwrap();
    let approve = || authorize(state, &db.0, pid, &selection, &def, &review, (true, true)).unwrap();
    approve();
    // The previous build could leave a sending receipt with no failure detail.
    db.0.execute(
        "INSERT INTO ext_journal_runs VALUES(?1,'old','sending','2026-01-01T00:00:00Z',NULL)",
        [pid],
    )
    .unwrap();
    db.0.execute(
        "UPDATE ext_journal_configs SET last_error='unavailable' WHERE plugin_id=?1",
        [pid],
    )
    .unwrap();
    let pending = status();
    assert!(!pending.send_authorized && pending.excerpts && pending.diagnostics);
    assert!(pending.last_error.unwrap().contains("可能重复发送"));
    assert_eq!(run(false).await.unwrap_err().code, "permission_denied");
    assert_eq!(attempts.load(Ordering::SeqCst), 0);
    approve();
    assert!(status().last_error.is_none());
    for (index, explanation) in ["HTTP 429", "无法解析", "没有返回笔记正文"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(run(index == 0).await.unwrap_err().code, "journal_failed");
        let failed = status();
        assert!(failed.send_authorized && failed.excerpts && failed.diagnostics);
        assert!(!failed.running);
        assert_eq!(failed.note_count, 0);
        let message = failed.last_error.unwrap();
        assert!(message.contains(explanation), "{message}");
        assert!(!message.contains("private-response"));
        assert_eq!(attempts.load(Ordering::SeqCst), index + 1);
    }
    run(false).await.unwrap();
    let saved = status();
    assert!(saved.send_authorized && saved.excerpts && saved.diagnostics);
    assert!(saved.last_error.is_none());
    assert_eq!(saved.note_count, 1);
    assert!(
        saved
            .selected_note
            .unwrap()
            .markdown
            .starts_with("整理成功")
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 4);
    let original = &saved.notes[0];
    let reissue = |id: String| {
        run_period(
            state.clone(),
            pid.clone(),
            plugin.digest.clone(),
            None,
            Period::FromNote(id),
        )
    };
    assert_eq!(
        reissue("unknown".into()).await.unwrap_err().code,
        "not_found"
    );
    let watermark = || {
        load_config(&db.0, pid, &selection, &def)
            .unwrap()
            .last_window_end
    };
    let before = watermark();
    let copy = reissue(original.note_id.clone()).await.unwrap();
    assert_eq!(copy.notes.len(), 2);
    assert_eq!(copy.notes[0].window_start, original.window_start);
    assert_eq!(copy.notes[0].window_end, original.window_end);
    assert!(copy.notes[0].time_label.ends_with("重整"));
    assert_ne!(copy.notes[0].relative_path, original.relative_path);
    assert_eq!(copy.notes[1].note_id, original.note_id);
    assert_eq!(copy.last_run_at, saved.last_run_at);
    assert_eq!(before, watermark());
    assert_eq!(attempts.load(Ordering::SeqCst), 5);
    assert_eq!(
        db.0.query_row(
            "SELECT count(*) FROM ext_journal_runs WHERE stage='failed'",
            [],
            |r| r.get::<_, u32>(0)
        )
        .unwrap(),
        3
    );
    server.abort();
}

#[test]
fn document_only_exposes_selected_text_and_comparable_aggregate_windows() {
    let mut notes: Vec<JournalNoteSummary> = (1..=12)
        .rev()
        .map(|i| {
            serde_json::from_value(json!({
            "noteId":format!("id-{i}"), "cadence":"1h", "title":"private-title",
            "windowStart":format!("2026-12-12T{:02}:00:00Z",i-1),
            "windowEnd":format!("2026-12-12T{i:02}:00:00Z"),
            "dateKey":"2026-12-12", "timeLabel":"time", "generatorLabel":"private-model",
            "requestCount":i,"sessionCount":i,"relativePath":"private-directory","createdAt":"time"
        })).unwrap()
        })
        .collect();
    notes[1].cadence = JournalCadence::Weekly;
    notes[2].title = "selected".into();
    notes[3].window_end = "2026-12-12T09:30:00Z".into();
    notes[4].session_count = None;
    let mut detail = JournalNoteDetail {
        image_status: None,
        note_id: notes[2].note_id.clone(),
        markdown: "selected text".into(),
        document: None,
        session_images: vec![],
        session_deliveries: vec![],
        insights: Some(JournalInsights::default()),
    };
    let plain = document_input("note", &notes[2], &detail, &notes);
    assert_eq!(
        plain,
        json!({"mode":"note","markdown":"selected text","title":"selected","timeLabel":"time"})
    );
    detail
        .session_images
        .push(local_agent_core::plugin::platform::JournalImage {
            project: "排风模型".into(),
            jpeg: "private-bytes".into(),
            kind: Some("screenshot".into()),
            time_label: Some("10:03".into()),
        });
    detail
        .session_deliveries
        .push(local_agent_core::plugin::platform::JournalDelivery {
            project: "排风模型".into(),
            kind: "html".into(),
            time_label: "10:05".into(),
            id: "private-id".into(),
            label: "private-name.html".into(),
            target: "/private-dir/private-name.html".into(),
        });
    for mode in ["note", "report"] {
        let input = document_input(mode, &notes[2], &detail, &notes);
        assert_eq!(
            input["deliveryInfo"],
            json!([{"project":"排风模型","kind":"html","timeLabel":"10:05"}])
        );
        assert!(!input.to_string().contains("private-"));
        assert_eq!(input["imageProjects"], json!(["排风模型"]));
        assert_eq!(
            input["imageInfo"],
            json!([{"kind":"screenshot","timeLabel":"10:03"}])
        );
        assert!(!input.to_string().contains("private-bytes"));
    }
    let report = document_input("report", &notes[2], &detail, &notes);
    assert!(!report.to_string().contains("private-"));
    assert_eq!(
        report["trend"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["sessionCount"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [2, 3, 4, 5, 6, 7, 10]
    );
    notes[2].session_count = None;
    assert_eq!(
        document_input("report", &notes[2], &detail, &notes)["trend"],
        json!([])
    );
}

#[tokio::test]
async fn connection_refusal_can_retry_but_lost_receipts_pause_further_sends() {
    use tokio::io::AsyncReadExt;
    let fixture = crate::domain::Fixture::new().await;
    let state = &fixture.state;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let target = register_receiver(state, format!("http://{addr}"));
    let plugin = install(
        state,
        &JOURNAL.replace("test-journal", "interruption-fixture"),
    )
    .await;
    let pid = &plugin.manifest.id;
    let (selection, def) = state.plugins.active_platform(pid, &plugin.digest).unwrap();
    let def = def.journal.unwrap();
    let db = open_store(state).unwrap();
    configure(
        &db.0,
        pid,
        &selection,
        &def,
        JournalCadence::Hourly1,
        Some(JournalTargetKind::Provider),
        Some(target),
    )
    .unwrap();
    let status = || slot_status(state, &db.0, pid, &selection, &def, None).unwrap();
    let run = || {
        run_now(
            state.clone(),
            pid.clone(),
            plugin.digest.clone(),
            None,
            None,
            false,
        )
    };
    let review = status().send_review.unwrap();
    authorize(state, &db.0, pid, &selection, &def, &review, (true, false)).unwrap();
    assert_eq!(run().await.unwrap_err().code, "journal_failed");
    let failed = status();
    assert!(failed.send_authorized && failed.excerpts);
    assert!(failed.last_error.unwrap().contains("无法连接"));

    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    let mut task = tokio::spawn(run());
    let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
        .await
        .unwrap()
        .unwrap();
    assert!(stream.read(&mut [0; 1024]).await.unwrap() > 0);
    let active = status();
    assert!(active.running && active.send_authorized && active.excerpts);
    assert!(active.last_error.is_none());
    assert_eq!(
        authorize(state, &db.0, pid, &selection, &def, &review, (false, false))
            .unwrap_err()
            .code,
        "busy"
    );
    assert_eq!(run().await.unwrap_err().code, "busy");
    drop(stream);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), &mut task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code,
        "journal_unconfirmed"
    );
    let paused = status();
    assert!(!paused.running && !paused.send_authorized && paused.excerpts && !paused.diagnostics);
    assert!(paused.last_error.unwrap().contains("连接中断"));
    assert_eq!(run().await.unwrap_err().code, "permission_denied");
    assert_eq!(status().note_count, 0);
}

#[tokio::test]
async fn metadata_only_notes_retain_project_links_in_the_saved_note_and_file() {
    let mut fixture = crate::domain::Fixture::new().await;
    let home = tempfile::tempdir().unwrap();
    let logs = home.path().join(".claude/projects/fixture");
    std::fs::create_dir_all(&logs).unwrap();
    let now = Utc::now();
    for (name, title) in [
        ("studio", "导出相册时保留原来的文件名"),
        ("studio-lite", "同步设置时保留本机的快捷键"),
    ] {
        let root = home.path().join(name);
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let cwd = root.join("src");
        std::fs::create_dir(&cwd).unwrap();
        let mut rows = String::new();
        for (i, (text, minutes)) in [(title, 90), ("private follow-up", 2)]
            .into_iter()
            .enumerate()
        {
            let row = json!({"type":"user", "cwd":cwd, "sessionId":name, "uuid":format!("{name}{i}"),
                "timestamp":(now - chrono::Duration::minutes(minutes)).to_rfc3339(),
                "message":{"role":"user","content":text}});
            rows.push_str(&format!("{row}\n"));
        }
        std::fs::write(logs.join(format!("{name}.jsonl")), rows).unwrap();
    }
    let state = &mut fixture.state;
    state.sessions = std::sync::Arc::new(local_agent_core::sessions::NativeSessions::new(
        home.path().into(),
        &["claude".into()],
    ));
    state.sessions.refresh().unwrap();
    let mut scope = Scope::capture(state).unwrap();
    let sample = &state.sessions.query(SessionQuery::default()).unwrap().items[0];
    assert!(journal_project(sample, &scope).is_some());
    scope.hidden.push(sample.project_id.clone().unwrap());
    assert!(journal_project(sample, &scope).is_none());
    let visible = collect_observed_sessions(
        state,
        now - chrono::Duration::hours(1),
        now,
        &scope,
        true,
        false,
    )
    .unwrap();
    assert_eq!(visible.len(), 1);
    assert!(!visible.iter().any(|s| s.id == sample.id));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = register_receiver(state, format!("http://{}", listener.local_addr().unwrap()));
    let (tx, mut received) = tokio::sync::mpsc::channel(2);
    let router = Router::new().route("/v1/chat/completions",post(move |Json(body): Json<Value>| async move {
        tx.send(body["messages"][1]["content"].as_str().unwrap().to_owned()).await.unwrap();
        Json(json!({"choices":[{"message":{"content":"**Studio-Lite** 同步设置时，本机快捷键要保留。"}}]}))
    }));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let plugin = install(state, &JOURNAL.replace("test-journal", "project-notes")).await;
    let pid = &plugin.manifest.id;
    let (selection, def) = state.plugins.active_platform(pid, &plugin.digest).unwrap();
    let def = def.journal.unwrap();
    let db = open_store(state).unwrap();
    configure(
        &db.0,
        pid,
        &selection,
        &def,
        JournalCadence::Hourly1,
        Some(JournalTargetKind::Provider),
        Some(target),
    )
    .unwrap();
    let review = slot_status(state, &db.0, pid, &selection, &def, None)
        .unwrap()
        .send_review
        .unwrap();
    authorize(state, &db.0, pid, &selection, &def, &review, (false, false)).unwrap();
    let result = run_now(state.clone(), pid.clone(), plugin.digest, None, None, false)
        .await
        .unwrap();
    let request = received.try_recv().unwrap();
    assert!(received.try_recv().is_err());
    server.abort();
    assert!(!request.contains("private follow-up"));
    assert!(!request.contains(home.path().to_str().unwrap()));
    let records = request.split_once("\n---\n").unwrap().1;
    let rows: Vec<Value> = records
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row["延续之前的会话"] == true));
    assert_eq!(rows[0]["项目"], "studio");
    assert_eq!(rows[1]["项目"], "studio-lite");
    let note = result.selected_note.unwrap().markdown;
    assert!(note.starts_with("**Studio-Lite** 同步设置时"));
    assert!(note.contains("**studio** · 相关会话「导出相册时保留原来的文件名」"));
    assert_eq!(note.matches("相关会话").count(), 1);
    let file = default_dir(state, pid).join(&result.notes[0].relative_path);
    assert!(std::fs::read_to_string(file).unwrap().contains(&note));
}

#[tokio::test]
async fn scheduled_and_manual_excerpts_and_unsent_revocation_use_the_same_window() {
    let fixture = crate::domain::Fixture::new().await;
    let state = &fixture.state;
    let transcript = state
        .sessions
        .home()
        .join(".claude/projects/fixture/fixture.jsonl");
    let current = std::fs::read_to_string(&transcript).unwrap();
    let mut prefix = String::new();
    for (text, at) in [
        (
            "outside-payload",
            Some(Utc::now() - chrono::Duration::hours(3)),
        ),
        ("undated-payload", None),
    ] {
        let mut row = json!({"type":"assistant","sessionId":"activity-fixture","uuid":text,"message":{"id":text,"content":[{"type":"text","text":text}]}});
        if let Some(at) = at {
            row["timestamp"] = json!(at.to_rfc3339());
        }
        prefix.push_str(&format!("{row}\n"));
    }
    std::fs::write(transcript, prefix + &current).unwrap();
    state.sessions.refresh().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut receiver) = tokio::sync::mpsc::channel(4);
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| async move {
            tx.send(body.to_string()).await.unwrap();
            Json(json!({"choices":[{"message":{"content":"local summary"}}]}))
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let target = register_receiver(state, endpoint);
    let plugin = install(state, &JOURNAL.replace("test-journal", "window-fixture")).await;
    let pid = &plugin.manifest.id;
    let (selection, def) = state.plugins.active_platform(pid, &plugin.digest).unwrap();
    let def = def.journal.unwrap();
    let db = open_store(state).unwrap();
    configure(
        &db.0,
        pid,
        &selection,
        &def,
        JournalCadence::Hourly1,
        Some(JournalTargetKind::Provider),
        Some(target.clone()),
    )
    .unwrap();
    let review = slot_status(state, &db.0, pid, &selection, &def, None)
        .unwrap()
        .send_review
        .unwrap();
    authorize(state, &db.0, pid, &selection, &def, &review, (true, false)).unwrap();
    for scheduled in [true, false] {
        run_now(
            state.clone(),
            pid.clone(),
            plugin.digest.clone(),
            Some(PlatformStore::revision(&db.0, pid, selection.revision).unwrap()),
            None,
            scheduled,
        )
        .await
        .unwrap();
        let body = receiver.try_recv().unwrap();
        assert!(body.contains("owned reply"));
        assert!(!body.contains("outside-payload"));
        assert!(!body.contains("undated-payload"));
    }

    // Revoke after collection. Exercise the actual last check in call_provider
    // with the very same recipient, even after the source is enabled again.
    let scope = Scope::capture(state).unwrap();
    let end = Utc::now();
    let lease = RunLease {
        scheduled: None,
        plugin: pid.clone(),
        revision: PlatformStore::revision(&db.0, pid, selection.revision).unwrap(),
        authorization: scope.journal_access.clone(),
        approved: consent(&db.0, pid, &selection).unwrap(),
        config: load_config(&db.0, pid, &selection, &def).unwrap(),
        selection,
        note_id: "unsent".into(),
        end,
    };
    let window = collect_gateway_window(
        state,
        end - chrono::Duration::hours(1),
        end,
        JournalCadence::Hourly1,
        &scope,
        lease.approved.as_ref(),
        None,
    )
    .unwrap();
    let prompt = window.prompt.unwrap().text;
    let provider = resolve_provider_for_target(state, JournalTargetKind::Provider, &target)
        .unwrap()
        .0;
    lease.ensure(state, &db.0).unwrap();
    state.sessions.set_enabled("claude", false).unwrap();
    assert!(lease.ensure(state, &db.0).is_err());
    state.sessions.set_enabled("claude", true).unwrap();
    assert!(
        call_provider(state, &provider, &prompt, &lease)
            .await
            .is_err()
    );
    assert!(receiver.try_recv().is_err());
    assert_eq!(note_count(&db.0, pid).unwrap(), 2);
    assert_eq!(
        db.0.query_row(
            "SELECT count(*) FROM ext_journal_runs WHERE note_id='unsent'",
            [],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    server.abort();
}
