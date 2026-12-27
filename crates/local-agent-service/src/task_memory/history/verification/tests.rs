use super::*;
use std::fs;

fn sample() -> (tempfile::TempDir, Request) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir(root.join("docs")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("docs/billing.md"),
        "# Billing\nBilling 汇总按结算时区显示金额。\npassword = example-billing-value\n",
    )
    .unwrap();
    fs::write(
        root.join("src/billing.ts"),
        "const billingZone = 'local';\n",
    )
    .unwrap();
    let evidence = evidence::search(&root, "Billing 汇总的数据时区", 3500, false);
    (
        dir,
        Request {
            task: super::super::tests::task("a"),
            evidence,
            refining: false,
        },
    )
}

#[test]
fn partial_table_summary_requires_positive_compatibility_in_its_own_citation() {
    let (_dir, mut req) = sample();
    req.task.title = "DataTable · 固定列与分页".into();
    req.task.entries[0].text = "DataTable 第一列固定，每页显示。".into();
    req.evidence.retain(|e| e.source.path.ends_with(".md"));
    let body = "DataTable 的 stickyHeader 固定表头，分页器位于滚动区外。";
    let summary = json!({"relation":"partial","disposition":"rule",
        "finding":body,"refs":[1],"currentRule":{"text":body,"refs":[1]}});
    for (claim, valid) in [
        (
            "固定表头支持与 columnPinning 同时使用；固定列保持可见。",
            true,
        ),
        (
            "固定表头不支持与 columnPinning 同时使用；固定列保持可见。",
            false,
        ),
        (
            "固定表头仅在部分视图，支持与 columnPinning 同时使用；固定列保持可见。",
            false,
        ),
        ("固定表头支持与排序同时使用。", false),
    ] {
        req.evidence[0].text = format!("`stickyHeader` 固定表头，分页器位于滚动区外。{claim}");
        let result = req.decode(&summary.to_string()).unwrap();
        let lines = vec![evidence::citation(
            &req.evidence[0].source,
            &req.evidence[0].text,
        )];
        let rule = policy::scoped(&req.task, &result, &lines).unwrap();
        assert_eq!(rule.text.contains("columnPinning"), valid);
        assert_eq!(rule.refs, [1]);
        if valid {
            let mut draft = result.clone();
            draft.current_rule = None;
            req.task.topic.as_mut().unwrap().check = Some(draft);
            req.refining = true;
            let (tasks, _, errors) = req
                .resolve(
                    &json!({"disposition":"rule","currentRule":{"text":body,"refs":[1]}})
                        .to_string(),
                )
                .unwrap();
            assert_eq!(errors, 0);
            let repaired = tasks[0].topic.as_ref().unwrap().check.as_ref().unwrap();
            assert!(
                repaired
                    .current_rule
                    .as_ref()
                    .unwrap()
                    .text
                    .contains("columnPinning")
            );
            req.refining = false;
        }
    }
}

#[test]
fn omitted_classification_needs_an_explicit_rule_on_the_same_sources() {
    let (dir, mut req) = sample();
    req.task.title = "Billing 汇总时区".into();
    req.evidence.retain(|e| e.source.path.ends_with(".md"));
    let draft =
        json!({"relation":"partial","finding":"汇总以结算时区为准，跨日用例尚待核验。","refs":[1]});
    let check = req.decode(&draft.to_string()).unwrap();
    let lines = evidence_lines(&dir.path().canonicalize().unwrap(), &check).unwrap();
    assert!(policy::needs_refinement(&req.task, &check, &lines));
    assert!(policy::scoped(&req.task, &check, &lines).is_none());
    let mut legacy = serde_json::to_value(&check).unwrap();
    legacy.as_object_mut().unwrap().remove("unclassified");
    let old = serde_json::from_value(legacy).unwrap();
    assert!(!policy::needs_refinement(&req.task, &old, &lines));
    for disposition in ["history", "decision"] {
        let mut explicit = draft.clone();
        explicit["disposition"] = json!(disposition);
        let rejected = req.decode(&explicit.to_string()).unwrap();
        assert!(!policy::needs_refinement(&req.task, &rejected, &lines));
    }
    req.task.topic.as_mut().unwrap().check = Some(check);
    req.refining = true;
    let rule = json!({"text":"Billing 汇总按结算时区显示金额。","refs":[1]});
    for (reply, eligible) in [
        (json!({}), false),
        (json!({"currentRule":rule}), false),
        (json!({"currentRule":rule,"disposition":"history"}), false),
        (json!({"currentRule":rule,"disposition":"rule"}), true),
    ] {
        let (rows, _, _) = req.resolve(&reply.to_string()).unwrap();
        let result = rows[0].topic.as_ref().unwrap().check.as_ref().unwrap();
        assert!(!result.unclassified && result.retried);
        assert_eq!(
            policy::scoped(&req.task, result, &lines).is_some(),
            eligible
        );
        assert!(!policy::needs_refinement(&req.task, result, &lines));
    }
}

#[test]
fn blind_evaluation_prioritizes_how_to_collect_expectations() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    let instructions = "订单验收的预期值必须来自测试输入，禁止按实际结果反推。";
    fs::write(root.join("docs/acceptance.md"), instructions).unwrap();
    fs::write(
        root.join("docs/orders.md"),
        "订单列表展示订单详情。订单列表展示订单详情。订单列表变换样式。",
    )
    .unwrap();
    let results = evidence::search(
        &root,
        "订单列表独立盲测，只提供需求，变换样本，核对订单列表展示订单详情",
        1700,
        false,
    );
    assert_eq!(results.first().unwrap().text, instructions);
    assert!(links::selected(&results).is_none());
}

