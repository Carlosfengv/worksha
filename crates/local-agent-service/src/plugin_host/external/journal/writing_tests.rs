use super::*;

fn start() -> DateTime<Utc> {
    parse_rfc3339_utc(Some("2026-10-01T00:00:00Z")).unwrap()
}

#[tokio::test]
async fn notes_use_the_end_of_long_conversations_only_with_excerpt_consent() {
    let mut fixture = crate::domain::Fixture::new().await;
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join(".claude/projects/photos");
    std::fs::create_dir_all(&project).unwrap();
    let rows: String = (0..215)
        .map(|i| {
            let text = match i {
                0 => "按拍摄时间给照片排序",
                197 => "没有日期的放最后",
                213 => "再看看没有拍摄时间的照片怎么排",
                214 => "下一次整理才可见",
                _ => "中间步骤",
            };
            let role = if (198..206).contains(&i) {
                "assistant"
            } else {
                "user"
            };
            let row = json!({
                "type":role, "sessionId":"long", "uuid":format!("u{i}"),
                "timestamp":(start() + chrono::Duration::seconds(i)).to_rfc3339(),
                "message":{"role":role,"content":text}
            });
            format!("{row}\n")
        })
        .collect();
    std::fs::write(project.join("photos.jsonl"), rows).unwrap();
    let state = &mut fixture.state;
    state.sessions = std::sync::Arc::new(local_agent_core::sessions::NativeSessions::new(
        home.path().into(),
        &["claude".into()],
    ));
    state.sessions.refresh().unwrap();
    let scope = Scope::capture(state).unwrap();
    let collect = |excerpts, template| {
        collect_gateway_window(
            state,
            start(),
            start() + chrono::Duration::hours(1),
            JournalCadence::Hourly1,
            &scope,
            Some(&Consent {
                target: "offline".into(),
                excerpts,
                diagnostics: false,
            }),
            template,
        )
        .unwrap()
    };

    let title_only = collect(false, None);
    assert_eq!((title_only.request_count, title_only.session_count), (0, 1));
    let prompt = title_only.prompt.unwrap().text;
    assert!(prompt.contains("按拍摄时间给照片排序"));
    assert!(!prompt.contains("对话摘录"));
    assert!(!prompt.contains("中间步骤"));
    assert!(!prompt.contains("Token"));
    assert!(!prompt.contains("工具调用"));

    let with_body = collect(true, None).prompt.unwrap().text;
    assert!(with_body.contains("再看看没有拍摄时间的照片怎么排"));
    assert_eq!(with_body.matches("用户：").count(), 6);
    let id = &state.sessions.query(SessionQuery::default()).unwrap().items[0].id;
    let excerpt = extract_conversation_highlights(
        state,
        id,
        start() + chrono::Duration::seconds(213),
        start() + chrono::Duration::seconds(214),
    );
    assert_eq!(excerpt, ["用户：再看看没有拍摄时间的照片怎么排"]);
    let updates = extract_conversation_highlights(
        state,
        id,
        start() + chrono::Duration::seconds(197),
        start() + chrono::Duration::seconds(206),
    );
    assert_eq!(updates.len(), 6);
    assert_eq!(updates[0], "用户：没有日期的放最后");
    assert!(updates[1..].iter().all(|entry| entry == "助手：中间步骤"));

    let compact = collect(false, Some("<!-- journal:compact -->\n给明天的自己留句话"))
        .prompt
        .unwrap()
        .text;
    assert!(compact.starts_with("给明天的自己留句话\n\n整理周期为最近 1 小时"));
    assert!(compact.contains("按拍摄时间给照片排序"));
    assert!(!compact.contains("对话摘录"));
    assert!(!compact.contains("网关累计 Token"));

    let custom = collect(false, Some("只列统计")).prompt.unwrap().text;
    assert!(custom.starts_with("只列统计\n\n---\n\n"));
    assert!(custom.contains("已观测活跃会话 1 个"));
    assert!(custom.contains("网关累计 Token"));
    assert!(!custom.contains("中间步骤"));
}

#[test]
fn request_retries_and_automated_reviews_do_not_become_separate_accomplishments() {
    let request = ModelObservation {
        id: "one".into(),
        started_at: start().to_rfc3339(),
        session_id: Some("album".into()),
        status: "success".into(),
        model: Some("unrelated-model".into()),
        ..Default::default()
    };
    let rows = [
        request.clone(),
        ModelObservation {
            id: "two".into(),
            ..request.clone()
        },
        ModelObservation {
            id: "check".into(),
            agent_id: "codex-desktop".into(),
            session_id: Some("review".into()),
            ..request
        },
    ];
    let titles = BTreeMap::from([
        ("album".into(), "调整相册".into()),
        ("review".into(), "Guardian review".into()),
    ]);
    let text = "没写日期的照片放最后\n---\n附件";
    let snippets = BTreeMap::from([
        ("one".into(), text.into()),
        ("two".into(), text.into()),
        ("check".into(), "例行放行".into()),
    ]);
    for cadence in [
        JournalCadence::Hourly2,
        JournalCadence::Hourly4,
        JournalCadence::Daily,
        JournalCadence::Weekly,
    ] {
        let prompt = writing::prompt(
            &writing::instructions(cadence, None).unwrap(),
            start()..start() + chrono::Duration::seconds(cadence.window_seconds()),
            false,
            &[],
            &rows,
            &titles,
            &snippets,
        )
        .unwrap();
        let (instruction, records) = prompt.text.split_once("\n---\n").unwrap();
        assert!(instruction.contains(match cadence {
            JournalCadence::Daily => "日报",
            JournalCadence::Weekly => "周报",
            _ => "短笔记",
        }));
        assert!(instruction.contains("## 项目原名 · 具体主题"));
        assert!(instruction.contains("## 相册 · 没有拍摄日期的照片\n\n"));
        assert!(instruction.contains("\n\n- 关掉相册再打开"));
        assert!(!instruction.contains("## 今日工作"));
        assert!(!records.contains("没有拍摄日期的照片"));
        let record: Value = serde_json::from_str(records).unwrap();
        assert_eq!(record["标题"], "调整相册");
        assert_eq!(record["用户请求"], text);
        assert!(!records.contains("success"));
        assert!(!records.contains("unrelated-model"));
    }
}

