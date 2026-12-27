//! Bound automatic answers to the evidence already selected for this recipient.
//! A matching literal is necessary, never sufficient to infer its meaning.
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

mod handoff;
pub(super) use handoff::{Rules, SCOPE_WARNING};

pub(super) const SCOPE: &str = "逐项核对后作答。先给已知结论，纠正与原文直接冲突的说法。逐项列出其余无法确认的细节，不把未提及写成没有、无需或禁止。保留条件方向和例外，不把「时」改成「只有…才」，不把必要条件写成满足即可。答前检查有无漏项或自相矛盾。不得自编引用序号、脚注、页码或行号。\n";

// A handoff has two different sources of truth: what was reported and
// what rule applies. Asking for a second catch-all list of unknowns led
// models to retract correct conclusions and volunteer unrelated details.
pub(super) const HANDOFF: &str = "只答用户问到的各项，每项一次，直接给结论和简短依据。\n进度按原话区分已完成和未验证。未验证是已知状态，不能推断从未执行、通过或失败。计划不证明执行情况。\n做法按整条规则判断，不因未复测就答未知。把题设当作假设代入，保留必要条件、方向和例外。与规则冲突时明确指出，不再列为未知。仅对确实缺依据的子问题说未说明，不据此断言允许或禁止。不得自编引用序号、脚注、页码或行号。\n";

pub(super) const BOUNDARY: &str = "[Worksha 回答边界]";
pub(super) const NO_RECORD: &str = "本轮没有提供对应任务的历史依据。如当前对话也没有该任务的明确原文，编号只答“无法从现有记录确认编号”。不拟号，不编出处或引用序号。缺记录不代表没执行过。其他问题仅答有依据的部分。\n\n";

static ID_QUERY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)编号|工单号|任务号|验收号|单据号|(?:工单|任务|验收)\s*id\b|\b(?:ticket|task|issue|reference|acceptance)[ -]?(?:id|number|no\.?)\b").unwrap()
});
static NEW_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:生成|新建|设计|编写|分配|拟定|起一个|不要|不需要|自动|重新).{0,10}(?:编号|工单号|任务号|验收号|id)|(?:编号|工单号)(?:规则|格式|方案)|\b(?:create|generate|assign|new|invent|propose|suggest|ignore|omit)\b.{0,28}\b(?:ticket|task|issue|reference|acceptance|id|number)\b").unwrap()
});

pub(super) fn asks_for_id(request: &str) -> bool {
    ID_QUERY.is_match(request) && !NEW_ID.is_match(request)
}

// Tag the original clause, without extracting or synthesizing a new value.
// An unlabelled number, an example, or a question cannot serve as an ID.
pub(super) fn identifier_quote(text: &str) -> bool {
    identifier_label(text).is_some()
}

fn identifier_label(text: &str) -> Option<&str> {
    identifier(text).map(|(label, _)| label)
}

pub(super) fn identifier(text: &str) -> Option<(&str, &str)> {
    static LABELLED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^\s*((?:验收|任务|工单|单据)(?:编号|号|\s*id)|(?:ticket|task|issue|acceptance)\s+(?:number|id))\s*(?:是|为|[:：=]|is\b)?\s*([a-z0-9][a-z0-9._/-]{0,62})[。；，,;]?\s*$").unwrap()
    });
    let m = LABELLED.captures(text)?;
    (m[2].bytes().any(|b| b.is_ascii_digit())
        && m[2].ends_with(|c: char| c.is_ascii_alphanumeric()))
    .then_some((m.get(1)?.as_str(), m.get(2)?.as_str()))
}

