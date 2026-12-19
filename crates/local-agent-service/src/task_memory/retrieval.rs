//! Local matching for the project library and automatic cross-session recall.
use std::collections::{HashMap, HashSet};

// Apply to new candidates and to older automatic excerpts on read. Users
// can still explicitly save a temporary request in a reviewed task.
pub(super) fn one_off(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "this week",
        "today",
        "this time",
        "right now",
        "本周",
        "今天",
        "这次",
    ]
    .iter()
    .any(|p| lower.contains(p))
        && ["answer unknown", "write unknown", "写未知", "回答未知"]
            .iter()
            .any(|p| lower.contains(p))
        && ![
            "every ", "always ", "from now", "must ", "decided", "每周", "每天", "以后", "长期",
            "固定", "决定", "改为", "必须",
        ]
        .iter()
        .any(|p| lower.contains(p))
}

// A user explicitly starting a separate task takes precedence over lexical overlap.
// Keep the original message as evidence for later questions about that new task.
pub(super) fn query_terms(raw: &str) -> HashSet<String> {
    let start = raw.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '“' | '「' | '【')
    });
    let lower = start.to_ascii_lowercase();
    if ["新任务", "另一个任务", "换个话题", "new task", "new topic"]
        .iter()
        .any(|label| {
            lower
                .strip_prefix(label)
                .is_some_and(|tail| tail.chars().next().is_none_or(|c| !c.is_alphanumeric()))
        })
    {
        return HashSet::new();
    }
    // Ignore generic question and response-format phrases before forming
    // bigrams. Do this once for the query, not for every stored excerpt.
    let mut topic = lower;
    for phrase in [
        "不使用工具",
        "不用工具",
        "不调用工具",
        "不要调用工具",
        "分别是",
        "是什么",
        "已知信息",
        "未提供",
        "已提供",
        "写未知",
        "不用调用工具",
        "按最新约定",
        "只说已知",
        "不知道就",
        "缺少的字段",
    ] {
        if topic.contains(phrase) {
            topic = topic.replace(phrase, " ");
        }
    }
    terms(&topic)
}

// Only fold common plurals. Do not use substrings to match unrelated words
// (for example, "port" and "export") or split numeric identifiers.
fn singular(word: &str) -> String {
    if word.len() >= 5 && word.bytes().all(|c| c.is_ascii_alphabetic()) {
        if let Some(base) = word.strip_suffix("ies") {
            return format!("{base}y");
        }
        if !["ss", "is", "us"].iter().any(|s| word.ends_with(s))
            && let Some(base) = word.strip_suffix('s')
        {
            return base.to_owned();
        }
    }
    word.to_owned()
}

pub(super) fn terms(raw: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let text = raw.to_lowercase();
    for word in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if word.len() >= 3
            && !matches!(
                word,
                "please"
                    | "this"
                    | "the"
                    | "and"
                    | "for"
                    | "with"
                    | "that"
                    | "continue"
                    | "help"
                    | "answer"
                    | "reply"
                    | "respond"
                    | "only"
                    | "unknown"
                    | "from"
                    | "you"
                    | "can"
                    | "worksha"
                    | "user"
                    | "task"
                    | "use"
                    | "code"
                    | "what"
                    | "which"
                    | "how"
                    | "are"
                    | "was"
                    | "have"
                    | "our"
                    | "its"
                    | "give"
                    | "missing"
                    | "using"
                    | "tools"
                    | "recorded"
                    | "previously"
                    | "based"
                    | "write"
                    | "absent"
                    | "tell"
                    | "according"
                    | "agreed"
                    | "did"
                    | "decided"
            )
        {
            out.insert(singular(word));
        }
    }
    let mut last = None;
    for c in text.chars() {
        if ('一'..='鿿').contains(&c) {
            if let Some(a) = last {
                let pair = format!("{a}{c}");
                if !matches!(
                    pair.as_str(),
                    "继续"
                        | "帮我"
                        | "之前"
                        | "这个"
                        | "一下"
                        | "请帮"
                        | "只回"
                        | "仅回"
                        | "请回"
                        | "回答"
                        | "回复"
                        | "仅答"
                        | "作答"
                        | "未知"
                        | "任务"
                        | "需要"
                        | "处理"
                        | "问题"
                        | "现在"
                        | "上次"
                        | "然后"
                        | "我们"
                        | "请你"
                        | "项目"
                        | "代码"
                        | "功能"
                        | "完成"
                        | "一个"
                        | "相关"
                        | "修改"
                        | "什么"
                        | "检查"
                        | "不要"
                        | "原始"
                        | "已隐"
                        | "隐藏"
                        | "藏凭"
                        | "凭据"
                ) {
                    out.insert(pair);
                }
            }
            last = Some(c);
        } else {
            last = None
        }
    }
    out
}
// A generic modifier alone (e.g. "export") must not select a task. The
// remaining subject can still identify a topic when a question omits it.
pub(super) fn generic(word: &str) -> bool {
    matches!(
        word,
        "export"
            | "import"
            | "workflow"
            | "process"
            | "service"
            | "project"
            | "report"
            | "configuration"
            | "config"
            | "setting"
            | "policy"
            | "rule"
            | "decision"
            | "system"
            | "data"
            | "archive"
            | "file"
            | "format"
            | "type"
            | "size"
            | "number"
            | "name"
            | "value"
            | "label"
            | "任务"
            | "数据"
            | "信息"
            | "文件"
            | "格式"
            | "导出"
            | "导入"
            | "配置"
            | "设置"
            | "方案"
            | "约定"
            | "系统"
            | "服务"
            | "流程"
            | "规则"
            | "规定"
            | "大小"
            | "类型"
            | "编号"
            | "名称"
    )
}

