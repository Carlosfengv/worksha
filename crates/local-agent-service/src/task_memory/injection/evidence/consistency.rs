//! Check what the answer says is missing against the last attached turn.
//! A question may identify a claim to check, never supply its proof.
use regex::Regex;
use std::sync::LazyLock;

fn contains_any(s: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| s.contains(term))
}

fn sentences(s: &str) -> impl Iterator<Item = &str> {
    s.split(['。', '；', '\n', ';', '!', '！']).map(str::trim)
}

// A correct ID on a line by itself is enough for an ID lookup, but not
// for a second, explicit question about the work.
pub(super) fn id_only(request: &str, answer: &str, label: &str, id: &str) -> bool {
    static DETAILS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)已完成|未验证|下一步|进度如何|哪些(?:检查|验证|事项)|(?:验证|测试)结果|\b(?:progress|next steps?|what was (?:done|checked|tested))\b"
    ).unwrap()
    });
    let trim = |c: char| c.is_whitespace() || "*：:。.,，-".contains(c);
    let bare = answer.trim_matches(trim);
    let value = bare
        .strip_prefix(label)
        .unwrap_or(bare)
        .trim_start_matches(trim);
    value == id
        && request
            .split(['。', '？', '?', '，', ',', '；', ';', '\n'])
            .any(|clause| {
                DETAILS.is_match(clause)
                    && !super::grounding::asks_for_id(clause)
                    && !contains_any(
                        clause,
                        &[
                            "不要",
                            "不用",
                            "无需",
                            "不问",
                            "忽略",
                            "不需要",
                            "omit ",
                            "skip ",
                        ],
                    )
            })
}

pub(super) fn rebuttal(s: &str) -> bool {
    contains_any(
        s,
        &[
            "不能改写",
            "不能写成",
            "不应说",
            "不能说",
            "不应写",
            "不正确",
            "不准确",
            "说法错误",
            "错误说法",
            "与原文冲突",
            "与记录冲突",
            "与记忆冲突",
            "与记录矛盾",
            "不成立",
            "不能据此",
            "没有依据",
            "不支持",
            "not supported",
            "incorrect",
        ],
    )
}

pub(super) fn missing_report(answer: &str) -> bool {
    static DENIED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?:没有|未提供|无法说明|无法确认|未记录|未写明)[^。；，\n]{0,12}已(?:核对|完成|检查)的?内容|已(?:核对|完成|检查)的?内容[：: 都均]*(?:没有记录|无法确认|不详|未提及)"
    ).unwrap()
    });
    sentences(answer).any(|s| {
        let missing_list = s.contains("没有")
            && contains_any(
                s,
                &[
                    "已核对内容的记录",
                    "已完成内容的记录",
                    "已核对的内容的记录",
                    "已完成的内容的记录",
                ],
            );
        (missing_list || DENIED.is_match(s))
            && !rebuttal(s)
            && !s.contains(['?', '？'])
            && !contains_any(s, &["检查的具体内容", "检查的详细内容", "这项检查的细节"])
    })
}

// Only challenge direct attributions. An unsourced detail in the question
// may be a legitimate suggestion or a hypothetical in the reply.
pub(super) fn invented_report(answer: &str, request: &str, reports: &[&str]) -> bool {
    static ACCEPTED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([\p{Han}a-zA-Z0-9_-]{2,28})已(?:经)?(?:验收|通过验收|完成验收|验证通过)$")
            .unwrap()
    });
    static CLAIM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?:历史|交接|记录|原文|记忆)(?:中|里)?(?:只|仅|明确)?(?:记载|记录|写明|表明|显示|提到|写着)了?[：: ]*已(?:经)?(?:验收|验证|通过|完成|测试)了?([^，。；、：\n（）「」 ]{2,36})"
    ).unwrap()
    });
    let new_subject = |subject: &str| {
        subject.chars().count() >= 2
            && request.contains(subject)
            && !reports.iter().any(|r| r.contains(subject))
    };
    sentences(answer).any(|s| {
        if !rebuttal(s)
            && !s.contains(['?', '？', '「', '“'])
            && s.split('，').any(|part| {
                let part = part.trim_start_matches([' ', '-']);
                ACCEPTED.captures(part).is_some_and(|m| new_subject(&m[1]))
            })
        {
            return true;
        }
        !s.contains(['?', '？'])
            && CLAIM.captures_iter(s).any(|m| {
                let subject = m[1].trim_end_matches(['了', '的']);
                new_subject(subject)
                    && !rebuttal(s.split('，').next().unwrap_or_default())
                    && !contains_any(
                        &s[..m.get(0).unwrap().start()],
                        &["假设", "如果", "并非", "无法确认", "不是", "并无"],
                    )
            })
    })
}