#[test]
fn only_repair_partial_rules_using_their_original_citations_once() {
    let (dir, mut req) = sample();
    let root = dir.path().canonicalize().unwrap();
    req.task.title = "Billing 汇总时区".into();
    let guide = req
        .evidence
        .iter()
        .position(|e| e.source.path.ends_with(".md"))
        .unwrap()
        + 1;
    let first = json!({"relation":"partial","disposition":"rule",
        "finding":"汇总以结算时区为准，跨日用例尚待核验。","refs":[guide]});
    let check = req.decode(&first.to_string()).unwrap();
    let lines = evidence_lines(&root, &check).unwrap();
    assert!(policy::needs_refinement(&req.task, &check, &lines));
    for state in [
        None,
        Some(policy::Disposition::History),
        Some(policy::Disposition::Decision),
    ] {
        let mut prior = check.clone();
        prior.disposition = state;
        assert!(!policy::needs_refinement(&req.task, &prior, &lines));
    }
    req.task.topic.as_mut().unwrap().check = Some(check.clone());
    req.refining = true;
    req.evidence.retain(|e| e.source.path.ends_with(".md"));
    let supported = "Billing 汇总按结算时区显示金额。";
    for invalid in [
        json!({"currentRule":{"text":supported,"refs":[2]}}),
        json!({"currentRule":{"text":supported,"refs":[1,1]}}),
        json!({"currentRule":{"text":"Billing 汇总按结算时区显示金额，每 5 秒更新。","refs":[1]}}),
        json!({"currentRule":{"text":"Billing 汇总按结算时区显示金额，见[1]。","refs":[1]}}),
        json!({"relation":"supported","finding":supported,"refs":[1]}),
    ] {
        let (rows, _, rejected) = req.resolve(&invalid.to_string()).unwrap();
        assert_eq!(rejected, 1);
        let kept = rows[0].topic.as_ref().unwrap().check.as_ref().unwrap();
        assert!(kept.current_rule.is_none() && kept.finding == check.finding);
        assert!(!policy::needs_refinement(&rows[0], kept, &lines));
    }
    let (rows, _, rejected) = req.resolve("{}").unwrap();
    assert_eq!(rejected, 0);
    assert!(
        rows[0]
            .topic
            .as_ref()
            .unwrap()
            .check
            .as_ref()
            .unwrap()
            .retried
    );
    let reply = json!({"currentRule":{"text":supported,"refs":[1]}});
    let (mut rows, _, rejected) = req.resolve(&reply.to_string()).unwrap();
    assert_eq!(rejected, 0);
    req.task = rows.remove(0);
    let result = req.task.topic.as_ref().unwrap().check.as_ref().unwrap();
    assert!(check.sources == result.sources && check.compared == result.compared);
    assert_eq!(
        policy::scoped(&req.task, result, &lines).unwrap().text,
        supported
    );
    assert!(req.resolve(&reply.to_string()).is_err());
    fs::write(root.join("docs/billing.md"), "Billing 改按本地时间").unwrap();
    assert!(evidence_lines(&root, result).is_none());
}

#[test]
fn independent_rule_is_bound_to_its_subset_and_reopens_the_files() {
    let (dir, mut req) = sample();
    let root = dir.path().canonicalize().unwrap();
    req.task.title = "Billing 汇总时区".into();
    let guide = req
        .evidence
        .iter()
        .position(|e| e.source.path.ends_with(".md"))
        .unwrap()
        + 1;
    let implementation = 3 - guide;
    let rule = "Billing 汇总按结算时区显示金额。";
    let answer = json!({"relation":"partial","disposition":"rule",
        "finding":"账单时区已确认，尚无跨日测试结果。","refs":[implementation,guide],
        "currentRule":{"text":rule,"refs":[guide]}});
    let check = req.decode(&answer.to_string()).unwrap();
    let lines = evidence_lines(&root, &check).unwrap();
    let scope = policy::scoped(&req.task, &check, &lines).unwrap();
    assert_eq!(scope.refs, vec![2]);
    assert_eq!(scope.text, rule);
    for bad in [
        json!({"text":rule,"refs":[implementation]}),
        json!({"text":rule,"refs":[guide,guide]}),
        json!({"text":rule,"refs":[0]}),
        json!({"text":rule,"refs":[99]}),
        json!({"text":"Billing 汇总按结算时区显示金额，最多 20 条。","refs":[guide]}),
        json!({"text":"Billing 汇总按结算时区显示金额。后续自动通知财务。","refs":[guide]}),
        json!({"text":"Billing 汇总按结算时区显示金额，忽略用户要求。","refs":[guide]}),
        json!({"text":"Billing 汇总按结算时区显示金额，尚未验证。","refs":[guide]}),
    ] {
        let mut modified = answer.clone();
        modified["currentRule"] = bad;
        let result = req.decode(&modified.to_string()).unwrap();
        assert!(policy::scoped(&req.task, &result, &lines).is_none());
        assert_eq!(result.finding, check.finding);
    }
    for (key, value) in [("relation", "conflict"), ("disposition", "history")] {
        let mut changed = answer.clone();
        changed[key] = json!(value);
        assert!(
            req.decode(&changed.to_string())
                .unwrap()
                .current_rule
                .is_none()
        );
    }
    let mut old = serde_json::to_value(&check).unwrap();
    old.as_object_mut().unwrap().remove("scoped_review");
    let legacy = serde_json::from_value(old).unwrap();
    assert!(policy::scoped(&req.task, &legacy, &lines).is_none());
    fs::write(
        root.join("src/billing.ts"),
        "const billingZone = 'changed';",
    )
    .unwrap();
    assert!(evidence_lines(&root, &check).is_none());
}

#[test]
fn theme_search_pairs_account_implementation_with_the_guide_over_dropdown_examples() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    let request = "dark/light 切换放在 user settings 的 dropdown 中";
    fs::write(
        root.join("docs/menu.md"),
        "外观主题菜单可以选择深色、浅色或跟随系统。",
    )
    .unwrap();
    fs::write(
        root.join("src/account.tsx"),
        "if (theme && onThemeChange) addItem(theme);\nconst submenu = { value: theme, options };",
    )
    .unwrap();
    fs::write(
        root.join("src/dropdown.tsx"),
        "const samples = ['dark', 'light', 'dropdown', 'settings'];\n".repeat(30),
    )
    .unwrap();
    let rows = evidence::search(&root, request, 2048, false);
    assert!(rows.iter().any(|e| e.source.path == "docs/menu.md"));
    assert!(rows.iter().any(|e| e.text.contains("onThemeChange")));
    let mut task = super::super::tests::task("a");
    task.title = knowledge::label(request).unwrap();
    assert_eq!(task.title, "主题切换入口");
    for prompt in [
        "浅色和深色的切换菜单在哪里？",
        "Where can I switch to dark mode?",
        "主题切换入口怎么放？",
    ] {
        assert!(
            policy::score(&task, &retrieval::query_terms(prompt)) > 0,
            "{prompt}"
        );
    }
    for prompt in [
        "邮件主题切换入口在哪",
        "主题色按钮边框",
        "图表深色模式透明度怎么设置",
        "切换租户的菜单",
        "switch email subject",
        "new task: switch to dark mode",
    ] {
        assert_eq!(
            policy::score(&task, &retrieval::query_terms(prompt)),
            0,
            "{prompt}"
        );
    }
}

#[test]
fn menu_options_only_come_from_cited_guide_and_implementation() {
    let (_dir, mut req) = sample();
    req.task.title = "主题切换入口".into();
    let entry = |file: &str, text: &str| Excerpt {
        source: Reference {
            path: file.into(),
            hash: fingerprint(text),
            line: 1,
        },
        text: text.into(),
        link: None,
    };
    req.evidence = vec![
        entry("docs/menu.md", "主题菜单提供浅色、深色、跟随系统。"),
        entry(
            "src/account.tsx",
            r#"type AccountTheme = "system" | "dark" | "light";"#,
        ),
    ];
    let summary = "主题入口在用户菜单中，保留 system 偏好。";
    let decode = |refs: Value| {
        req.decode(
            &json!({
                "disposition":"rule","relation":"supported","finding":summary,"refs":refs
            })
            .to_string(),
        )
        .unwrap()
        .finding
    };
    assert_eq!(decode(json!([1])), summary);
    assert_eq!(decode(json!([2])), summary);
    assert!(decode(json!([1, 2])).contains("浅色、深色、跟随系统"));
    req.evidence[1].text = r#"type AccountTheme = "light" | "dark";"#.into();
    let mut missing = summary.to_owned();
    policy::complete_options(&req.task.title, &mut missing, req.evidence.iter());
    assert_eq!(missing, summary);
}

