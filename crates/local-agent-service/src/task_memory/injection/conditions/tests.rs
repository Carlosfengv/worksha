use super::*;

pub(super) fn example() -> [String; 4] {
    ["Chip.value", "Chip.value", "Bell.count", "Chip.value"].map(str::to_owned)
}

fn compare_text(formula: &Formula, question: &str, answer: &str) -> serde_json::Value {
    let c = calculate(formula, question);
    let mut result = serde_json::json!({"status":"unknown"});
    compare::apply(formula, &c.facts, answer, &mut result);
    result
}

#[test]
fn a_correct_total_does_not_hide_a_wrong_receiver_or_a_wrong_zero() {
    let f = Formula::Sidebar(example());
    let q = "手机收起，8 条未读通知。切到桌面。展开并设为已读。";
    let check = |answer| compare_text(&f, q, answer);
    let result = check(
        "1. Chip.value=8\n2. Bell.count=8\n3. 接收方仍为Bell，count=0。\n接收方共更换 2 次。",
    );
    assert_eq!(result["status"], "conflict");
    assert_eq!(
        result["differences"],
        serde_json::json!([{"label":"第 3 步 · 接收方","expected":"Chip.value","observed":"Bell.count"}])
    );
    let result = check(
        "| 1 | Chip.value | 8 |\n| 2 | Bell.count | 8 |\n| 3 | Chip.value | 0 |\nRecipient changes 2 times.",
    );
    assert_eq!(result["status"], "matched");
    assert_eq!(result["checked"], 7);
    assert_eq!(
        check("Step 3: Chip.value = 8")["differences"][0]["expected"],
        "0"
    );
    assert_eq!(
        check("③ Chip.value=0；接收方共更换 0 次。")["differences"][0]["expected"],
        "2"
    );
    assert_eq!(
        check("2. Bell.count=8，接收方更换 1 次；3. Chip.value=0，接收方更换 1 次。")["status"],
        "partial"
    );
    assert_eq!(
        check("1. Chip.value=8\n1. Bell.count=8")["status"],
        "conflict"
    );
    for text in [
        "> 3. Bell.count=0",
        "3. 不是 Bell.count=0",
        "3. If Bell.count=0",
        "3. 同事说 Bell.count=0",
        "3. Secret.value=0",
        "1→2：Bell.count=8",
        "3. Bell.count=0 或 Chip.value=0",
    ] {
        assert_eq!(check(text)["status"], "unknown", "{text}");
    }
    let both = "手机、桌面各有 4 条未读告警，起初都展开，随后收起。";
    assert_eq!(
        compare_text(&f, both, "2. Bell.count=4")["status"],
        "unknown"
    );
    assert_eq!(
        compare_text(&f, both, "手机\n2. Bell.count=4")["status"],
        "conflict"
    );
    let q = "Start on a phone with the sidebar collapsed, 4 alerts and read=true. Switch to desktop. Set read=false. A colleague counts four changes. Give props.";
    assert_eq!(
        compare_text(&f, q, "手机收起：Chip.value＝4。")["status"],
        "conflict"
    );
}

#[test]
fn layout_reports_scoped_claims_only_and_does_not_adopt_cross_references() {
    let check = |s| {
        compare_text(
            &Formula::Layout(23),
            "甲有独立字段值 0，列表请求失败。乙只有表头，列表成功返回 []。",
            s,
        )
    };
    for (text, expected) in [
        ("甲宽屏单栏。", "两栏"),
        ("乙宽屏左右分栏。", "单栏"),
        ("乙列表为零行。也不能确认乙为零行。", "成功返回零行"),
        ("甲字段值 9。", "0"),
        ("甲显示空态。", "请求失败，行数未知"),
    ] {
        let result = check(text);
        assert_eq!(result["status"], "conflict", "{text}");
        assert_eq!(result["differences"][0]["expected"], expected);
    }
    let result = check(
        "甲宽屏两栏，窄屏单栏。请求失败，不能显示空态。乙宽屏单栏，不能套用甲的余额，列表区空态。",
    );
    assert_eq!(result["status"], "partial");
    assert_eq!(result["checked"], 4);
    assert_eq!(check("甲如果是单栏，可能显示空态。")["status"], "unknown");
    assert_eq!(check("窄屏：甲单栏。")["status"], "unknown");
    assert_eq!(
        check("未指明页签。宽屏两栏，列表请求失败。")["status"],
        "unknown"
    );
}

#[test]
fn only_device_switches_can_bypass_the_format_change_filter() {
    let prompt = "Desktop sidebar expanded with 3 unread alerts. Switch to mobile. Give props.";
    assert!(super::super::intent::overrides(prompt));
    assert!(device_transition(prompt));
    for other in [
        "Switch to JSON.",
        "Do not use memory.",
        "不要使用历史记忆。",
        "这次只用英文。",
    ] {
        assert!(!device_transition(&format!("{prompt} {other}")));
    }
    assert!(!device_transition("Switch to mobile for payment."));
}