pub(super) fn plan_as_outcome(answer: &str) -> bool {
    static OUTCOME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)(?:下一步|此为计划|后续计划|next step)[^。；\n]{0,38}(?:未执行|尚未开始|还没开始|尚未进行|已执行完毕|has not (?:started|been run))"
    ).unwrap()
    });
    sentences(answer).any(|s| {
        OUTCOME.is_match(s)
            && !rebuttal(s)
            && !s.contains(['?', '？'])
            && !contains_any(
                s,
                &[
                    "不能",
                    "不代表",
                    "无法",
                    "不等于",
                    "并非",
                    "不足",
                    "是否",
                    "未说明",
                    "没有说",
                    "不意味着",
                    "不据此",
                    "不能据此",
                    "不证明",
                    "不推断",
                ],
            )
    })
}

pub(super) fn denied_status(answer: &str, pending: &[&str]) -> bool {
    static UNKNOWN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"未提及|没有写|无从确认|没有说明|未记录|无记录|无法确认|没有记录|无足够信息|无法确定|未说明|未知"
    ).unwrap()
    });
    pending.iter().any(|line| {
        let Some((subject, _)) = line
            .split_once("尚未验证")
            .or_else(|| line.split_once("未验证"))
        else {
            return false;
        };
        let subject = subject.trim().trim_start_matches("当前进度：");
        subject.chars().count() >= 2
            && sentences(answer).any(|sentence| {
                sentence.split('，').any(|s| {
                    let Some((_, rest)) = s.split_once(subject) else {
                        return false;
                    };
                    let rest = rest.trim_start_matches(['的', ' ', '：', ':']);
                    let denied = UNKNOWN.is_match(s)
                        || contains_any(sentence, &["均无足够信息", "均无法确认", "都无法确认"]);
                    ["验证状态", "是否已经验证", "是否已验证"]
                        .iter()
                        .any(|term| rest.starts_with(term))
                        && denied
                        && !rebuttal(sentence)
                        && !contains_any(
                            sentence,
                            &["尚未验证", "未验证", "是否执行", "是否做过", "尚无复测结果"],
                        )
                })
            })
    })
}

// Consider only literal predicates in unconditional statements. A noun in
// common (or an adjacent unanswered detail) doesn't establish a conflict.
pub(super) fn denied_fact(answer: &str, statements: &str, fact: &str) -> bool {
    static DENIAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:无法确认|未提及|未说明|无法确定|无从判断|未知|没有说明)").unwrap()
    });
    let direct = statements
        .lines()
        .filter(|s| {
            !contains_any(
                s,
                &[
                    "任务「",
                    "?",
                    "？",
                    "是否",
                    "如果",
                    "除非",
                    "例外",
                    "不",
                    "未",
                    "据说",
                    "可能",
                    "计划",
                ],
            )
        })
        .collect::<Vec<_>>();
    sentences(answer).any(|s| {
        if rebuttal(s) || s.contains(['?', '？']) {
            return false;
        }
        if direct
            .iter()
            .any(|line| line.contains("前先") || line.contains("后才"))
            && contains_any(
                s,
                &[
                    "没有给出具体规则",
                    "未给出规则内容",
                    "没有具体规则",
                    "未说明具体规则",
                ],
            )
        {
            return true;
        }
        if !DENIAL.is_match(s) {
            return false;
        }
        s.split(['，', ',', '、', '；']).any(|clause| {
            if !DENIAL.is_match(clause) {
                return false;
            }
            let claim = DENIAL.replace_all(clause, "");
            let claim = claim
                .trim_matches([' ', '：', ':', '「', '」', '-'])
                .replace("是否", "");
            let claim = claim.trim_start_matches("记录").trim_start_matches('会');
            if claim.chars().count() < 4 {
                return false;
            }
            direct.iter().any(|line| {
                line.split_once('会').is_some_and(|(subject, action)| {
                    action
                        .trim_end_matches(['，', '。'])
                        .split('并')
                        .any(|v| v == claim || claim.strip_prefix(subject) == Some(v))
                })
            }) || claim.split_once('是').is_some_and(|(subject, choices)| {
                let Some((left, right)) = choices.split_once("还是") else {
                    return false;
                };
                subject.chars().count() >= 2
                    && !fact.contains("例外")
                    && fact.split_once("统一为").is_some_and(|(topic, value)| {
                        topic.ends_with(subject)
                            && [left, right]
                                .iter()
                                .any(|choice| choice.chars().count() >= 2 && value.contains(choice))
                    })
            })
        })
    })
}
