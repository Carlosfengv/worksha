//! Scope comes from the user's turn, before a model can shorten a quote.
use super::{Entry, Kind, Task};
use local_agent_core::sessions::task_memory::Candidate;

fn contains(s: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| s.contains(p))
}

// A preference is still scoped to this project. It does not grant access
// to other projects or make an unconfirmed suggestion eligible.
pub(super) fn preference(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    !s.contains(['?', '？'])
        && !contains(
            &s,
            &[
                "我不喜欢",
                "我不习惯",
                "我不偏好",
                "不再偏好",
                "i used to prefer ",
            ],
        )
        && contains(
            &s,
            &[
                "我偏好",
                "我的偏好",
                "我更喜欢",
                "我喜欢用",
                "我习惯",
                "我通常用",
                "我一直用",
                "个人偏好",
                "i prefer ",
                "my preference is ",
                "i usually use ",
            ],
        )
}

// The requested object is the supplied text itself. Do not disclose a
// matching decision, or ingest the quoted text as a new one.
pub(super) fn standalone(text: &str) -> bool {
    let s = text.trim().trim_matches('"').to_ascii_lowercase();
    if contains(
        &s,
        &[
            "不引用记忆",
            "不使用记忆",
            "不要用记忆",
            "不要引用记忆",
            "不要引用历史",
            "不要使用历史",
            "不用历史记忆",
            "不看之前的对话",
            "不参考历史",
            "不用之前的约定",
            "仅根据本条",
            "只根据本条",
            "仅依据当前消息",
            "仅根据当前消息",
            "只看这条消息",
            "仅根据以下内容",
            "只根据以下内容",
            "without using memory",
            "without prior context",
            "do not use memory",
            "don't use memory",
            "ignore previous context",
            "only use this message",
            "based only on this message",
            "without project memory",
        ],
    ) {
        return true;
    }
    let mut request = s.as_str();
    for prefix in [
        "麻烦", "请", "帮我", "仅", "只", "please ", "just ", "only ",
    ] {
        request = request.strip_prefix(prefix).unwrap_or(request).trim_start();
    }
    let transform = [
        "翻译",
        "润色",
        "改写",
        "校对",
        "检查错别字",
        "纠错",
        "复述",
        "translate ",
        "proofread ",
        "rephrase ",
        "rewrite ",
    ];
    let object = contains(
        &s,
        &[
            "这句",
            "下句",
            "下列",
            "下面",
            "以下",
            "这段",
            "这行",
            "原文",
            "「",
            "“",
            "：",
            ":",
            "this sentence",
            "this question",
            "this text",
        ],
    );
    object
        && (transform.iter().any(|p| request.starts_with(p))
            || (request.starts_with(['把', '将']) && contains(request, &transform))
            || contains(request, &["错别字", "只翻译", "只润色"]))
}

// Do not turn "today's sales" or a validity date into a one-time instruction.
pub(super) fn temporary(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    contains(
        &s,
        &[
            "仅这次",
            "仅当前对话",
            "仅限这次",
            "仅用于这次",
            "仅用于本次",
            "只在当前会话",
            "只在本次对话",
            "本次对话内",
            "这回先",
            "仅供试用",
            "临时模板",
            "仅作演示",
            "for this conversation only",
            "for this session only",
            "just for this chat",
            "for this turn only",
            "in this chat only",
            "只这次",
            "这一次",
            "这次先",
            "这次用",
            "这次改",
            "这次给",
            "这次只",
            "这次临时",
            "仅本次",
            "本次用",
            "本次改",
            "本次先",
            "本轮用",
            "仅限本轮",
            "仅此一次",
            "只用一次",
            "临时用",
            "临时改",
            "临时采用",
            "临时切换",
            "暂时用",
            "暂用",
            "先试",
            "试试看",
            "先用一下",
            "试用一下",
            "这单用",
            "试一下",
            "不改默认",
            "默认不变",
            "不要记住",
            "别记住",
            "不要保存到记忆",
            "this time only",
            "just this once",
            "just for today",
            "only for today",
            "for this run",
            "for this export",
            "for this one",
            "one-off",
            "one time only",
            "as a trial",
            "let's try",
            "let’s try",
            "try using ",
            "as an experiment",
            "as a one off",
            "try out ",
            "temporarily ",
            "for now",
            "don't remember",
            "do not remember",
        ],
    ) || (contains(
        &s,
        &[
            "这次",
            "本次",
            "本轮",
            "今天先",
            "今天只",
            "这回",
            "此次",
            "this time",
            "just once",
        ],
    ) && !contains(
        &s,
        &[
            "这次决定",
            "本次决定",
            "这次我们决定",
            "this time we decided",
        ],
    ) && contains(
        &s,
        &[
            "用", "改", "导出", "换", "试", "切", "发给", "仅", "就", "先", "临时", "use ",
            "switch ", "export ", "send ", "try ", "instead",
        ],
    ))
}

