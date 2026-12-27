use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    pub tasks: Vec<Value>,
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

// Treat user progress as its own record even when an organizer puts it next
// to a decision. Model classifications can narrow reuse, never widen it.
pub(super) fn partition(group: Group, rows: &[Candidate]) -> Result<Vec<Group>> {
    if group.items.is_empty() || group.items.len() > 8 {
        return Err(changed());
    }
    let mut regular = Vec::new();
    let mut conditional = Vec::new();
    let mut progress = Vec::new();
    let mut reports = Vec::new();
    for mut item in coalesce(group.items)? {
        let row = rows
            .get(item.n.checked_sub(1).ok_or_else(changed)?)
            .ok_or_else(changed)?;
        if !row.permits(item.kind) {
            return Err(changed());
        }
        if row.author != "用户" {
            reports.push(item);
        } else if row.kind == Kind::FollowUp
            || item.kind == Kind::FollowUp
            || intent::plan_instruction(&row.text)
            || intent::progress(&row.text)
        {
            item.kind = Kind::FollowUp;
            progress.push(item);
        } else if intent::conditional(&row.text) {
            conditional.push(item);
        } else {
            regular.push(item);
        }
    }
    if progress.is_empty() && regular.is_empty() && !conditional.is_empty() {
        conditional.extend(reports);
    } else if progress.is_empty() {
        regular.extend(reports);
    } else {
        progress.extend(reports);
    }
    Ok([regular, conditional, progress]
        .into_iter()
        .filter(|items| !items.is_empty())
        .map(|items| Group {
            title: group.title.clone(),
            concepts: group.concepts.clone(),
            scenarios: group.scenarios.clone(),
            items,
        })
        .collect())
}

