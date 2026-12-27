use super::*;

fn source() -> Source {
    Source {
        origin: MemoryOrigin::Main,
        snapshot: "snapshot".into(),
        id: "s".into(),
        agent: "codex".into(),
        title: "test".into(),
        project_id: "p".into(),
        project: "p".into(),
        root: None,
        branch: None,
        updated_at: None,
        identity: "origin".into(),
        route_session: None,
        temporary: false,
    }
}
pub(super) fn task(id: &str) -> Task {
    serde_json::from_value(json!({
        "topic":{"archived":false,"notes":{id:{"field":"位置","summary":"顶部"}}},
        "id":id,"revision":1,"updatedAt":"2026","title":"面板设置","projectId":"p",
        "automatic":true,"partial":false,"origins":{"s":"origin"},"review":"uncertain",
        "entries":[{"key":id,"sessionId":"s","eventId":"e","author":"用户","kind":"decision",
         "text":"默认顶部弹出","at":"2026-12-02T02:00:00Z"}]
    }))
    .unwrap()
}
#[test]
fn file_calculations_require_complete_unchanged_history() {
    let mut sources = HashMap::from([("s".to_owned(), source())]);
    let t = task("docs");
    let mut progress = Progress::default();
    assert!(!progress.covers(&sources, &t));
    let mut cursor = Cursor {
        stamp: "snapshot".into(),
        ..Cursor::default()
    };
    progress.sessions.insert("origin".into(), cursor.clone());
    assert!(!progress.covers(&sources, &t));
    cursor.complete = true;
    progress.sessions.insert("origin".into(), cursor.clone());
    assert!(progress.covers(&sources, &t));
    progress.verify = true;
    assert!(progress.covers(&sources, &t));
    progress.interrupted = true;
    assert!(!progress.covers(&sources, &t));
    progress.interrupted = false;
    sources.get_mut("s").unwrap().snapshot.push('x');
    assert!(!progress.covers(&sources, &t));
    sources.insert("s".into(), source());
    cursor.skipped = true;
    progress.sessions.insert("origin".into(), cursor);
    assert!(!progress.covers(&sources, &t));
    assert!(!progress.covers(&HashMap::new(), &t));
}

#[test]
fn browsing_never_collapses_approval_or_branch_boundaries() {
    let mut item = task("topic");
    let a = source();
    let mut b = source();
    item.topic.as_mut().unwrap().standard = true;
    item.title = "账户菜单 · 切换入口".into();
    let group = item.knowledge_section(&[&a]).unwrap();
    item.title = "shipping-panel · 侧栏 · 空间切换与账户菜单".into();
    assert_eq!(item.knowledge_section(&[&a]).unwrap(), group);
    b.branch = Some("other".into());
    assert_ne!(item.knowledge_section(&[&b]).unwrap(), group);
    assert!(item.knowledge_section(&[&a, &b]).is_none());
    item.review = Some(decisions::Review::Applied);
    assert!(item.knowledge_section(&[&a]).is_none());
    assert!(knowledge::inspiration("调研一些电商网站，找灵感整理方案"));
    assert!(knowledge::inspiration(
        "你给我的页面看起来不符合规范，是否影响这次验收和提交"
    ));
    assert!(knowledge::inspiration(
        "Will this lint warning affect the release?"
    ));
    for request in [
        "这次是否影响提交，以后必须先通过验收",
        "本次是否影响合并，记住本项目默认延迟部署",
        "当前版本是否影响发布，应该用发布队列还是直接部署",
        "Does this build affect the release if the feature is disabled?",
    ] {
        assert!(!knowledge::inspiration(request));
    }
    assert!(knowledge::inspiration(
        "review skill 是否具备指导工具开发的条件"
    ));
    assert!(knowledge::inspiration("希望你参考这种比较新的组件库"));
    assert!(!knowledge::inspiration(
        "帮我分析一下 skill，必须先验证发布失败原因"
    ));
    assert!(!knowledge::inspiration(
        "调研一些电商网站，找灵感整理方案，默认使用抽屉"
    ));
}

