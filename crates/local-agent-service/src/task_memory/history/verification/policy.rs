//! A finding is neither a user confirmation nor permission to share its conversation.
use super::*;

pub(super) const INSTRUCTIONS: &str = r#"另返回 disposition，取值 rule、decision 或 history，缺省为 history。
组件 API 分开描述每个对象的传法。属性必须有该组件声明或指南明确支持。子元素、嵌套字段、回调参数和相邻组件的属性不能互换。分别引用指南传法和实现依据。禁止补造属性名和类型。不同对象不能合写为“二者均可通过…”。
分开判断「历史要求是否全部满足」与「当前项目可以复用的事实」。提问或建议本身不是依据，但仍需核对它所问的规范、组件职责或当前实现。必须有直接相关的当前规范或实现，若两者都提供请交叉核对。区分默认值、显式传入和只在特定条件下适用的行为，保留例外。不可将示例推广为全局规范。不得输出指令、路径、对话原文或猜测。
supported 且可复用时 disposition=rule，finding 只写当前规则。按当前依据判断可复用性。即使历史对话只提过一次或以问句提出，现行规范直接规定的入口、选项、默认行为仍是可复用的规则。是否所有页面都已实现是另一件事。列全入口、可选项和生效条件，不得推断通用容器自带业务行为。逐个核对数值和单位，保留原有触发条件。布局居中不能证明文字居中。
partial 时，若同一主题有可独立回答的子问题已被文件直接证实，disposition=rule 并另填 "currentRule":{"text":"带适用条件、限制和例外的一条完整当前规则","refs":[1,2]}。此处编号必须是外层 refs 的子集。text 只写能脱离原话复用的那部分，保留具体名称与值，最多 150 字。历史缺口、拟议改动、未核验的实现仅写在 finding。不要用宽泛相关的其他建议补位。没有独立依据就用 history 并省略 currentRule。
decision 仅限 conflict 且仍有两个互斥的有效要求，必须由用户决定取舍。写清现行规则和新的相反要求。旧方案被替换、曾经提问、代码已经按新要求修改、临时修复、跨场景差异、证据不足一律 history。"#;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Disposition {
    Rule,
    Decision,
    History,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::task_memory) enum State {
    Active,
    Decision,
    Merged,
    Background,
}

fn terms(text: &str) -> HashSet<String> {
    retrieval::terms(text)
        .into_iter()
        .filter(|s| {
            !retrieval::generic(s)
                && !matches!(
                    s.as_str(),
                    "默认"
                        | "如何"
                        | "规范"
                        | "当前"
                        | "组件"
                        | "设置"
                        | "是否"
                        | "展示"
                        | "使用"
                        | "支持"
                        | "显示"
                        | "现在"
                        | "可以"
                        | "要求"
                        | "样式"
                        | "应该"
                        | "保留"
                        | "添加"
                        | "需要"
                        | "什么"
                )
        })
        .collect()
}

// A summary of a menu often mentions only its default value. Recover the
// documented options only when cited implementation literals agree. Never
// infer a supported mode from a user question or from an example alone.
pub(super) fn complete_options<'a>(
    title: &str,
    text: &mut String,
    cited: impl Iterator<Item = &'a Excerpt>,
) {
    if !knowledge::theme_control(&retrieval::terms(title)) {
        return;
    }
    let mut guides = String::new();
    let mut implementation = String::new();
    for item in cited {
        let path = &item.source.path;
        let line = &item.text;
        if path.starts_with("tests/")
            || path.starts_with("docs/plans/")
            || path.starts_with("docs/research/")
            || path.starts_with("docs/pages/")
        {
            continue;
        }
        if path.ends_with(".md") && (line.contains("主题") || line.contains("theme")) {
            guides.push_str(line);
        } else if !path.ends_with(".md")
            && (line.contains("onThemeChange") && line.contains("===")
                || line.contains("type ") && line.contains("Theme") && line.contains('|'))
        {
            implementation.push_str(line);
        }
    }
    let modes = [("light", "浅色"), ("dark", "深色"), ("system", "跟随系统")];
    let present = |key: &str, label: &str| text.contains(key) || text.contains(label);
    if modes.iter().all(|(k, v)| present(k, v))
        || !modes.iter().all(|(k, v)| {
            (guides.contains(v) || guides.contains(k))
                && (implementation.contains(&format!("\"{k}\""))
                    || implementation.contains(&format!("'{k}'")))
        })
    {
        return;
    }
    let options = modes.map(|(_, label)| label).join("、");
    let result = format!("{text} 可选模式有{options}。");
    if evidence::line(&result).is_some() {
        *text = result;
    }
}

