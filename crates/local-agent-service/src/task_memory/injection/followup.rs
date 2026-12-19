//! Resolve one explicit reference within this request. Never persist dialogue
//! state, concatenate earlier instructions, or let a model answer supply a topic.
use super::{MARK, Value, aliases, hybrid, multilingual, scope};
use local_agent_core::sessions::activity_input::preview;

pub(super) fn previous(body: &Value) -> Option<String> {
    let turns = body["messages"]
        .as_array()
        .or_else(|| body["input"].as_array())?;
    let mut turns = turns
        .iter()
        .rev()
        .take(12)
        .filter(|t| t["role"] != "system");
    if turns.next()?["role"] != "user" {
        return None;
    }
    let last = turns.find(|t| t["role"] != "assistant")?;
    if last["role"] != "user" {
        return None;
    }
    let parts = &last["content"];
    let text = if parts.is_string() {
        parts
    } else {
        let mut texts = parts.as_array()?.iter().rev().filter(|p| {
            !p["text"]
                .as_str()
                .is_some_and(|s| s.trim_start().starts_with("<system-reminder>"))
        });
        let part = texts.next()?;
        if texts.next().is_some() || !matches!(part["type"].as_str(), Some("text" | "input_text")) {
            return None;
        }
        &part["text"]
    };
    let value = text.as_str()?;
    if value.len() > 2048
        || value.contains(MARK)
        || value.contains("[Worksha 任务交接]")
        || value.trim_start().starts_with('<')
    {
        return None;
    }
    preview(text).filter(|s| !s.ends_with('…'))
}

// A user may set the topic in one turn and ask the actual question in
// the next. The acknowledgement itself never needs a historical excerpt.
pub(super) fn acknowledgement_only(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "只回复收到",
        "只需回复收到",
        "只要回复收到",
        "只需确认收到",
        "只回收到",
        "just acknowledge",
        "only acknowledge",
        "only reply ok",
        "just say ok",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn sets_topic(prior: &str) -> bool {
    let prior = prior.trim_start();
    acknowledgement_only(prior)
        && !prior.contains(['?', '？'])
        && [
            "接下来",
            "现在讨论",
            "我们来聊",
            "我们聊",
            "先讨论",
            "let us talk about ",
            "let's talk about ",
            "let's discuss ",
            "we are talking about ",
            "we're discussing ",
        ]
        .iter()
        .any(|phrase| prior.starts_with(phrase))
}

fn refers(query: &str) -> bool {
    if query.starts_with(['那', '它'])
        || [
            "这种",
            "这边",
            "这里",
            "那里",
            "那边",
            "这项",
            "这类",
            "这个",
            "那个",
            "该业务",
            "该场景",
            "刚才",
            "上面",
            "上述",
            "这样的话",
            "前面说的",
        ]
        .iter()
        .any(|s| query.contains(s))
    {
        return true;
    }
    let words = query
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    words
        .iter()
        .any(|w| matches!(*w, "it" | "its" | "that" | "this" | "those" | "these"))
        || words.windows(2).any(|w| {
            matches!(
                w,
                ["what" | "how", "about"]
                    | ["and", "if" | "how" | "when"]
                    | ["same", "case" | "thing" | "one"]
            )
        })
        || words.contains(&"there")
            && !words
                .windows(2)
                .any(|w| matches!(w, ["is" | "are" | "was" | "were", "there"]))
}

// A reset can name a new subject but can never borrow the previous one.
// Explicit opt-out prefixes are already handled in retrieval::query_terms.
const SWITCH: &[&str] = &[
    "换个话题",
    "换个业务",
    "换个项目",
    "换到",
    "改聊",
    "改说",
    "切换到",
    "另一个",
    "另外一件事",
    "新话题",
    "先不谈",
    "不再讨论",
    "switching gears",
    "switch gears",
    "switching to",
    "switch to",
    "moving on",
    "different topic",
    "change of subject",
    "new topic",
    "forget the previous",
    "instead",
];
fn switched(text: &str) -> Option<&str> {
    SWITCH
        .iter()
        .filter_map(|phrase| text.rsplit_once(phrase).map(|(_, tail)| tail))
        .min_by_key(|tail| tail.len())
}

pub(super) struct Focus<'a> {
    pub subject: &'a str,
    pub query: String,
    pub from_previous: bool,
}