#[test]
fn handoff_places_the_tip_of_a_revision_chain_first_and_omits_every_old_value() {
    let mut item = task("old");
    item.entries[0].text = "Billing currency uses USD".into();
    for (day, value) in [(3, "EUR"), (4, "GBP")] {
        let mut next = item.entries[0].clone();
        next.key = format!("change{day}");
        next.text = format!("Billing currency changed to {value}");
        next.at = Some(format!("2026-12-0{day}T02:00:00Z"));
        item.entries.push(next);
    }
    let brief = item.handoff();
    assert!(brief.find("GBP").unwrap() < brief.find("历史变更").unwrap());
    assert_eq!(brief.matches("GBP").count(), 1);
    assert!(brief.contains("2 处旧值已省略"));
    assert!(!brief.contains("其余原话"));
    assert_eq!(brief.matches("已省略").count(), 1);
    assert!(!brief.contains("USD") && !brief.contains("EUR"));
}

#[test]
fn original_time_wins_over_import_order_and_independent_fields_survive() {
    let mut item = task("a");
    let mut old = item.entries[0].clone();
    old.at = Some("2026-12-01T02:00:00Z".into());
    old.key = "b".into();
    old.text = "右侧弹出".into();
    let position = || Note {
        field: "位置".into(),
        summary: "右侧".into(),
    };
    assert!(!add(&mut item, old.clone(), position(), &source()).unwrap());
    assert_eq!(item.entries[0].text, "默认顶部弹出");
    old.key = "c".into();
    old.text = "白色".into();
    assert!(
        add(
            &mut item,
            old,
            Note {
                field: "背景".into(),
                summary: "白色".into()
            },
            &source()
        )
        .unwrap()
    );
    assert_eq!(item.entries.len(), 2);
    assert!(!item.eligible(false, true));
    assert!(item.frozen());
}
#[test]
fn isolated_work_is_not_grouped_as_project_knowledge() {
    let mut item = task("work");
    item.review = None;
    item.entries[0].kind = Kind::FollowUp;
    let mut p = Progress::default();
    p.advance(0, std::slice::from_ref(&item), false);
    assert!(!p.pending());
    assert!(!item.eligible(false, true));
    assert!(unresolved("The browser flow was not yet verified"));
    assert!(unresolved("交互仍未验证。"));
    assert!(!unresolved("全部检查通过。"));
}
#[test]
fn grouping_keeps_exact_evidence_and_never_grants_permission() {
    let mut second = task("b");
    second.entries[0].text = "保留账户区".into();
    let items = [task("a"), second, task("c")];
    let text = json!({"groups":[{"ids":[1,2],"title":"导航","summary":"模型的说明","kind":"knowledge"}],"archive":[3]});
    let (new, retired, rejected) = synthesis::resolve(&items, &text.to_string()).unwrap();
    assert_eq!(rejected, 0);
    assert_eq!(retired[0].id, "b");
    assert_eq!(new[0].entries.len(), 2);
    assert!(new[0].handoff().contains("保留账户区"));
    assert!(!new[0].handoff().contains("模型的说明"));
    assert!(!new[0].eligible(false, false));
    assert!(new[1].task_only());
    for ids in [json!([1, 1]), json!([0]), json!([1, 4])] {
        let text =
            json!({"groups":[{"ids":ids,"title":"导航","summary":"归并","kind":"knowledge"}]});
        let (new, retired, rejected) = synthesis::resolve(&items, &text.to_string()).unwrap();
        assert!(new.is_empty() && retired.is_empty() && rejected == 1);
    }
}
#[test]
fn questions_are_not_presented_as_final_even_when_the_model_did_so() {
    let mut item = task("row");
    item.entries[0].text = "是否统一去掉左侧的边线比较好".into();
    item.topic.as_mut().unwrap().headline = Some("删除边线".into());
    let excerpt = highlights::excerpt(&item, maintenance::today()).unwrap();
    assert_eq!(excerpt["discussion"], true);
    assert!(excerpt.get("explanation").is_none());
    assert!(item.handoff().contains("讨论原话"));
    assert!(!item.handoff().contains("【决定"));
    item.entries[0].text = "确定去掉边线".into();
    let excerpt = highlights::excerpt(&item, maintenance::today()).unwrap();
    assert_eq!(excerpt["explanation"], "删除边线");
    assert_eq!(excerpt["text"], "确定去掉边线");
}
#[test]
fn reject_bad_rows_without_losing_verified_siblings() {
    let row = json!({"field":"色彩","title":"外观","quote":"默认深色","summary":"默认深色","kind":"decision","n":1});
    let (items, rejected) = decode(&json!({"topics":[row,{"n":false}]}).to_string()).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(rejected, 1);
    assert!(decode(r#"{"topics":[{}]}"#).is_err());
    assert!(decode(r#"{"topics":[]}"#).is_ok());
    assert!(decode(r#"{"topic":[]}"#).is_err());
}
#[test]
fn append_and_recompression_resume_but_same_last_message_is_not_a_prefix_proof() {
    let candidate = |key: &str| Candidate {
        key: key.into(),
        session_id: "s".into(),
        event_id: key.into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: "原始消息不可进入进度记录".into(),
        truncated: false,
    };
    let rows = [candidate("a"), candidate("b"), candidate("c")];
    let old = Cursor {
        stamp: "x".into(),
        offset: 2,
        last: Some("b".into()),
        complete: true,
        sent: 2,
        prefix: Some(Cursor::digest(&rows[..2])),
        ..Default::default()
    };
    assert!(old.resume("x").complete);
    let mut cur = old.resume("z");
    assert!(!cur.complete);
    cur.validate(&rows).unwrap();
    assert_eq!((cur.offset, cur.reused), (2, 2));
    assert!(!serde_json::to_string(&cur).unwrap().contains("原始消息"));
    cur.validate(&[candidate("changed"), candidate("b"), candidate("c")])
        .unwrap();
    assert_eq!((cur.offset, cur.sent, cur.reused), (0, 0, 0));
    let mut shorter = old.resume("z");
    shorter.validate(&rows[..1]).unwrap();
    assert_eq!(shorter.offset, 0);
    let legacy = Cursor {
        prefix: None,
        ..old
    };
    assert_eq!(legacy.resume("changed").offset, 0);
}

#[test]
fn identity_scopes_generic_labels_but_allows_a_named_setting_across_sessions() {
    let a = source();
    let mut b = source();
    b.identity = "second".into();
    let key = |s: &Source, text: &str| identity::key(s, knowledge::label(text).as_deref(), text);
    let old = "Billing currency uses USD";
    let new = "Billing currency changed to EUR";
    assert_eq!(key(&a, old), key(&b, new));
    assert_ne!(key(&a, old), key(&b, "Shipping currency changed to EUR"));
    let generic = "详情页左侧显示字段，右侧展示列表";
    assert_eq!(key(&a, generic), key(&b, generic));
    b.agent = "opencode".into();
    assert_ne!(key(&a, generic), key(&b, generic));
    b.agent = a.agent.clone();
    b.id = "other-session".into();
    assert_ne!(key(&a, generic), key(&b, generic));
    assert_eq!(key(&a, old), key(&b, new));
    b.branch = Some("preview".into());
    assert_ne!(key(&a, old), key(&b, new));
    b.branch = None;
    b.project_id = "different".into();
    assert_ne!(key(&a, old), key(&b, new));
    let mut t = task("origin");
    assert!(identity::editable(&t));
    t.auto_use.paused = true;
    assert!(!identity::editable(&t));
    t.auto_use.paused = false;
    t.entries[0].corrected = true;
    assert!(!identity::editable(&t));
    t.entries[0].corrected = false;
    t.review = Some(decisions::Review::Applied);
    assert!(!identity::editable(&t));
}

#[test]
fn pinning_and_pagination_keep_the_interaction_not_the_sample_defaults() {
    let mut rows = [Candidate {
        key: "x".into(),
        session_id: "s".into(),
        event_id: "1".into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: "mock 一个 DataTable 测试页面，首列和末列固定，17 条数据，每页 8 条。".into(),
        truncated: false,
    }];
    let mut facts = vec![];
    knowledge::preserve(&mut facts, &rows, None);
    knowledge::preserve(&mut facts, &rows, None);
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].title, "DataTable · 固定列与分页");
    assert_eq!(facts[0].kind, "inquiry");
    assert_eq!(facts[0].quote, rows[0].text);
    assert_eq!(
        knowledge::label("DataTable 分页与冻结列的组合"),
        Some(facts[0].title.clone())
    );
    assert!(knowledge::table_state("DataTable 固定高度，每页 5 个").is_none());
    assert!(knowledge::table_state("分页时固定列").is_none());
    facts.clear();
    rows[0].truncated = true;
    knowledge::preserve(&mut facts, &rows, None);
    assert!(facts.is_empty());
}

#[test]
fn named_omissions_are_proposals_and_fragments_cannot_acquire_an_object() {
    let rows = [Candidate {
        key: "x".into(),
        session_id: "s".into(),
        event_id: "1".into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: "Pay currency uses CNY".into(),
        truncated: false,
    }];
    let mut facts = vec![];
    knowledge::preserve(&mut facts, &rows, None);
    knowledge::preserve(&mut facts, &rows, None);
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].title, "Pay currency");
    assert_eq!(facts[0].kind, "decision");
    facts[0].kind = "progress".into();
    facts[0].quote = "CNY".into();
    knowledge::preserve(&mut facts, &rows, Some("x"));
    assert_eq!(facts[0].kind, "progress");
    knowledge::preserve(&mut facts, &rows, None);
    assert_eq!(facts[0].kind, "decision");
    assert_eq!(facts[0].quote, rows[0].text);
    assert!(knowledge::fragment("另外 hover 颜色不一致"));
    assert!(!knowledge::fragment("另外菜单的 hover 颜色不一致"));
    assert!(!knowledge::fragment("收起时默认保留间距"));
}

#[test]
fn persisted_cursor_is_resumable_and_does_not_store_messages() {
    let mut p = Progress::default();
    p.sessions.insert(
        "origin".into(),
        Cursor {
            stamp: "stamp".into(),
            last: Some("k".into()),
            offset: 3,
            sent: 2,
            complete: true,
            ..Default::default()
        },
    );
    p.advance(1, &[task("a")], false);
    let json = serde_json::to_string(&p).unwrap();
    assert!(!json.contains("顶部"));
    let mut restored: Progress = serde_json::from_str(&json).unwrap();
    assert!(restored.pending());
    assert_eq!(restored.stats()["grouping"], true);
    assert_eq!(restored.stats()["turns"], 2);
    assert_eq!(restored.sessions["origin"].offset, 3);
    restored.interrupted = true;
    assert!(!restored.pending());
    assert_eq!(restored.stats()["interrupted"], true);
    restored.interrupted = false;
    restored.awaiting.clear();
    assert!(!restored.pending());
}

#[test]
fn previous_backfill_permission_is_not_repository_permission() {
    let config: automatic::Config = serde_json::from_value(json!({
        "projectId":"p","agents":["claude"],"recipients":[],"organizer":"s",
        "confirmedOnly":true,"backfill":true
    }))
    .unwrap();
    assert!(!config.verify_project);
    assert!(!config.maintain_project);
    let mut old = serde_json::to_value(&config).unwrap();
    assert!(old.get("maintainProject").is_none());
    old["verifyProject"] = json!(true);
    let old: automatic::Config = serde_json::from_value(old).unwrap();
    assert!(old.verify_project && !old.maintain_project);
    assert!(!old.derive_project);
    assert!(!old.use_project_facts);
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("useProjectFacts")
            .is_none()
    );
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("deriveProject")
            .is_none()
    );
    assert!(
        serde_json::to_value(&config)
            .unwrap()
            .get("verifyProject")
            .is_none()
    );
    let mut row = task("discussion");
    row.topic.as_mut().unwrap().inquiry = true;
    assert!(row.historical_discussion());
    assert!(!row.eligible(false, true));
}