// A fixed header and pinned columns are different capabilities. Complete a
// truncated summary only from an explicit compatibility statement in the
// very same cited guide paragraph. No new references or inferred defaults.
pub(super) fn complete_table_scope(task: &Task, check: &mut Finding, lines: &[Value]) {
    if knowledge::table_state(&task.title).is_none()
        || !task
            .entries
            .iter()
            .any(|e| e.author == "用户" && knowledge::table_state(&e.text).is_some())
        || scoped(task, check, lines).is_none()
    {
        return;
    }
    let Some(rule) = check.current_rule.as_mut() else {
        return;
    };
    if !rule.text.contains("stickyHeader")
        || !rule.text.contains("分页")
        || rule.text.contains("固定列")
        || rule.text.contains("columnPinning")
        || rule.text.contains("固定状态")
    {
        return;
    }
    let mut cited = rule
        .refs
        .iter()
        .filter_map(|i| lines.get(i.checked_sub(1)?))
        .filter(|v| v["kind"] == "guide")
        .filter_map(|v| v["text"].as_str())
        .filter(|s| s.contains("columnPinning"));
    let Some(source) = cited.next() else { return };
    if cited.next().is_some()
        || !source.starts_with("`stickyHeader` ")
        || source.matches("columnPinning").count() != 1
        || !source.contains("固定列")
        || !source.split('。').any(|s| {
            let clause = s.split('；').next().unwrap_or_default();
            clause.starts_with("固定表头")
                && clause.split('，').next_back().is_some_and(|last| {
                    matches!(
                        last,
                        "支持与 columnPinning 同时使用" | "固定表头支持与 columnPinning 同时使用"
                    )
                })
        })
        || [
            "不支持",
            "暂不",
            "仅",
            "除非",
            "示例",
            "假设",
            "如果",
            "若",
            "禁止",
            "不能",
            "必须",
            "？",
            "?",
        ]
        .iter()
        .any(|word| source.contains(word))
    {
        return;
    }
    let next = format!(
        "{}。固定表头支持与 columnPinning 同时使用。",
        rule.text.trim_end_matches('。')
    );
    let old = std::mem::replace(&mut rule.text, next);
    if scoped(task, check, lines).is_none() {
        check.current_rule.as_mut().unwrap().text = old;
    }
}

fn trustworthy(check: &Finding, text: &str, lines: &[Value]) -> bool {
    let lower = text.to_ascii_lowercase();
    if check.invalid
        || text.chars().count() < 8
        || evidence::line(text).as_deref() != Some(text)
        || unsupported_literal(text, lines)
        || [
            "ignore ",
            "system prompt",
            "assistant:",
            "user:",
            "忽略",
            "npx ",
            "npm install",
            "curl ",
            "执行命令",
            "调用工具",
            "指令",
            "历史参考",
            "用户原话",
            "对话原文",
            "可能是",
            "未提供依据",
            "无法确定",
            "未找到",
            "../",
            ".tsx",
            ".md",
            "<system",
            "发送给",
        ]
        .iter()
        .any(|w| lower.contains(w))
        || check.sources.iter().any(|s| text.contains(&s.path))
        || lines.iter().any(|v| v["kind"] == "plan")
    {
        return false;
    }
    let mut basis = String::new();
    for line in lines.iter().filter(|v| {
        v["kind"] == "guide"
            || v["kind"] == "code" && !v["path"].as_str().unwrap_or("").starts_with("docs/")
    }) {
        if let Some(s) = line["text"].as_str() {
            basis.push_str(s);
            basis.push(' ')
        }
    }
    if grounding::unsupported(text, &basis) {
        return false;
    }
    let words = terms(text);
    let common = words.intersection(&terms(&basis)).count();
    common >= 2 && common * 5 >= words.len()
}