#[test]
fn project_references_require_opt_in_and_never_replay_excerpts_as_titles() {
    let sessions = [ObservedSessionItem {
        events: JournalEvents::default(),
        id: "album-1".into(),
        continued: true,
        title: "同步设置\n![链接](https://example.test)".into(),
        project: Some("photos".into()),
        source_label: "claude".into(),
        updated_at: start(),
        highlights: vec!["用户：对话中的私密细节".into()],
        model: None,
        input_tokens: None,
        output_tokens: None,
        message_count: 0,
        tool_calls: 0,
    }];
    let prepare = |template| {
        writing::prompt(
            &writing::instructions(JournalCadence::Daily, template).unwrap(),
            start()..start() + chrono::Duration::hours(1),
            false,
            &sessions,
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .unwrap()
    };
    let compact = prepare(Some("<!-- journal:compact -->\n只写一句"));
    assert_eq!(compact.finish("一句。".into()), "一句。");
    let projects = prepare(Some(
        "<!-- journal:compact -->\n<!-- journal:projects -->\n按项目写",
    ));
    assert!(
        projects
            .text
            .starts_with("按项目写\n\n整理周期为每日活动日报")
    );
    let result = projects.finish("在看同步。".into());
    assert!(result.contains("**photos**"));
    assert!(!result.contains("私密细节"));
    assert!(!result.contains("![链接]"));
    assert!(!result.contains("同步设置\n"));
    let already_named = "**Photos** 要同步哪些设置？";
    assert_eq!(
        prepare(None).finish(already_named.to_string()),
        already_named
    );
    let full = "x".repeat(MAX_NOTE_BYTES);
    assert_eq!(prepare(None).finish(full.clone()), full);
}

#[test]
fn repeated_titles_cannot_crowd_out_a_recent_result_or_merge_projects() {
    let mut sessions: Vec<_> = (0..100)
        .map(|i| ObservedSessionItem {
            id: i.to_string(),
            events: JournalEvents::default(),
            continued: false,
            title: "整理照片".into(),
            project: Some(if i == 95 { "旅行" } else { "家庭" }.into()),
            source_label: "claude".into(),
            updated_at: start() + chrono::Duration::seconds(i),
            highlights: vec![],
            model: None,
            input_tokens: None,
            output_tokens: None,
            message_count: 0,
            tool_calls: 0,
        })
        .collect();
    let note = |items: &[ObservedSessionItem]| {
        writing::prompt(
            &writing::instructions(JournalCadence::Weekly, None).unwrap(),
            start()..start() + chrono::Duration::days(7),
            false,
            items,
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .unwrap()
    };
    let compact = note(&sessions);
    assert_eq!(compact.text.matches("整理照片").count(), 2);
    let rows = [95, 99].map(|i| ModelObservation {
        id: format!("request-{i}"),
        session_id: Some(i.to_string()),
        started_at: start().to_rfc3339(),
        ..Default::default()
    });
    let linked = writing::prompt(
        &writing::instructions(JournalCadence::Hourly1, None).unwrap(),
        start()..start() + chrono::Duration::hours(1),
        false,
        &sessions,
        &rows,
        &BTreeMap::from([
            ("95".into(), "整理照片".into()),
            ("99".into(), "整理照片".into()),
        ]),
        &BTreeMap::from([
            ("request-95".into(), "按日期排序".into()),
            ("request-99".into(), "按日期排序".into()),
        ]),
    )
    .unwrap();
    let by_project = linked
        .text
        .split_once("\n---\n")
        .unwrap()
        .1
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(by_project.len(), 4);
    for pair in by_project.chunks_exact(2) {
        assert_eq!(pair[0]["项目"], pair[1]["项目"]);
        assert_eq!(pair[1]["用户请求"], "按日期排序");
    }
    assert_ne!(by_project[0]["项目"], by_project[2]["项目"]);
    for session in &mut sessions {
        session.highlights = vec!["相".repeat(180); 6];
    }
    sessions.last_mut().unwrap().highlights = vec!["助手：缺日期的照片现在排在最后。".into()];
    let prompt = note(&sessions);
    let (instruction, records) = prompt.text.split_once("\n---\n").unwrap();
    assert!(records.contains("旅行"));
    assert!(instruction.contains("只覆盖部分记录"));
    assert!(records.len() <= MAX_CONTEXT_BYTES);
    assert!(records.contains("缺日期的照片现在排在最后"));
    assert!(
        records
            .lines()
            .all(|line| serde_json::from_str::<Value>(line).is_ok())
    );
}

#[test]
fn empty_and_metadata_only_windows_need_no_model_and_do_not_claim_inactivity() {
    let window = start()..start() + chrono::Duration::hours(1);
    assert!(
        writing::prompt(
            &writing::instructions(JournalCadence::Hourly1, None).unwrap(),
            window.clone(),
            false,
            &[],
            &[ModelObservation::default()],
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .is_none()
    );
    let empty = writing::local_note(window.clone(), false, false);
    assert!(empty.contains("没有记录到活动"));
    assert!(!empty.contains("网关"));
    assert!(writing::local_note(window.clone(), false, true).contains("无法确认"));
    assert!(writing::local_note(window, true, false).contains("有活动"));
}