#[test]
fn short_user_corrections_require_a_shared_subject_and_exclude_questions() {
    let user = |text: &str| Candidate {
        key: "k".into(),
        event_id: "e".into(),
        session_id: "s".into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: text.into(),
        truncated: false,
    };
    let first = "关闭之后向左滑动";
    for (later, expected) in [
        ("我希望默认向右滑动", 2),
        ("我希望使用大号字体", 1),
        ("改成向右滑动？", 1),
        ("这次向右滑动", 1),
    ] {
        let mut facts = vec![Fact {
            n: 1,
            title: "抽屉".into(),
            field: "关闭".into(),
            summary: first.into(),
            quote: first.into(),
            kind: "decision".into(),
        }];
        preserve_amendments(&mut facts, &[user(first), user(later)]);
        assert_eq!(facts.len(), expected);
        if expected == 2 {
            assert_eq!(facts[1].quote, later)
        }
    }
}

#[test]
fn scope_is_an_inquiry_from_one_spec_with_an_explicit_follow_up() {
    let row = |text: &str| Candidate {
        key: "row".into(),
        event_id: "1".into(),
        session_id: "s".into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: text.into(),
        truncated: false,
    };
    for (name, instruction, expected) in [
        (
            "open access-2026-plan.md",
            "请按照这份计划开始实施第一阶段",
            1,
        ),
        ("access-plan.md, billing-plan.md", "按这份计划开始实施", 0),
        ("access-plan.md", "不要开始实施这份计划", 0),
        ("access-plan.md", "开始实施另外的工作", 0),
        ("access-plan.md", "可以开始实施这份计划吗？", 0),
    ] {
        let input = [row(name), row(instruction)];
        let mut facts = vec![];
        preserve_scope(&mut facts, &input);
        preserve_scope(&mut facts, &input);
        assert_eq!(facts.len(), expected);
        if let Some(item) = facts.first() {
            assert_eq!(item.n, 1);
            assert_eq!(item.kind, "inquiry");
            assert_eq!(item.quote, "access-2026-plan.md");
        }
    }
}

