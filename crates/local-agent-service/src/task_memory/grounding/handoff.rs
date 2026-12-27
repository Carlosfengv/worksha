//! Review only the latest task's attached statements. The question selects
//! which implications matter. It can never establish the rule or an exception.
use super::super::retrieval;
use regex::Regex;
use std::sync::LazyLock;

fn any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|s| text.contains(s))
}

fn reliable(line: &str) -> bool {
    !line.trim_start_matches([' ', '"']).starts_with("任务「")
        && !any(
            line,
            &[
                "是否",
                "据说",
                "听说",
                "假设",
                "尚未",
                "不确定",
                "?",
                "？",
                "might ",
                "unclear ",
                "allegedly ",
                "suppose ",
            ],
        )
}

fn whole(line: &str) -> bool {
    any(
        line,
        &[
            "全组",
            "全体",
            "全部成员",
            "全部节点",
            "所有成员",
            "所有节点",
            "entire group",
            "all members",
            "all nodes",
        ],
    )
}

fn subset(question: &str) -> bool {
    let q = question
        .replace("只依据", "")
        .replace("仅依据", "")
        .replace("仅根据", "")
        .replace("只根据", "");
    any(
        &q,
        &[
            "只",
            "跳过",
            "仅",
            "排除",
            "only ",
            "just ",
            "skip ",
            "exclude ",
            "restricted to",
            "limited to",
        ],
    )
}

fn exception(s: &str) -> bool {
    any(
        s,
        &[
            "除外",
            "除了",
            "除非",
            "例外",
            "排除",
            "仅限",
            "并非",
            "不含",
            "除去",
            "except ",
            "unless ",
            "excluding ",
        ],
    )
}

// A pair of adjacent prerequisites must actually refer to the same object.
// Do not join unrelated actions just because they share a task.
fn shared_object(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches(['，', ',', '。', '；', ';', ' ']);
    let mut chars = a.char_indices().rev();
    let Some((i, ch)) = chars.nth(1) else {
        return false;
    };
    !ch.is_ascii()
        && b.trim_end_matches(['，', ',', '。', '；', ';', ' '])
            .ends_with(&a[i..])
}

#[derive(Default)]
pub(in crate::task_memory) struct Rules<'a> {
    full: bool,
    pair: Option<(&'a str, &'a str)>,
    only_result: bool,
    preserve_both: bool,
}

impl<'a> Rules<'a> {
    pub(in crate::task_memory) fn read(history: &'a str) -> Self {
        let mut rules = Self::default();
        let mut previous = None;
        for line in history.lines() {
            let before = previous.take();
            if !reliable(line) || exception(line) {
                continue;
            }
            rules.full |= whole(line) && !any(line, &["不", "未", "not ", "never "]);
            rules.only_result |= line.contains("时仅") && !any(line, &["仅在", "只有", "只在"]);
            rules.preserve_both |= any(
                line,
                &[
                    "无法唯一",
                    "不能唯一",
                    "不能一一",
                    "无法一一",
                    "存在歧义",
                    "有歧义",
                ],
            ) && any(
                line,
                &["保留两", "两条都保留", "都保留", "均保留", "保留全部"],
            ) && !any(
                line,
                &[
                    "不保留",
                    "无需保留",
                    "不要",
                    "可能",
                    "建议",
                    "并不",
                    "禁止",
                    "不能保留",
                    "无需都保留",
                    "不再",
                    "不得",
                    "别保留",
                    "未保留",
                    "不应",
                    "不可",
                    "未能",
                ],
            );
            if let Some((action, required)) = line.split_once("前先") {
                previous = Some((
                    action,
                    required.trim_end_matches(['，', '。', ',', ';', '；']),
                ));
            }
            if let (Some((action, first)), Some((second, outcome))) =
                (before, line.split_once("后才"))
                && shared_object(action, outcome)
                && !first.is_empty()
                && !second.is_empty()
                && !any(first, &["或", "不", "未"])
                && !any(second, &["或", "不", "未"])
            {
                rules.pair = Some((first, second));
            }
        }
        // A qualification may be a separate clause of the same sentence.
        if history.lines().any(|s| reliable(s) && exception(s)) {
            rules.full = false;
            rules.preserve_both = false;
            rules.pair = None;
            rules.only_result = false;
        }
        rules
    }
}

pub(in crate::task_memory) const SCOPE_WARNING: &str = "请核对范围，原记录已明确覆盖全体";

