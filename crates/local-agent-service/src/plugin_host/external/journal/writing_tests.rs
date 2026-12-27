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
    // Preserve the latest actual reply even when the tail is all questions.
    assert_eq!(with_body.matches("用户：").count(), 5);
    assert_eq!(with_body.matches("助手：中间步骤").count(), 1);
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
        &[],
        false,
    );
    assert_eq!(excerpt, ["用户：再看看没有拍摄时间的照片怎么排"]);
    let updates = extract_conversation_highlights(
        state,
        id,
        start() + chrono::Duration::seconds(197),
        start() + chrono::Duration::seconds(206),
        &[],
        false,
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
fn short_closing_proposals_do_not_lose_their_qualifier() {
    let proposal = "下一步建议增加移动端离线编辑，这样在地铁里也能改完所有照片，等到网络恢复时再自动上传，并且可以在电脑上继续调整分类，不用重新打开网页。还可以考虑缩略图和原图分开保存，减少弱网下使用的流量。具体做法需要先确认。";
    assert!(proposal.chars().count() > 90);
    let text = format!("已完成网页端相册。{}{proposal}", "检查".repeat(90));
    let summary = excerpts::select(vec![excerpts::Excerpt::new("助手", false, &text)]);
    assert!(summary[0].contains(proposal));
    assert!(summary[0].starts_with("助手：已完成网页端相册。"));
    assert!(summary[0].chars().count() <= 183);
}

#[test]
fn long_replies_keep_change_rows_and_commit_subjects_inside_the_existing_budget() {
    let render = |raw: &str| {
        let text = local_agent_core::sessions::journal_text(raw);
        let excerpt =
            excerpts::select(vec![excerpts::Excerpt::new("助手", false, &text)]).remove(0);
        assert!(excerpt.chars().count() <= 183, "{excerpt}");
        excerpt
    };
    let table = format!(
        "已交付[新旧对比](file:///private/index.html)。{}\n\n\
         | 模式 | 得分 |\n|---|---|\n| 列表 | 2/2 |\n\n\
         ## 两轮对比\n\n| 验收项 | 上轮 | 本轮 |\n|---|---:|---:|\n\
         | 组件正文 | 5/8 | **8/8** |\n| 整页可用 | 1/8 | **8/8** |\n\n{}只在本机更新，尚未部署。",
        "核对".repeat(80),
        "检查".repeat(80)
    );
    let summary = render(&table);
    for value in [
        "新旧对比",
        "验收项|上轮|本轮",
        "组件正文|5/8|8/8",
        "整页可用|1/8|8/8",
        "尚未部署",
    ] {
        assert!(summary.contains(value), "{summary}");
    }
    assert!(!summary.contains("private"));
    let mut commits = format!(
        "已将 7 个提交合入主线，保留了原来的拆分。{}\n\n| Commit | 内容 |\n|---|---|\n",
        "过程".repeat(90)
    );
    for i in 0..7 {
        commits.push_str(&format!(
            "| [abcdef{i}](https://github.com/a/b/commit/abcdef{i}) | 第{i}项功能 |\n"
        ));
    }
    commits.push_str(&format!("\n{}合入后的检查刚触发。", "检查".repeat(60)));
    let summary = render(&commits);
    assert_eq!(summary.matches("项功能").count(), 7, "{summary}");
    assert!(summary.contains("合入后的检查刚触发") && !summary.contains("abcdef"));
    let limits = format!(
        "已修改。{}\n|项目|之前|之后|\n|---|---|---|\n|延时|50 ms|15%（10 到 50 ms）|\n|说明|超长字段{}|不能拼接|\n\n还未启用。",
        "核对".repeat(80),
        "字".repeat(180)
    );
    let summary = render(&limits);
    assert!(summary.contains("延时|50 ms|15%（10 到 50 ms）") && summary.ends_with("还未启用。"));
    assert!(!summary.contains("超长字段"));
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
            start()..start() + chrono::Duration::seconds(cadence.fixed_seconds().unwrap()),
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
        assert!(instruction.contains("先写记录中的项目名称"));
        assert!(!instruction.contains("## 项目原名"));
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
    let legacy = "<!-- journal:compact -->\n<!-- journal:projects -->\n<!-- journal:timeline -->\n写一篇笔记\n\n语气示例，不要套用其中事实：\n\n## 相册 · 翻旧照片不用等原图了";
    for (body, truncated) in [
        ("## 相册 · 翻旧照片不用等原图了\n\n实际项目 photos", false),
        (
            "## photos · 保存\n\n### 项目原名 · 一眼能懂的变化或结果",
            false,
        ),
        ("## photos · 只生成了半段", true),
    ] {
        let prompt = prepare(Some(legacy));
        assert!(!prompt.text.contains("翻旧照片"));
        let (note, fallback) = prompt.review(body.into(), truncated);
        assert!(fallback);
        assert!(note.contains("## photos") && note.contains("同步设置"));
        assert!(!note.contains("私密细节") && !note.contains("![链接]"));
        assert!(!note.contains("相册") && !note.contains("项目原名") && !note.contains("半段"));
    }
    let valid = "## photos · 同步设置\n\n相册列表已测试。";
    assert_eq!(
        prepare(Some(legacy)).review(valid.into(), false),
        (valid.into(), false)
    );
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
    let scope = Scope::capture(state).unwrap();
    let records = |until| {
        let result =
            collect_observed_sessions(state, start(), until, &scope, false, false).unwrap();
        assert!(result[0].highlights.is_empty());
        writing::event_labels(&result[0])
    };
    let failed = records(start() + chrono::Duration::seconds(6));
    assert!(!failed.iter().any(|item| item.contains("图")));
    assert!(records(end).contains(&"有图片生成成功记录"));
    assert!(records(end).contains(&"回复附有图片或预览链接"));
    let highlights = extract_conversation_highlights(
        state,
        &session.summary.id,
        start(),
        end,
        &session
            .output_images
            .iter()
            .map(|item| item.at)
            .collect::<Vec<_>>(),
        false,
    );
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
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary",
            "content":[{"text":"![处理中](stage.png) [计划查看](planned.png) ![参考图](reference.png)"}]}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer",
            "content":[{"text":"[旧版截图](old.png) [新版截图](new.png) [下载模型](drawer.stl) [切片](drawer.3mf) ![输入图](input.png) ![图标](icon.png) ![四款设计方案](options.png) ![正式版](final.png)"}]}}),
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
            ("options.png", OutputKind::Design),
            ("new.png", OutputKind::Screenshot),
            ("screen.png", OutputKind::Screenshot),
            ("final.png", OutputKind::Preview),
            ("drawer.stl", OutputKind::Model),
            ("drawer.3mf", OutputKind::Model),
            ("icon.png", OutputKind::Image),
            ("stage.png", OutputKind::Progress)
        ]
    );
}