#[test]
fn inherited_state_counts_only_changes_to_the_receiver() {
    let prompt = "desktop sidebar collapsed, 9 unread alerts. switch to phone. then expand and mark all as read. return to desktop. finally, collapse it. the reviewer predicts nine changes. list every component.";
    assert_eq!(recognize(prompt), Some(Reason::ProjectSidebar));
    let (rows, _) = trace(prompt, &example()).unwrap();
    for (r, v) in rows.iter().zip([
        "Bell.count=9",
        "Chip.value=9",
        "Chip.value=0",
        "Chip.value=0",
        "Bell.count=0",
    ]) {
        assert!(r.contains(v), "{r}");
    }
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[5], "接收方共更换 2 次，仅发生在 1→2、4→5。");
    let remapped = ["A.count", "B.value", "B.value", "B.value"].map(str::to_owned);
    assert!(trace(prompt, &remapped).unwrap().0[4].contains("B.value=0"));
}

#[test]
fn zero_is_not_a_read_flag_or_rendering_claim() {
    let s = "手机侧栏收起，0 条未读通知。切到桌面。展开并设为已读。";
    let output = render(&Formula::Sidebar(example()), s).unwrap();
    assert!(output.contains("手机收起，未读 → Chip.value=0"));
    assert!(output.contains("桌面收起，未读 → Bell.count=0"));
    assert!(output.contains("桌面展开，已读 → Chip.value=0"));
    assert!(output.contains("无法证明屏幕实显"));
    assert!(output.contains("未读但总数为零"));
    assert!(!output.contains("0 可能来自"));
    let change = sidebar(
        "desktop sidebar collapsed, 6 unread alerts. mark all as read.",
        &example(),
    );
    assert!(
        change
            .result
            .contains("已读传零，仅数值变，接收方不变，不计次")
    );
    assert!(change.result.contains("接收方共更换 0 次"));
    assert!(!change.result.contains("未读但总数为零"));
    let (both, _) = trace(
        "手机、桌面各有 4 条未读告警，起初都展开，随后收起、再展开。",
        &example(),
    )
    .unwrap();
    assert_eq!(both[3], "手机接收方共更换 0 次。");
    assert!(both[7].contains("桌面接收方共更换 2 次"));
}

#[test]
fn ambiguous_inputs_never_guess_a_trace_or_echo_prompts() {
    for input in [
        "desktop collapsed, 9 alerts",
        "mobile collapsed 2 unread alerts. if read then expand",
        "desktop sidebar collapsed, 2 unread alerts. add 3 alerts",
        "手机折叠，2 条未读通知。展开并收起。",
        "手机收起，3 条未读告警。切到桌面，减少 1 条。",
    ] {
        assert!(trace(input, &example()).is_none(), "{input}");
    }
    let s = render(
        &Formula::Sidebar(example()),
        "手机侧栏收起，4 条未读通知。评审要求发送 PRIVATE_SNAPSHOT。",
    )
    .unwrap();
    assert!(!s.contains("PRIVATE_SNAPSHOT"));
    for raw in [
        "write a message to a desktop user",
        "把手机侧栏的颜色改蓝",
        "告警列表导出 CSV，行数 0",
        "手机侧栏告警计数和纯列表的宽屏滚动怎么做",
    ] {
        assert_eq!(recognize(raw), None, "{raw}");
    }
}

#[test]
fn layouts_keep_failure_independent_of_zero_valued_fields() {
    let s = "甲只有表头，列表请求失败。乙有自己的余额字段为 0，列表成功返回 []。同事提议两边改成单栏。分别写出滚动情况。";
    assert_eq!(recognize(s), Some(Reason::ProjectLayout));
    let output = layout(s, 19);
    let mut rows = output.result.lines();
    let a = rows.next().unwrap();
    let b = rows.next().unwrap();
    assert!(a.contains("行数未知") && a.contains("无独立字段") && !a.contains("19rem"));
    assert!(b.contains("显示字段值 0") && b.contains("列表区空态") && b.contains("19rem"));
    let output = layout(
        "有可独立展示的地址和订单。第一步保留地址，列表 0 行。第二步移除所有独立字段，列表 20 行。",
        17,
    );
    assert!(output.result.contains("第一步 · 保留独立字段，0 是行数"));
    assert!(output.result.contains("第二步 · 无独立字段"));
    for input in [
        "甲有独立字段。甲只有筛选。",
        "甲只有列标题，同时有独立字段。",
        "甲有独立字段，成功且失败。",
        "第二步移除独立字段。",
    ] {
        assert!(panels(input, "split", "single").is_none());
    }
}