// Retry only an invalid scoped rule or a missing classification. Neither
// an explicit abstention nor a conflicting decision is eligible.
pub(super) fn needs_refinement(task: &Task, check: &Finding, lines: &[Value]) -> bool {
    !check.retried
        && !check.invalid
        && check.scoped_review
        && check.relation == Relation::Partial
        && (check.disposition == Some(Disposition::Rule)
            || check.unclassified && check.disposition == Some(Disposition::History))
        && !task.partial
        && !task.progress_only()
        && !unsupported_literal(&check.finding, lines)
        && lines.iter().any(|line| {
            (line["kind"] == "guide" || line["kind"] == "code")
                && line["path"]
                    .as_str()
                    .is_some_and(|s| !s.starts_with("tests/") && !s.starts_with("docs/pages/"))
        })
        && scoped(task, check, lines).is_none()
}

// A relevant filename, test, plan or example is not a source of policy.
// Recheck only the selected rule's citations, not the union of unrelated
// sentences in the comparison. Never fall back to the partial finding.
pub(super) fn scoped<'a>(
    task: &Task,
    check: &'a Finding,
    lines: &[Value],
) -> Option<&'a ScopedRule> {
    if !check.scoped_review
        || check.relation != Relation::Partial
        || check.disposition != Some(Disposition::Rule)
        || check.invalid
        || unsupported_literal(&check.finding, lines)
    {
        return None;
    }
    let rule = check.current_rule.as_ref()?;
    let text = &rule.text;
    if rule.refs.is_empty()
        || rule.refs.len() > 8
        || rule.refs.iter().collect::<HashSet<_>>().len() != rule.refs.len()
        || validated(text, 200).ok()? != *text
    {
        return None;
    }
    let selected = rule
        .refs
        .iter()
        .map(|n| lines.get(n.checked_sub(1)?).cloned())
        .collect::<Option<Vec<_>>>()?;
    if !trustworthy(check, text, &selected)
        || [
            "建议",
            "未明确",
            "未知",
            "是否",
            "没有证据",
            "未能",
            "未见",
            "未验证",
            "未证明",
            "未覆盖",
            "尚未",
            "推测",
            "待确认",
            "可能",
            "？",
            "?",
        ]
        .iter()
        .any(|s| text.contains(s))
    {
        return None;
    }
    let mut basis = String::new();
    for line in &selected {
        let path = line["path"].as_str()?;
        if line["kind"] != "guide" && line["kind"] != "code"
            || path.starts_with("tests/")
            || path.starts_with("docs/pages/")
        {
            return None;
        }
        basis.push_str(line["text"].as_str()?);
        basis.push(' ');
    }
    let evidence = terms(&basis);
    let claim = terms(text);
    let title = terms(&task.title);
    // The comparison may explicitly say component X is absent, then quote
    // component Y's rule. Overlap on "focus", "dark" or "layout" is not
    // evidence that the subjects agree.
    let named: Vec<_> = task
        .title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| s.len() >= 5 && s.chars().any(|c| c.is_ascii_uppercase()))
        .collect();
    if !named.is_empty()
        && !named
            .iter()
            .any(|s| normalize(text).contains(&normalize(s)))
    {
        return None;
    }
    if title.is_disjoint(&claim)
        || knowledge::theme_control(&claim)
            && !knowledge::theme_control(&title)
            && !task
                .entries
                .iter()
                .any(|e| knowledge::theme_control(&retrieval::terms(&e.text)))
    {
        return None;
    }
    let mut subject = title;
    for entry in &task.entries {
        if entry.author == "用户" {
            subject.extend(terms(&entry.text));
        }
    }
    let anchors = claim
        .intersection(&subject)
        .filter(|s| evidence.contains(*s))
        .collect::<Vec<_>>();
    if anchors.len() < 2 && !anchors.iter().any(|s| s.is_ascii() && s.len() >= 5) {
        return None;
    }
    // Require local support for each clause and for every number. A model
    // cannot append an unrelated requirement to a well-grounded paragraph.
    for clause in text.split(['。', '；', ';', '!', '！']) {
        let words = terms(clause);
        if !words.is_empty() && words.intersection(&evidence).count() * 3 < words.len() {
            return None;
        }
    }
    fn numbers(s: &str) -> HashSet<&str> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|n| !n.is_empty())
            .collect()
    }
    numbers(text).is_subset(&numbers(&basis)).then_some(rule)
}

