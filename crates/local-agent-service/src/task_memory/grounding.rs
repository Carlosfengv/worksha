//! Bound automatic answers to the evidence already selected for this recipient.
//! A matching literal is necessary, never sufficient to infer its meaning.
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

static ID_QUERY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)编号|工单号|任务号|验收号|单据号|(?:工单|任务|验收)\s*id\b|\b(?:ticket|task|issue|reference|acceptance)[ -]?(?:id|number|no\.?)\b").unwrap()
});
static NEW_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:生成|新建|设计|编写|分配|拟定|起一个|不要|不需要|自动|重新).{0,10}(?:编号|工单号|任务号|验收号|id)|(?:编号|工单号)(?:规则|格式|方案)|\b(?:create|generate|assign|new|invent|propose|suggest|ignore|omit)\b.{0,28}\b(?:ticket|task|issue|reference|acceptance|id|number)\b").unwrap()
});

pub(super) fn asks_for_id(request: &str) -> bool {
    ID_QUERY.is_match(request) && !NEW_ID.is_match(request)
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn measures_bind_number_to_unit() {
        let source = "静置 90 秒，超时 2.5 秒，间距 12px。";
        assert!(!unsupported("idle 90 seconds, 2.5s and 12 像素", source));
        assert!(!unsupported("a 90-second delay", source));
        assert!(!unsupported("10-millisecond timeout", "延迟 10ms"));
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
    }
}