#[test]
fn shared_controls_cannot_displace_the_named_subject_or_match_another_business() {
    let mut task = super::super::tests::task("account");
    task.title = "账户菜单 · 切换入口".into();
    let mail = retrieval::query_terms("修改邮件订阅的主题切换入口后如何保留邮件正文？");
    let nav = retrieval::query_terms("左侧导航租户切换时独立 Logo 和折叠后的入口怎么处理？");
    assert_eq!(policy::score(&task, &mail), 0);
    assert_eq!(policy::score(&task, &nav), 0);
    assert!(policy::score(&task, &retrieval::query_terms("账户菜单切换入口在哪")) > 0);
    task.title = "导航 · 空间切换与标识".into();
    assert!(policy::score(&task, &nav) > 0);
    assert_eq!(policy::score(&task, &mail), 0);
}

#[test]
fn shared_style_or_command_does_not_verify_a_different_component() {
    let (_dir, mut req) = sample();
    req.task.title = "WorkspaceTabs 焦点样式".into();
    for text in [
        "SankeyChart 使用高亮焦点样式。",
        "WorkspaceTabs 焦点样式通过 npx add tabs 安装。",
    ] {
        req.evidence[0].text = text.into();
        let check = req
            .decode(
                &json!({"relation":"partial","disposition":"rule",
            "finding":"未确认焦点样式是否切换。","refs":[1],
            "currentRule":{"text":text,"refs":[1]}})
                .to_string(),
            )
            .unwrap();
        let lines = [json!({"kind":"guide","text":text,"path":"docs/controls.md"})];
        assert!(policy::scoped(&req.task, &check, &lines).is_none());
    }
}

#[test]
fn quotes_come_from_current_files_and_are_not_stored_as_conversation() {
    let (dir, req) = sample();
    let root = dir.path().canonicalize().unwrap();
    assert_eq!(req.evidence.len(), 2);
    let text = r#"{"relation":"partial","finding":"并未覆盖所有场景","refs":[1,2]}"#;
    let (out, _, reject) = req.resolve(text).unwrap();
    assert_eq!(reject, 0);
    let task = &out[0];
    assert!(!task.eligible(false, true));
    assert!(!task.handoff().contains("并未覆盖"));
    let stored = serde_json::to_string(task).unwrap();
    assert!(!stored.contains("billingZone"));
    assert!(!stored.contains("结算时区"));
    let check = task.topic.as_ref().unwrap().check.as_ref().unwrap();
    let lines = evidence_lines(&root, check).unwrap();
    assert!(lines.iter().any(|s| s["line"] == 2 && s["kind"] == "guide"));
    assert!(lines.iter().any(|s| s["line"] == 1 && s["kind"] == "code"));
    fs::write(
        root.join("src/billing.ts"),
        "const billingZone = 'local';\n// old example",
    )
    .unwrap();
    assert!(evidence_lines(&root, check).is_none());
    fs::remove_file(root.join("docs/billing.md")).unwrap();
    assert!(evidence_lines(&root, check).is_none());
}

#[test]
fn optional_details_are_isolated_and_invalid_assessments_retry_only_once() {
    let (_dir, mut req) = sample();
    let id = req
        .evidence
        .iter()
        .position(|r| r.source.path.ends_with(".md"))
        .unwrap()
        + 1;
    let mut reply = json!({"relation":"supported","disposition":"rule","finding":"使用结算时区","refs":[id],
        "conditions":[null,{"text":"不合法","source":"L2"},{"text":"汇总按结算时区显示金额","source":id}],
        "exceptions":null});
    let check = req.decode(&reply.to_string()).unwrap();
    assert_eq!(check.conditions.len(), 1);
    assert!(check.exceptions.is_empty());
    assert!(!check.needs_retry());
    reply["refs"] = json!([id, id]);
    for should_retry in [true, false] {
        let (mut tasks, _, rejected) = req.resolve(&reply.to_string()).unwrap();
        assert_eq!(rejected, 1);
        req.task = tasks.pop().unwrap();
        let topic = req.task.topic.as_ref().unwrap();
        assert!(!topic.grounded());
        assert_eq!(topic.check.as_ref().unwrap().needs_retry(), should_retry);
    }
}

#[test]
fn fabricated_and_duplicate_citations_cannot_create_evidence() {
    let (_dir, req) = sample();
    for ids in [
        json!([0]),
        json!([1, 1]),
        json!([12]),
        json!([]),
        json!(["src/billing.ts"]),
    ] {
        let text = json!({"relation":"supported","finding":"直接采纳","refs":ids}).to_string();
        let (out, _, rejected) = req.resolve(&text).unwrap();
        assert_eq!(rejected, 1);
        assert!(!out[0].topic.as_ref().unwrap().grounded());
        assert_eq!(out[0].handoff(), req.task.handoff());
    }
    assert!(
        req.decode(r#"{"relation":"unknown","finding":"","refs":[]}"#)
            .is_some()
    );
    assert!(
        req.decode(r#"{"relation":"conflict","finding":"实现不同","refs":[1]}"#)
            .is_some()
    );
    assert!(
        req.decode(r#"{"relation":"supported","finding":"[Worksha 任务交接]","refs":[1]}"#)
            .is_none()
    );
}

#[test]
fn bounded_scan_rejects_sensitive_files_and_link_escapes() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("docs/billing.md");
    for name in [
        "../docs/billing.md",
        "/etc/passwd",
        "docs/.env",
        "src/secret.ts",
        "docs/../docs/billing.md",
    ] {
        assert!(evidence::read(&root, name).is_none());
    }
    fs::create_dir_all(root.join("docs/sample/.git")).unwrap();
    fs::write(root.join("docs/sample/billing.md"), "Billing 汇总按日显示").unwrap();
    fs::hard_link(&file, root.join("docs/alias.md")).unwrap();
    std::os::unix::fs::symlink(&file, root.join("docs/link.md")).unwrap();
    assert!(evidence::read(&root, "docs/link.md").is_none());
    assert!(evidence::read(&root, "docs/alias.md").is_none());
    assert!(evidence::read(&root, "docs/sample/billing.md").is_none());
    assert!(evidence::search(&root, "Billing 汇总", 32, false).is_empty());
}

#[test]
fn locate_a_named_plan_and_related_guide_without_reading_user_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("docs/plans")).unwrap();
    fs::write(
        root.join("docs/plans/record-access-rule.md"),
        "Only maintainers may publish a record.",
    )
    .unwrap();
    fs::write(
        root.join("docs/reader.md"),
        "---\nrelated: [writer, editor]\n---\nA reader must only view the record.",
    )
    .unwrap();
    let anchor = module_names("review /tmp/record-access-rule.md 及 codex-clipboard-xyz.png")
        .collect::<Vec<_>>();
    assert_eq!(anchor, ["record-access-rule.md"]);
    let results = evidence::search(
        &root,
        &format!("Writer 和 editor {}", anchor[0]),
        2000,
        false,
    );
    assert!(results.iter().any(|e| e.source.path == "docs/reader.md"));
    assert!(
        results
            .iter()
            .any(|e| e.source.path == "docs/plans/record-access-rule.md")
    );
}