#[test]
fn ambiguous_merge_never_archives_a_valid_topic() {
    let batch = [task("a"), task("b"), task("c")];
    let text = json!({"groups":[{"ids":[1,2],"title":"导航","summary":"合并说明","kind":"knowledge"}],"archive":[1,3]});
    let (out, retired, rejected) = synthesis::resolve(&batch, &text.to_string()).unwrap();
    assert!(retired.is_empty());
    assert_eq!(rejected, 2);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].id, "c");
}

#[test]
fn keep_discussions_separate_from_confirmed_wording_even_after_merging() {
    let mut questions = [task("a"), task("b")];
    questions[0].topic.as_mut().unwrap().inquiry = true;
    let plan = json!({"groups":[{"ids":[1,2],"title":"弹层位置","summary":"统一顶部","kind":"knowledge"}]}).to_string();
    let (out, replaced, rejected) = synthesis::resolve(&questions, &plan).unwrap();
    assert!(out.is_empty() && replaced.is_empty());
    assert_eq!(rejected, 1);
    questions[1].entries[0].text = "右侧也有相同要求吗？".into();
    let (out, replaced, rejected) = synthesis::resolve(&questions, &plan).unwrap();
    assert_eq!((out.len(), replaced.len(), rejected), (1, 1, 0));
    assert!(out[0].historical_discussion());
    assert!(out[0].topic.as_ref().unwrap().headline.is_none());
    assert_eq!(out[0].entries.len(), 2);
    assert!(!out[0].eligible(false, true));
}

