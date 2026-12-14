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
    let decision = "因为导入日期会误导排序，决定把无日期的照片放在末尾。";
    let details = format!("{}{}{}", "检查".repeat(85), decision, "补充".repeat(60));
    let rows: String = (0..215)
        .map(|i| {
            let text = match i {
                0 => "按拍摄时间给照片排序",
                195 => details.as_str(),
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
    assert!(!prompt.contains(decision));
    assert!(!prompt.contains("中间步骤"));
    assert!(!prompt.contains("Token"));
    assert!(!prompt.contains("工具调用"));

    let with_body = collect(true, None).prompt.unwrap().text;
    assert!(with_body.contains("再看看没有拍摄时间的照片怎么排"));
    assert_eq!(with_body.matches("用户：").count(), 6);
    assert!(with_body.contains(decision));
    let compact_with_body = collect(
        true,
        Some("<!-- journal:compact -->\n<!-- journal:projects -->\n按项目整理"),
    )
    .prompt
    .unwrap()
    .text;
    assert!(compact_with_body.contains(decision));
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
fn excerpts_preserve_bounded_change_evidence_and_order_across_followups() {
    use excerpts::Excerpt;
    let earlier = format!(
        "一开始每次请求都写磁盘。{}因为断网会丢稿，决定保留本地草稿，代价是多占空间。{}还未上线。",
        "过程".repeat(95),
        "检查".repeat(80)
    );
    let mut items = vec![
        Excerpt::new("用户", false, "离线怎么保存？"),
        Excerpt::new("助手", false, &earlier),
    ];
    for _ in 0..9 {
        items.push(Excerpt::new("用户", false, "还有进展吗？"));
    }
    items.extend([
        Excerpt::new("助手", true, "因为有冲突，决定先试临时方案。"),
        Excerpt::new("助手", false, "已经验证飞行模式。"),
        Excerpt::new("用户", false, "先不做跨设备同步。"),
        Excerpt::new("助手", true, "我在核对。"),
    ]);
    let selected = excerpts::select(items);
    assert_eq!(selected.len(), 6);
    assert_eq!(selected[0], "用户：离线怎么保存？");
    assert!(selected[1].starts_with("助手：一开始"));
    assert!(selected[1].contains("因为断网会丢稿，决定保留本地草稿，代价是多占空间。"));
    assert!(selected[1].ends_with("还未上线。"));
    assert!(selected[1].chars().count() <= 183);
    assert_eq!(selected[3], "助手：已经验证飞行模式。");
    assert_eq!(selected[4], "用户：先不做跨设备同步。");
    assert_eq!(selected[5], "助手：我在核对。");
    assert!(!selected.join("").contains("临时方案"));
}

#[test]
fn short_or_unrelated_excerpts_keep_their_text_and_long_changes_do_not_overlap() {
    use excerpts::Excerpt;
    let one = |text: &str| excerpts::select(vec![Excerpt::new("助手", false, text)]).remove(0);
    assert_eq!(one(" 还在比较，\n没决定。 "), "助手：还在比较， 没决定。");
    let plain = "方".repeat(200);
    assert_eq!(
        one(&plain),
        format!("助手：{}…{}", "方".repeat(119), "方".repeat(60))
    );
    for at in [1, 48, 61, 83, 132, 193] {
        for length in [181_usize, 235, 490] {
            let change = "缓存从 5 s 改为 3 s";
            let input = format!(
                "{}{}{}",
                "🟦".repeat(at),
                change,
                "验".repeat(length.saturating_sub(at + change.chars().count()))
            );
            let body = one(&input);
            assert!(body.chars().count() <= 183);
            assert_eq!(body.matches(change).count(), 1, "{body}");
        }
    }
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
        assert!(instruction.contains("当时的问题、具体改动和能确认的结果"));
        assert!(instruction.contains("提问或计划不等于完成"));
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
        counts: JournalCounts::Native {
            messages: 0,
            tools: 0,
        },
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
            counts: JournalCounts::Native {
                messages: 0,
                tools: 0,
            },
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

#[tokio::test]
async fn codex_excerpts_keep_the_actual_request_and_final_result_without_the_attachment_envelope() {
    let mut fixture = crate::domain::Fixture::new().await;
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("排风模型");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    let directory = home.path().join(".codex/sessions/2026/10/01");
    std::fs::create_dir_all(&directory).unwrap();
    let rows = [
        json!({"type":"session_meta","payload":{"cwd":project,"id":"drawer"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# Files mentioned by the user:\n## ref.png: /private/ref.png\n## My request:\n把抽屉上的斜槽往下移，留出一块白面"}]}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":[{"text":"我会先量一下尺寸。![过程图](draft.png)"}]}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":[{"text":"我会先核对工具。"}]}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"text":"把手别动\n![参考图](reference.png)"}]}}),
        json!({"type":"event_msg","payload":{"type":"image_generation_end","saved_path":project.join("failed.png"),"status":"failed"}}),
        json!({"type":"event_msg","payload":{"type":"image_generation_end","saved_path":project.join("render.png"),"status":"completed"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"text":format!("改好了，把手没动。{}\n![新预览](result.png)\n![输入图](/private/ref.png)\n![之前的图](reference.png)\n![网上的图](https://example.org/x.png)\n还没实际打印。", "过程".repeat(120))}]}}),
    ];
    let mut transcript = String::new();
    for (index, mut row) in rows.into_iter().enumerate() {
        row["timestamp"] = json!((start() + chrono::Duration::seconds(index as i64)).to_rfc3339());
        transcript.push_str(&format!("{row}\n"));
    }
    std::fs::write(directory.join("rollout-drawer.jsonl"), transcript).unwrap();
    let state = &mut fixture.state;
    state.sessions = std::sync::Arc::new(local_agent_core::sessions::NativeSessions::new(
        home.path().into(),
        &["codex".into()],
    ));
    state.sessions.refresh().unwrap();
    let end = start() + chrono::Duration::minutes(1);
    let items = state
        .sessions
        .journal_window(&BTreeSet::from(["codex".to_string()]), start()..end, 10)
        .unwrap();
    assert_eq!(items.len(), 1);
    let session = &items[0];
    let images: Vec<_> = session
        .output_images
        .iter()
        .map(|i| i.path.clone())
        .collect();
    assert_eq!(
        images,
        [project.join("result.png"), project.join("render.png")]
    );
    let before_output = state
        .sessions
        .journal_window(
            &BTreeSet::from(["codex".to_string()]),
            start()..start() + chrono::Duration::seconds(6),
            10,
        )
        .unwrap();
    assert!(before_output[0].output_images.is_empty());
    let highlights = extract_conversation_highlights(state, &session.summary.id, start(), end);
    assert_eq!(highlights.len(), 3);
    assert_eq!(highlights[0], "用户：把抽屉上的斜槽往下移，留出一块白面");
    assert_eq!(highlights[1], "用户：把手别动");
    assert!(highlights[2].starts_with("助手：改好了，把手没动。"));
    assert!(highlights[2].ends_with("还没实际打印。"));
    assert!(!highlights.join("").contains(".png"));
}

#[tokio::test]
async fn screenshot_tools_require_completed_calls_and_skip_reference_inputs() {
    use local_agent_core::sessions::{NativeSessions, OutputKind};
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("排风模型");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    let directory = home.path().join(".codex/sessions/2026/10/01");
    std::fs::create_dir_all(&directory).unwrap();
    let mut rows = vec![
        json!({"type":"session_meta","payload":{"cwd":project,"id":"stages"}}),
        json!({"type":"event_msg","payload":{"type":"user_message","local_images":[project.join("input.png")]}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"text":"生成抽屉的预览图"}]}}),
    ];
    for (id, status, filename) in [
        ("ok", "completed", "screen.png"),
        ("failed", "failed", "failed.png"),
        ("cancel", "cancelled", "cancelled.png"),
        ("input", "completed", "input.png"),
        ("parent", "completed", "../other.png"),
    ] {
        rows.push(json!({"type":"event_msg","payload":{"type":"item_completed","item":{
            "type":"McpToolCall","id":id,"server":"playwright","tool":"browser_take_screenshot",
            "arguments":{"filename":filename},"status":status,"result":{"isError":status=="failed"}
        }}}));
    }
    rows.extend([
        json!({"type":"response_item","payload":{"type":"function_call","name":"take_screenshot","call_id":"no-receipt","arguments":"{\"filePath\":\"missing.png\"}"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"no-receipt","output":"unverified"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer",
            "content":[{"text":"[旧版截图](old.png) [新版截图](new.png) [下载模型](drawer.stl) [切片](drawer.3mf) ![输入图](input.png) ![图标](icon.png)"}]}}),
    ]);
    let mut data = String::new();
    for (n, mut row) in rows.into_iter().enumerate() {
        row["timestamp"] = json!((start() + chrono::Duration::seconds(n as i64)).to_rfc3339());
        data.push_str(&format!("{row}\n"));
    }
    std::fs::write(directory.join("rollout-stage.jsonl"), data).unwrap();
    let sessions = NativeSessions::new(home.path().into(), &["codex".into()]);
    sessions.refresh().unwrap();
    let items = sessions
        .journal_window(
            &BTreeSet::from(["codex".into()]),
            start()..start() + chrono::Duration::minutes(5),
            5,
        )
        .unwrap();
    let files: Vec<_> = items[0]
        .output_images
        .iter()
        .map(|i| (i.path.file_name().unwrap().to_str().unwrap(), i.kind))
        .collect();
    assert_eq!(
        files,
        [
            ("new.png", OutputKind::Screenshot),
            ("screen.png", OutputKind::Screenshot),
            ("drawer.stl", OutputKind::Model),
            ("drawer.3mf", OutputKind::Model),
            ("icon.png", OutputKind::Image)
        ]
    );
}