#[cfg(test)]
fn score(query: &HashSet<String>, text: &str) -> usize {
    weight(query, &terms(text))
}
fn weight(query: &HashSet<String>, matches: &HashSet<String>) -> usize {
    let mut weight = 0;
    let mut specific = false;
    for word in query.intersection(matches) {
        let subject = !generic(word);
        specific |= subject;
        weight += if subject && word.is_ascii() && word.len() >= 4 {
            2
        } else {
            1
        };
    }
    if specific { weight } else { 0 }
}
// Semantic expansion is done once by the organizing model. At request time
// match individual concepts, never add up weak hits across unrelated phrases.
pub(super) fn relevance(
    query: &HashSet<String>,
    title: &str,
    concepts: &[String],
    evidence: &str,
) -> usize {
    Words::new(title, concepts, evidence).relevance(query)
}

// Tokenization is independent of the query. Cache it for the authorized
// excerpt only, never for earlier revisions or the incoming question.
pub(super) struct Words {
    pub subject: HashSet<String>,
    title: HashSet<String>,
    aliases: Vec<HashSet<String>>,
    evidence: HashSet<String>,
}
impl Words {
    pub fn new(title: &str, concepts: &[String], evidence: &str) -> Self {
        // A bilingual alias sometimes joins the English project name directly
        // to a Chinese topic. Remove it only when the title confirms the prefix.
        let project = title
            .split_ascii_whitespace()
            .next()
            .filter(|p| p.len() >= 3 && p.bytes().all(|ch| ch.is_ascii_alphabetic()))
            .map(str::to_ascii_lowercase);
        let aliases = concepts
            .iter()
            .map(|phrase| {
                let topic = project
                    .as_deref()
                    .and_then(|prefix| phrase.strip_prefix(prefix))
                    .map(str::trim_start)
                    .filter(|rest| rest.starts_with(|c: char| ('一'..='鿿').contains(&c)))
                    .unwrap_or(phrase);
                terms(topic)
            })
            .collect();
        let mut subject = terms(title);
        for phrase in concepts {
            subject.extend(terms(phrase));
        }
        Self {
            subject,
            title: terms(title),
            aliases,
            evidence: terms(evidence),
        }
    }

    pub fn literal(&self, query: &HashSet<String>) -> usize {
        let n = weight(query, &self.evidence);
        if n < 2 { 0 } else { n }
    }