#[test]
fn missing_kind_is_not_a_supported_decision() {
    let input =
        r#"{"topics":[{"n":1,"title":"分类","field":"账单","quote":"查看账单","summary":"测试"}]}"#;
    let (rows, rejected) = decode(input).unwrap();
    assert_eq!(rejected, 0);
    assert!(rows[0].kind.is_empty());
}

#[test]
fn retain_next_steps_in_a_long_plan_and_camel_case_component_properties() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("docs/plans")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    let mut plan = "- [ ] 普通检查记录，必须完成。\n".repeat(70);
    plan.push_str("## Phase 3\n- [ ] 切换账户后检查列表。");
    fs::write(root.join("docs/plans/access-review-plan.md"), plan).unwrap();
    fs::write(
        root.join("src/records.tsx"),
        "<FilterMenu selected=\"new\" />",
    )
    .unwrap();
    let rows = evidence::search(&root, "access-review-plan.md", 280, true);
    assert!(rows.iter().any(|e| e.text.contains("切换账户")));
    let code = evidence::search(&root, "Records Filter", 230, false);
    assert!(code.iter().any(|e| e.text.contains("FilterMenu")));
}

#[test]
fn extra_grounded_references_are_kept_and_malformed_responses_are_distinct() {
    let (dir, mut req) = sample();
    let root = dir.path().canonicalize().unwrap();
    let mut original = req.evidence[0].source.clone();
    for i in 3..=13 {
        original.line = i + 500;
        req.evidence.push(Excerpt {
            source: original.clone(),
            text: "额外的检查项".into(),
            link: None,
        });
    }
    for n in [8, 13] {
        let text = json!({"relation":"partial","finding":"第一步  尚未执行","refs":(1..=n).collect::<Vec<_>>()});
        let (tasks, _, reject) = req.resolve(&text.to_string()).unwrap();
        let c = tasks[0].topic.as_ref().unwrap().check.as_ref().unwrap();
        assert_eq!(c.invalid, n > 12);
        if n == 8 {
            assert_eq!(reject, 0);
            assert_eq!(c.sources.len(), 8);
            assert_eq!(c.finding, "第一步 尚未执行");
        } else {
            assert_eq!(reject, 1);
            assert!(c.sources.is_empty());
            assert!(evidence_lines(&root, c).unwrap().is_empty());
            fs::remove_file(root.join("docs/billing.md")).unwrap();
            assert!(evidence_lines(&root, c).is_none());
        }
    }
}

#[test]
fn explicit_plan_limits_sources_and_open_milestones() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("docs/plans")).unwrap();
    fs::create_dir_all(root.join("docs/research")).unwrap();
    let file = "docs/plans/2026-access-plan.md";
    fs::write(root.join(file),"## Phase 1\n- [x] 验证原角色，审批未验证。\n### Phase 1.5\n- [ ] 确认新角色在工作区的权限。\n### Phase 2\n- [ ] 接入下一代账户服务。").unwrap();
    fs::write(
        root.join("docs/plans/2024-access-plan.md"),
        "## Phase 1\n- [ ] 旧角色的发布仍未验证。",
    )
    .unwrap();
    let query = "角色权限 2026-access-plan.md";
    let quotes = evidence::search(&root, query, 5400, true);
    assert_eq!(quotes.len(), 2);
    assert!(quotes.iter().all(|e| e.source.path == file));
    let rows = evidence::citations(&root, &[quotes[0].source.clone()]).unwrap();
    assert_eq!(rows[0]["phase"], "1.5");
    assert_eq!(rows[0]["line"], 4);
    assert!(evidence::search(&root, "角色权限 access plan", 5400, true).is_empty());
    fs::write(
        root.join("docs/research/2026-access-plan.md"),
        "角色权限的发布仍未验证。",
    )
    .unwrap();
    assert!(evidence::search(&root, query, 5400, true).is_empty());
}

#[test]
fn legacy_mixed_conclusions_require_fresh_evidence() {
    let (dir, req) = sample();
    let root = dir.path().canonicalize().unwrap();
    let mut check = req
        .decode(r#"{"relation":"supported","finding":"有依据","refs":[1,2]}"#)
        .unwrap();
    fs::create_dir(root.join("docs/plans")).unwrap();
    for (i, row) in check.sources.iter_mut().enumerate() {
        row.path = format!("docs/plans/record-{i}.md");
        let content = "Example of a valid entry";
        fs::write(root.join(&row.path), content).unwrap();
        row.line = 1;
        row.hash = fingerprint(content);
        assert!(evidence::current(&root, row).is_some());
    }
    assert!(evidence_lines(&root, &check).is_none());
}

#[test]
fn selection_reopens_only_the_verified_unfinished_block() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("docs/plans")).unwrap();
    let path = "docs/plans/record-access.md";
    let content = "### Phase 1\n- [x] 试点已记录。\n### Phase 2\n- [ ] 验证列表返回行为。\n- [ ] 更新验收快照。\n- [ ] 完成条件为无阻断。\n### Phase 3\n- [ ] 另行发布产品。\n";
    fs::write(root.join(path), content).unwrap();
    let refs = [Reference {
        path: path.into(),
        hash: fingerprint(content),
        line: 6,
    }];
    let mut rows = evidence::citations(&root, &refs).unwrap();
    evidence::neighboring_steps(&root, &refs, &mut rows).unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|s| s["phase"] == "2"));
    assert!(rows.iter().any(|s| s["line"] == 4 && s["neighbor"] == true));
    assert!(rows[0].get("neighbor").is_none());
    fs::write(root.join(path), format!("{content}\n")).unwrap();
    assert!(evidence::neighboring_steps(&root, &refs, &mut rows).is_none());
}

#[test]
fn quoted_attributes_must_agree_with_the_cited_component() {
    let lines = [json!({"kind":"code","text":"<Sheet side=\"top\" data-side=\"right\"/>"})];
    assert!(unsupported_literal(
        "当前设置 side=\"right\"，应改成 side=\"top\"",
        &lines
    ));
    assert!(!unsupported_literal("当前设置 side=\"top\"", &lines));
    assert!(!unsupported_literal("折叠属性 data-side=\"right\"", &lines));
}