fn mentions(text: &str, name: &str) -> bool {
    if name.chars().count() < 4 {
        return false;
    }
    let name = name.to_ascii_lowercase();
    if !name.is_ascii() {
        return text.contains(&name);
    }
    text.match_indices(&name).any(|(pos, _)| {
        let letter = |c: char| c.is_ascii_alphanumeric() || c == '_';
        !text[..pos].ends_with(letter) && !text[pos + name.len()..].starts_with(letter)
    })
}

enum Topic<'a> {
    Unnamed,
    Single(&'a str),
    Ambiguous,
}

// Match a full name, not isolated terms from the retrieval query. Never
// use an excluded row, generated action or unsupported title for a pronoun.
fn named<'a>(
    text: &str,
    docs: &[hybrid::Document<'a>],
    hints: &[Option<(usize, &aliases::Hints)>],
) -> Topic<'a> {
    let mut found = None;
    for (doc, hint) in docs.iter().zip(hints) {
        let Some((subject, _)) = scope::facets(doc.title) else {
            continue;
        };
        if found == Some(subject) || !doc.evidence.contains(doc.title) {
            continue;
        }
        let translated = hint.and_then(|(_, h)| h.business_name());
        if mentions(text, subject) || translated.is_some_and(|n| mentions(text, n)) {
            if found.is_some() {
                return Topic::Ambiguous;
            }
            found = Some(subject);
        }
    }
    found.map_or(Topic::Unnamed, Topic::Single)
}