#[test]
fn two_scope_citations_for_one_document_create_one_inquiry() {
    let row = |text: &str| Candidate {
        key: "k".into(),
        event_id: "e".into(),
        session_id: "s".into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: text.into(),
        truncated: false,
    };
    let body = "按照这份计划开始实施。";
    let mut facts = vec![Fact {
        n: 2,
        title: "迁移计划权限边界".into(),
        field: "权限".into(),
        summary: "是否允许更新".into(),
        kind: "inquiry".into(),
        quote: body.into(),
    }];
    preserve_scope(&mut facts, &[row("请看 migration-plan.md"), row(body)]);
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].quote, "migration-plan.md");
}

#[test]
fn explicit_alternatives_survive_a_bad_quote_without_becoming_a_decision() {
    let question = "还没想好使用 AccountMenu，还是单独创建一个 &#x20; # Profile Card，如何选择";
    assert_eq!(
        alternatives(question),
        Some(("AccountMenu", "Profile Card"))
    );
    assert_eq!(
        alternatives("should we use Redis or Postgres?"),
        Some(("Redis", "Postgres"))
    );
    for text in [
        "默认改成 AccountMenu",
        "是否使用同一个按钮",
        "应该选 Redis 还是 redis，怎么选",
        "是否从 /tmp/test.md 还是 Draft 读取",
    ] {
        assert!(alternatives(text).is_none());
    }
    let rows = [Candidate {
        key: "k".into(),
        event_id: "e".into(),
        session_id: "s".into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: question.into(),
        truncated: false,
    }];
    let mut facts = vec![Fact {
        n: 1,
        title: "错误标题".into(),
        field: "选型".into(),
        summary: "已经确定".into(),
        kind: "inquiry".into(),
        quote: "原文里没有的内容".into(),
    }];
    preserve_choices(&mut facts, &rows);
    preserve_choices(&mut facts, &rows);
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].kind, "inquiry");
    assert_eq!(facts[0].quote, question);
    assert_eq!(facts[0].title, "AccountMenu 与 Profile Card 的选型");
}