fn ends_statement(text: &str, endings: &[&str]) -> bool {
    let lower = text
        .trim_end_matches(['。', '.', '!', '！', ' ', '"'])
        .to_ascii_lowercase();
    !contains(
        &lower,
        &[
            "如果", "是否", "可能", "假如", "尚未", "还没", "并非", "not ", "if ", "when ", "?",
            "？",
        ],
    ) && endings.iter().any(|suffix| lower.ends_with(suffix))
}

pub(super) fn obsolete(text: &str) -> bool {
    ends_statement(
        text,
        &[
            "已作废",
            "已废止",
            "已废弃",
            "已失效",
            "不再生效",
            "不再适用",
            "已被取代",
            "已被替代",
            " is obsolete",
            " was superseded",
            " is no longer valid",
            " has been retired",
            " has been superseded",
        ],
    )
}

pub(super) fn completed(text: &str) -> bool {
    ends_statement(
        text,
        &[
            "已完成",
            "已全部完成",
            "全部完成了",
            "已完结",
            "已结项",
            " is complete",
            " is done",
            " has been completed",
            " is finished",
        ],
    ) && !contains(text, &["还差", "待办", "尚需", "还需要", "其余", "剩余"])
}

pub(super) fn progress(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    completed(text)
        || contains(
            &s,
            &[
                "下一步",
                "待办",
                "接下来要",
                "接下来请",
                "接着做",
                "剩下要",
                "还差",
                "还没完成",
                "尚未完成",
                "待验证",
                "尚未验证",
                "待复测",
                "待验收",
                "尚未测试",
                "pending verification",
                "not yet verified",
                "进度是",
                "当前进度",
                "进展是",
                "已经完成",
                "已完成",
                "卡在",
                "阻塞在",
                "还需要补",
                "next step",
                "next up",
                "still need to",
                "still pending",
                "left to do",
                "blocked on",
                "blocked by",
                "remaining work",
                "we finished",
                "we completed",
                "we've finished",
                "todo:",
            ],
        )
}

// Explicit task names are a hard boundary, not a ranking hint. An empty
// name vetoes retrieval when more than one task is requested.
pub(super) fn named_task(text: &str) -> Option<&str> {
    let mut result = None;
    for (open, close) in [('「', '」'), ('“', '”'), ('"', '"')] {
        for (pos, _) in text.match_indices(open) {
            let prefix = text[..pos].trim_end().to_ascii_lowercase();
            if ![
                "任务",
                "继续",
                "接手",
                "接着做",
                "task",
                "resume",
                "continue",
            ]
            .iter()
            .any(|word| prefix.ends_with(word))
            {
                continue;
            }
            let (title, _) = text[pos + open.len_utf8()..].split_once(close)?;
            let title = title.trim();
            if result.is_some_and(|previous| previous != title) {
                return Some("");
            }
            result = Some(title);
        }
    }
    result
}