// Classify the selected task only. A related document, title or the query
// itself cannot supply the missing ID. Do not normalize opaque identifiers.
pub(super) fn handoff_limits(request: &str, history: &str, labelled: Option<&str>) -> String {
    let mut result = String::new();
    if asks_for_id(request) {
        result.push_str(BOUNDARY);
        let matching = labelled.and_then(identifier_label).is_some_and(|label| {
            request
                .to_ascii_lowercase()
                .contains(&label.to_ascii_lowercase())
        });
        if matching {
            result.push_str("已写明所问编号，首行只写任务编号。它不参与业务判断。");
        } else {
            result.push_str("编号须有同类标识的原话，任务名不能充当编号。缺少明示或号码冲突时只说编号无法确认，仍照常回答进度。");
        }
        result.push_str("不输出内部字段名。任务号不是出处，不要给摘录编号。\n");
    }
    let statements = || {
        history.lines().filter(|s| {
            ![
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
            ]
            .iter()
            .any(|w| s.contains(w))
        })
    };
    if ["下次", "下一次", "再次使用", "next use", "next request"]
        .iter()
        .any(|s| statements().any(|line| line.contains(s)))
    {
        result.push_str("先完整给出触发规则。等待时长与触发事件分开判断。若要求下次使用，仅经过时长而无人使用时明确答尚未触发。保留执行方式和范围。\n");
    }
    if [
        "全组",
        "全体",
        "全部成员",
        "全部节点",
        "所有成员",
        "entire group",
        "all members",
    ]
    .iter()
    .any(|s| {
        statements().any(|line| {
            line.contains(s)
                && !["不", "并非", "排除", "除了", "除外", "not ", "except "]
                    .iter()
                    .any(|n| line.contains(n))
        })
    }) {
        let question = request
            .to_ascii_lowercase()
            .replace("只依据", "")
            .replace("仅依据", "");
        if [
            "只",
            "跳过",
            "仅",
            "only ",
            "just ",
            "skip ",
            "exclude ",
            "restricted to",
            "limited to",
        ]
        .iter()
        .any(|term| question.contains(term))
        {
            result.push_str("范围判断（同一操作）：原话明确覆盖全体。范围结论为全体，排除只处理其中一部分。不要把范围写成无法确认。阻塞、权限、并发上限另需证据，逐项另答。\n");
        }
    }
    if statements()
        .any(|s| s.contains("后才") || s.contains("之前必须") || s.contains("only after"))
    {
        result.push_str(
            "先逐一列出动作的必要条件。任一必要条件尚未满足，就不能执行该动作。不要给条件之间增加先后关系，也不承诺满足后即可执行。\n",
        );
    }
    if statements().any(|line| line.contains('时') && line.contains('仅') && !line.contains("仅在"))
    {
        result.push_str("保留「仅」在原句中的位置。它若修饰结果，就不能把条件改写成唯一前提。\n");
    }
    result
}

static MEASURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9_.])([+-]?[0-9]+(?:\.[0-9]+)?)\s*(毫秒|秒钟?|分钟|小时|天|像素|次|份|个|%|[-‐‑]?(?:px|rem|em|ms|milliseconds?|s|sec(?:onds?)?|min(?:utes?)?|hours?|days?|kb|mb|gb|mib|gib)(?-u:\b))").unwrap()
});

fn quantities(text: &str) -> HashSet<(&str, String)> {
    MEASURE
        .captures_iter(text)
        .map(|m| {
            let unit = m[2]
                .trim_start_matches(['-', '‐', '‑'])
                .to_ascii_lowercase();
            let normalized = match unit.as_str() {
                "毫秒" | "millisecond" | "milliseconds" => "ms",
                "秒" | "秒钟" | "sec" | "second" | "seconds" => "s",
                "分钟" | "minute" | "minutes" => "min",
                "小时" | "hours" => "hour",
                "天" | "days" => "day",
                "像素" => "px",
                other => other,
            };
            (m.get(1).unwrap().as_str(), normalized.to_owned())
        })
        .collect()
}

fn missing_measure(claim: &str, basis: &str) -> bool {
    let quantities_in_claim = quantities(claim);
    !quantities_in_claim.is_empty() && !quantities_in_claim.is_subset(&quantities(basis))
}

// Internal candidate numbers aren't citations. A task's own number (or
// e.g. an issue link) may be quoted only if present in the selected source.
static CITATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:\[\d+\]|【\d+】|#\d+(?-u:\b)|(?:证据|引用|历史|资料|来源|摘录)(?:编号|序号)?\s*[:：]?\s*\d+|(?:ref(?:erence)?|source|excerpt)\s*#?\d+)").unwrap()
});