#[test]
fn repeatable_protocols_keep_input_and_sample_variations_without_promoting_a_decision() {
    let row = |text: &str| Candidate {
        key: "key".into(),
        event_id: "event".into(),
        session_id: "session".into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: text.into(),
        truncated: false,
    };
    let mut rows = [
        row("全新会话做盲测，只提供需求，不提示实现"),
        row("再做盲测，换几组输入，并随机打乱顺序"),
        row("停止盲测，不提示实现"),
        row("给一次测试换一组数据"),
        row("盲测时只提供 /Users/test/input"),
        row("独立验收，只提供文档"),
        row("Blind evaluation: vary the sample size"),
    ];
    rows[5].truncated = true;
    let mut facts = vec![];
    preserve_protocols(&mut facts, &rows);
    facts[0].title = "模型的临时标题".into();
    facts[1].kind = "decision".into();
    preserve_protocols(&mut facts, &rows);
    assert_eq!(facts.len(), 3);
    assert_eq!(facts[0].title, facts[1].title);
    assert!(
        facts
            .iter()
            .all(|f| f.kind == "inquiry" && f.quote == rows[f.n - 1].text)
    );
    let mut t = task("a");
    t.entries.clear();
    for (i, f) in facts.iter().take(2).enumerate() {
        let mut entry = task("b").entries.remove(0);
        entry.key = i.to_string();
        entry.text = f.quote.clone();
        assert!(
            add(
                &mut t,
                entry,
                Note {
                    field: f.field.clone(),
                    summary: f.summary.clone()
                },
                &source()
            )
            .unwrap()
        );
    }
    assert_eq!(t.entries.len(), 2);
}

#[test]
fn preserve_exceptions_without_expanding_sensitive_paths() {
    assert!(complete_rule("所有导出默认保留税额，但退货时必须剔除。"));
    assert!(complete_rule("Lock by default unless a reviewer approves."));
    assert!(!complete_rule("默认锁定但可读取 /Users/test/doc"));
    assert!(!complete_rule("不能显示[已隐藏]"));
    assert!(!complete_rule("普通标题"));
}

#[test]
fn consecutive_edits_are_stable_even_if_the_model_drops_intermediate_turns() {
    let row = |text: &str| Candidate {
        key: "k".into(),
        event_id: "1".into(),
        session_id: "a".into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: text.into(),
        truncated: false,
    };
    let mut rows = [
        row("设置菜单上方增加一个发票入口"),
        row("发票入口和设置菜单中间加分隔线"),
        row("设置菜单中的发票入口去掉"),
        row("发票入口改成右侧弹出"),
        row("我希望默认顶部弹出"),
        row("给全局增加一个日历"),
    ];
    let mut facts = vec![];
    series::preserve(&mut facts, &rows);
    assert_eq!(facts.len(), 5);
    assert!(facts.iter().all(|f| f.kind == "inquiry"
        && f.title == facts[0].title
        && rows[f.n - 1].text == f.quote));
    facts[1].title = "新的临时标题".into();
    series::preserve(&mut facts, &rows);
    assert_eq!(facts.len(), 5);
    assert_eq!(facts[0].title, facts[1].title);
    facts.clear();
    rows[2].session_id = "b".into();
    series::preserve(&mut facts, &rows);
    assert!(facts.is_empty());
    rows[2] = row("仅这次设置菜单中的发票入口去掉");
    series::preserve(&mut facts, &rows);
    assert!(facts.is_empty());
    let input = [
        row("Filter、Menu、Panel 统一颜色"),
        row("Panel 和 Menu 也要跟 Filter 一致"),
        row("去掉 Panel、Menu、Filter 的覆盖"),
    ];
    series::preserve(&mut facts, &input);
    assert_eq!(facts.len(), 3);
    assert!(series::dedicated(&facts[0].title));
    assert!(facts.iter().all(|f| f.kind == "inquiry"));
}

