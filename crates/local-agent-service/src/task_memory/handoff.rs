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