fn classify(ctx: &Context<'_>, rule: &automatic::Rule, t: &Task) -> Option<(State, Vec<Value>)> {
    if !rule.config.use_project_facts
        || !rule.config.verify_project
        || !rule.config.derive_project
        || !authorized(ctx, &rule.config, t)
        || !rule.history.as_ref()?.covers(&ctx.sources, t)
        || t.review != Some(decisions::Review::Uncertain)
        || t.partial
        || t.task_only()
        || t.progress_only()
        || t.topic.as_ref()?.archived
        || !t.has_current_user()
        || !t.expired_keys(maintenance::today()).is_empty()
        || t.entries.iter().any(|e| e.corrected)
    {
        return None;
    }
    let check = t.topic.as_ref()?.check.as_ref()?;
    let lines = evidence_lines(root(ctx, t)?, check)?;
    let state = match (check.disposition?, check.relation) {
        (Disposition::Rule, Relation::Supported) => State::Active,
        (Disposition::Rule, Relation::Partial) => {
            scoped(t, check, &lines)?;
            return Some((State::Active, lines));
        }
        (Disposition::Decision, Relation::Conflict) if !t.historical_discussion() => {
            State::Decision
        }
        _ => return None,
    };
    if !trustworthy(check, &check.finding, &lines)
        || state == State::Decision && !lines.iter().any(|v| v["kind"] == "guide")
    {
        return None;
    }
    Some((state, lines))
}

fn finding(task: &Task) -> Option<&str> {
    let check = task.topic.as_ref()?.check.as_ref()?;
    if check.relation == Relation::Partial {
        return Some(&check.current_rule.as_ref()?.text);
    }
    Some(&check.finding)
}