#[tokio::test]
async fn busy_window_retains_a_design_and_the_next_choice_without_disclosing_attachments() {
    let mut fixture = crate::domain::Fixture::new().await;
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("画册");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    let folder = home.path().join(".codex/sessions/2026/10/01");
    std::fs::create_dir_all(&folder).unwrap();
    let transcript = |id: &str, offset: i64, messages: Vec<(&str, &str)>| {
        let mut rows = vec![json!({"type":"session_meta","payload":{"cwd":project,"id":id}})];
        for (role, text) in messages {
            rows.push(
                json!({"type":"response_item","payload":{"type":"message","role":role,
                "content":[{"type":"text","text":text}]}}),
            );
        }
        let mut data = String::new();
        for (i, mut row) in rows.into_iter().enumerate() {
            row["timestamp"] =
                json!((start() + chrono::Duration::seconds(offset + i as i64)).to_rfc3339());
            data.push_str(&format!("{row}\n"));
        }
        std::fs::write(folder.join(format!("rollout-{id}.jsonl")), data).unwrap();
    };
    let board = format!(
        "这里是四款封面。\n\n![私密图注 设计方案](private-board.png)\n\n\
         | 方案 | 外观 |\n|---|---|\n| 01 海边 | {} |\n| **04 夜车** | 夜空上留白，标题能看清 |\n\n{}还没换上书架。",
        "蓝色渐变".repeat(45),
        "后续说明".repeat(40)
    );
    let mut conversation = vec![
        ("user", "试几款封面"),
        ("assistant", board.as_str()),
        ("user", "用 **04 夜车** 这版"),
    ];
    for _ in 0..8 {
        conversation.extend([("user", "页码呢？"), ("assistant", "还在核对。")]);
    }
    transcript("cover", 0, conversation);
    transcript(
        "publish",
        24,
        vec![
            ("user", "导出封面"),
            (
                "assistant",
                "排版文件已导出，还没印刷。\n\n![正式版](private-final.png)",
            ),
        ],
    );
    // Both deliveries are older than the twelve most recent sessions, and
    // the newer one must not displace the design in the same project.
    for i in 0..26 {
        transcript(
            &format!("later-{i}"),
            30 + i,
            vec![("user", "校对文字"), ("assistant", "校对中。")],
        );
    }
    let state = &mut fixture.state;
    state.sessions = std::sync::Arc::new(local_agent_core::sessions::NativeSessions::new(
        home.path().into(),
        &["codex".into()],
    ));
    state.sessions.refresh().unwrap();
    let end = start() + chrono::Duration::minutes(1);
    let mut scope = Scope::capture(state).unwrap();
    let collect = |scope: &Scope, excerpts| {
        let sessions =
            collect_observed_sessions(state, start(), end, scope, excerpts, false).unwrap();
        assert_eq!(sessions.len(), 28);
        assert_eq!(
            sessions.iter().filter(|s| !s.highlights.is_empty()).count(),
            if excerpts { 12 } else { 0 }
        );
        writing::prompt(
            &writing::instructions(JournalCadence::Hourly1, None).unwrap(),
            start()..end,
            false,
            &sessions,
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .unwrap()
        .text
    };
    let short = collect(&scope, false);
    assert!(short.contains("回复附有图片或预览链接"));
    assert!(!short.contains("夜车") && !short.contains("对话摘录"));
    let full = collect(&scope, true);
    assert!(full.contains("排版文件已导出，还没印刷"));
    assert!(!short.contains("排版文件") && !full.contains("private-final"));
    for text in [&short, &full] {
        for excluded in ["私密图注", "private-board", "有图片生成成功记录", "/Users/"]
        {
            assert!(!text.contains(excluded), "{excluded}");
        }
    }
    let row: Value = serde_json::from_str(
        full.split_once("\n---\n")
            .unwrap()
            .1
            .lines()
            .find(|line| line.contains("试几款封面"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(row["项目"], "画册");
    let excerpts = row["对话摘录"].as_array().unwrap();
    assert_eq!(excerpts.len(), 6);
    let output = excerpts[1].as_str().unwrap();
    assert!(
        output.contains("四款封面")
            && output.contains("夜空上留白")
            && output.ends_with("还没换上书架。"),
        "{output}"
    );
    assert!(output.chars().count() <= 183);
    assert_eq!(excerpts[2], "用户：用 **04 夜车** 这版");
    let id = state.sessions.query(SessionQuery::default()).unwrap().items[0]
        .project_id
        .clone()
        .unwrap();
    scope.hidden.push(id);
    for excerpts in [false, true] {
        // A hidden project has no material in the journal, including the
        // title, the presence of images, and any previously visible text.
        assert!(
            collect_observed_sessions(state, start(), end, &scope, excerpts, false)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn a_non_visual_delivery_keeps_its_qualification_despite_later_messages() {
    use excerpts::Excerpt;
    let mut items = vec![
        Excerpt::new("用户", false, "月底需要对账"),
        Excerpt::new("助手", false, "已导出差异表，还没对账。"),
        Excerpt::new("用户", false, "等财务核对后再发"),
    ];
    for _ in 0..10 {
        items.push(Excerpt::new("用户", false, "还有其他问题吗？"));
    }
    let selected = excerpts::select(items);
    assert_eq!(selected.len(), 6);
    assert_eq!(selected[1], "助手：已导出差异表，还没对账。");
    assert_eq!(selected[2], "用户：等财务核对后再发");
}

#[test]
fn a_late_review_request_does_not_replace_what_was_delivered() {
    use excerpts::Excerpt;
    let selected = excerpts::select(vec![
        Excerpt::new("用户", false, "让旧手机也能打开相册"),
        Excerpt::new(
            "助手",
            false,
            "已更新到 2.1，原来整屏白着，现在先显示缩略图。",
        ),
        Excerpt::new("助手", true, "2.2 安装包已经生成，还没有安装。"),
        Excerpt::new("助手", true, "窗口验收通过了，接下来更新应用。"),
        Excerpt::new("用户", false, "完成后请评审一下"),
        Excerpt::new("助手", true, "我会从读者角度评审。"),
    ]);
    let text = selected.join(" ");
    assert!(
        text.contains("已更新到 2.1") && text.contains("还没有安装") && text.contains("验收通过了")
    );
    assert!(text.contains("完成后请评审") && !text.contains("我会从读者"));
    assert_eq!(
        local_agent_core::sessions::journal_text(
            r#"<send_user_message_question_reply>[{"questionItemId":"internal-id","answer":"选夜车版"}]</send_user_message_question_reply>"#
        ),
        "选夜车版"
    );
}

#[tokio::test]
async fn a_historical_window_gets_only_the_requested_middle_of_a_long_session() {
    let fixture = crate::domain::Fixture::new().await;
    let state = &fixture.state;
    let log = state
        .sessions
        .home()
        .join(".claude/projects/fixture/fixture.jsonl");
    let lines:String=(0..450).map(|n| {
        let message=if n==211 {"只在目标时段，改用本地预览。"} else {"outside-window"};
        let row=json!({"type":"assistant","sessionId":"activity-fixture","uuid":format!("m{n}"),"timestamp":(start()+chrono::Duration::seconds(n)).to_rfc3339(),"message":{"id":format!("r{n}"),"role":"assistant","content":message}});
        format!("{row}\n")
    }).collect();
    std::fs::write(log, lines).unwrap();
    state.sessions.refresh().unwrap();
    let id = &state.sessions.query(SessionQuery::default()).unwrap().items[0].id;
    let middle = extract_conversation_highlights(
        state,
        id,
        start() + chrono::Duration::seconds(211),
        start() + chrono::Duration::seconds(212),
        &[],
        false,
    );
    assert_eq!(middle, ["助手：只在目标时段，改用本地预览。"]);
    let all = state
        .sessions
        .journal_messages(id, start()..start() + chrono::Duration::seconds(500))
        .unwrap();
    assert_eq!(all.len(), 160);
    assert_eq!(
        parse_rfc3339_utc(all[0].timestamp.as_deref()),
        Some(start())
    );
    assert_eq!(
        state
            .sessions
            .conversation(id, None, None)
            .unwrap()
            .items
            .len(),
        40
    );
}

#[tokio::test]
async fn timeline_confirms_only_matching_local_runtime_checks_in_the_same_window() {
    let mut fixture = crate::domain::Fixture::new().await;
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("album");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    let dir = home.path().join(".codex/sessions/2026/10/01");
    std::fs::create_dir_all(&dir).unwrap();
    let status = "Confirmed local desktop 1.2.3 private.album.plugin 2.3.4 active";
    let returned = |id: &str, code, text: &str| {
        let result = json!({"exit_code":code,"output":format!("private-output\n{text}\n")});
        json!({"type":"custom_tool_call_output","call_id":id,"output":[{"type":"text","text":result.to_string()}]})
    };
    let call = |id: &str| json!({"type":"custom_tool_call","call_id":id,"name":"exec","input":"private-command"});
    let mut rows = vec![
        json!({"type":"session_meta","timestamp":start().to_rfc3339(),"payload":{"cwd":project,"id":"album"}})
            .to_string(),
    ];
    for (i, payload) in [
        json!({"type":"message","role":"user","content":[{"text":"检查相册"}]}),
        json!({"type":"message","role":"assistant","phase":"commentary","content":[{"text":"应用 1.2.3 和插件 2.3.4 已打包，还没安装。"}]}),
        returned("orphan", 0, status),
        call("failed"),
        returned("failed", 1, status),
        call("old"),
        returned("old", 0, &status.replace("2.3.4", "2.3.3")),
        call("ambiguous"),
        returned("ambiguous", 0, &format!("{status}\n{status}")),
        call("latest"),
        returned("latest", 0, status),
    ].into_iter().enumerate() {
        rows.push(json!({"timestamp":(start()+chrono::Duration::seconds(i as i64)).to_rfc3339(),"type":"response_item","payload":payload}).to_string());
    }
    std::fs::write(dir.join("rollout-album.jsonl"), rows.join("\n") + "\n").unwrap();
    let state = &mut fixture.state;
    state.sessions = std::sync::Arc::new(local_agent_core::sessions::NativeSessions::new(
        home.path().into(),
        &["codex".into()],
    ));
    state.sessions.refresh().unwrap();
    let end = start() + chrono::Duration::minutes(1);
    let sessions = state
        .sessions
        .journal_window(&BTreeSet::from(["codex".to_string()]), start()..end, 10)
        .unwrap();
    let highlights = |until, timeline| {
        extract_conversation_highlights(
            state,
            &sessions[0].summary.id,
            start(),
            until,
            &[],
            timeline,
        )
        .join("\n")
    };
    assert!(!highlights(end, false).contains("本机核对"));
    assert!(!highlights(start() + chrono::Duration::seconds(10), true).contains("本机核对"));
    let verified = highlights(end, true);
    assert!(verified.contains("本机核对：["), "{verified}");
    assert!(verified.contains(":00:10]") && verified.contains(":00:01]"));
    assert!(verified.contains("2.3.4") && !verified.contains("private"));
    let scope = Scope::capture(state).unwrap();
    assert!(
        collect_observed_sessions(state, start(), end, &scope, false, true).unwrap()[0]
            .highlights
            .is_empty()
    );
}

#[test]
fn timeline_keeps_comparable_results_caveats_and_a_late_correction() {
    let template =
        "<!-- journal:compact -->\n<!-- journal:projects -->\n<!-- journal:timeline -->\n写交接";
    assert!(
        writing::instructions(JournalCadence::Hourly1, Some(template))
            .unwrap()
            .timeline
    );
    assert!(
        !writing::instructions(
            JournalCadence::Hourly1,
            Some("<!-- journal:compact -->旧模板")
        )
        .unwrap()
        .timeline
    );
    let summary = format!(
        "{}。\n| 指标 | 旧版 | 新版 |\n|---|---|---|\n| 整页通过 | 1/8 | 8/8 |\n| 相同样本 | 0/4 | 4/4 |\n{}。\n组件同时变化，不能把提升都归给模板。",
        "整理相册".repeat(15),
        "验收过程".repeat(30)
    );
    let mut entries = Vec::new();
    for (i, (progress, text)) in [
        (false, summary.as_str()),
        (true, "已经完成第一轮检查。"),
        (true, "检查通过，但更新后仍有两台设备未同步。"),
        (true, "接下来我会继续查看。"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut entry = excerpts::Excerpt::new("助手", progress, text);
        entry.stamp(format!("12-01 11:05:0{i}"));
        entries.push(entry);
    }
    let items = excerpts::select(entries);
    let text = items.join("\n");
    assert!(items.len() <= 6);
    for expected in [
        "0/4",
        "4/4",
        "不能把提升都归给模板",
        "两台设备未同步",
        "11:05:02",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn timeline_keeps_a_change_and_its_check_after_a_short_go_ahead() {
    let entries = |reply: &str| {
        let mut rows = Vec::new();
        for (i, (role, progress, message)) in [
            ("用户", false, "相册的离线预览怎么做？"),
            ("助手", false, "为了避免重复传输，选择按需下载。"),
            ("用户", false, "出门没网就看不到照片了。"),
            ("助手", false, "已确认缓存过期会让预览失效。"),
            ("用户", false, reply),
            ("助手", true, "预览已经改用本机副本，原图仍然按需下载。"),
            ("助手", true, "断网测试已经通过，清理缓存的情况仍需验证。"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut entry = excerpts::Excerpt::new(role, progress, message);
            entry.stamp(format!("12-01 11:05:0{i}"));
            rows.push(entry);
        }
        let selected = excerpts::select(rows);
        assert!(selected.len() <= 6);
        selected.join("\n")
    };
    let text = entries("同意,开始修复");
    assert!(text.contains("已确认缓存过期"));
    assert!(text.contains("改用本机副本"));
    assert!(text.contains("仍需验证"));
    for constraint in ["不同意，开始修复", "继续，保留旧版", "开始修复？"] {
        assert!(entries(constraint).contains(constraint));
    }
}

#[test]
fn timeline_keeps_a_late_interface_check_without_directives_or_paths() {
    let verified = excerpts::interface_result(
        r#"::browser-complete{title="Verified native playback controls"}"#,
    )
    .unwrap();
    let progress = vec![
        excerpts::Excerpt::new("助手", true, "接下来我会验证原生窗口的播放按钮。"),
        excerpts::Excerpt::new("助手", true, &verified),
        excerpts::Excerpt::new("助手", true, "我会清理测试副本。"),
    ];
    let text = excerpts::select(progress).join("");
    assert!(text.contains("Verified native playback controls"));
    assert!(!text.contains("::browser-complete"));
    for invalid in [
        r#"::browser-complete{title="Stopped browser work"}"#,
        r#"::browser-complete{title="Verified /private/receipt"}"#,
        r#"::browser-complete{title="Verified UI"} extra"#,
        r#"::browser-complete{title="Checked <img>"}"#,
    ] {
        assert!(excerpts::interface_result(invalid).is_none());
    }
}
