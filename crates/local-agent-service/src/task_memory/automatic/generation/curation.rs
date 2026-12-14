use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    pub tasks: Vec<Group>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Group {
    pub title: String,
    #[serde(default)]
    pub concepts: Vec<String>,
    #[serde(default)]
    pub scenarios: Vec<String>,
    pub items: Vec<Choice>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Choice {
    pub n: usize,
    pub kind: Kind,
    #[serde(default)]
    facts: Vec<Fact>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fact {
    field: String,
    quote: String,
}

// Suppress unambiguous noise before spending tokens. The planner judges the
// usefulness of substantive turns; short decisions such as "用 Go" still count.
pub(super) fn worth_considering(text: &str) -> bool {
    let s = text
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    if matches!(
        s.as_str(),
        "" | "ok"
            | "okay"
            | "got it"
            | "thanks"
            | "thank you"
            | "收到"
            | "好"
            | "好的"
            | "已收到"
            | "谢谢"
            | "继续"
            | "明白"
            | "明白了"
            | "确认"
            | "不客气"
    ) {
        return false;
    }
    if s.len() > 150 {
        return true;
    }
    let mut expr = s.clone();
    for word in [
        "只回答",
        "只答",
        "请问",
        "请计算",
        "计算",
        "数学算式",
        "这次",
        "一道算术题",
        "等于几",
        "是多少",
        "等于多少",
        "的结果",
        "what is",
        "only answer",
        "plus",
        "minus",
        "times",
    ] {
        expr = expr.replace(word, " ");
    }
    !expr.trim().is_empty()
        && !expr.chars().all(|c| {
            c.is_ascii_digit()
                || c.is_whitespace()
                || "零一二三四五六七八九十百千万加减乘除以+-*/×÷=().，,？?".contains(c)
        })
}

// A request to read back an agreement and its answer are not a new agreement.
// Keep this per native session, even if turns from several agents interleave.
pub(super) fn filter_turns(mut rows: Vec<Candidate>) -> Vec<Candidate> {
    let mut skip = HashSet::new();
    rows.retain(|row| {
        if row.author == "用户" {
            skip.remove(&row.session_id);
            if recall_only(&row.text) {
                skip.insert(row.session_id.clone());
            }
        }
        !skip.contains(&row.session_id) && worth_considering(&row.text)
    });
    rows
}

fn recall_only(text: &str) -> bool {
    let lower = text.to_lowercase();
    if [
        "改为",
        "改成",
        "更正",
        "决定采用",
        "换成",
        "必须",
        "设为",
        "change to",
        "switch to",
        "instead",
        "must ",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return false;
    }
    let lookup = [
        "是什么",
        "分别是",
        "各是",
        "是多少",
        "有多大",
        "几个",
        "说出",
        "列出",
        "告诉我",
        "什么格式",
        "what ",
        "which ",
        "list ",
        "give ",
        "remind ",
        "recall ",
        "how ",
        "tell ",
        "确认一下",
        "回顾",
        "多少",
        "哪种",
        "哪个",
        "怎么定",
    ]
    .iter()
    .any(|p| lower.contains(p));
    let reference = [
        "已有信息",
        "已提供",
        "已知",
        "未知",
        "既有资料",
        "之前约定",
        "已约定",
        "按最新约定",
        "历史参考",
        "agreed",
        "unknown",
        "previously",
        "recorded",
        "as decided",
        "on file",
        "earlier",
        "按记录",
        "已定",
    ]
    .iter()
    .any(|p| lower.contains(p));
    (lookup && reference) || retrieval::one_off(&lower)
}

// Use the existing search-only metadata for paraphrases. They can never
// supply a fact, citation, or instruction to another session.
pub(super) fn concepts(values: Vec<String>, scenarios: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    let names = values.into_iter().take(8).map(|s| (s, 40));
    let contexts = scenarios.into_iter().take(4).map(|s| (s, 80));
    for (value, limit) in names.chain(contexts) {
        let term = value.trim().to_lowercase();
        if (2..=limit).contains(&term.chars().count())
            && term
                .chars()
                .all(|c| c.is_alphabetic() || matches!(c, ' ' | '-'))
            && !out.contains(&term)
        {
            out.push(term);
        }
    }
    out
}

// Rewording a task should not discard all of its previous translations.
// Require surviving user evidence, not a title match or assistant text. These
// aliases are used only by local search, never to fill a field or a prompt.
pub(super) fn retain_topics(task: &mut Task, old: &Task) {
    if !task
        .entries
        .iter()
        .any(|e| e.author == "用户" && old.entries.iter().any(|prev| prev.key == e.key))
    {
        return;
    }
    for term in &old.concepts {
        if task.concepts.len() >= 12 {
            break;
        }
        if !task.concepts.contains(term) {
            task.concepts.push(term.clone());
        }
    }
}

fn current_value(quote: &str) -> &str {
    // Even if the model selects the entire correction, never deliver both
    // values of "从 A 改为 B". Preserve the evidence key of the correcting turn.
    for marker in ["改为", "改成", "换成", "调整为", "变更为", "切换到"] {
        if let Some((before, after)) = quote.rsplit_once(marker)
            && !before.is_empty()
            && !after.trim().is_empty()
            && !before.ends_with(['不', '别', '未', '要'])
        {
            return after.trim();
        }
    }
    quote
}

pub(super) fn excerpt(
    c: &Candidate,
    choice: &Choice,
    resolved: &mut HashSet<String>,
) -> Result<Option<(String, Vec<Field>)>> {
    if c.author != "用户" {
        if !choice.facts.is_empty() {
            return Err(changed());
        }
        return Ok(Some((c.text.clone(), vec![])));
    }
    if !(1..=8).contains(&choice.facts.len()) {
        return Err(changed());
    }
    let mut parts = Vec::new();
    let mut local = HashSet::new();
    for fact in &choice.facts {
        let field = validated(&fact.field, 48)?;
        let quote = validated(&fact.quote, 480)?;
        if !c.text.contains(&quote) || quote.contains("[已隐藏凭据]") {
            return Err(changed());
        }
        let key = field.to_lowercase().split_whitespace().collect::<String>();
        if !local.insert(key.clone()) {
            return Err(changed());
        }
        if !resolved.insert(key.clone()) {
            continue;
        }
        let value = current_value(&quote);
        // Field names are model output. Only render labels also present verbatim
        // in the same source, and never put search concepts into the payload.
        let display = if !value.contains(&field)
            && c.text
                .split_once(value)
                .is_some_and(|(prefix, _)| prefix.contains(&field))
        {
            format!("{field} {value}")
        } else {
            value.to_owned()
        };
        if !parts.iter().any(|part: &Field| part.text == display) {
            parts.push(Field { key, text: display });
        }
    }
    if parts.is_empty() {
        return Ok(None);
    }
    Ok(Some((validated(&join_fields(&parts), 480)?, parts)))
}

fn join_fields(fields: &[Field]) -> String {
    fields
        .iter()
        .map(|f| f.text.as_str())
        .collect::<Vec<_>>()
        .join("，")
}

// A split across multiple groups is ambiguous, even if one has the old title.
// Use the stable title only when no original citation survived in the plan.
pub(super) fn successor(
    old: &Task,
    tasks: &[Task],
    citations: &HashMap<&str, usize>,
) -> Option<usize> {
    let mut links = old
        .entries
        .iter()
        .filter_map(|e| citations.get(e.key.as_str()).copied());
    if let Some(first) = links.next() {
        return links.all(|i| i == first).then_some(first);
    }
    let mut by_title = tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.title == old.title);
    let (index, _) = by_title.next()?;
    by_title.next().is_none().then_some(index)
}

// Carry forward only verifiable user fields that fell outside this batch.
// Never resend old excerpts to the organizer merely to keep them in memory.
pub(super) fn carry(task: &mut Task, old: &Task, batch: &HashSet<&str>) {
    let mut resolved: HashSet<_> = task
        .entries
        .iter()
        .flat_map(|e| e.fields.iter().map(|f| f.key.clone()))
        .collect();
    for previous in old.entries.iter().rev() {
        if task.entries.len() >= 8 {
            break;
        }
        if previous.author != "用户"
            || batch.contains(previous.key.as_str())
            || previous.fields.is_empty()
        {
            continue;
        }
        let mut kept = previous.clone();
        kept.fields.retain(|f| resolved.insert(f.key.clone()));
        if kept.fields.is_empty() {
            continue;
        }
        kept.text = join_fields(&kept.fields);
        task.origins.insert(
            kept.session_id.clone(),
            old.origins[&kept.session_id].clone(),
        );
        task.entries.push(kept);
    }
    task.entries.sort_by(|a, b| a.at.cmp(&b.at));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn apply(text: &str, facts: Value, resolved: &mut HashSet<String>) -> Result<Option<String>> {
        let choice =
            serde_json::from_value(json!({"n":1,"kind":"decision","facts":facts})).unwrap();
        let row = Candidate {
            key: "a".into(),
            session_id: "b".into(),
            event_id: "c".into(),
            at: None,
            author: "用户",
            kind: Kind::Decision,
            text: text.into(),
            truncated: false,
        };
        excerpt(&row, &choice, resolved).map(|e| e.map(|(text, _)| text))
    }

    #[test]
    fn newer_fields_win_without_losing_independent_constraints() {
        let mut seen = HashSet::new();
        let new = apply(
            "导出格式从 CSV 改为 JSONL",
            json!([{"field":"导出格式","quote":"导出格式从 CSV 改为 JSONL"}]),
            &mut seen,
        )
        .unwrap()
        .unwrap();
        let old = apply("导出格式 CSV，维持 UTC+8", json!([{"field":"导出格式","quote":"导出格式 CSV"},{"field":"时区","quote":"维持 UTC+8"}]), &mut seen).unwrap().unwrap();
        assert_eq!(new, "导出格式 JSONL");
        assert_eq!(old, "维持 UTC+8");
        assert!(
            apply(
                "CSV",
                json!([{"field":"导出格式","quote":"CSV"}]),
                &mut seen
            )
            .unwrap()
            .is_none()
        );
        assert!(
            apply(
                "CSV",
                json!([{"field":"导出格式","quote":"TSV"}]),
                &mut seen
            )
            .is_err()
        );
        assert_eq!(
            apply(
                "保留 90 天",
                json!([{"field":"虚构字段","quote":"保留 90 天"}]),
                &mut seen
            )
            .unwrap()
            .unwrap(),
            "保留 90 天"
        );
    }

    fn make_task(session: &str, fields: Value) -> Task {
        serde_json::from_value(json!({
                "id":session,"revision":1,"updatedAt":"now","title":"财务报表","projectId":"p",
                "automatic":true,"partial":true,"origins":{(session):"source"},
                "entries":[{"key":session,"sessionId":session,"eventId":"e","kind":"decision","text":"source","author":"用户","at":session,"fields":fields}]
            })).unwrap()
    }
    #[test]
    fn optional_search_scenarios_are_bounded_and_filtered() {
        let group: Group = serde_json::from_str(r#"{"title":"a","items":[]}"#).unwrap();
        assert!(group.scenarios.is_empty());
        let kept = concepts(
            vec!["Archive".into()],
            vec![
                "Find last year's report".into(),
                "Archive".into(),
                "代号 A12".into(),
                "找回往年记录".into(),
            ],
        );
        assert_eq!(kept, ["archive", "找回往年记录"]);
        assert_eq!(concepts(vec![], vec!["长".repeat(81)]).len(), 0);
    }

    #[test]
    fn search_aliases_require_shared_evidence_and_stay_out_of_the_handoff() {
        let mut old = make_task("1", json!([]));
        old.concepts = vec![
            "continuity".into(),
            "容灾".into(),
            "disaster recovery".into(),
        ];
        let mut new = make_task("2", json!([]));
        new.concepts = vec!["容灾".into(), "故障恢复".into()];
        retain_topics(&mut new, &old);
        assert_eq!(new.concepts.len(), 2);
        new.entries[0].key = "1".into();
        new.title = "故障恢复".into();
        retain_topics(&mut new, &old);
        retain_topics(&mut new, &old);
        assert_eq!(new.concepts.len(), 4);
        assert!(new.concepts.contains(&"continuity".to_string()));
        assert!(!new.handoff().contains("continuity"));
        old.concepts = (0..20).map(|n| format!("alias{n}")).collect();
        retain_topics(&mut new, &old);
        assert_eq!(new.concepts.len(), 12);
    }

    #[test]
    fn fully_replaced_decision_still_links_older_fields_after_a_title_change() {
        let seed = make_task(
            "1",
            json!([{"key":"批次","text":"A17"},{"key":"时区","text":"UTC+8"}]),
        );
        let mut old = make_task(
            "2",
            json!([{"key":"格式","text":"JSONL"},{"key":"核验码","text":"old"}]),
        );
        carry(&mut old, &seed, &HashSet::from(["2"]));
        let mut new = make_task(
            "3",
            json!([{"key":"格式","text":"Parquet"},{"key":"核验码","text":"new"}]),
        );
        new.title = "报表导出配置".into();
        let mut tasks = vec![make_task("4", json!([])), new];
        // In the model plan 2 and 3 were grouped together. Only 3 has any
        // surviving fields; 1 has already left the input window.
        let citations = HashMap::from([("3", 1), ("2", 1), ("4", 0)]);
        let index = successor(&old, &tasks, &citations).unwrap();
        assert_eq!(index, 1);
        carry(&mut tasks[index], &old, &HashSet::from(["2", "3", "4"]));
        assert_eq!(tasks[1].entries[0].text, "A17，UTC+8");
        assert_eq!(tasks[1].entries.len(), 2);
        assert!(!tasks[1].origins.contains_key("2"));
        assert_eq!(tasks[0].entries.len(), 1);
        // Split citations are not resolved by title or order.
        assert_eq!(
            successor(&old, &tasks, &HashMap::from([("1", 0), ("2", 1)])),
            None
        );
        assert_eq!(successor(&old, &tasks, &HashMap::new()), Some(0));
        tasks[1].title.clone_from(&old.title);
        assert_eq!(successor(&old, &tasks, &HashMap::new()), None);
    }

    #[test]
    fn rolling_window_preserves_verified_fields_only_once() {
        let old = make_task(
            "1",
            json!([{"key":"格式","text":"CSV"},{"key":"时区","text":"UTC+8"}]),
        );
        let mut current = make_task("2", json!([{"key":"格式","text":"JSONL"}]));
        let batch = HashSet::from(["2"]);
        carry(&mut current, &old, &batch);
        carry(&mut current, &old, &batch);
        assert_eq!(current.entries.len(), 2);
        assert_eq!(current.entries[0].text, "UTC+8");
        assert_eq!(current.origins.len(), 2);
        assert!(!current.handoff().contains("CSV"));
    }

    #[test]
    fn recall_questions_are_not_decisions() {
        assert!(recall_only("核验码和批次代号分别是什么？只说已知信息。"));
        assert!(recall_only(
            "What is our current agreement? Unknown for missing fields."
        ));
        assert!(!recall_only("最终决定，格式改为 JSONL。列出其他已知约定。"));
        assert!(!recall_only("处理未知错误时必须列出请求编号"));
        assert!(recall_only(
            "Export this week’s totals. If no data, answer unknown."
        ));
        assert!(recall_only("今天的统计做成表格，没数据写未知。"));
        assert!(!recall_only("以后每天导出今天的统计，没数据写未知。"));
        assert!(!recall_only("This week we decided to keep the old schema."));
    }

    #[test]
    fn suppress_noise_without_discarding_short_decisions() {
        for text in [
            "收到。",
            "好的！",
            "只回答数学算式 37 加 18 的结果。",
            "这次只答一道算术题，十七乘四等于几？",
            "55",
            "What is 4 plus 7?",
        ] {
            assert!(!worth_considering(text), "{text}");
        }
        for text in ["用 Go", "改为 JSON", "保留 55 天", "还有 4 件事要处理"] {
            assert!(worth_considering(text), "{text}");
        }
    }
}