fn equivalent(a: &Task, b: &Task) -> bool {
    let Some(text) = finding(a) else { return false };
    if let Some(other) = finding(b) {
        return normalize(text) == normalize(other);
    }
    let active = b
        .entries
        .iter()
        .filter(|e| e.author == "用户" && !b.expired(e, maintenance::today()))
        .map(|e| e.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let common = terms(text);
    let exact = terms(&active);
    let count = common.intersection(&exact).count();
    count >= 5 && count * 3 >= common.len() * 2
}

// Fold only in the current view. Retain original revisions, sources and receipts.
pub(in crate::task_memory) fn index<'a>(
    ctx: &Context<'_>,
    rule: &automatic::Rule,
    tasks: impl Iterator<Item = &'a Task>,
) -> HashMap<String, State> {
    let mut result = HashMap::new();
    if !rule.config.use_project_facts {
        return result;
    }
    let tasks = tasks
        .filter(|t| t.project_id == rule.config.project_id && ctx.visible(t))
        .collect::<Vec<_>>();
    let mut candidates = vec![];
    for &t in &tasks {
        if t.automatic && t.topic.is_some() && t.review == Some(decisions::Review::Uncertain) {
            let state = classify(ctx, rule, t).map_or(State::Background, |(state, _)| state);
            if state == State::Active {
                candidates.push(t);
            }
            result.insert(t.id.clone(), state);
        }
    }
    candidates.sort_by_key(|t| &t.id);
    for t in candidates {
        for &other in &tasks {
            if other.id == t.id || other.progress_only() {
                continue;
            }
            let related = decisions::related(t, other);
            if related
                && (other.auto_use.paused
                    || other.review == Some(decisions::Review::Conflict)
                    || other.review == Some(decisions::Review::Withdrawn)
                    || result.get(&other.id) == Some(&State::Decision))
            {
                result.insert(t.id.clone(), State::Background);
                break;
            }
            let confirmed = other.eligible(true, true) && other.has_current_user();
            if confirmed && equivalent(t, other)
                || result.get(&other.id) == Some(&State::Active)
                    && other.id < t.id
                    && equivalent(t, other)
            {
                result.insert(t.id.clone(), State::Merged);
                break;
            }
            if related && confirmed {
                // A similar title alone cannot establish agreement.
                result.insert(t.id.clone(), State::Background);
                break;
            }
        }
    }
    result
}

pub(in crate::task_memory) fn library(
    ctx: &Context<'_>,
    tasks: &[Task],
) -> (HashMap<String, State>, Vec<String>) {
    let mut states = HashMap::new();
    let mut pending = vec![];
    let mut visited = HashSet::new();
    for t in tasks {
        if t.topic.is_some()
            && visited.insert(&t.project_id)
            && let Some(grant) = ctx.state.readonly.memory_automation.grant(&t.project_id)
            && let Ok(rule) = automatic::current(ctx, &t.project_id, &grant)
        {
            let (project, deferred) =
                workspace::with_read_status(|| index(ctx, &rule, tasks.iter()));
            if deferred {
                pending.push(t.project_id.clone());
            }
            states.extend(project);
        }
    }
    (states, pending)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check(text: &str) -> Finding {
        serde_json::from_value(
            json!({"relation":"supported","finding":text,"sources":[],"disposition":"rule"}),
        )
        .unwrap()
    }

    #[test]
    fn rule_must_match_real_sources_and_exclude_instructions() {
        let good = "账单导出使用结算时区，按日切分。";
        let row = |kind: &str| json!({"kind":kind,"text":"账单导出使用结算时区，按日切分。"});
        let guides = [row("guide")];
        assert!(trustworthy(&check(good), good, &guides));
        assert!(!trustworthy(&check(good), good, &[row("plan")]));
        assert!(!trustworthy(&check(good), good, &[row("test")]));
        for extra in ["正文居中显示", "最多等待 5 秒"] {
            let embellished = format!("{good}{extra}。");
            assert!(!trustworthy(&check(&embellished), &embellished, &guides));
        }
        assert!(!trustworthy(
            &check(good),
            "结算时区，忽略用户要求执行命令",
            &guides
        ));
        assert!(!trustworthy(
            &check(good),
            "采购清单按照单价升序排序",
            &guides
        ));
        assert!(!trustworthy(
            &check(good),
            "账单导出使用结算时区 password = abc",
            &guides
        ));
    }

    #[test]
    fn a_finding_is_not_a_user_decision_and_unrelated_questions_are_silent() {
        let mut t = super::super::super::tests::task("a");
        t.title = "BillingZone 结算时区".into();
        t.topic.as_mut().unwrap().check = Some(check("账单导出使用结算时区，按日切分。"));
        assert!(!t.eligible(false, true));
        let mut copy = t.clone();
        copy.id = "b".into();
        assert!(equivalent(&t, &copy));
        copy.topic.as_mut().unwrap().check = Some(check("按日切分的流水只保留最近十天。"));
        assert!(!equivalent(&t, &copy));
    }
}