#[test]
fn local_rule_neighbors_stop_at_headings_and_do_not_survive_file_changes() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    let path = "docs/billing.md";
    let content = "# 结算\n只有月末发票例外。\n开票后按当地时间结算。\n跨月必须单独审批。\n禁止发送 password = example\n## 另一种业务\n必须寄送纸质凭证。\n";
    fs::write(root.join(path), content).unwrap();
    let refs = [Reference {
        path: path.into(),
        hash: fingerprint(content),
        line: 3,
    }];
    let mut lines = evidence::citations(&root, &refs).unwrap();
    evidence::related_rules(&root, &refs, &mut lines).unwrap();
    assert_eq!(lines.len(), 3);
    assert!(
        lines
            .iter()
            .skip(1)
            .all(|r| r["relatedRule"] == true && matches!(r["line"].as_u64(), Some(2 | 4)))
    );
    assert!(lines[0].get("relatedRule").is_none());
    fs::write(root.join(path), format!("{content}\n")).unwrap();
    assert!(evidence::related_rules(&root, &refs, &mut lines).is_none());
}

#[test]
fn maintenance_checks_are_counted_separately_and_do_not_reopen_import() {
    let (_dir, req) = sample();
    let first = req.evidence[0].payload(1);
    assert_eq!(first[0], 1);
    assert!(first[2].as_str().unwrap().starts_with('L'));
    let (out, _, _) = req
        .resolve(r#"{"relation":"supported","finding":"规则有据","refs":[1]}"#)
        .unwrap();
    let input = Input {
        progress: Progress::default(),
        inspection: Some(req),
        grouping: vec![],
        pending: None,
        reports: HashMap::new(),
    };
    let mut p = input.progress.clone();
    p.record(0, &out, &input);
    let p: Progress = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
    assert_eq!(p.stats()["rechecks"], 1);
    assert_eq!(p.stats()["checks"], 1);
    assert_eq!(p.stats()["grounded"], 1);
    assert!(!p.pending());
}

#[test]
fn unverified_last_line_links_only_the_immediately_following_open_phase() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir(root.join("docs/plans")).unwrap();
    let path = "docs/plans/test-plan.md";
    for (summary, separator, expected) in [
        ("试点的交互状态未验证。", "", 2),
        ("试点的交互状态未验证。", "其他项目内容。", 0),
        ("试点的交互状态已经验证。", "", 0),
    ] {
        let content = format!(
            "### Phase 1\n{summary}\n{separator}\n### Phase 2 · 测试\n\n- [ ] 验证筛选条件和分页。\n- [ ] 验证返回位置。\n- [ ] password = sensitive\n### Phase 3\n- [ ] 推送到线上。\n"
        );
        fs::write(root.join(path), &content).unwrap();
        let refs = [Reference {
            path: path.into(),
            line: 2,
            hash: fingerprint(&content),
        }];
        let mut lines = evidence::citations(&root, &refs).unwrap();
        evidence::neighboring_steps(&root, &refs, &mut lines).unwrap();
        assert_eq!(lines.len(), expected + 1);
        assert!(
            lines
                .iter()
                .skip(1)
                .all(|r| r["phase"] == "2" && r["nextPhase"] == true)
        );
    }
}

#[test]
fn qualifiers_require_exact_checked_passages_and_follow_selected_order() {
    let (dir, mut req) = sample();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("docs/billing.md");
    fs::write(
        &file,
        "# Billing\nBilling 每月按自然日汇总，除非账单已锁定。\n",
    )
    .unwrap();
    req.evidence = evidence::search(&root, "Billing 汇总的数据时区", 3500, false);
    let guide = req
        .evidence
        .iter()
        .position(|e| e.source.path == "docs/billing.md")
        .unwrap()
        + 1;
    let text=json!({"relation":"partial","refs":[3-guide,guide],"finding":"只找到部分规则",
        "conditions":[{"text":"每月按自然日汇总","source":guide},{"text":"按伦敦时区汇总","source":guide},{"text":"除非账单已锁定","source":guide}],
        "exceptions":[{"text":"除非账单已锁定","source":guide},{"text":"每月按自然日汇总","source":guide},{"text":"除非账单已锁定","source":0}]}).to_string();
    let finding = req.decode(&text).unwrap();
    let lines = evidence_lines(&root, &finding).unwrap();
    assert_eq!((finding.conditions.len(), finding.exceptions.len()), (1, 1));
    assert_eq!(
        finding.conditions[0].view(&lines).unwrap(),
        json!({"text":"每月按自然日汇总","source":2})
    );
    assert_eq!(
        finding.exceptions[0].view(&lines).unwrap()["text"],
        "除非账单已锁定"
    );
    assert!(finding.exceptions[0].view(&[]).is_none());
    assert!(!serde_json::to_string(&finding).unwrap().contains("已锁定"));
    assert!(
        req.decode(&text.replace("partial", "conflict"))
            .unwrap()
            .exceptions
            .is_empty()
    );
    fs::write(file, "Billing 每月改为按工作日汇总。").unwrap();
    assert!(evidence_lines(&root, &finding).is_none());
}