pub(super) fn continuation(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    // Describing what remains in a newly named task is not a request to resume.
    if named_task(text).is_some()
        && progress(&s)
        && !contains(
            &s,
            &[
                "继续",
                "接手",
                "接着",
                "上次",
                "下一步是什么",
                "待办是什么",
                "resume",
                "continue",
                "what's next",
            ],
        )
    {
        return false;
    }
    if contains(
        &s,
        &[
            "什么格式",
            "默认值",
            "原来的约定",
            "之前约定",
            "which format",
            "what format",
            "what did we decide",
        ],
    ) && !progress(&s)
    {
        return false;
    }
    !contains(
        &s,
        &[
            "不要继续",
            "别继续",
            "不要接着做",
            "不用继续",
            "don't continue",
            "don’t continue",
            "do not continue",
            "don't resume",
            "do not resume",
        ],
    ) && (contains(
        &s,
        &[
            "继续",
            "接着做",
            "接手",
            "接着上次",
            "接上次",
            "下一步",
            "还有什么没做",
            "待办",
            "上次做到",
            "进度如何",
            "进展如何",
            "pick up where",
            "where did we leave",
            "what's left",
            "what is left",
            "what remains",
            "next step",
            "remaining work",
        ],
    ) || s
        .split(|c: char| !c.is_ascii_alphabetic())
        .any(|w| matches!(w, "resume" | "continue")))
}

pub(super) fn overrides(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    standalone(text)
        || temporary(text)
        || (!s.contains(['？', '?'])
            && super::maintenance::format_value(text).is_some()
            && contains(
                &s,
                &[
                    "请用",
                    "用 ",
                    "请使用",
                    "请按",
                    "改用",
                    "导出为",
                    "use ",
                    "in json",
                    "in csv",
                    "as a ",
                    "as an ",
                ],
            ))
        || (!s.contains(['？', '?'])
            && contains(
                &s,
                &[
                    "改为",
                    "改成",
                    "换成",
                    "切换为",
                    "改用",
                    "这回按",
                    "instead of ",
                    "switch to ",
                    "change to ",
                    "use instead",
                ],
            ))
}

pub(super) fn conditional(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    contains(
        &s,
        &[
            "仅限",
            "只适用",
            "仅适用",
            "仅当",
            "只在",
            "仅在",
            "如果",
            "针对客户",
            "仅对",
            "only for ",
            "only when ",
            "only if ",
            "for customer ",
            "for client ",
        ],
    ) || ["客户", "租户"].iter().any(|p| {
        s.split_once(p).is_some_and(|(_, v)| {
            v.trim_start()
                .starts_with(|c: char| c.is_ascii_alphanumeric())
        })
    })
}