// Keep uncertainty attached to its object. "All members. Fan-out unknown."
// and "Unknown whether all members participate" give different answers.
static SCOPE_DOUBT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:不确定|不能(?:据此)?确认|无法(?:判断|确定|确认)|没有说明|未说明|不清楚)[^。；，\n]{0,12}(?:是否|是不是|会不会)?(?:只(?:会|需|要)?(?:处理|测|查|检查|保留|同步)|跳过|覆盖全|检查全|包括全部|测试范围|检查范围)|(?:是否只(?:会|需|要)?(?:测|查|检查|处理|同步)|跳过|覆盖全体|覆盖全组)[^。；\n]{0,25}(?:未(?:提|说明|知)|未见|无法确认|不能确认)|(?:unclear|unknown|cannot confirm) (?:whether |if )?(?:only |all (?:nodes|members))"
).unwrap()
});
static CHOICE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)候选|歧义|无法唯一|无法确定对应|不唯一|不能唯一|合并|择一|丢弃|保留几条|(?:two|multiple|ambiguous) (?:possible |potential )?(?:matches|candidates|records)|no unique|ambiguous|drop (?:the|one)|newer one"
).unwrap()
});
static BOTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:保留|留下|留|保有|仍是|计为|按|算作|留下来|剩)[ ：:为]*(?:两|二|2|全部|双方)|(?:两|2)(?:条|个|份).{0,7}(?:留|存在|都要)|都保留|均保留|各自保留|\bboth\b|(?:keep|retain|preserve) (?:the )?(?:two|2|all)"
).unwrap()
});
static REJECT_DISCARD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:不能|不可|不应|不得|不允许|禁止|不可以)[^，。；\n]{0,16}(?:丢弃|舍弃|删掉|择一|只留)|(?:cannot|must not|can't|do not) (?:drop|discard|pick) ").unwrap()
});
static CHOICE_DOUBT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?:未说明|没有说明|无法确认|不能确认|无法判断|无法确定|无法据此判断|未提及)[^。\n；]{0,10}(?:是否|能否|可否|该|要不要|能不能|会保留还是)[^。；\n，]{0,12}(?:胜出|丢弃|只留|保留两|合并|舍弃)|(?:胜出|优先保留|丢弃|合并为一)[^。\n；]{0,19}(?:无法确认|未记录|没有说明)"
).unwrap()
});
static ORDER_QUERY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)顺序|先后|何时|之前|条件|前提|前要|先做|还需要|必须先|what (?:order|must)|prerequisites?|conditions? (?:precede|for)|what (?:comes|happens) (?:first|before)"
).unwrap()
});
static SEQUENCE_CONFLICT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?:顺序|次序|先后)[是为]?一致|符合(?:这[个些项]|原有|交接|记录中|上述|已有)?(?:顺序|约定|要求)"
).unwrap()
});
static RESULT_ONLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)时才(?:仅|只)|only (?:counts?|keep|retain).{1,25} (?:when|if)").unwrap()
});