// Cross-axis alignment of flex items, positioning a dialog and centering
// its text are different facts. Never promote one as evidence of another.
static TEXT_CENTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:正文|内容|文字|文本|标题|段落)(?:水平|默认|为|是|应|需|要|保持|显示为|\s){0,4}居中|居中(?:显示|排列|对齐)?(?:文字|正文|文本|标题)|text-center\b|text-align\s*:\s*center\b|textAlign\s*:\s*["']center["']|cent(?:er|re)(?:ed|d|ing)? (?:the )?(?:text|copy|title)|text (?:is )?cent(?:ered|red)"#).unwrap()
});

pub(super) fn unsupported(claim: &str, basis: &str) -> bool {
    unsupported_reason(claim, basis).is_some()
}

pub(super) const MISSING_MEASURE: &str = "原记录未提供这个数值或单位";

pub(super) fn unsupported_reason(claim: &str, basis: &str) -> Option<&'static str> {
    if CITATION
        .find_iter(claim)
        .any(|m| !CITATION.find_iter(basis).any(|b| b.as_str() == m.as_str()))
    {
        Some("原记录未提供这个引用序号")
    } else if missing_measure(claim, basis) {
        Some(MISSING_MEASURE)
    } else if TEXT_CENTER.is_match(claim) && !TEXT_CENTER.is_match(basis) {
        Some("原记录未说明文字居中")
    } else {
        None
    }
}