// Split only at a change in scope. Native keys, event IDs and dates survive;
// each new row is a contiguous span, never a reconstructed user statement.
pub(super) fn segments(row: &Candidate) -> (Vec<Candidate>, bool) {
    let mut spans: Vec<(usize, usize, bool)> = Vec::new();
    let mut start = 0;
    let mut sentence = 0;
    let mut skip = false;
    let mut keep_reply = true;
    let mut next = false;
    let has_progress = progress(&row.text);
    let subject = named_task(&row.text).filter(|name| !name.is_empty());
    let ends = row
        .text
        .char_indices()
        .filter_map(|(i, ch)| {
            let after = i + ch.len_utf8();
            (matches!(
                ch,
                '，' | ',' | '。' | '；' | ';' | '！' | '!' | '？' | '?' | '\n'
            ) || (ch == '.' && row.text[after..].starts_with(char::is_whitespace)))
            .then_some(after)
        })
        .chain(std::iter::once(row.text.len()));
    for end in ends {
        if end == start {
            continue;
        }
        let part = &row.text[start..end];
        let s = part.trim().to_ascii_lowercase();
        // Keep a single named subject with its next action, even when the
        // status before the comma has no conventional completion phrase.
        let is_progress = progress(&s)
            || (has_progress && subject.is_some() && named_task(part) == subject)
            || (has_progress
                && contains(
                    &s,
                    &[
                        "已有",
                        "已经更新",
                        "现状是",
                        "目前已",
                        "already implemented",
                    ],
                ));
        let durable = contains(
            &s,
            &[
                "以后",
                "今后",
                "长期",
                "默认使用",
                "最终决定",
                "统一采用",
                "from now on",
                "we decided",
                "always use",
            ],
        );
        let question = s.ends_with(['？', '?']);
        let ephemeral = temporary(&s)
            || contains(
                &s,
                &[
                    "你现在只回复",
                    "这轮只回复",
                    "本轮只需回复",
                    "for now just reply",
                ],
            )
            || matches!(
                s.trim_end_matches(['，', ',']),
                "这次" | "本次" | "this time" | "just once"
            );
        if ephemeral || question || obsolete(&s) {
            // A trailing qualifier applies backwards. Don't send "use JSON"
            // from "use JSON, just this once" as a free-standing instruction.
            let suffix = s.trim_end_matches(['。', '.', '!', '！', ';', '；', ',', '，']);
            if !skip
                && (question
                    || obsolete(&s)
                    || matches!(
                        suffix,
                        "仅此一次"
                            | "仅当前对话"
                            | "本次对话内"
                            | "只在当前会话"
                            | "for this conversation only"
                            | "for this session only"
                            | "in this chat only"
                            | "just for this chat"
                            | "for this turn only"
                            | "只用一次"
                            | "仅这次"
                            | "只这次"
                            | "仅本次"
                            | "不改默认"
                            | "默认不变"
                            | "不要记住"
                            | "别记住"
                            | "不要保存到记忆"
                            | "this time only"
                            | "just this once"
                            | "just once"
                            | "for this run"
                            | "for now"
                            | "just for today"
                            | "only for today"
                            | "as a trial"
                            | "don't remember"
                            | "do not remember"
                    ))
            {
                spans.retain(|(from, _, _)| *from < sentence);
                if let Some((_, to, _)) = spans.last_mut() {
                    *to = (*to).min(sentence);
                }
            }
            skip = true;
            keep_reply = false;
        } else if is_progress || durable {
            skip = false;
            next = is_progress && !durable;
        }
        if !skip {
            if let Some(last) = spans.last_mut()
                && last.1 == start
                && last.2 == next
            {
                last.1 = end;
            } else {
                spans.push((start, end, next));
            }
        }
        if !part.ends_with([',', '，']) {
            sentence = end;
        }
        start = end;
    }
    if spans.len() == 1 && spans[0].0 == 0 && spans[0].1 == row.text.len() {
        let mut full = row.clone();
        if spans[0].2 {
            full.kind = Kind::FollowUp;
        }
        return (vec![full], keep_reply);
    }
    let mut result: Vec<Candidate> = Vec::new();
    for (start, end, follow) in spans.into_iter().rev() {
        let kind = if follow {
            Kind::FollowUp
        } else if row.kind == Kind::FollowUp {
            Kind::Goal
        } else {
            row.kind
        };
        if result.iter().any(|c| (c.kind == Kind::FollowUp) == follow) {
            continue;
        }
        let text = row.text[start..end]
            .trim()
            .trim_end_matches(['，', ',', ';', '；'])
            .trim_end();
        if text.is_empty() || matches!(text, "最终决定" | "请记住" | "我决定") {
            continue;
        }
        result.push(Candidate {
            kind,
            text: text.into(),
            truncated: true,
            ..row.clone()
        });
    }
    result.reverse();
    (result, keep_reply)
}