    pub fn relevance(&self, query: &HashSet<String>) -> usize {
        let literal = weight(query, &self.evidence);
        let topic = weight(query, &self.title);
        let mut qualifiers: HashMap<String, Vec<HashSet<String>>> = HashMap::new();
        let concept = self
            .aliases
            .iter()
            .map(|words| {
                let mut hits = words.intersection(query);
                let Some(subject) = hits.find(|s| !generic(s)) else {
                    return 0;
                };
                let overlap = words.intersection(query).count();
                if overlap == words.len() && overlap > 1 {
                    return 4 + overlap;
                }
                // Both a two-character Chinese topic and a single English noun
                // can be meaningful. Only drop generic modifiers from compounds.
                if overlap == 1 {
                    let distinctive = !subject.is_ascii() || subject.len() >= 5;
                    if !distinctive {
                        return 0;
                    }
                    let modifiers: HashSet<_> = words
                        .difference(query)
                        .filter(|word| !generic(word))
                        .cloned()
                        .collect();
                    if modifiers.is_empty() {
                        return if words.len() == 1 { 5 } else { 3 };
                    }
                    // A model may attach a name to every translation. Only
                    // corroborate the SAME topic across independent phrases.
                    // A reordered or pluralized duplicate adds no evidence.
                    let prior = qualifiers.entry(subject.clone()).or_default();
                    let corroborated = prior.iter().any(|other| other.is_disjoint(&modifiers));
                    prior.push(modifiers);
                    return if corroborated { 2 } else { 0 };
                }
                if overlap * 2 >= words.len() {
                    2 + overlap
                } else {
                    0
                }
            })
            .max()
            .unwrap_or(0);
        if topic < 2 && concept == 0 && literal < 2 {
            return 0;
        }
        literal + topic * 2 + concept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_task_skips_history_but_is_searchable_later() {
        let first = "\"新任务：星环备份。长期约定是每个分片 73 MiB。只需确认，不使用工具。\"";
        assert!(query_terms(first).is_empty());
        assert!(query_terms("  New task: revise backup").is_empty());
        assert!(query_terms("换个话题，今天呢？").is_empty());
        assert!(!query_terms("新任务列表如何分页").is_empty());
        assert!(score(&query_terms("星环备份的分片大小是什么？"), first) >= 2);
    }

    #[test]
    fn reply_format_is_not_a_task_match() {
        assert!(score(&terms("继续完成账单导出"), "导出账单") >= 2);
        assert!(score(&terms("继续任务"), "继续任务") < 2);
        let text = "青柚对账的批次代号、导出格式和结算时区各是什么？只回答已提供的信息，缺少的字段写未知。";
        assert!(score(&query_terms("只回答数学算式 37 加 18 的结果。"), text) < 2);
        let other = "青柚对账核验码和导出格式分别是什么？未提供的信息写未知，不用工具。";
        assert!(
            score(
                &query_terms("星环备份分片大小和标签分别是什么？未提供写未知，不使用工具。"),
                other
            ) < 2
        );
        assert!(
            score(
                &terms("Only answer 37 plus 18"),
                "Only answer the billing question"
            ) < 2
        );
        assert!(score(&terms("请回答青柚对账的新决定"), text) >= 2);
    }

    #[test]
    fn semantic_match_without_literal_overlap() {
        let q = query_terms("Which archive retention period did we decide on?");
        let evidence = "文件保留三十天";
        assert_eq!(score(&q, evidence), 0);
        assert!(relevance(&q, "留存策略", &["archive retention".into()], evidence) > 1);
        assert_eq!(
            relevance(
                &q,
                "其他任务",
                &["archive upload".into(), "trial period".into()],
                "上传大小限制"
            ),
            0
        );
    }
    #[test]
    fn bilingual_topic_survives_a_shorter_query() {
        // Old saved tasks may only have a compound English alias.
        let aliases = [
            "对账导出",
            "批次代号",
            "结算时区",
            "数据格式",
            "reconciliation export",
        ]
        .map(str::to_string);
        for q in [
            "Based on the recorded reconciliation decisions, give only the batch ID, file format, verification ID and time zone, in that order. Write unknown if absent.",
            "What reconciliation exports did we agree on?",
            "Reconciliation：之前敲定的交付物是什么？",
        ] {
            assert!(
                relevance(&query_terms(q), "青柚对账", &aliases, "格式 JSONL") > 1,
                "{q}"
            );
        }
        for q in [
            "Export my photos",
            "A new file format for thumbnails",
            "只回答一个格式问题",
            "输出天气数据的格式是什么？",
        ] {
            assert_eq!(
                relevance(&query_terms(q), "青柚对账", &aliases, "格式 JSONL"),
                0,
                "{q}"
            );
        }
    }

    #[test]
    fn mixed_alias_requires_a_matching_project_name() {
        let query = query_terms("容灾的时限和演练代号各是什么？");
        let aliases = ["orchid容灾".to_string(), "灾备演练".to_string()];
        assert!(relevance(&query, "Orchid disaster recovery", &aliases, "47 minutes") > 1);
        assert_eq!(relevance(&query, "Other work", &aliases, "47 minutes"), 0);
    }

    #[test]
    fn repeated_subject_requires_independent_modifiers() {
        let q = query_terms("Which shard size and archive tag did we select for the backups?");
        let ranked = |aliases: [&str; 2]| {
            relevance(
                &q,
                "星环备份",
                &aliases.map(str::to_string),
                "每个分片 73 MiB",
            )
        };
        assert!(ranked(["xinghuan backup", "sharded backup"]) > 1);
        assert_eq!(ranked(["xinghuan backup", "backups xinghuan"]), 0);
        assert_eq!(ranked(["xinghuan backup", "xinghuan data backup"]), 0);
        assert_eq!(ranked(["xinghuan backup", "archive photos"]), 0);
        assert_eq!(ranked(["scheduled export", "archive import"]), 0);
        assert!(ranked(["shard size", "archive import"]) > 1);
        // A generic word shared by many aliases is never itself a subject.
        assert_eq!(ranked(["photo size", "email size"]), 0);
    }

    #[test]
    fn short_chinese_alias_and_inflected_english_phrase() {
        let aliases = ["容灾", "灾后恢复", "restore points"].map(str::to_string);
        for q in [
            "我们容灾怎么定的？",
            "灾后如何恢复？",
            "Which restore_point is recorded?",
        ] {
            assert!(
                relevance(&query_terms(q), "Business continuity", &aliases, "RTO 4h") > 1,
                "{q}"
            );
        }
        let generic = ["文件", "格式", "export", "file type"].map(str::to_string);
        for q in ["导出这份文件", "What format is this?", "Export this chart"] {
            assert_eq!(relevance(&query_terms(q), "报表", &generic, "保留三年"), 0);
        }
    }
}