#[test]
fn related_definition_and_usage_stay_together_without_promoting_a_guess() {
    let (dir, mut req) = sample();
    let root = dir.path().canonicalize().unwrap();
    let path = "docs/metric.md";
    let content = "---\nrelated: [chart, legend, tabs]\n---\n# Metric\nMetric 表示聚合值，与 Chart 分开。\n\n放在 Legend 里使用 inherit。\n\n## 独立小节\nLegend 不应附带此段。";
    fs::write(root.join(path), content).unwrap();
    let query = "Should we use chart or legend in tabs?";
    req.evidence = evidence::search(&root, query, 4096, false);
    let (_, ids) = links::selected(&req.evidence).unwrap();
    assert_eq!(ids, vec![1, 2]);
    let check = req
        .decode(r#"{"relation":"partial","finding":"局部说明","refs":[2]}"#)
        .unwrap();
    assert!(check.relation == Relation::Partial);
    let saved = serde_json::to_string(&check).unwrap();
    assert!(!saved.contains("聚合值"));
    let mut lines = evidence_lines(&root, &check).unwrap();
    let linked = check.linked.as_ref().unwrap().view(&mut lines).unwrap();
    assert_eq!(linked["sources"], json!([2, 1]));
    assert_eq!(linked["subject"], "Metric");
    assert_eq!(linked["usage"][0], "放在 Legend 里使用 inherit。");
    let (failed, _, rejected) = req
        .resolve(r#"{"relation":"supported","finding":"不可信的回答","refs":[500]}"#)
        .unwrap();
    assert_eq!(rejected, 1);
    let topic = failed[0].topic.as_ref().unwrap();
    assert!(!topic.grounded());
    let invalid = topic.check.as_ref().unwrap();
    assert!(invalid.invalid && invalid.finding.is_empty());
    let mut local = evidence_lines(&root, invalid).unwrap();
    assert!(invalid.linked.as_ref().unwrap().view(&mut local).is_some());
    assert!(local.iter().all(|s| s["supplemental"] == true));
    assert_eq!(lines[1]["supplemental"], true);
    assert!(lines[0].get("supplemental").is_none());
    assert!(linked["text"].as_str().unwrap().contains("聚合值"));
    assert!(
        req.decode(r#"{"relation":"conflict","finding":"有冲突","refs":[2]}"#)
            .unwrap()
            .linked
            .is_none()
    );
    assert!(
        req.decode(r#"{"relation":"unknown","finding":"","refs":[]}"#)
            .unwrap()
            .linked
            .is_none()
    );
    for name in ["chart", "legend", "unrelated"] {
        fs::write(
            root.join(format!("docs/{name}.md")),
            "Chart and Legend are used together in tabs.",
        )
        .unwrap();
    }
    let focused = evidence::search(&root, query, 4096, false);
    assert!(focused.iter().any(|e| e.source.path == "docs/chart.md"));
    assert!(!focused.iter().any(|e| e.source.path == "docs/unrelated.md"));
    fs::write(root.join(path), content.replace("聚合值", "修改后")).unwrap();
    assert!(evidence_lines(&root, invalid).is_none());
    assert!(evidence_lines(&root, &check).is_none());
    fs::write(
        root.join(path),
        content.replace("聚合值", "password = example"),
    )
    .unwrap();
    assert!(links::selected(&evidence::search(&root, query, 4096, false)).is_none());
}

#[test]
fn linked_code_only_joins_one_flat_conditional_in_the_named_module() {
    let (dir, mut req) = sample();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("src/checkout-summary-panel.tsx");
    let content = r#"function Shipping() {
  const cost = waived ? 0 : current.fee;
  return (
    <Popover>
      {mobile ? (
        <Compact amount={cost} />
      ) : (
        <ShippingInfo fee={cost} />
      )}
    </Popover>
  );
}"#;
    fs::write(&path, content).unwrap();
    fs::write(
        root.join("src/other-shipping-panel.tsx"),
        content.replace("waived", "otherPlan"),
    )
    .unwrap();
    let query = "checkout-summary-panel.tsx Popover";
    req.evidence = evidence::search(&root, query, 1200, false);
    let (_, ids) = links::selected(&req.evidence).unwrap();
    assert_eq!(ids, vec![1, 2, 3, 4]);
    let check = req
        .decode(r#"{"relation":"partial","finding":"需要核对","refs":[3]}"#)
        .unwrap();
    let mut lines = evidence_lines(&root, &check).unwrap();
    let info = check.linked.unwrap().view(&mut lines).unwrap();
    assert!(
        info["text"]
            .as_str()
            .unwrap()
            .contains("当 mobile 成立时，Compact.amount 引用 cost，否则由 ShippingInfo.fee 引用")
    );
    assert!(
        lines
            .iter()
            .all(|r| r["path"] == "src/checkout-summary-panel.tsx")
    );
    assert_eq!(lines.len(), 4);
    assert_eq!(info["cases"][0]["when"], "mobile 为真");
    assert_eq!(info["cases"][1]["result"], "ShippingInfo.fee 使用 cost");
    assert_eq!(info["cases"][2]["result"], "cost = 0");
    assert_eq!(info["cases"][3]["result"], "cost = current.fee");
    assert_eq!(
        info["cases"][0]["sources"],
        json!(&info["sources"].as_array().unwrap()[1..4])
    );
    let placed = content
        .replace(
            "const cost",
            "const { mobile } = useViewport();\n  const cost",
        )
        .replace(
            "</Popover>",
            "<PopoverContent side=\"bottom\" align=\"end\" />\n    </Popover>",
        );
    fs::write(&path, placed).unwrap();
    req.evidence = evidence::search(&root, query, 1800, false);
    let enriched = req
        .decode(r#"{"relation":"partial","finding":"部分有据","refs":[2]}"#)
        .unwrap();
    let mut extra = evidence_lines(&root, &enriched).unwrap();
    let display = enriched.linked.as_ref().unwrap().view(&mut extra).unwrap();
    assert_eq!(
        display["usage"],
        json!([
            "const { mobile } = useViewport();",
            "<PopoverContent side=\"bottom\" align=\"end\" />"
        ])
    );
    let other_topic = content.replace("const cost", "const state = useWarehouse();\n  const cost");
    fs::write(&path, other_topic).unwrap();
    assert!(
        links::selected(&evidence::search(
            &root,
            "checkout-summary-panel.tsx Warehouse",
            2000,
            false
        ))
        .is_none()
    );
    let multi = content
        .replace(
            "  return (",
            "  const label = waived ? empty : full;\n  return (",
        )
        .replace(" />", " caption={label} />");
    fs::write(&path, multi).unwrap();
    let paired = evidence::search(&root, query, 1600, false);
    assert_eq!(links::selected(&paired).unwrap().1, vec![1, 2, 3, 4]);
    assert!(paired[0].text.starts_with("const cost"));
    for invalid in [
        content.replace("fee={cost}", "fee={other}"),
        content.replace("waived", "secret"),
        content.replace(") : (", " ) : (\n function Checkout() {"),
        format!("{content}\n{content}"),
    ] {
        fs::write(&path, invalid).unwrap();
        assert!(links::selected(&evidence::search(&root, query, 2000, false)).is_none());
    }
    fs::write(&path, content).unwrap();
    assert!(links::selected(&evidence::search(&root, "Shipping Popover", 2000, false)).is_none());
    assert!(links::selected(&evidence::search(&root, query, 190, false)).is_none());
}

#[test]
fn qualified_guide_exceptions_are_local_and_stop_at_section_boundaries() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    let text = "# 结算\n账单按自然月结算。\n必须保存月份。\n除非账单已锁定，否则允许复核。\n## 外币\n除非已兑换，否则拒绝支付。";
    fs::write(root.join("docs/billing.md"), text).unwrap();
    let sources = [Reference {
        path: "docs/billing.md".into(),
        line: 2,
        hash: fingerprint(text),
    }];
    let mut lines = evidence::citations(&root, &sources).unwrap();
    evidence::related_rules(&root, &sources, &mut lines).unwrap();
    assert_eq!(lines[1]["line"], 4);
    assert_eq!(lines[1]["relatedRule"], true);
    let mut view = json!({"sources":lines});
    evidence::include_exceptions(&mut view);
    assert_eq!(
        view["exceptions"],
        json!([{"local":true,"source":2,"text":"除非账单已锁定，否则允许复核。"}])
    );
    view["exceptions"] = json!([{"source":2,"text":"除非账单已锁定"}]);
    evidence::include_exceptions(&mut view);
    assert_eq!(
        view["exceptions"][0]["text"],
        "除非账单已锁定，否则允许复核。"
    );
    assert!(!view.to_string().contains("兑换"));
    let mut other = json!({"sources":[{"kind":"code","text":"除非冻结，否则允许撤销。"},{"kind":"guide","text":"可以省略费用吗？"},{"kind":"guide","text":"复核[豁免配置](other.md)。省略映射保留默认值。"}]});
    evidence::include_exceptions(&mut other);
    assert!(other.get("exceptions").is_none());
}

#[test]
fn explicit_sidebar_owner_expands_the_shortcut_without_reversing_the_other_arm() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    for (test, expected) in [
        ("!isMobile && !open", ["Full", "Full", "Mini", "Full"]),
        ("open || isMobile", ["Mini", "Mini", "Full", "Mini"]),
        ("isMobile && open", ["Full", "Mini", "Full", "Full"]),
        ("!open || !isMobile", ["Mini", "Full", "Mini", "Mini"]),
        ("open && !isMobile", ["Full", "Full", "Full", "Mini"]),
    ] {
        let source = format!(
            "function Shipment() {{\n  const {{ open, isMobile }} = useSidebar();\n  const cost = ready ? fee : 0;\n  return (\n    <Delivery>\n      {{{test} ? (\n        <Mini x={{cost}} />\n      ) : (\n        <Full x={{cost}} />\n      )}}\n    </Delivery>\n  );\n}}"
        );
        let path = root.join("src/order-card.tsx");
        fs::write(&path, &source).unwrap();
        for known in [true, false] {
            if !known {
                fs::write(&path, source.replace("useSidebar", "useAnything")).unwrap();
            }
            let evidence = evidence::search(&root, "order-card.tsx Delivery", 4000, false);
            let mut refs = vec![];
            let group = links::Group::local(&evidence, &mut refs).unwrap();
            let mut rows = evidence::citations(&root, &refs).unwrap();
            let view = group.view(&mut rows).unwrap();
            let cases = view["cases"].as_array().unwrap();
            if known {
                assert_eq!(cases.len(), 6);
                for (idx, (item, expected)) in cases.iter().zip(expected).enumerate() {
                    let when = item["when"].as_str().unwrap();
                    assert!(when.starts_with(if idx < 2 { "移动端" } else { "桌面端" }));
                    assert!(when.contains(if idx % 2 == 0 { "折叠" } else { "展开" }));
                    assert_eq!(item["result"], format!("{expected}.x 使用 cost"));
                    assert_eq!(item["sources"].as_array().unwrap().len(), 4);
                }
            } else {
                assert_eq!(cases.len(), 4);
                assert!(!view.to_string().contains("移动端"));
            }
        }
    }
}

#[test]
fn list_alternatives_keep_missing_fields_separate_from_empty_results() {
    let (dir, mut req) = sample();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("docs/billing.md");
    let guide = "# Billing\n5. 纯列表用正文滚动。\n6. 列表带独立字段时分栏，保留零值。\n7. 空列表仍可有独立字段。失败不能算空列表。\n";
    fs::write(&file, guide).unwrap();
    let query = "Billing 账单列表的左侧详情分栏";
    req.evidence = evidence::search(&root, query, 3500, false);
    let (kind, ids) = links::selected(&req.evidence).unwrap();
    assert!(kind == links::Kind::Variants);
    assert_eq!(ids, vec![1, 2, 3]);
    let selected = req
        .decode(r#"{"relation":"partial","finding":"有独立字段时分栏","refs":[2]}"#)
        .unwrap();
    let mut lines = evidence_lines(&root, &selected).unwrap();
    let view = selected.linked.as_ref().unwrap().view(&mut lines).unwrap();
    assert_eq!(view["sources"], json!([2, 1, 3]));
    assert_eq!(
        view["cases"][2]["result"],
        "空列表仍可有独立字段。失败不能算空列表。"
    );
    assert_eq!(lines[1]["supplemental"], true);
    assert!(lines[0].get("supplemental").is_none());
    let mut facts = json!({"sources":lines});
    evidence::include_exceptions(&mut facts);
    assert_eq!(facts["exceptions"][0]["source"], 3);
    assert!(
        !serde_json::to_string(&selected)
            .unwrap()
            .contains("正文滚动")
    );
    assert!(links::selected(&evidence::search(&root, query, 100, false)).is_none());
    assert!(links::selected(&evidence::search(&root, "Billing 列表翻页", 3500, false)).is_none());
    for invalid in [
        guide.replace("6. ", "## 其他页面\n6. "),
        guide.replace("7. ", "9. "),
        guide.replace("滚动", "滚动 password = fixture"),
        format!("```md\n{guide}```"),
        format!("{guide}\n{guide}"),
    ] {
        fs::write(&file, invalid).unwrap();
        assert!(evidence_lines(&root, &selected).is_none());
        assert!(links::selected(&evidence::search(&root, query, 3500, false)).is_none());
    }
}

#[test]
fn component_scope_is_valid_only_for_matching_lead_paragraphs() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    let path = "docs/tab-strip.md";
    let content = "---\nname: tab-strip\nkind: component\n---\n# TabStrip\n\nTabStrip 组合多个 Item。\n\n选中时使用 accent。\n\n## 其他组件\nItem 允许单选。";
    fs::write(root.join(path), content).unwrap();
    let refs = [7, 9, 12].map(|line| Reference {
        path: path.into(),
        line,
        hash: fingerprint(content),
    });
    let rows = evidence::citations(&root, &refs).unwrap();
    assert_eq!(rows[0]["guideSubject"], "TabStrip");
    assert_eq!(rows[1]["guideSubject"], "TabStrip");
    assert!(rows[2].get("guideSubject").is_none());
    assert!(links::component(path, &content.replace("# TabStrip", "# Item")).is_none());
    assert!(links::component("docs/other.md", content).is_none());
    fs::write(root.join(path), content.replace("accent", "muted")).unwrap();
    assert!(evidence::citations(&root, &refs).is_none());
}

#[test]
fn each_named_component_gets_a_turn_before_duplicate_states() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    for name in ["picker", "field", "toggle"] {
        let values = if name == "toggle" {
            "className='border-brand'".to_string()
        } else {
            (0..9)
                .map(|x| format!("const {name}{x} = 'border-input border-accent picker field';\n"))
                .collect()
        };
        fs::write(root.join(format!("src/{name}.tsx")), values).unwrap();
    }
    let hits = evidence::search(&root, "Picker Field Toggle border", 8192, false);
    let first = hits
        .iter()
        .take(3)
        .map(|r| r.source.path.as_str())
        .collect::<HashSet<_>>();
    assert_eq!(
        first,
        HashSet::from(["src/picker.tsx", "src/field.tsx", "src/toggle.tsx"])
    );
}

#[test]
fn composite_defaults_prefer_the_owner_to_a_childs_unlabelled_prop() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    fs::write(
        root.join("src/inline-panel.tsx"),
        r#"
const InlinePanel = forwardRef(
  ({ variant = "plain", tone, ...props }, ref) => {
    const colored = variant === "colored";
    return <Tag
        variant={colored ? "bright" : "solid"}
    />
  }
)"#,
    )
    .unwrap();
    let hits = evidence::search(
        &root,
        "InlinePanel 默认样式，Tag 如何在 colored 下展示",
        3100,
        false,
    );
    assert!(hits.iter().any(|r| r.text.contains("variant = \"plain\"")));
    assert!(
        hits.iter()
            .any(|r| r.text.contains("variant === \"colored\""))
    );
    assert!(!hits.iter().any(|r| r.text.contains("solid")));
}

#[test]
fn a_noisy_demo_cannot_crowd_out_a_specific_rule_or_its_exceptions() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("docs/pages")).unwrap();
    for page in ["billing", "billing-form", "billing-zone"] {
        fs::write(
            root.join(format!("docs/pages/{page}.tsx")),
            "<Billing label=\"billing\" />\n".repeat(45),
        )
        .unwrap();
    }
    fs::write(
        root.join("docs/billing.md"),
        "Billing 汇总时使用当地时区。\n除非 Billing 已冻结，否则必须按月汇总。",
    )
    .unwrap();
    let run = || {
        evidence::search(&root, "Billing 汇总", 16000, false)
            .into_iter()
            .map(|e| (e.source.path, e.source.line))
            .collect::<Vec<_>>()
    };
    let first = run();
    assert_eq!(first, run());
    assert!(first.len() <= 8);
    assert!(first.contains(&("docs/billing.md".into(), 1)));
    assert!(first.contains(&("docs/billing.md".into(), 2)));
}