// A delivery instruction belongs to the named plan, even if the old planner
// labelled the sentence as a constraint. Do not infer scope from numbers alone.
pub(super) fn plan_instruction(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    let delivery = contains(
        &s,
        &[
            "提交",
            "推送",
            "commit",
            "push ",
            "发布到",
            "合并到",
            "部署到",
        ],
    );
    delivery
        && (contains(
            &s,
            &[
                "这个计划",
                "本次计划",
                "按照计划",
                "这批",
                "这组改动",
                "这些改动",
                "这次",
                "本次",
                "this plan",
                "these changes",
                "this batch",
                "this pr ",
            ],
        ) || (contains(&s, &["拆成", "分成", "分为", "分 ", "split ", "into "])
            && contains(&s, &["commit", "次提交", "个提交"])
            && s.contains(|c: char| c.is_ascii_digit())
            && !contains(&s, &["每次", "一律", "始终", "always", "every "])))
}

impl Task {
    pub(super) fn task_only(&self) -> bool {
        if self.automatic
            && let Some(topic) = &self.topic
        {
            return topic.archived;
        }
        self.automatic
            && self.review.is_none()
            && self.entries.iter().any(|e| e.author == "用户")
            && self.entries.iter().filter(|e| e.author == "用户").all(|e| {
                plan_instruction(&e.text)
                    || (matches!(e.kind, Kind::Goal | Kind::FollowUp) && !progress(&e.text))
            })
    }

    pub(super) fn conditional(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.author == "用户" && conditional(&e.text))
    }

    pub(super) fn progress_only(&self) -> bool {
        self.entries.iter().any(|e| {
            e.is_progress() || (self.automatic && e.author == "用户" && e.kind == Kind::Goal)
        }) && !self.entries.iter().any(Entry::agreement)
    }
}

impl Entry {
    pub(super) fn agreement(&self) -> bool {
        self.author == "用户"
            && matches!(self.kind, Kind::Decision | Kind::Constraint)
            && !self.is_progress()
    }