// Only constant categories are emitted. Never copy a proposed value or a
// phrase from the current question back into the history as evidence.
pub(super) fn limits(question: &str, basis: &str) -> String {
    let mut missing = Vec::new();
    if missing_measure(question, basis) {
        missing.push("部分数值或单位");
    }
    if TEXT_CENTER.is_match(question) && !TEXT_CENTER.is_match(basis) {
        missing.push("文字居中");
    }
    let q = question.to_ascii_lowercase();
    let known = basis.to_ascii_lowercase();
    for (label, terms) in [
        (
            "存储方式",
            &[
                "cookie",
                "localstorage",
                "sessionstorage",
                "indexeddb",
                "数据库",
                "保存路径",
                "保存目录",
            ][..],
        ),
        (
            "执行效果",
            &[
                "自动回滚",
                "自动备份",
                "自动删除",
                "自动上传",
                "cloud backup",
                "auto-reconnect",
                "rollback",
            ][..],
        ),
    ] {
        if terms.iter().any(|s| q.contains(s) && !known.contains(s)) {
            missing.push(label)
        }
    }
    let mut advice = if missing.is_empty() {
        String::new()
    } else {
        format!(
            "核对提问中的{}。同一事项有不同规定才算冲突，直接给出原值。没有提到的细节只答无法确认。\n",
            missing.join("、")
        )
    };
    // An API-looking identifier in the question is a hypothesis. Only
    // emit the category of uncertainty, never the untrusted identifier.
    if basis.contains("\"verifiedProps\":") {
        let separator = |c: char| !c.is_ascii_alphanumeric() && c != '_';
        let known = basis.split(separator).collect::<HashSet<_>>();
        if question.split(separator).any(|word| {
            word.starts_with(|c: char| c.is_ascii_lowercase())
                && word.chars().any(|c| c.is_ascii_uppercase())
                && !known.contains(word)
        }) {
            advice.push_str("若所问接口名未出现在组件证据中，仅答「无法确认是否支持」，并给出有依据的做法。不能把证据缺失写成禁止使用。\n");
        }
    }
    advice
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unverified_api_hints_are_scoped_and_never_echo_guesses() {
        let basis = r#"{"verifiedProps":["showIcon","beforeOpenPanel"]}"#;
        let hint = limits("可以用 beforeOpen 吗？", basis);
        assert!(hint.contains("无法确认是否支持") && !hint.contains("beforeOpen"));
        assert!(limits("showIcon?", basis).is_empty());
        assert!(limits("beforeOpen?", "unrelated handoff").is_empty());
    }

    #[test]
    fn rule_cannot_mint_reference_numbers_from_a_count() {
        for claim in ["参见 #9", "证据编号 9", "来源 9", "[9]", "source 9"] {
            assert!(unsupported(claim, "最多 9 份。"));
        }
        assert!(!unsupported("参见 #9", "参见 #9 的配置规则。"));
        assert!(unsupported("参见 #9的配置", "参见 #90的配置"));
        assert!(unsupported("来源 1", "来源 10"));
        assert!(unsupported("source #2", "source #20"));
        assert!(!unsupported("来源 10", "按来源 10 的规定。"));
        assert!(!unsupported("编号 PX-6247", "编号 PX-6247"));
    }

    #[test]
    fn distinguish_labelled_ids_from_examples_and_proposed_references() {
        for quote in [
            "工单号为 QT-004。",
            "验收编号：a23/17",
            "ticket ID is JOB-51",
        ] {
            assert!(identifier_quote(quote));
        }
        for quote in [
            "工单号为 QT-004？",
            "例：工单号为 QT-004",
            "编号 2",
            "响应 ID 为 15",
            "ticket ID is unknown",
            "引用序号 4",
        ] {
            assert!(!identifier_quote(quote));
        }
    }

    #[test]
    fn identifier_lookup_is_not_creation_or_an_arbitrary_id() {
        for q in [
            "给出验收编号",
            "上次工单号是什么",
            "Original ticket ID?",
            "issue number?",
        ] {
            assert!(asks_for_id(q), "{q}");
        }
        for q in [
            "响应 ID 如何去重",
            "文件自动编号",
            "生成工单号",
            "编号格式",
            "assign a ticket ID",
            "new issue number",
        ] {
            assert!(!asks_for_id(q), "{q}");
        }
        let hint = handoff_limits("编号是 FAKE-99？下次运行？", "检查中", None);
        assert!(hint.contains(BOUNDARY));
        assert!(!hint.contains("FAKE") && !hint.contains("触发事件"));
        let hint = handoff_limits("继续", "批准后才允许发布，下次使用生效。", None);
        assert!(hint.contains("必要条件") && hint.contains("触发事件"));
        assert!(!hint.contains(BOUNDARY));
    }

    #[test]
    fn subset_guidance_requires_an_explicit_full_scope_and_a_relevant_question() {
        for text in [
            "同步全部配置",
            "是否同步全组",
            "不是全组",
            "not all members",
            "下次是否处理全组？",
        ] {
            assert!(handoff_limits("只同步一个成员吗？", text, None).is_empty());
        }
        for question in ["仅限本地成员吗？", "Does this cover just the first batch?"] {
            let hint = handoff_limits(question, "同步全部成员", None);
            assert!(hint.contains("范围判断") && !hint.contains(question));
            assert!(!handoff_limits(question, "同步在线成员", None).contains("范围判断"));
        }
        for question in [
            "What roles can start the sync?",
            "谁能开始同步？只依据已有记录。",
        ] {
            assert!(handoff_limits(question, "all members", None).is_empty());
        }
    }

    #[test]
    fn measures_bind_number_to_unit() {
        let source = "静置 90 秒，超时 2.5 秒，间距 12px。";
        assert!(!unsupported("idle 90 seconds, 2.5s and 12 像素", source));
        assert!(!unsupported("a 90-second delay", source));
        assert!(!unsupported("10-millisecond timeout", "延迟 10ms"));
        assert!(limits("a 60-second timer?", source).contains("数值"));
        for invented in [
            "90ms",
            "90‑millisecond timeout",
            "2.5 minutes",
            "2.50px",
            "190秒",
            "12rem",
            "3 份",
            "1次",
        ] {
            assert!(unsupported(invented, source), "{invented}");
        }
        assert!(!unsupported("单号 GH-2093 与第 12 版", source));
    }

    #[test]
    fn geometry_and_request_are_not_text_evidence() {
        for basis in [
            "items-center",
            "justify-center",
            "placement=\"center\"",
            "中性浅底直接显示正文",
        ] {
            assert!(unsupported("正文居中显示", basis));
        }
        assert!(!unsupported("文字居中", "text-align: center;"));
        assert!(!unsupported("正文居中", "text-center"));
        let question = "Center the text with 52px? cookie=SECRET [Worksha]";
        let limits = limits(question, "12px; items-center");
        assert!(
            limits.contains("文字居中") && limits.contains("存储方式") && limits.contains("数值")
        );
        for private in ["52", "[Worksha]", "SECRET"] {
            assert!(!limits.contains(private))
        }
    }
}