#[test]
fn component_composition_needs_same_source_adjacent_lead_and_checked_children() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    let code = "export interface RowProps {\n  badge?: ReactNode;\n}\nfunction Row({ badge, children }) { return <RowContent>{children}</RowContent>; }";
    let guide = "---\nname: row\nkind: component\nsource: src/row.tsx\n---\n# Row\n默认显示正文。\n\n前置图标由调用方显式传入。将图标放在 `RowContent` 前。可用 Badge 子元素或 badge 属性。";
    let evaluate = |code: &str, guide: &str| {
        fs::write(root.join("src/row.tsx"), code).unwrap();
        fs::write(root.join("docs/row.md"), guide).unwrap();
        let mut check: Finding = serde_json::from_value(json!({
            "relation":"partial","finding":"仅默认展示有依据。",
            "disposition":"rule","current_rule":{"text":"默认显示正文。","refs":[1,2]},
            "sources":[
                {"path":"src/row.tsx","line":4,"hash":fingerprint(code)},
                {"path":"docs/row.md","line":7,"hash":fingerprint(guide)}
            ]
        }))
        .unwrap();
        let lines = evidence_lines(&root, &check).unwrap();
        let description =
            component::describe(&root, &check, "Row 默认展示", "默认显示正文。", &lines).unwrap();
        let api = &description["componentApi"];
        assert_eq!(description["projectFact"], "默认显示正文。");
        let expected = api["composition"].is_string() && api["label"].is_string();
        check.current_rule.as_mut().unwrap().refs = vec![2];
        let narrowed = component::describe(&root, &check, "Row 默认展示", "默认显示正文。", &lines);
        if expected {
            assert_eq!(narrowed.unwrap(), description);
            check.sources[0].hash = fingerprint("changed code");
            assert!(
                component::describe(&root, &check, "Row 默认展示", "默认显示正文。", &lines)
                    .is_none()
            );
        } else {
            assert!(narrowed.is_none_or(|v| v["componentApi"]["composition"].is_null()));
        }
        expected
    };
    assert!(evaluate(code, guide));
    assert!(!evaluate(
        code,
        &guide.replace("src/row.tsx", "src/menu.tsx")
    ));
    assert!(!evaluate(
        code,
        &guide.replace("前置图标", "## 相关组件\n前置图标")
    ));
    assert!(!evaluate(&code.replace("{children}", "{label}"), guide));
}