#[test]
fn truncated_model_quote_does_not_lose_conditions_or_extend_into_attachment_paths() {
    let quote = "上传条目要分组";
    let request = "上传条目要分组，另外超时的条目单独展示";
    let with_image = format!(
        "# Files mentioned by the user:\n/Users/test/screenshot.png\n## My request:\n{request}\n<image path=\"/private/draft.png\">"
    );
    assert_eq!(rule_quote(&with_image, quote), request);
    assert_eq!(rule_quote(&with_image, "不存在"), "不存在");
    assert_eq!(
        rule_quote("## My request: 上传条目要分组，另外看 /Users/test", quote),
        quote
    );
    let mut row = Candidate {
        key: "t".into(),
        event_id: "e".into(),
        session_id: "a".into(),
        at: None,
        author: "用户",
        kind: Kind::Goal,
        text: String::new(),
        truncated: false,
    };
    for (text, expected) in [
        ("上传菜单如果有批量操作就不显示单个删除按钮", 1),
        ("上传菜单如果有批量操作就不显示单个删除按钮吗", 0),
        ("上传菜单如果有批量操作就提交到 main", 0),
        ("如果没结果就试试", 0),
    ] {
        row.text = text.into();
        let mut facts = vec![];
        preserve_conditions(&mut facts, std::slice::from_ref(&row));
        preserve_conditions(&mut facts, std::slice::from_ref(&row));
        assert_eq!(facts.len(), expected);
        assert!(facts.iter().all(|f| f.kind == "inquiry" && f.quote == text));
    }
}

#[test]
fn stable_labels_use_complete_scoped_turns_and_distinguish_pages() {
    let row = |text: &str| Candidate {
        key: "k".into(),
        event_id: "1".into(),
        session_id: "s".into(),
        at: None,
        author: "用户",
        kind: Kind::Decision,
        text: text.into(),
        truncated: false,
    };
    let mut fact = Fact {
        title: "随意标题".into(),
        field: "边距".into(),
        n: 1,
        kind: "decision".into(),
        quote: "左侧".into(),
        summary: "摘要".into(),
    };
    let a = row("订单详情页左侧显示状态，右侧显示列表");
    let b = row("发票详情页左侧显示状态，右侧显示列表");
    let (key, quote) = knowledge::anchor(&fact, &a, "左侧").unwrap();
    assert_eq!(quote, a.text);
    fact.title = "另一个标题".into();
    assert_eq!(knowledge::anchor(&fact, &a, "右侧").unwrap().0, key);
    assert_ne!(knowledge::anchor(&fact, &b, "左侧").unwrap().0, key);
    assert!(knowledge::anchor(&fact, &a, "没有的引用").is_none());
    let catalog = row("怎么区分订单页、支付页、开票页面的布局");
    assert_eq!(
        knowledge::anchor(&fact, &catalog, "布局").unwrap().0,
        "页面布局 · 订单页、支付页、开票页面的区别"
    );
    assert!(knowledge::anchor(&fact, &row("支付详情页的布局如何区分"), "布局").is_none());
    let x = row("BillingService 重试次数上限为 3");
    assert_eq!(
        knowledge::anchor(&fact, &x, "重试").unwrap().0,
        "BillingService · 重试策略"
    );
    assert!(
        knowledge::anchor(
            &fact,
            &row("BillingService 缓存过期，重试次数上限为 2"),
            "重试"
        )
        .is_none()
    );
    assert!(knowledge::anchor(&fact, &row("积分详情页左侧列表 [已隐藏]"), "左侧").is_none());
    fact.kind = "progress".into();
    assert!(knowledge::anchor(&fact, &a, "左侧").is_none());
}