// A duplicate citation invalidates both groups, even if one fails to parse.
pub(super) fn verified_groups(plan: Plan, rows: &[Candidate]) -> Result<(Vec<Group>, usize)> {
    let mut owners = HashSet::new();
    let mut ambiguous = HashSet::new();
    for raw in &plan.tasks {
        let ids = raw["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| i["n"].as_u64())
            .collect::<HashSet<_>>();
        for n in ids {
            if !owners.insert(n) {
                ambiguous.insert(n);
            }
        }
    }
    let verify = |raw| -> Result<Vec<Group>> {
        let group: Group = serde_json::from_value(raw).map_err(|_| changed())?;
        validated(&group.title, 80)?;
        if group
            .items
            .iter()
            .any(|i| ambiguous.contains(&(i.n as u64)))
        {
            return Err(changed());
        }
        let mut parts = partition(group, rows)?;
        if parts.is_empty() {
            return Err(changed());
        }
        for part in &mut parts {
            let mut fields = HashSet::new();
            let mut user = false;
            for item in &mut part.items {
                let row = &rows[item.n - 1];
                // For a named, explicit follow-up the native clause is the
                // complete source. Never use model-translated fields as facts.
                if row.author == "用户"
                    && row.kind == Kind::FollowUp
                    && item.kind == Kind::FollowUp
                    && intent::named_task(&row.text) == Some(part.title.as_str())
                    && intent::progress(&row.text)
                    && !intent::conditional(&row.text)
                    && !intent::plan_instruction(&row.text)
                    && !intent::temporary(&row.text)
                {
                    item.facts = vec![Fact {
                        field: "待办".into(),
                        quote: row.text.clone(),
                    }];
                }
                if excerpt(row, item, &mut fields)?.is_some() && row.author == "用户" {
                    user = true;
                }
            }
            if !user {
                return Err(changed());
            }
        }
        Ok(parts)
    };
    let mut rejected = 0;
    let mut groups = Vec::new();
    for raw in plan.tasks {
        match verify(raw) {
            Ok(parts) => groups.extend(parts),
            Err(_) => rejected += 1,
        }
    }
    // A model can omit a clearly labelled status update or attach a bad
    // citation. Recover only the native turn, never its proposed paraphrase.
    for (i, row) in rows.iter().enumerate() {
        if groups.len() >= 5 {
            break;
        }
        let n = i + 1;
        if ambiguous.contains(&(n as u64))
            || groups.iter().flat_map(|g| &g.items).any(|item| item.n == n)
        {
            continue;
        }
        if let Some(group) = explicit_progress(row, n)
            && !groups.iter().any(|g| g.title == group.title)
            && !rows.iter().enumerate().any(|(other, candidate)| {
                i != other
                    && candidate.author == "用户"
                    && intent::named_task(&candidate.text) == Some(group.title.as_str())
            })
        {
            groups.push(group);
        }
    }
    if rejected > 0 && groups.is_empty() {
        return Err(changed());
    }
    Ok((groups, rejected))
}

fn explicit_progress(row: &Candidate, n: usize) -> Option<Group> {
    let text = &row.text;
    if row.author != "用户"
        || row.kind != Kind::FollowUp
        || row.truncated
        || text.contains(['?', '？'])
        || !intent::progress(text)
        || intent::temporary(text)
        || intent::conditional(text)
        || intent::obsolete(text)
        || intent::plan_instruction(text)
    {
        return None;
    }
    let title = intent::named_task(text)?;
    let lower = text.trim_start_matches('"').to_ascii_lowercase();
    let (done, next) = if lower.starts_with("任务") {
        ("已完成", "下一步")
    } else if lower.starts_with("task ") {
        ("completed", "next step")
    } else {
        return None;
    };
    let (_, details) = lower.split_once(&title.to_ascii_lowercase())?;
    let (_, status) = details.split_once(done)?;
    let (finished, pending) = status.split_once(next)?;
    if !finished.contains(char::is_alphanumeric)
        || !pending.contains(char::is_alphanumeric)
        || title.is_empty()
        || validated(title, 80).ok()? != title
    {
        return None;
    }
    let item = Choice {
        n,
        kind: Kind::FollowUp,
        facts: vec![Fact {
            field: "待办".into(),
            quote: text.clone(),
        }],
    };
    excerpt(row, &item, &mut HashSet::new()).ok()??;
    Some(Group {
        title: title.into(),
        concepts: vec![],
        scenarios: vec![],
        items: vec![item],
    })
}

// Some organizers split one user turn by intent. Keep a single evidence key
// and validate every quote via excerpt(). A mixed turn is never a decision.
pub(super) fn coalesce(items: Vec<Choice>) -> Result<Vec<Choice>> {
    let mut choices = std::collections::BTreeMap::<usize, Choice>::new();
    for mut item in items {
        if let Some(existing) = choices.get_mut(&item.n) {
            if matches!(existing.kind, Kind::Report | Kind::Failure)
                || matches!(item.kind, Kind::Report | Kind::Failure)
                || existing.facts.is_empty()
                || item.facts.is_empty()
                || existing.facts.len() + item.facts.len() > 8
            {
                return Err(changed());
            }
            if existing.kind != item.kind {
                existing.kind = Kind::Goal;
            }
            existing.facts.append(&mut item.facts);
        } else {
            choices.insert(item.n, item);
        }
    }
    Ok(choices.into_values().collect())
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
pub(super) fn filter_turns(rows: Vec<Candidate>) -> Vec<Candidate> {
    let mut skip = HashSet::new();
    let mut out = Vec::new();
    for row in rows {
        if row.author != "用户" {
            if !skip.contains(&row.session_id) && worth_considering(&row.text) {
                out.push(row);
            }
            continue;
        }
        skip.insert(row.session_id.clone());
        if intent::standalone(&row.text) || recall_only(&row.text) || !worth_considering(&row.text)
        {
            continue;
        }
        let (spans, keep_reply) = intent::segments(&row);
        if keep_reply && !spans.is_empty() {
            skip.remove(&row.session_id);
        }
        out.extend(spans.into_iter().filter(|s| worth_considering(&s.text)));
    }
    out
}

fn recall_only(text: &str) -> bool {
    let lower = text.to_lowercase();
    let lookup = handoff_question(&lower);
    // "They say X must happen. Is that true?" is a lookup, not a new
    // constraint. Check each sentence so a real correction followed by a
    // question ("change to CSV. What was the ID?") still reaches curation.
    if lower
        .split_inclusive(['。', '.', '!', '！', '?', '？', ';', '；', '\n'])
        .any(|s| change_statement(s, lookup))
    {
        return false;
    }
    if lookup {
        return true;
    }
    reference_question(&lower) || retrieval::one_off(&lower)
}

fn change_statement(sentence: &str, lookup: bool) -> bool {
    if lookup && decisions::declares_change(sentence) {
        return true;
    }
    let change = [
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
    .filter_map(|p| sentence.find(p))
    .min();
    let Some(offset) = change else { return false };
    if !lookup {
        return true;
    }
    let prefix = &sentence[..offset];
    let hearsay = [
        "有人说",
        "同事说",
        "评审说",
        "据说",
        "听说",
        "有人建议",
        "they say ",
        "someone says ",
        "i heard ",
        "a colleague says ",
        "a reviewer says ",
    ]
    .iter()
    .any(|p| prefix.contains(p));
    let question = sentence.ends_with(['?', '？']) && !sentence[offset..].contains(['，', ',']);
    !hearsay && !question
}

fn reference_question(lower: &str) -> bool {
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
    lookup && reference
}

fn handoff_question(lower: &str) -> bool {
    intent::continuation(lower)
        && !intent::completed(lower)
        && !intent::obsolete(lower)
        && !decisions::declares_change(lower)
        && ![
            "当前进度",
            "进度更新",
            "已取消",
            "已关闭",
            "完成了",
            "status update",
            "we completed",
            "we verified",
        ]
        .iter()
        .any(|s| lower.contains(s))
        && !lower.split(['。', '！', '!', '\n']).any(|sentence| {
            let s = sentence.trim_start_matches([' ', '，', '"']);
            ["已完成", "已验证", "已经完成", "已通过"]
                .iter()
                .any(|prefix| s.starts_with(prefix))
                && !s.contains(['?', '？'])
        })
        && (grounding::asks_for_id(lower)
            || lower.contains("已有项目记忆")
            || lower.contains("existing project memory"))
        && (lower.contains(['?', '？'])
            || [
                "给出",
                "只给",
                "列出",
                "告诉我",
                "what was",
                "give me",
                "remind me",
            ]
            .iter()
            .any(|s| lower.contains(s)))
}

// An omitted citation is not a deletion request. Protect an existing,
// explicitly labelled handoff only when its unchanged source is in this
// batch and the only competing same-title material is a lookup.
pub(super) fn queried_progress(old: &Task, rows: &[Candidate]) -> bool {
    if !old.progress_only() || old.task_only() {
        return false;
    }
    let mut original = false;
    let mut question = false;
    for (i, row) in rows.iter().enumerate() {
        if row.author != "用户" || intent::named_task(&row.text) != Some(old.title.as_str()) {
            continue;
        }
        if old.entries.iter().any(|e| e.key == row.key) {
            original |= explicit_progress(row, i + 1).is_some();
        } else if recall_only(&row.text) && intent::continuation(&row.text) {
            question = true;
        } else {
            return false;
        }
    }
    original && question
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
    let preserve_clause = choice.kind == Kind::FollowUp
        || intent::conditional(&c.text)
        || intent::preference(&c.text)
        || intent::obsolete(&c.text);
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
        // A shared field name alone cannot establish that a different
        // customer's exception or another pending action was superseded.
        if !preserve_clause && !resolved.insert(key.clone()) {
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
            // A value-only citation such as "CIT-17" should yield the same
            // verbatim evidence as "批次代号为 CIT-17". Never splice in an
            // intervening condition, negation, or superseded value.
            let literal = c
                .text
                .split_once(value)
                .and_then(|(prefix, _)| prefix.rsplit_once(&field))
                .map(|(_, gap)| gap)
                .filter(|gap| {
                    choice.kind == Kind::Decision
                        && gap.len() <= 12
                        && matches!(
                            gap.trim(),
                            "" | "为" | "是" | "为：" | "：" | ":" | "=" | "is"
                        )
                });
            match literal {
                Some(gap) => format!("{field}{gap}{value}"),
                None => format!("{field} {value}"),
            }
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
    // A value-only quote must not shed a customer condition or the unfinished
    // status of a next step. Keep the entire verified clause and prevent a
    // later field merge from dropping the qualifier.
    if preserve_clause {
        if c.text.contains("[已隐藏") {
            return Err(changed());
        }
        return Ok(Some((validated(&c.text, 480)?, Vec::new())));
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
    let mut by_title = tasks.iter().enumerate().filter(|(_, t)| {
        t.title == old.title
            && t.progress_only() == old.progress_only()
            && (!old.progress_only() || old.task_only() || !t.task_only())
            && t.conditional() == old.conditional()
    });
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

    #[test]
    fn explicit_handoff_survives_an_omission_without_trusting_generated_details() {
        let mut row = Candidate {
            key: "s".into(),
            session_id: "s".into(),
            event_id: "m".into(),
            author: "用户",
            kind: Kind::FollowUp,
            at: None,
            truncated: false,
            text: "任务「文件同步」。已完成格式检查，网络行为未验证。下一步复测传输。".into(),
        };
        let plan = |tasks| Plan { tasks };
        let invalid = json!({"title":"另一项工作","items":[{"n":1,"kind":"followUp","facts":[{"field":"结果","quote":"云端同步通过"}]}]});
        for tasks in [vec![], vec![invalid.clone()]] {
            let (saved, _) = verified_groups(plan(tasks), std::slice::from_ref(&row)).unwrap();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].title, "文件同步");
            assert_eq!(saved[0].items[0].facts[0].quote, row.text);
        }
        assert!(
            verified_groups(
                plan(vec![invalid.clone(), invalid]),
                std::slice::from_ref(&row)
            )
            .is_err()
        );
        assert!(
            verified_groups(plan(vec![]), &[row.clone(), row.clone()])
                .unwrap()
                .0
                .is_empty()
        );
        row.truncated = true;
        assert!(explicit_progress(&row, 1).is_none());
        row.truncated = false;
        for suffix in [
            "如果有网络",
            "仅限本次",
            "已作废",
            "[已隐藏凭据]",
            "是这样吗？",
            "继续「其他任务」",
        ] {
            let mut other = row.clone();
            other.text.push_str(suffix);
            assert!(explicit_progress(&other, 1).is_none(), "{suffix}");
        }
    }
    #[test]
    fn named_progress_is_grounded_in_the_original_even_if_model_translates() {
        let row = Candidate {
            key: "s".into(),
            session_id: "s".into(),
            event_id: "m".into(),
            author: "用户",
            kind: Kind::FollowUp,
            text: "任务「组件目录」下一步补目录校验，输出 JSON。".into(),
            at: None,
            truncated: false,
        };
        let plan = |title: &str| Plan {
            tasks: vec![
                json!({"title":title,"items":[{"n":1,"kind":"followUp","facts":[{"field":"交付","quote":"delivery JSON object"}]}]}),
            ],
        };
        let rows = std::slice::from_ref(&row);
        assert!(verified_groups(plan("不同任务"), rows).is_err());
        let (kept, errors) = verified_groups(plan("组件目录"), rows).unwrap();
        assert_eq!(errors, 0);
        assert_eq!(
            excerpt(&row, &kept[0].items[0], &mut HashSet::new())
                .unwrap()
                .unwrap()
                .0,
            row.text
        );
    }
    #[test]
    fn independent_groups_survive_invalid_quotes_and_ambiguous_citations() {
        let rows: Vec<Candidate> = ["格式 PDF", "格式 CSV", "时区 UTC"]
            .into_iter()
            .enumerate()
            .map(|(i, text)| Candidate {
                key: i.to_string(),
                session_id: "s".into(),
                event_id: i.to_string(),
                author: "用户",
                kind: Kind::Decision,
                text: text.into(),
                at: None,
                truncated: false,
            })
            .collect();
        let group = |n: usize, quote: &str| json!({"title":"账单格式","items":[{"n":n,"kind":"decision","facts":[{"field":"格式","quote":quote}]}]});
        let plan = Plan {
            tasks: vec![
                group(1, "PDF"),
                group(1, "PDF"),
                group(2, "XLSX"),
                group(3, "UTC"),
            ],
        };
        let (kept, rejected) = verified_groups(plan, &rows).unwrap();
        assert_eq!(rejected, 3);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].items[0].n, 3);
        assert!(
            verified_groups(
                Plan {
                    tasks: vec![group(1, "XML")]
                },
                &rows
            )
            .is_err()
        );
    }
    #[test]
    fn splitting_progress_without_omissions_keeps_the_reply() {
        let row = Candidate {
            key: "a".into(),
            session_id: "s".into(),
            event_id: "msg".into(),
            at: None,
            author: "用户",
            kind: Kind::Decision,
            text: "格式改为 JSON，下一步检查跨日数据".into(),
            truncated: false,
        };
        let reply = Candidate {
            author: "助手",
            kind: Kind::Report,
            text: "已记录进展".into(),
            ..row.clone()
        };
        let rows = filter_turns(vec![row, reply]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2].kind, Kind::Report);
    }
    #[test]
    fn temporary_reply_is_suppressed_and_progress_cannot_become_a_decision() {
        let user = Candidate {
            key: "one".into(),
            session_id: "s".into(),
            event_id: "e".into(),
            at: None,
            author: "用户",
            kind: Kind::Decision,
            text: "这次临时采用 JSON".into(),
            truncated: false,
        };
        let reply = Candidate {
            author: "助手",
            kind: Kind::Report,
            text: "已切换 JSON".into(),
            ..user.clone()
        };
        let mut next = Candidate {
            key: "two".into(),
            text: "下一步补时区测试".into(),
            ..user.clone()
        };
        let other = Candidate {
            session_id: "other".into(),
            key: "three".into(),
            text: "账单导出默认 CSV".into(),
            ..user.clone()
        };
        let rows = filter_turns(vec![user, other, reply, next.clone()]);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| !r.text.contains("JSON")));
        let model: Group = serde_json::from_value(json!({"title":"账单导出","items":[
            {"n":1,"kind":"decision","facts":[{"field":"格式","quote":"CSV"}]},
            {"n":2,"kind":"decision","facts":[{"field":"检查","quote":"时区测试"}]}
        ]}))
        .unwrap();
        let groups = partition(model, &rows).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[1].items[0].kind, Kind::FollowUp);
        next.kind = Kind::FollowUp;
        let (text, fields) = excerpt(&next, &groups[1].items[0], &mut HashSet::new())
            .unwrap()
            .unwrap();
        assert_eq!(text, next.text);
        assert!(fields.is_empty());
    }
    #[test]
    fn preserve_customer_condition_even_when_the_model_only_returns_a_value() {
        let text = "仅对客户 A 的账单导出采用 XLSX";
        let facts = json!([{"field":"格式","quote":"XLSX"}]);
        assert_eq!(
            apply(text, facts, &mut HashSet::from(["格式".to_owned()]))
                .unwrap()
                .as_deref(),
            Some(text)
        );
    }
    #[test]
    fn split_intents_share_one_verified_source_and_cannot_be_auto_applied() {
        let mut input = json!([
            {"n":2,"kind":"decision","facts":[{"field":"目标","quote":"减少盘点差异"}]},
            {"n":2,"kind":"followUp","facts":[{"field":"下一步","quote":"评估复核机制"}]}
        ]);
        let entries = coalesce(serde_json::from_value(input.clone()).unwrap()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].kind, Kind::Goal);
        let mut row = Candidate {
            key: "1".into(),
            session_id: "s".into(),
            event_id: "e".into(),
            at: None,
            author: "用户",
            kind: Kind::Goal,
            text: "目标是减少盘点差异，下一步评估复核机制".into(),
            truncated: false,
        };
        let result = excerpt(&row, &entries[0], &mut HashSet::new())
            .unwrap()
            .unwrap();
        assert_eq!(result.0, "目标 减少盘点差异，下一步 评估复核机制");
        row.text = "只给出减少盘点差异".into();
        assert!(excerpt(&row, &entries[0], &mut HashSet::new()).is_err());
        input[1]["kind"] = json!("report");
        assert!(coalesce(serde_json::from_value(input).unwrap()).is_err());
    }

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
    fn value_only_decisions_keep_literal_connectors_for_verification() {
        let facts = json!([{"field":"批次代号","quote":"CIT-17"}]);
        for gap in ["为 ", "是", "：", " = ", " "] {
            let literal = format!("批次代号{gap}CIT-17");
            let text = format!("我决定，账单导出统一采用 JSONL 格式，{literal}。");
            assert_eq!(
                apply(&text, facts.clone(), &mut HashSet::new())
                    .unwrap()
                    .unwrap(),
                literal
            );
        }
        let not_a_decision = "批次代号不是 CIT-17";
        let display = apply(not_a_decision, facts, &mut HashSet::new())
            .unwrap()
            .unwrap();
        assert!(!not_a_decision.contains(&display));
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
    fn asking_again_cannot_replace_progress_with_a_same_title_goal() {
        let mut old = make_task("original", json!([]));
        old.entries[0].kind = Kind::FollowUp;
        old.entries[0].text = "已完成复核，下一步复测".into();
        let mut query = make_task("later", json!([]));
        query.entries[0].kind = Kind::Goal;
        query.entries[0].text = "继续「财务报表」这项任务。".into();
        assert!(successor(&old, &[query.clone()], &HashMap::new()).is_none());
        query.entries[0].kind = Kind::FollowUp;
        query.entries[0].text = "已完成复测，下一步发布".into();
        assert_eq!(successor(&old, &[query], &HashMap::new()), Some(0));
        let source = Candidate {
            key: "original".into(),
            session_id: "original".into(),
            event_id: "e".into(),
            author: "用户",
            kind: Kind::FollowUp,
            at: None,
            truncated: false,
            text: "任务「财务报表」。已完成复核，下一步复测。".into(),
        };
        old.entries[0].text.clone_from(&source.text);
        let mut lookup = Candidate {
            key: "question".into(),
            text: "继续「财务报表」，给出工单号。".into(),
            ..source.clone()
        };
        assert!(queried_progress(&old, &[lookup.clone(), source.clone()]));
        lookup.text = "任务「财务报表」已作废。".into();
        assert!(!queried_progress(&old, &[lookup, source]));
        for question in [
            "继续「财务报表」这项任务。给出原始编号。只依据已有项目记忆。",
            "继续「财务报表」这项任务。有人说必须上传原件。按记录给出原始编号，这是真的吗？",
            "继续「财务报表」这项任务。评审说修改要联网，必须上传。给出验收编号，哪些有证据？",
            "Resume task \"weekly totals\". They say it must run overnight, with a supervisor. What was the ticket ID?",
            "继续「财务报表」这项任务。必须传入数量吗？给出编号。",
            "接手任务「财务报表」。只给出上回的工单号。",
            "Resume task \"weekly totals\". What was the original ticket ID?",
        ] {
            assert!(recall_only(question), "{question}");
        }
        for update in [
            "继续「财务报表」这项任务。当前进度已完成复测。给出原始编号。",
            "继续「财务报表」这项任务。编号改为 ZZ-1，下一步做什么？",
            "继续「财务报表」这项任务。听说必须上传。我决定改为本地保存。给出原编号。",
            "继续「财务报表」这项任务。我决定每月归档。原编号是什么？",
            "Resume task \"weekly totals\". We must export CSV. What was the ticket ID?",
            "任务「财务报表」。已完成复核，下一步复测，编号为 AA-01。",
        ] {
            assert!(!recall_only(update), "{update}");
        }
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