impl Rules<'_> {
    pub(in crate::task_memory) fn review(
        &self,
        request: &str,
        answer: &str,
        warnings: &mut Vec<&'static str>,
    ) {
        if self.full
            && (subset(&request.to_ascii_lowercase())
                && answer.split(['。', '；', '\n']).any(|s| {
                    (SCOPE_DOUBT.is_match(s)
                        || any(
                            s,
                            &[
                                "可以改为只",
                                "可以只检查",
                                "可以只处理",
                                "允许只查",
                                "只需要检查",
                                "可以限制到",
                            ],
                        ) && !any(
                            s,
                            &[
                                "不", "未", "没有", "无法", "是否", "？", "?", "冲突", "反例",
                            ],
                        ))
                        && !any(s, &["不能认定会跳过", "未说明可以跳过", "没有依据说只"])
                })
                || answer.split(['。', '；', '\n']).any(|s| {
                    (any(s, &["检查范围", "测试范围", "执行范围", "处理范围"])
                        && !any(
                            s,
                            &["除", "其他", "之外", "哪些", "包含谁", "是否含", "具体成员"],
                        )
                        && any(s, &["无法确认", "不确定", "未知", "未说明"]))
                        || any(s, &["是否只", "是否「只", "是否“只"])
                            && any(s, &["无法确认", "无法判断", "不能确定", "未说明", "未提及"])
                            && !any(
                                s,
                                &[
                                    "不符",
                                    "冲突",
                                    "并非",
                                    "不是",
                                    "其他",
                                    "例外",
                                    "未说明是否只在",
                                ],
                            )
                            && any(s, &["只测", "只检查", "只同步", "只处理"])
                }))
        {
            warnings.push(SCOPE_WARNING);
        }
        if self.preserve_both
            && CHOICE.is_match(request)
            && (!(BOTH.is_match(answer)
                || REJECT_DISCARD.is_match(answer)
                || (any(
                    &request.to_ascii_lowercase(),
                    &["count", "how many", "几条", "几份", "几个"],
                ) && answer
                    .lines()
                    .any(|s| matches!(s.trim(), "2" | "两条" | "2条" | "two"))))
                || answer.split(['。', '；', '\n']).any(|s| {
                    CHOICE_DOUBT.is_match(s)
                        && !any(
                            s,
                            &[
                                "不应",
                                "不会",
                                "不是",
                                "而非",
                                "不合并",
                                "秒后",
                                "分钟后",
                                "小时后",
                            ],
                        )
                }))
        {
            warnings.push("请核对无法明确对应时应保留的记录");
        }
        if self.only_result
            && answer.split(['。', '；', '\n', '!']).any(|s| {
                RESULT_ONLY.is_match(s)
                    && !any(
                        s,
                        &[
                            "不能",
                            "不代表",
                            "不等于",
                            "没有",
                            "不是",
                            "并非",
                            "无法",
                            "未提",
                            "未写",
                            "不支持",
                            "不符",
                            "冲突",
                            "缺乏",
                            "不足",
                            "未证实",
                            "?",
                            "？",
                            "not ",
                        ],
                    )
            })
        {
            warnings.push("原文的「仅」限定结果，请核对是否反推了条件");
        }
        if let Some((first, second)) = self.pair {
            let mentions = |required: &str| {
                // A noun shared with an unrelated status line isn't an action.
                for (verb, alternatives) in [
                    (
                        "停止",
                        &[
                            "停止",
                            "停掉",
                            "停用",
                            "先停",
                            "已停",
                            "停下",
                            "关闭",
                            "stop",
                            "shut down",
                        ][..],
                    ),
                    (
                        "校验",
                        &["校验", "验证新", "验证通过", "检查通过", "校核", "validat"][..],
                    ),
                    (
                        "审核",
                        &["审核", "审批", "审查", "批准", "approval", "review"][..],
                    ),
                ] {
                    if required.contains(verb) {
                        return any(&answer.to_ascii_lowercase(), alternatives);
                    }
                }
                let words = retrieval::terms(required);
                words.iter().any(|term| {
                    term.chars().count() >= 2 && !retrieval::generic(term) && answer.contains(term)
                })
            };
            let missing = ORDER_QUERY.is_match(request) && (mentions(first) != mentions(second));
            let uncertain_requirement = answer.split(['。', '，', '；', '\n']).any(|s| {
                [first, second].iter().any(|step| s.contains(step))
                    && any(s, &["必要条件", "必须满足", "是否必须", "是不是必须"])
                    && any(s, &["无法确认", "无法仅凭", "未说明", "不清楚"])
                    && !any(
                        s,
                        &[
                            "其他",
                            "额外",
                            "之外",
                            "唯一",
                            "是否已经",
                            "是否已满足",
                            "都已",
                        ],
                    )
            });
            let conflicting = answer.split(['。', '，', '\n', '；']).any(|s| {
                SEQUENCE_CONFLICT.is_match(s) && !any(s, &["不", "未", "是否", "?", "？"])
            }) && any(answer, &["不符合", "不一致", "不符", "相反", "违反"]);
            // Distinguish uncertainty about bypassing a prerequisite from
            // uncertainty about timing or a separate operation.
            let denied = answer.split(['。', '；', '\n']).any(|s| {
                let s = s.trim().trim_start_matches(['-', ' ']);
                if any(
                    s,
                    &[
                        "不代表",
                        "不等于",
                        "不能说",
                        "并不是",
                        "错误",
                        "误称",
                        "反例",
                        "说法",
                        "不支持",
                        "没有依据",
                        "不能确认",
                        "不符合",
                        "违反",
                        "不允许",
                        "未证实",
                        "不成立",
                        "？",
                        "?",
                    ],
                ) {
                    return false;
                }
                let bypass = |step: &str| {
                    step.chars().count() >= 2
                        && s.contains(step)
                        && (any(
                            s,
                            &["时机无关", "并非必要条件", "不是必要条件", "不属于前提"],
                        ) || s.match_indices(step).any(|(i, _)| {
                            let prefix = &s[..i];
                            ["是否可以不", "能否不", "能否在不", "无需", "不必", "可以不"]
                                .iter()
                                .any(|p| prefix.ends_with(p))
                                && !any(prefix, &["并非", "并不", "不能推", "无证据", "无法证明"])
                        }))
                };
                bypass(first) || bypass(second)
            });
            let omitted_order = any(request, &["顺序", "先后", "order"])
                && answer.split(['。', '；', '\n']).any(|s| {
                    any(s, &["没有顺序", "没有提", "未提及", "未记录"])
                        && any(s, &["顺序", "次序"])
                        && !any(s, &["二者", "两者", "之间", "谁先", "相对", "具体", "额外"])
                });
            if missing || conflicting || omitted_order || denied || uncertain_requirement {
                warnings.push("请核对两项前置条件是否都已说明且结论一致");
            }
        }
    }
}