#[test]
fn standard_groups_retain_all_edits_without_promoting_or_copying_explanations() {
    let mut t = task("a");
    t.topic.as_mut().unwrap().standard = true;
    t.entries[0].text = "发票格式使用 CSV".into();
    let mut second = t.entries[0].clone();
    second.text = "发票格式改为 JSON".into();
    second.at = Some("2026-12-03T01:00:00Z".into());
    second.key = "b".into();
    for _ in 0..2 {
        assert!(
            add(
                &mut t,
                second.clone(),
                Note {
                    field: "位置".into(),
                    summary: "模型的个人意见".into()
                },
                &source()
            )
            .unwrap()
        );
    }
    assert_eq!(t.entries.len(), 2);
    assert_eq!(t.amendments(), vec![("a", "b")]);
    assert!(t.handoff().contains("历史变更"));
    assert!(!t.handoff().contains("个人意见"));
    assert!(!t.handoff().contains("CSV"));
    assert!(t.handoff().contains("发票格式改为 JSON"));
    assert!(!t.eligible(false, true));
    t.entries[1].text = "明细格式改为 JSON".into();
    assert!(t.amendments().is_empty());
    t.entries[0].text = "快捷操作面板右侧弹出，保留搜索".into();
    t.entries[1].text = "我希望默认顶部弹出".into();
    assert_eq!(t.amendments(), vec![("a", "b")]);
    let brief = t.handoff();
    assert!(brief.find("保留搜索").unwrap() < brief.find("历史变更").unwrap());
    assert!(brief.contains("仍需保留的要求"));
    assert!(brief.contains("仅更改方向"));
    assert!(!t.handoff().contains("右侧"));
    assert!(t.handoff().contains("默认顶部弹出"));
    assert!(t.entries[0].text.contains("右侧"));
    t.entries[0].text = "快捷操作面板右侧弹出，不要用全屏模态框".into();
    assert_eq!(t.user_boundaries(), vec!["不要用全屏模态框"]);
    let brief = t.handoff();
    assert!(brief.contains("本场景仍适用的禁止项 · 与方向变更无关】「不要用全屏模态框」"));
    assert!(brief.contains("原值请标为未知"));
    assert!(!brief.contains("右侧"));
    assert_eq!(brief.matches("不要用全屏模态框").count(), 1);
    assert!(!t.entries[0].earlier_requirement().contains("禁止项"));
    t.entries[0].text = "快捷操作面板右侧弹出，当用户只读时，不要用全屏模态框".into();
    assert!(!t.handoff().contains("本场景仍适用的禁止项"));
    assert!(t.handoff().contains("当用户只读时，不要用全屏模态框"));
    t.entries[0].text =
        "样式保持一致，展示当前订单的数据，不是把旧订单搬过来，因为订单会变化".into();
    assert_eq!(
        t.user_boundaries(),
        vec!["展示当前订单的数据，不是把旧订单搬过来"]
    );
    t.entries[0].text = "不要用全屏模态框吗？".into();
    assert!(t.user_boundaries().is_empty());
    t.entries[0].text = "快捷操作面板右侧弹出，保留搜索".into();
    t.entries[1].text = "改为抽屉顶部弹出".into();
    assert!(t.amendments().is_empty());
    t.entries[1].text = "改为顶部弹出吗？".into();
    assert!(t.amendments().is_empty());
    t.entries[1].text = "改为顶部弹出".into();
    t.auto_use.paused = true;
    assert!(t.amendments().is_empty());
    t.auto_use.paused = false;
    t.entries[1].session_id = "another".into();
    assert!(t.amendments().is_empty());
}

#[test]
fn model_group_across_threads_needs_overlap_in_the_original_words() {
    let mut first = task("a");
    first.entries[0].text = "发票导出使用结算时区".into();
    let mut second = task("b");
    second.origins = HashMap::from([("other".into(), "id".into())]);
    second.entries[0].session_id = "other".into();
    second.entries[0].text = "顶部抽屉显示活动记录".into();
    let plan =
        json!({"groups":[{"ids":[1,2],"title":"发票","summary":"同一条规则","kind":"knowledge"}]})
            .to_string();
    let (out, retired, rejected) =
        synthesis::resolve(&[first.clone(), second.clone()], &plan).unwrap();
    assert!(out.is_empty() && retired.is_empty() && rejected == 1);
    second.entries[0].text = "发票汇总也用结算时区".into();
    let (out, retired, rejected) = synthesis::resolve(&[first, second], &plan).unwrap();
    assert_eq!((out.len(), retired.len(), rejected), (1, 1, 0));
}