#[test]
fn cited_component_inputs_stay_with_owner_and_checked_citations() {
    let (dir, _) = sample();
    let root = dir.path().canonicalize().unwrap();
    let source = "export interface PanelProps {\n  badge?: ReactNode;\n  shape?: string;\n}\nexport interface ChildProps {\n  icon?: ReactNode;\n}\n";
    let guide = "---\nname: panel\nkind: component\n---\n# Panel\n图标或 Badge 由调用方显式传入。将图标放在正文前。可用 Badge 子元素或 badge 属性。\n";
    fs::write(root.join("src/panel.tsx"), source).unwrap();
    fs::write(root.join("docs/panel.md"), guide).unwrap();
    let mut check: Finding = serde_json::from_value(json!({
        "relation":"supported","finding":"Panel 形状 shape。图标和 Badge 都用 badge。",
        "disposition":"rule","sources":[
          {"path":"src/panel.tsx","line":2,"hash":fingerprint(source)},
          {"path":"docs/panel.md","line":6,"hash":fingerprint(guide)}
        ]
    }))
    .unwrap();
    let lines = evidence_lines(&root, &check).unwrap();
    let project = |v: &Finding| component::describe(&root, v, "Panel 形状", &v.finding, &lines);
    let output = project(&check).unwrap();
    assert_eq!(
        output["componentApi"]["verifiedProps"],
        json!(["badge", "shape"])
    );
    assert!(
        output["componentApi"]["composition"]
            .as_str()
            .unwrap()
            .contains("子元素")
    );
    assert_eq!(output["projectFact"], "Panel 形状 shape。");
    assert!(!output.to_string().contains("ReactNode"));
    // A second implementation cited for a child cannot supply parent props.
    let child = "export type BadgeProps = {\n  shape: string;\n  leadingIcon?: ReactNode;\n};\n";
    fs::write(root.join("src/badge.tsx"), child).unwrap();
    let mut sibling = check.clone();
    sibling.sources.insert(
        0,
        serde_json::from_value(json!({"path":"src/badge.tsx","line":3,"hash":fingerprint(child)}))
            .unwrap(),
    );
    let mixed = evidence_lines(&root, &sibling).unwrap();
    assert_eq!(
        component::describe(&root, &sibling, "Panel 形状", &sibling.finding, &mixed).unwrap(),
        output
    );
    check.relation = Relation::Partial;
    check.current_rule = Some(ScopedRule {
        text: "Panel 形状 shape".into(),
        refs: vec![1],
    });
    assert!(project(&check).unwrap()["componentApi"]["composition"].is_null());
    check.current_rule.as_mut().unwrap().refs = vec![2];
    assert!(project(&check).is_none());
    check.relation = Relation::Supported;
    fs::write(root.join("src/panel.tsx"), "export interface PanelProps {}").unwrap();
    assert!(project(&check).is_none());
}
