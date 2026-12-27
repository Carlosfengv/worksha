//! A projection of the versioned task document, never another copy of its text.
//! Indexes and byte ranges are local. Both readers resolve them against the
//! current evidence and apply their own visibility / recipient permissions.
use super::*;
use chrono::NaiveDate;

// Bound the persisted offsets independently of the serialized handoff budget.
const MAX_PARTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Slot {
    Goal,
    Rule,
    Reported,
    Verify,
    Blocked,
    Next,
    Closed,
    Unknown,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Part {
    entry: usize,
    start: usize,
    end: usize,
    slot: Slot,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Outline {
    revision: u32,
    parts: Vec<Part>,
}

fn classify(text: &str) -> Slot {
    use Slot::*;
    let s = text.trim().to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
    if s.contains(['?', '？']) || has(&["如果", "假如", "是否", "一旦", "除非", "if ", "once "])
    {
        return Unknown;
    }
    if has(&[
        "任务已取消",
        "任务取消",
        "任务已关闭",
        "全部完成",
        "已结项",
        "task cancelled",
        "task canceled",
        "task closed",
        "all done",
    ]) && !has(&["未", "没有", "还需", "仍需", "not "])
    {
        return Closed;
    }
    if has(&[
        "阻塞在",
        "被阻塞",
        "卡在",
        "受阻于",
        "blocked by",
        "blocked on",
    ]) && !has(&["未被阻塞", "不再", "not blocked", "unblocked"])
    {
        return Blocked;
    }
    if has(&[
        "未验证",
        "没验证",
        "待验证",
        "待验收",
        "未验收",
        "待复测",
        "未复测",
        "尚未测试",
        "未测试",
        "没测试",
        "未核验",
        "待核验",
        "未确认",
        "未跑",
        "还没跑",
        "not verified",
        "unverified",
        "not yet verified",
        "not tested",
        "untested",
        "pending verification",
        "still need to verify",
    ]) {
        return Verify;
    }
    if has(&[
        "下一步",
        "待办",
        "还差",
        "还需",
        "仍需",
        "尚需",
        "接下来",
        "未完成",
        "未全部完成",
        "没完成",
        "尚未",
        "未通过",
        "失败",
        "未解决",
        "剩余",
        "next step",
        "next up",
        "todo:",
        "still need",
        "still pending",
        "not done",
        "not complete",
        "not yet",
        "failed",
        "remaining work",
    ]) {
        return Next;
    }
    // A noun such as 请求日志 or 申请单 isn't an imperative. Keep a real
    // request ("请确认已完成…") out of user-reported results.
    if s.match_indices('请')
        .any(|(pos, _)| !s[..pos].ends_with('申') && !s[pos + '请'.len_utf8()..].starts_with('求'))
        || has(&[
            "请求确认",
            "请求核实",
            "计划",
            "需要",
            "准备",
            "预计",
            "须",
            "之前",
            "再做",
            "要求",
            "未",
            "不要",
            "没有",
            "尚无",
            "should ",
            "must ",
            "will ",
            "not ",
            "never ",
            "to be ",
        ])
    {
        return Unknown;
    }
    if has(&[
        "已完成",
        "已经完成",
        "已通过",
        "已验证",
        "已修复",
        "已覆盖",
        "已实现",
        "已合并",
        "已提交",
        "测试通过",
        "检查通过",
        "we completed",
        "we finished",
        "tests passed",
        "checks passed",
        "verified:",
    ]) {
        return Reported;
    }
    Unknown
}

fn split(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive(['。', '；', ';', '\n', '！', '？', '?'])
        .flat_map(|sentence| {
            let lower = sentence.to_lowercase();
            let conditional = [
                "如果", "假如", "除非", "一旦", "是否", "若", "？", "?", "if ", "once ",
            ]
            .iter()
            .any(|w| lower.contains(w));
            sentence.split_inclusive(move |c| !conditional && matches!(c, '，' | ','))
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

impl Outline {
    // Older outlines discarded the whole entry after eight clauses. Rebuild
    // missing offsets from this revision only, without writing a new memory.
    pub(super) fn missing_progress(&self, task: &Task) -> bool {
        self.revision == task.revision
            && task.entries.iter().enumerate().any(|(i, e)| {
                e.author == "用户"
                    && e.kind == Kind::FollowUp
                    && !self.parts.iter().any(|p| p.entry == i)
            })
    }

    pub(super) fn build(task: &Task) -> Self {
        let mut parts = Vec::new();
        for (entry, e) in task.entries.iter().enumerate() {
            if e.author != "用户" {
                continue;
            }
            if e.agreement() || !e.is_progress() {
                parts.push(Part {
                    entry,
                    start: 0,
                    end: e.text.len(),
                    slot: if e.agreement() {
                        Slot::Rule
                    } else {
                        Slot::Goal
                    },
                });
                continue;
            }
            // A pathological sequence of separators must not inflate storage.
            let start_len = parts.len();
            for part in split(&e.text) {
                if parts.len() - start_len == MAX_PARTS {
                    parts.truncate(start_len);
                    break;
                }
                let start = part.as_ptr() as usize - e.text.as_ptr() as usize;
                parts.push(Part {
                    entry,
                    start,
                    end: start + part.len(),
                    slot: classify(part),
                });
            }
        }
        Self {
            revision: task.revision,
            parts,
        }
    }
}

impl Task {
    fn parts(&self, day: NaiveDate) -> impl Iterator<Item = (&Entry, Slot, &str)> {
        self.outline
            .iter()
            .filter(move |o| o.revision == self.revision)
            .flat_map(|o| &o.parts)
            .filter_map(move |p| {
                let e = self.entries.get(p.entry)?;
                if e.author != "用户" || self.expired(e, day) {
                    return None;
                }
                let text = e.text.get(p.start..p.end)?;
                // Earlier outlines marked every 请求 / 申请 as unknown. Use
                // the live revision without rewriting the user's record.
                let slot = if p.slot == Slot::Unknown && text.contains('请') {
                    classify(text)
                } else {
                    p.slot
                };
                Some((e, slot, text))
            })
    }

    pub(super) fn progress_state(&self, day: NaiveDate) -> Option<Slot> {
        if self.auto_use.paused
            || !self.progress_only()
            || highlights::group(self, day) != "progress"
        {
            return None;
        }
        let last = self.entries.iter().rfind(|e| e.author == "用户")?;
        if intent::completed(&last.text) {
            return Some(Slot::Closed);
        }
        let mut state = Slot::Unknown;
        for (_, slot, _) in self.parts(day).filter(|(e, _, _)| e.key == last.key) {
            match slot {
                Slot::Blocked => return Some(slot),
                Slot::Closed if state == Slot::Unknown => state = slot,
                Slot::Verify => state = slot,
                Slot::Next if state != Slot::Verify => state = slot,
                _ => (),
            }
        }
        Some(state)
    }

    // A last assistant reply may identify an outstanding check on this turn.
    // Keep it local and separate from user evidence, even on manual tasks.
    pub(super) fn pending_check(&self, day: NaiveDate) -> Option<String> {
        if self.progress_state(day) == Some(Slot::Closed) || self.auto_use.paused {
            return None;
        }
        let (reply, prior) = self.entries.split_last()?;
        if reply.kind != Kind::Report || reply.author != "助手" || self.expired(reply, day) {
            return None;
        }
        let user = prior.iter().rfind(|e| e.author == "用户")?;
        if user.session_id != reply.session_id
            || self.expired(user, day)
            || reply.at < user.at
            || reply.text.contains("[已隐藏")
        {
            return None;
        }
        let line = split(&reply.text)
            .filter(|s| history::unresolved(s) && !s.contains(['?', '？']))
            .last()?;
        let (text, truncated) = clean(line, 180);
        (!truncated && !text.is_empty()).then_some(text)
    }

    pub(super) fn progress_lines(&self, day: NaiveDate) -> Vec<Value> {
        if self.progress_state(day).is_none() {
            return vec![];
        }
        let mut rows = vec![];
        let last = self.entries.iter().rfind(|e| e.author == "用户");
        let mut after_reply_format = false;
        for (e, slot, text) in self.parts(day) {
            if last.is_none_or(|v| v.key != e.key) {
                continue;
            }
            // Preserve identifiers and open questions, but do not carry over
            // the previous turn's reply format or a trailing transport quote.
            if slot == Slot::Unknown {
                if !text.chars().any(char::is_alphanumeric) {
                    continue;
                }
                if [
                    "这轮只答",
                    "本轮只答",
                    "本次只回复",
                    "这次只回复",
                    "for this turn only reply ",
                ]
                .iter()
                .any(|prefix| text.trim_start().starts_with(prefix))
                {
                    after_reply_format = true;
                    continue;
                }
                if after_reply_format
                    && matches!(
                        text.trim().trim_end_matches(['。', '.', '！', '!']),
                        "不要调用工具" | "不用工具" | "do not use tools"
                    )
                {
                    continue;
                }
            }
            after_reply_format = false;
            let (text, truncated) = clean(text, 180);
            rows.push(json!({"kind":slot,"text":text,"truncated":truncated}));
        }
        if rows.len() > MAX_PARTS
            || rows
                .iter()
                .all(|x| x["kind"] == "unknown" || x["kind"] == "goal")
        {
            return vec![];
        }
        rows
    }
}

// Only the complete object of a continuation verb qualifies. A title in the
// answer format, an adjacent task or the model's aliases cannot choose a row.
pub(super) fn names_task(request: &str, title: &str, evidence: &str) -> bool {
    if title.chars().count() < 4
        || !evidence
            .to_ascii_lowercase()
            .contains(&title.to_ascii_lowercase())
    {
        return false;
    }
    let q = request.trim().trim_matches('"').to_ascii_lowercase();
    if [
        "不要",
        "别",
        "不是",
        "除了",
        "不要继续",
        "instead",
        "rather than",
        "not ",
        "还是",
        "或者",
        "同时",
    ]
    .iter()
    .any(|v| q.contains(v))
    {
        return false;
    }
    resume_object(&q).is_some_and(|object| object.eq_ignore_ascii_case(title))
}

fn resume_object(q: &str) -> Option<&str> {
    let q = q.trim_start_matches("请").trim_start();
    let rest = ["接着做", "接手", "继续", "resume ", "continue "]
        .iter()
        .find_map(|v| q.strip_prefix(v))?;
    let rest = rest
        .trim_start()
        .strip_prefix("上次")
        .unwrap_or(rest)
        .trim_start();
    let rest = rest.strip_prefix("的").unwrap_or(rest).trim_start();
    let object = rest
        .split(['，', ',', '。', '？', '?', '；', ';', '\n'])
        .next()
        .unwrap_or_default()
        .trim();
    let object = object
        .strip_suffix("这项任务")
        .unwrap_or(object)
        .trim()
        .trim_matches(['「', '」', '“', '”', '"']);
    (!object.is_empty()).then_some(object)
}

// A shared operation and a request for the same output fields can dominate
// ranking. When both name the operation, require evidence for its subject
// before sending either the task or any related project rules.
pub(super) fn different_subject(request: &str, title: &str, evidence: &str) -> bool {
    let q = request.trim().trim_matches('"').to_ascii_lowercase();
    let Some(object) = resume_object(&q) else {
        return false;
    };
    // For an ID lookup a high semantic score is not evidence of identity.
    // The requested task and the candidate can also END in different verbs.
    // Keep ordinary descriptive follow-ups eligible for semantic matching.
    if super::grounding::asks_for_id(request)
        && let Some(subject) = [
            "验收", "检查", "复核", "核对", "走查", "演练", "回放", "迁移",
        ]
        .iter()
        .find_map(|suffix| object.strip_suffix(suffix))
    {
        let subject = subject.trim_end_matches(['的', ' ']);
        if subject.chars().count() >= 4
            && !subject.contains([' ', '「', '」', '？', '：'])
            && !title.to_ascii_lowercase().contains(subject)
            && !evidence.to_ascii_lowercase().contains(subject)
        {
            return true;
        }
    }
    let Some((at, _)) = title.char_indices().rev().nth(1) else {
        return false;
    };
    let action = &title[at..];
    if at == 0
        || !action
            .chars()
            .all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    {
        return false;
    }
    let Some(subject) = object.strip_suffix(action) else {
        return false;
    };
    let subject = subject.trim_end().trim_end_matches('的').trim_end();
    subject.chars().count() >= 2
        && !title.to_ascii_lowercase().contains(subject)
        && !evidence.to_ascii_lowercase().contains(subject)
}

// In-flight reference only. The session activity log retains independent
// revision-bound receipts so either item can be corrected or paused later.
pub(super) struct Link {
    pub version: decisions::Version,
    pub reason: confidence::Reason,
    pub value: Value,
}

pub(super) fn same_tree(ctx: &Context<'_>, task: &Task, source: &Source) -> bool {
    ctx.visible(task)
        && task.origins.keys().all(|id| {
            let origin = &ctx.sources[id];
            origin.root == source.root
                && (origin.branch.is_none()
                    || source.branch.is_none()
                    || origin.branch == source.branch)
        })
}

pub(super) fn resolve(
    ctx: &Context<'_>,
    rule: &automatic::Rule,
    source: &Source,
    t: &Task,
    reason: confidence::Reason,
) -> Option<Value> {
    if t.auto_use.paused
        || t.project_id != source.project_id
        || !rule.config.resume_tasks
        || t.origins.contains_key(&source.id)
        || !same_tree(ctx, t, source)
        || t.origins
            .keys()
            .any(|id| !rule.config.agents.contains(&ctx.sources[id].agent))
    {
        return None;
    }
    if reason == confidence::Reason::ProjectFact {
        return history::policy::verified(ctx, rule, t, source);
    }
    if !t.eligible(true, rule.config.auto_decisions) || t.conditional() || t.task_only() {
        return None;
    }
    let items = injection::included(t, &source.id, false);
    if items.is_empty() || items.iter().any(|(e, _)| !e.agreement()) {
        return None;
    }
    Some(json!({"agreement":items.into_iter().map(|(_,v)|v).collect::<Vec<_>>()}))
}

// Use the selected task's own terms. Never pick a rule just because a second,
// unrelated subject appeared in the question. Ambiguity drops only the link.
pub(super) fn select(
    ctx: &Context<'_>,
    rule: &automatic::Rule,
    source: &Source,
    task: &Task,
    snapshot: &resident::Snapshot,
    ratings: &HashMap<String, (u32, activity::Feedback)>,
) -> Option<Link> {
    use history::policy::{self, State};
    if !rule.config.resume_tasks || !task.progress_only() {
        return None;
    }
    let text = injection::evidence(task, &source.id, true)?.0;
    let query = retrieval::query_terms(&text);
    let states = policy::index(ctx, rule, snapshot.rows.iter().map(|row| &row.task));
    let mut choices = Vec::new();
    for row in &snapshot.rows {
        let t = &row.task;
        if t.progress_only() || t.id == task.id {
            continue;
        }
        let state = states.get(&t.id);
        let exact = t.title.eq_ignore_ascii_case(&task.title) && t.title.chars().count() >= 4;
        let score = if exact {
            64
        } else if matches!(state, Some(State::Active | State::Decision))
            || t.review == Some(decisions::Review::Conflict)
        {
            policy::score(t, &query)
        } else {
            0
        };
        if score == 0 || state == Some(&State::Merged) {
            continue;
        }
        if state == Some(&State::Decision) || t.review == Some(decisions::Review::Conflict) {
            return None;
        }
        let reason = if state == Some(&State::Active) {
            confidence::Reason::ProjectFact
        } else if exact && t.eligible(true, rule.config.auto_decisions) {
            confidence::Reason::TopicAndAction
        } else {
            continue;
        };
        choices.push((score, t, reason));
    }
    choices.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    let &(score, t, reason) = choices.first()?;
    if ratings.get(&t.id) == Some(&(t.revision, activity::Feedback::Irrelevant)) {
        return None;
    }
    let value = resolve(ctx, rule, source, t, reason)?;
    if let Some(&(next_score, other, next_reason)) = choices.get(1)
        && next_score + 1 >= score
    {
        // Two different descriptions can point at the same verified
        // component. Use a single stable representative, never concatenate
        // claims or choose a runner-up after a veto.
        if reason != confidence::Reason::ProjectFact
            || reason != next_reason
            || choices.get(2).is_some_and(|v| v.0 + 1 >= score)
            || ratings.get(&other.id) == Some(&(other.revision, activity::Feedback::Irrelevant))
            || !policy::same_component(
                t,
                other,
                &value,
                &resolve(ctx, rule, source, other, next_reason)?,
            )
        {
            return None;
        }
    }
    if reason != confidence::Reason::ProjectFact {
        ctx.evidence(t).ok()?;
    }
    Some(Link {
        version: decisions::Version::from(t),
        reason,
        value,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn task(text: &str) -> Task {
        let task:Task=serde_json::from_value(json!({
            "id":"t","revision":1,"title":"报表","updatedAt":"2026-12-12T00:00:00Z",
            "projectId":"demo","origins":{"old":"a"},"partial":false,
            "entries":[{"key":"1","sessionId":"old","eventId":"1","author":"用户","kind":"followUp","text":text},
                       {"key":"2","sessionId":"old","eventId":"2","author":"助手","kind":"report","text":"全部完成，已验收。"}]
        })).unwrap();
        serde_json::from_str(&store::encode(&task).unwrap()).unwrap()
    }
    #[test]
    fn progress_drops_one_turn_reply_format_but_keeps_unclassified_ids() {
        let task = task(
            "已完成桌面检查，移动端尚未验证。验收编号 T-509。只读环境。请勿发布。这轮只答收到。",
        );
        let lines =
            json!(task.progress_lines(NaiveDate::from_ymd_opt(2026, 12, 13).unwrap())).to_string();
        assert!(
            lines.contains("T-509") && lines.contains("只读环境") && lines.contains("请勿发布")
        );
        assert!(!lines.contains("只答收到"));
    }
    #[test]
    fn long_handoff_keeps_conditions_and_next_step_separate() {
        let t = task(
            "\"任务「发布检查」。已完成静态检查，先停止服务，批准后才切换。登录尚未验证。下一步验证登录，工单号为 U-030。这轮只答收到。不要调用工具。\"",
        );
        let day = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        let lines = t.progress_lines(day);
        assert!(!json!(lines).to_string().contains("不要调用工具"));
        for (kind, phrase) in [
            ("reported", "静态检查"),
            ("verify", "登录尚未验证"),
            ("next", "下一步验证登录"),
            ("unknown", "U-030"),
        ] {
            assert!(
                lines
                    .iter()
                    .any(|l| l["kind"] == kind && l["text"].as_str().unwrap().contains(phrase))
            );
        }
        let mut legacy = t.outline.clone().unwrap();
        assert!(!legacy.missing_progress(&t));
        legacy.parts.clear();
        assert!(legacy.missing_progress(&t));
        assert!(
            task(&"下一步核对。".repeat(MAX_PARTS + 1))
                .progress_lines(day)
                .is_empty()
        );
    }

    #[test]
    fn old_unknown_request_log_report_uses_the_current_revision_only() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        let mut t = task("已完成请求日志检查。下一步集成。");
        t.outline.as_mut().unwrap().parts[0].slot = Slot::Unknown;
        assert_eq!(t.progress_lines(day)[0]["kind"], "reported");
        t.revision += 1;
        assert!(t.progress_lines(day).is_empty());
        assert_eq!(classify("请求确认检查已完成"), Slot::Unknown);
    }

    #[test]
    fn persisted_slots_are_local_references_and_rebuilt_on_edit() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        let mut t = task("已完成静态检查，移动端尚未验证。下一步复测零值。");
        assert_eq!(t.progress_state(day), Some(Slot::Verify));
        let lines = t.progress_lines(day);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["kind"], "reported");
        assert_eq!(lines[1]["kind"], "verify");
        assert_eq!(lines[2]["kind"], "next");
        let local = store::encode(&t).unwrap();
        assert_eq!(local.matches("移动端").count(), 1);
        assert!(!serde_json::to_value(&t).unwrap()["outline"].is_object());
        t.revision += 1;
        t.entries[0].text = "卡在权限校验".into();
        assert!(t.progress_lines(day).is_empty());
        let mut changed: Task = serde_json::from_str(&store::encode(&t).unwrap()).unwrap();
        assert_eq!(changed.progress_state(day), Some(Slot::Blocked));
        changed.auto_use.paused = true;
        assert!(changed.progress_lines(day).is_empty());
    }
    #[test]
    fn assistant_gap_is_local_and_must_belong_to_the_same_turn() {
        let mut t = task("下一步验收报表。");
        let day = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        assert!(t.pending_check(day).is_none());
        t.entries[1].text = "静态检查已完成，移动端尚未验证。".into();
        assert_eq!(t.pending_check(day).as_deref(), Some("移动端尚未验证。"));
        assert!(!json!(t.progress_lines(day)).to_string().contains("移动端"));
        t.entries[1].session_id = "elsewhere".into();
        assert!(t.pending_check(day).is_none());
    }

    #[test]
    fn match_only_a_complete_grounded_resume_object() {
        let title = "客户报表验收";
        for input in [
            "继续「客户报表验收」这项任务。进度如何？",
            "接着做 客户报表验收，下一步是什么",
            "请继续上次的客户报表验收",
        ] {
            assert!(names_task(
                input,
                title,
                "任务「客户报表验收」下一步核验权限。"
            ));
            assert!(!names_task(input, title, "仅有一个不对应的标题"));
        }
        for input in [
            "继续",
            "继续客户报表验收补录",
            "继续其他任务，格式参照客户报表验收",
            "继续客户报表验收还是整理文档",
            "不要继续客户报表验收",
        ] {
            assert!(!names_task(input, title, title));
        }
    }

    #[test]
    fn shared_operation_does_not_ground_another_subject() {
        let conflict =
            |q| different_subject(q, "客户报表验收", "已完成客户报表验收，财务明细尚未验证");
        assert!(conflict("继续上次销售报表的验收，报表验收编号是多少？"));
        assert!(conflict("接着做售后客户报表验收，编号呢？"));
        assert!(!conflict("继续上次的客户报表验收，给出编号。"));
        assert!(!conflict("继续财务明细的验收，下一步是什么？"));
        assert!(!conflict("继续检查报表，进度如何？"));
        assert!(!conflict("resume the customer report review"));
        assert!(conflict("继续上次销售报表走查，给出原验收编号。"));
        assert!(!conflict("继续上次销售报表走查，有哪些思路？"));
        assert!(!conflict("接手「财务明细检查」，给出任务编号。"));
    }

    #[test]
    fn goals_questions_and_failures_never_claim_success() {
        for text in [
            "如果已验证则提交",
            "已完成了吗？",
            "需确认检查通过？",
            "尚未完成",
            "未通过",
            "not yet verified",
            "failed checks",
            "We have not completed this",
        ] {
            assert_ne!(classify(text), Slot::Reported, "{text}");
        }
        assert_eq!(classify("已完成请求日志核对"), Slot::Reported);
        assert_eq!(classify("申请单已提交"), Slot::Reported);
        assert_eq!(classify("请确认请求日志已提交"), Slot::Unknown);
        assert_eq!(classify("pending verification"), Slot::Verify);
        assert_eq!(classify("任务已取消"), Slot::Closed);
        assert_eq!(classify("未全部完成"), Slot::Next);
        assert_eq!(classify("blocked on access"), Slot::Blocked);
    }
}