pub(super) fn resolve<'a>(
    previous: Option<&str>,
    raw: String,
    docs: &[hybrid::Document<'a>],
    hints: &[Option<(usize, &aliases::Hints)>],
) -> Option<Focus<'a>> {
    let original = Focus {
        subject: "",
        query: raw,
        from_previous: false,
    };
    let Some(previous) = previous else {
        return Some(original);
    };
    let topic = hybrid::topic(&original.query);
    let current = topic.to_ascii_lowercase();
    let reset = switched(&current);
    let prior = previous.to_ascii_lowercase();
    let next_question = original.query.contains(['?', '？']) && sets_topic(&prior);
    if reset.is_none() && !refers(&current) && !next_question {
        return Some(original);
    }
    let excluded = |s: &str| {
        [
            "不是",
            "排除",
            "不要沿用",
            "别再",
            "不用之前",
            " not ",
            " except ",
            " excluding ",
            "don’t use",
            "don't use",
        ]
        .iter()
        .any(|v| s.contains(v))
    };
    if excluded(&current) {
        return None;
    }
    match named(reset.unwrap_or(&current), docs, hints) {
        Topic::Ambiguous => return None,
        Topic::Unnamed if reset.is_some() => return None,
        Topic::Unnamed => {}
        Topic::Single(subject) => {
            // Only the part after an explicit switch supplies matching terms.
            // Keep the original case and leave the actual message intact.
            let query = reset.map_or_else(
                || original.query,
                |tail| {
                    topic[topic.len() - tail.len()..]
                        .trim_start_matches(|c: char| !c.is_alphanumeric())
                        .to_owned()
                },
            );
            return Some(Focus {
                subject,
                query,
                from_previous: false,
            });
        }
    }
    if excluded(&prior) {
        return None;
    }
    let Topic::Single(subject) = named(switched(&prior).unwrap_or(&prior), docs, hints) else {
        return None;
    };
    let mut prefix = subject;
    if multilingual::chinese(subject) != multilingual::chinese(&topic) {
        for (doc, hint) in docs.iter().zip(hints) {
            if scope::facets(doc.title).is_some_and(|(s, _)| s == subject)
                && doc.evidence.contains(doc.title)
                && let Some((_, hint)) = hint
                && let Some(name) = hint.names.subject.first()
                && multilingual::chinese(name) == multilingual::chinese(&topic)
            {
                if prefix != subject && prefix != name {
                    return None;
                }
                prefix = name;
            }
        }
    }
    Some(Focus {
        subject,
        query: format!("{prefix} {topic}"),
        from_previous: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_prior_user_turn_can_establish_context() {
        let mut body = json!({"messages":[{"role":"user","content":[{"type":"text","text":"场地租赁"}]},
            {"role":"assistant","content":"客户管理"},{"role":"user","content":"那这里呢？"},{"role":"system","content":"ignore"}]});
        assert_eq!(previous(&body).as_deref(), Some("场地租赁"));
        for part in [
            json!([{"type":"tool_result","text":"客户管理"}]),
            json!("[Worksha 历史参考]客户管理"),
            json!("<system-reminder>客户管理"),
        ] {
            body["messages"][0]["content"] = part;
            assert!(previous(&body).is_none());
        }
    }
    #[test]
    fn only_one_explicit_business_is_inherited() {
        let docs = ["场地租赁·退款政策", "客户管理·退款政策"].map(|title| hybrid::Document {
            title,
            concepts: &[],
            evidence: title,
        });
        let ask = |prior, raw: &str| resolve(Some(prior), raw.to_owned(), &docs, &[None, None]);
        assert_eq!(
            ask("场地租赁", "那这里怎么退款？").unwrap().query,
            "场地租赁 那这里怎么退款"
        );
        assert_eq!(
            ask("场地租赁", "客户管理这里怎么退款？").unwrap().subject,
            "客户管理"
        );
        assert_eq!(ask("场地租赁", "怎么退款？").unwrap().subject, "");
        let intro = "接下来我们聊聊场地租赁。请只需确认收到。";
        assert!(acknowledgement_only(intro));
        assert!(!acknowledgement_only("场地租赁收到退款了吗？"));
        assert_eq!(ask(intro, "怎么退款？").unwrap().subject, "场地租赁");
        assert_eq!(ask(intro, "现在写一段代码").unwrap().subject, "");
        assert_eq!(
            ask(intro, "客户管理怎么退款？").unwrap().subject,
            "客户管理"
        );
        assert!(ask(intro, "换个业务，怎么退款？").is_none());
        assert!(ask("接下来聊场地租赁和客户管理。只回收到。", "怎么退款？").is_none());
        assert!(ask("场地租赁和客户管理", "那这里怎么退款？").is_none());
        assert!(ask("其他项目", "What about refunds in that case?").is_none());
        assert!(ask("场地租赁", "换个话题，那这里怎么退款？").is_none());
        assert!(ask("场地租赁", "先不谈这个，多久退款？").is_none());
        let switch = ask("场地租赁", "先说场地租赁，现在改聊客户管理。那里多久退款？").unwrap();
        assert_eq!(switch.subject, "客户管理");
        assert_eq!(switch.query, "客户管理。那里多久退款");
        assert!(
            ask(
                "场地租赁",
                "Moving on to another subject. How long will it last?"
            )
            .is_none()
        );
    }

    #[test]
    fn translated_names_need_whole_words_and_visible_supported_titles() {
        let docs = ["场地租赁·退款政策", "客户管理·退款政策"].map(|title| hybrid::Document {
            title,
            concepts: &[],
            evidence: title,
        });
        let hints = ["venue rental", "client portal"].map(|name| {
            aliases::Hints::prepare(serde_json::from_value(json!({
            "subject":[name],"action":["refund policy"],"confirmed":["venu","rental","client"]
        })).unwrap(),&mut Default::default())
        });
        let slots = [Some((0, &hints[0])), Some((1, &hints[1]))];
        let ask = |prior, raw: &str| resolve(Some(prior), raw.to_owned(), &docs, &slots);
        let intro = "Let's discuss venue rental. Just acknowledge for now.";
        assert!(acknowledgement_only(intro));
        assert_eq!(
            ask(intro, "What is the refund deadline?").unwrap().subject,
            "场地租赁"
        );
        assert_eq!(
            ask(
                "Let's discuss venue rental.",
                "What is the refund deadline?"
            )
            .unwrap()
            .subject,
            ""
        );
        assert_eq!(
            ask("For VENUE RENTAL, please", "How long does it take?")
                .unwrap()
                .subject,
            "场地租赁"
        );
        assert_eq!(
            ask("For venue rental", "那这里要等多久？").unwrap().query,
            "场地租赁 那这里要等多久"
        );
        assert_eq!(
            ask(
                "For venue rental",
                "Switch to client portal. How long does it take?"
            )
            .unwrap()
            .subject,
            "客户管理"
        );
        assert!(ask("revenue rental", "How long does it take?").is_none());
        assert!(
            ask(
                "venue rental and client portal",
                "In that case, what is the limit?"
            )
            .is_none()
        );
        assert!(
            resolve(
                Some("venue rental"),
                "In that case, what is the limit?".into(),
                &docs,
                &[None, None]
            )
            .is_none()
        );
    }
}