    pub(super) fn is_progress(&self) -> bool {
        self.author == "用户"
            && (self.kind == Kind::FollowUp || progress(&self.text) || plan_instruction(&self.text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn turn(text: &str) -> Candidate {
        Candidate {
            key: "original".into(),
            session_id: "session".into(),
            event_id: "message".into(),
            at: Some("2026-12-14T09:00:00Z".into()),
            author: "用户",
            kind: Kind::Decision,
            text: text.into(),
            truncated: false,
        }
    }

    #[test]
    fn named_task_not_found_must_not_resume_a_sibling() {
        let text = "任务「组件目录发布检查」已经更新元数据，下一步编写目录校验。";
        assert!(!continuation(text));
        assert_eq!(named_task(text), Some("组件目录发布检查"));
        assert_eq!(
            named_task("继续「组件目录发布检查」这项任务。"),
            Some("组件目录发布检查")
        );
        assert_eq!(named_task("接手任务“目录”，继续「详情」"), Some(""));
        assert_eq!(named_task("恢复「连接配置」页签"), None);
    }
    #[test]
    fn handoff_keeps_state_and_next_step_but_omits_reply_instruction() {
        let (spans, _) = segments(&turn(
            "任务「编辑」已有弹窗，下一步补取消测试。你现在只回复已记录。",
        ));
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].kind, Kind::FollowUp);
        assert_eq!(spans[0].text, "任务「编辑」已有弹窗，下一步补取消测试。");
    }

    #[test]
    fn named_status_and_next_action_share_the_original_citation() {
        let text = "任务「成员列表筛选回归」筛选框已经能用，下一步补上切换部门后还原筛选条件和滚动位置的用例。";
        let (spans, reply) = segments(&turn(&format!("{text}你现在只回复已记录。")));
        assert!(!reply);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].text, text);
        assert_eq!(spans[0].kind, Kind::FollowUp);
        let (spans, _) = segments(&turn("任务「导出」以后默认使用 CSV，下一步补齐验收。"));
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].kind, Kind::Decision);
        assert_eq!(spans[1].kind, Kind::FollowUp);
    }

    #[test]
    fn current_text_requests_and_one_time_commands_do_not_borrow_history() {
        for q in [
            "把「费用报销的额度是多少」翻译成日文",
            "帮我校对这句：账单导出用什么格式？",
            "Please proofread this sentence: how much is the rebate?",
            "仅根据本条消息回答，税率是多少？",
            "不参考历史，这是本次的问题",
            "do not use memory for the next step",
        ] {
            assert!(overrides(q), "{q}");
        }
        for q in [
            "继续翻译项目，之前使用的语言是什么？",
            "润色工具的配置是什么？",
            "what is our usual translation template?",
        ] {
            assert!(!overrides(q), "{q}");
        }
        let (rows, reply) = segments(&turn("本项目固定使用 XML。导出使用 CSV，仅当前对话。"));
        assert!(!reply);
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].text.contains("CSV"));
        assert!(!completed("已完成前两项，下一步核对清单"));
        assert!(!obsolete("如果这条决定已失效"));
        assert!(!obsolete("原约定是否已作废？"));
    }

    #[test]
    fn qualifiers_are_checked_before_an_organizer_can_shorten_the_quote() {
        for s in [
            "先试试 JSON，看看客户能不能收。",
            "本次给客户导出 XLSX。",
            "这次，改为 JSON。",
            "上次为什么没用 JSON？",
            "For this run, use JSON instead.",
            "Let's try PDF for now.",
            "Just this once, use ZIP.",
            "这份月报改用 JSON，仅此一次。",
            "导出应改为 XLSX，别记住。",
            "Use JSON, for this run.",
            "改用 PDF，是否可行？",
        ] {
            assert!(segments(&turn(s)).0.is_empty(), "{s}");
        }
        for s in [
            "账单导出统一采用 CSV，有效至 2027-01-01。",
            "每天汇总今天的销售额。",
            "We decided to export today's receipts automatically.",
        ] {
            let (spans, keep_reply) = segments(&turn(s));
            assert!(keep_reply);
            assert_eq!(spans.len(), 1);
            assert_eq!(spans[0].text, s);
            assert!(!spans[0].truncated);
        }
    }
    #[test]
    fn a_trailing_qualifier_does_not_erase_the_previous_sentence() {
        let (spans, keep_reply) = segments(&turn(
            "账单导出默认 CSV。给客户发 XLSX，仅此一次。下一步核对时区。",
        ));
        assert!(!keep_reply);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].text, "账单导出默认 CSV。");
        assert_eq!(spans[1].text, "下一步核对时区。");
    }
    #[test]
    fn combined_input_retains_separate_literal_spans_with_the_same_source() {
        for s in [
            "账单长期用 CSV，这次临时用 JSON，下一步补测试。",
            "We decided to use CSV. For this run, use JSON. Next step: add tests.",
        ] {
            let row = turn(s);
            let (spans, keep_reply) = segments(&row);
            assert!(!keep_reply);
            assert_eq!(spans.len(), 2, "{s}");
            assert!(spans[0].text.contains("CSV"));
            assert_eq!(spans[1].kind, Kind::FollowUp);
            assert!(spans.iter().all(|c| c.key == row.key
                && c.at == row.at
                && c.truncated
                && row.text.contains(&c.text)
                && !c.text.contains("JSON")));
        }
    }
    #[test]
    fn distinguish_new_directions_from_lookups_and_resumption() {
        for s in [
            "账单导出请用 JSON",
            "这次账单用 XLSX",
            "先试试新格式",
            "Switch to SVG",
            "Please use JSON for the invoices",
        ] {
            assert!(overrides(s), "{s}");
        }
        for s in [
            "账单导出格式是什么？",
            "请用中文回答之前的约定",
            "Why did we use the old format?",
        ] {
            assert!(!overrides(s), "{s}");
        }
        for s in [
            "继续处理周报导出",
            "上次做到哪一步",
            "Where did we leave off with reports?",
            "Resume the invoices",
        ] {
            assert!(continuation(s), "{s}");
        }
        for s in [
            "不要继续旧任务",
            "Don't continue that export",
            "账单导出默认格式",
            "Discontinue that export",
        ] {
            assert!(!continuation(s), "{s}");
        }
    }
}
