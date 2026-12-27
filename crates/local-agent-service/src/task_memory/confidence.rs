//! Automatic injection only. Reconcile independent query/passage logits
//! with first-stage evidence, retaining the conservative fallback on failure.
use super::{
    aliases, bge,
    hybrid::{self, Document, Score},
    multilingual::{chinese, incidental_title, shared_subject},
};

fn passage(doc: &Document<'_>) -> String {
    let body = doc
        .evidence
        .trim()
        .strip_prefix(doc.title)
        .unwrap_or(doc.evidence.trim());
    let mut text = String::from(doc.title);
    text.push(' ');
    let body = body.trim_start_matches(['，', ',', ' ']);
    text.extend(
        super::multilingual::without_identifier(body)
            .chars()
            .take(240),
    );
    // Include curated aliases only after the evidence, never in outgoing text.
    for alias in doc.concepts {
        text.push(' ');
        text.push_str(alias);
    }
    text
}

// When the user names the business verbatim, a second phrase in the
// original decision can confirm the unmodified E5 winner. Don't count the
// business twice or allow competing actions to share that confirmation.
fn literal_support(query: &str, docs: &[Document<'_>], i: usize) -> bool {
    literal_match(query, docs, i, 3)
}

// For an explicit continuation, a complete multi-word concept can name
// the task by itself. Require the entire object, including all qualifiers.
fn names_resume_target(query: &str, doc: &Document<'_>) -> bool {
    let text = query.trim().to_ascii_lowercase();
    let request = ["could we ", "can we ", "please ", "let's "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(&text);
    let Some(object) = ["resume ", "continue ", "pick up "]
        .iter()
        .find_map(|verb| request.strip_prefix(verb))
    else {
        return false;
    };
    let object = object.strip_prefix("the ").unwrap_or(object);
    let name = object.strip_suffix(" again").unwrap_or(object);
    if !name.is_ascii() || !doc.concepts.iter().any(|c| c.eq_ignore_ascii_case(name)) {
        return false;
    }
    let terms = super::retrieval::terms(name);
    terms.len() >= 2 && terms.iter().any(|term| !super::retrieval::generic(term))
}

fn literal_match(query: &str, docs: &[Document<'_>], i: usize, minimum: usize) -> bool {
    if !chinese(query)
        || ["还是", "不是", "除了", "或者", "不要", "排除"]
            .iter()
            .any(|s| query.contains(s))
    {
        return false;
    }
    let doc = &docs[i];
    let Some((subject, _)) = super::scope::facets(doc.title) else {
        return false;
    };
    if subject.chars().count() < 4 || !query.contains(subject) || !doc.evidence.contains(doc.title)
    {
        return false;
    }
    let mut terms = super::retrieval::query_terms(&query.replace(subject, " "));
    terms.retain(|t| chinese(t) && !super::retrieval::generic(t) && doc.evidence.contains(t));
    if terms.len() < minimum {
        return false;
    }
    docs.iter().enumerate().all(|(j, other)| {
        if i == j {
            return true;
        }
        let Some((domain, _)) = super::scope::facets(other.title) else {
            return true;
        };
        if subject != domain {
            return !query.contains(domain);
        }
        terms
            .iter()
            .filter(|t| other.evidence.contains(t.as_str()))
            .take(2)
            .count()
            < 2
    })
}

// Return the evidence path that actually won. The receipt never needs
// the user's question, vectors, score or text of other candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Reason {
    NamedField,
    TopicAndAction,
    Keywords,
    Semantic,
    Reranked,
    PriorTopic,
    ProjectSidebar,
    ProjectLayout,
    ProjectFact,
    Resume,
}

impl Reason {
    pub(super) fn derived(self) -> Option<&'static str> {
        match self {
            Self::ProjectSidebar => Some("侧栏状态与计数传值"),
            Self::ProjectLayout => Some("列表布局与数据状态"),
            _ => None,
        }
    }
}

pub(super) fn select(
    raw: &str,
    docs: &[Document<'_>],
    hints: Option<aliases::View<'_>>,
    need_reranker: impl FnOnce(),
    rank: impl FnOnce() -> Vec<Score>,
) -> Option<(usize, Reason)> {
    let original = hybrid::topic(raw);
    let query = hybrid::spoken(&original);
    if docs.is_empty() || query.is_empty() || broad(&query) {
        return None;
    }
    // A question explicitly naming a convention must not drift to a
    // neighboring task when that convention expires, is forgotten or is off.
    let specific = current_field(&query);
    let named = specific
        .map(|(subject, _)| subject)
        .or_else(|| named_convention(&query));
    let compatible = |doc: &Document<'_>| {
        named.is_none_or(|subject| {
            doc.title == subject
                || doc.evidence.contains(subject)
                || doc.concepts.iter().any(|s| s == subject)
        }) && super::scope::compatible(&original, doc.evidence)
            && !super::scope::other_operation(&query, docs, doc)
    };
    if let Some(subject) = named {
        let mut exact = docs
            .iter()
            .enumerate()
            .filter(|(_, doc)| doc.title == subject);
        if let Some((i, doc)) = exact.next() {
            if exact.next().is_some() {
                return None;
            }
            // A literal, unambiguous title and field in the approved text
            // remain useful even during a cold start of the local models.
            if let Some(field) = specific
                .map(|(_, field)| field)
                .or_else(|| query.split_once('的')?.1.strip_suffix("是什么"))
                && field.chars().count() >= 2
                && doc.evidence.contains(field)
                && compatible(doc)
            {
                return Some((i, Reason::NamedField));
            }
        }
    }
    // Exact, unambiguous requests do not depend on any encoder or ranker.
    let matches = hints
        .as_ref()
        .map(|v| v.index.find(&query, &v.slots))
        .unwrap_or_default();
    if matches.ambiguous {
        return None;
    }
    if let Some(i) = matches.exact {
        return compatible(&docs[i]).then_some((i, Reason::TopicAndAction));
    }
    // Without a dense vote require a longer, unique excerpt and a literal
    // operation cue. The view excludes penalized and session-filtered rows.
    if chinese(&query)
        && let Some(view) = &hints
    {
        let mut literal = docs.iter().enumerate().filter(|(i, doc)| {
            view.slots[*i].is_some()
                && super::scope::facets(doc.title).is_some_and(|(subject, action)| {
                    query.contains(subject)
                        && super::retrieval::terms(action).iter().any(|t| {
                            !super::retrieval::generic(t) && query.replace(subject, " ").contains(t)
                        })
                })
                && literal_match(&query, docs, *i, 4)
        });
        if let Some((i, doc)) = literal.next() {
            return (literal.next().is_none() && compatible(doc))
                .then_some((i, Reason::TopicAndAction));
        }
    }
    let mut ranked = rank();
    if ranked.len() != docs.len() {
        return None;
    }
    if ranked[0].reranked {
        if let Some(i) = hybrid::winner(&ranked)
            && (matches.agrees(i)
                || (ranked[i].intersection && matches.corroborates(i))
                || (hints.as_ref().is_some_and(|v| v.slots[i].is_some())
                    && ranked[i].semantic.is_some_and(|s| s >= 0.85)
                    && literal_support(&query, docs, i)))
            && ranked[i].semantic.is_some_and(|s| s >= 0.80)
            && compatible(&docs[i])
            && !shared_subject(&query, docs, i)
            && !incidental_title(&query, &docs[i])
        {
            return Some((i, Reason::Semantic));
        }
        matches.promote(&mut ranked);
        // A tight passage race can still have a clear intersection of the
        // two independent groups. Require a unique lead after bounded
        // lexical promotion and an unpenalized authorized alias view.
        if let Some(i) = hybrid::winner(&ranked)
            && ranked[i].intersection
            && matches.corroborates(i)
            && ranked[i].semantic.is_some_and(|s| s >= 0.80)
            && compatible(&docs[i])
            && !shared_subject(&query, docs, i)
            && !incidental_title(&query, &docs[i])
        {
            return Some((i, Reason::Semantic));
        }
    }
    let scores = ranked.as_slice();
    let fallback = || {
        let i = hybrid::winner(scores)?;
        let reason = if scores[i].reranked {
            Reason::Semantic
        } else {
            Reason::Keywords
        };
        (compatible(&docs[i]) && !matches.conflicts(i)).then_some((i, reason))
    };
    if !scores[0].reranked {
        return fallback();
    }
    // A single candidate has no second-place margin. Keep a qualified
    // exact match stable when the optional cross-encoder comes online.
    if let [doc] = docs
        && scores[0].lexical >= 2
        && names_resume_target(&original, doc)
    {
        return fallback();
    }
    let mut pool: Vec<_> = (0..scores.len())
        .filter(|&i| scores[i].total > 0. && !matches.conflicts(i))
        .collect();
    pool.sort_by(|&a, &b| scores[b].total.total_cmp(&scores[a].total));
    // The dense-only shortlist has sixteen places. Title candidates
    // compete for those same places. Keep the larger union for lexical hits.
    let dense_only = pool.iter().all(|&i| scores[i].lexical == 0);
    pool.truncate(if dense_only { 16 } else { bge::BATCH });
    if pool.is_empty() {
        return fallback();
    }
    need_reranker();
    let texts: Vec<_> = pool
        .iter()
        .map(|&i| {
            let mut text = passage(&docs[i]);
            if let Some((_, h)) = hints.as_ref().and_then(|v| v.slots[i]) {
                h.extend(&query, &mut text, matches.spoken(i));
            }
            text
        })
        .collect();
    // Fill padded rows with scope checks, sharing repeated subjects.
    let mut controls: Vec<(String, String)> = Vec::new();
    let mut available = bge::BATCH - pool.len();
    for (pos, &i) in pool.iter().take(4).enumerate() {
        if available == 0 {
            break;
        }
        for relevance in [3., 0.] {
            if let Some(probe) = super::scope::probe(&query, docs, i, relevance, pos != 0) {
                let super::scope::Probe {
                    query,
                    mut passages,
                    ..
                } = probe;
                passages.retain(|s| !controls.iter().any(|(q, p)| q == &query && p == s));
                if passages.len() <= available {
                    available -= passages.len();
                    controls.extend(passages.into_iter().map(|s| (query.clone(), s)));
                }
            }
        }
    }
    let mut pairs: Vec<_> = texts.iter().map(|s| (query.as_ref(), s.as_str())).collect();
    pairs.extend(controls.iter().map(|(q, p)| (q.as_str(), p.as_str())));
    let Some(outputs) = bge::pairs(&pairs).or_else(|| {
        // A speculative control may be too long for the tokenizer. It must
        // never disable the independent reranker for the actual shortlist.
        pairs.truncate(pool.len());
        (!controls.is_empty()).then(|| bge::pairs(&pairs)).flatten()
    }) else {
        return fallback();
    };
    let logits = &outputs[..pool.len()];
    let best = decide(&query, docs, scores, &pool, logits)?;
    let position = pool.iter().position(|&i| i == best)?;
    if !compatible(&docs[best])
        || matches.conflicts(best)
        || unsupported_domain(&query, docs, &pool, best)
    {
        return None;
    }
    super::scope::supported(
        &query,
        docs,
        best,
        logits[position],
        position != 0,
        |q, passages| {
            let cached = passages
                .iter()
                .map(|text| {
                    pairs
                        .iter()
                        .position(|&(question, p)| question == q && p == text)
                        .map(|i| outputs[i])
                })
                .collect::<Option<Vec<_>>>();
            cached.or_else(|| bge::score(q, passages))
        },
    )
    .then_some((best, Reason::Reranked))
}

// When multiple subjects match the very same operation, look for
// independent support outside that operation before overriding E5. A
// repeated action alone is ambiguous even when its full logit is high.
fn unsupported_domain(query: &str, docs: &[Document<'_>], pool: &[usize], best: usize) -> bool {
    if chinese(query) || docs.len() < 32 || pool.first() == Some(&best) {
        return false;
    }
    let Some((subject, action)) = super::scope::facets(docs[best].title) else {
        return false;
    };
    if !chinese(subject) || query.contains(subject) {
        return false;
    }
    let peers = pool
        .iter()
        .filter_map(|&i| super::scope::facets(docs[i].title));
    if peers.clone().any(|(s, a)| s == subject && a != action) {
        return false;
    }
    // Require a competing domain to have both the operation and another
    // independently retrieved action. A flat list of operations is neutral.
    peers.clone().any(|(s, a)| {
        a == action && s != subject && peers.clone().any(|(other, op)| other == s && op != action)
    })
}

// An explicit request for the current value must match both the complete
// subject and a field in the surviving evidence, never a similar project.
fn current_field(query: &str) -> Option<(&str, &str)> {
    let question = ["是什么", "是哪个", "是多少", "是哪一个"]
        .iter()
        .find_map(|ending| query.strip_suffix(ending))?;
    let (lead, field) = question.rsplit_once('的')?;
    if !(2..=16).contains(&field.chars().count()) || !field.chars().all(char::is_alphanumeric) {
        return None;
    }
    let lead = [
        "最新确定",
        "最后确认",
        "最新确认",
        "目前确定",
        "最终确认",
        "最新",
        "当前",
        "现行",
    ]
    .iter()
    .find_map(|marker| lead.strip_suffix(marker))?
    .trim_end_matches(['，', ',', ' ']);
    let subject = ["接手", "继续", "我在接手", "请问"]
        .iter()
        .find_map(|prefix| lead.strip_prefix(prefix))
        .unwrap_or(lead)
        .trim();
    ((4..=64).contains(&subject.chars().count())
        && subject
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '·' | '-' | '_' | ' ')))
    .then_some((subject, field))
}

fn named_convention(query: &str) -> Option<&str> {
    let (subject, field) = query
        .split_once("约定的")
        .or_else(|| query.split_once("决定的"))
        .or_else(|| {
            query.split_once('的').filter(|(_, question)| {
                [
                    "代号",
                    "批次代号",
                    "交接代号",
                    "格式",
                    "导出格式",
                    "文件格式",
                    "时区",
                    "约定",
                    "当前决定",
                ]
                .iter()
                .any(|field| question.starts_with(field))
            })
        })?;
    let subject = subject.trim();
    ((4..=64).contains(&subject.chars().count())
        && subject
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '·' | '-' | '_' | ' '))
        && !["请", "按", "根据", "我们", "之前", "刚才"]
            .iter()
            .any(|p| subject.starts_with(p))
        && (field.contains("是什么") || field.contains("是哪") || field.contains("是多少")))
    .then_some(subject)
}

// Broad requests about a whole area have no unique historical answer.
fn broad(q: &str) -> bool {
    let text = q.to_ascii_lowercase();
    [
        "哪些规定",
        "所有规定",
        "有哪些规则",
        "所有要求",
        "which rule applies",
        "what are the rules",
    ]
    .iter()
    .any(|s| text.contains(s))
}

// Logits are relative relevance scores, not calibrated probabilities. Use
// the gap to the closest competitor, the background of this query and the
// agreement between the two models. Do not learn thresholds across grants.
fn decide(
    query: &str,
    docs: &[Document<'_>],
    scores: &[Score],
    pool: &[usize],
    logits: &[f32],
) -> Option<usize> {
    let &first = pool.first()?;
    if pool.len() != logits.len() || logits.iter().any(|v| !v.is_finite()) {
        return None;
    }
    // E5 breaks near ties but cannot overwhelm the independent ranker.
    let adjusted = |i: usize, logit: f32| {
        logit + (24. * (scores[i].total - scores[first].total)).clamp(-1., 0.)
    };
    let mut ranked: Vec<_> = pool.iter().copied().zip(logits.iter().copied()).collect();
    ranked.sort_by(|&(i, x), &(j, y)| adjusted(j, y).total_cmp(&adjusted(i, x)));
    let (best, relevance) = ranked[0];
    if shared_subject(query, docs, best) || incidental_title(query, &docs[best]) {
        return None;
    }
    let prior = scores[best];
    let zh = chinese(query);
    let strong_terms = prior.lexical >= 2;
    if ranked.len() == 1 {
        // No observed margin or background, so require absolute support.
        return (relevance >= 2. || (strong_terms && relevance >= 0.)).then_some(best);
    }
    let (other, next) = ranked[1];
    let margin = adjusted(best, relevance) - adjusted(other, next);
    let agreed = best == first;
    let dense_lead = prior.total - scores[pool[1]].total;
    let crowded = agreed && dense_lead < 0.004;
    let isolated = logits.len() >= 5
        && logits.iter().filter(|&&v| relevance - v >= 2.).count() * 2 >= logits.len();
    let semantic_support = prior.total >= if zh { 0.85 } else { 0.79 };
    if !semantic_support && !strong_terms && relevance < 3. {
        return None;
    }
    // A small lead can be decisive when both models have strong evidence.
    // For colloquial cross-language questions the absolute logit may be
    // low. Require corroboration and separation from unrelated passages.
    let required = if !agreed {
        if !isolated || relevance < 0. {
            return None;
        }
        1.15
    } else if relevance >= 3. {
        0.30
    } else if relevance >= 0. && (isolated || strong_terms) {
        if crowded { 0.85 } else { 0.55 }
    } else if !zh && isolated && dense_lead >= 0.007 && relevance >= -2.5 {
        if relevance >= -1. { 0.5 } else { 0.95 }
    } else if !zh && isolated && dense_lead >= 0.01 && prior.lexical > 0 && relevance >= -5. {
        4.
    } else {
        return None;
    };
    if zh && !strong_terms && relevance < 1.8 {
        return None;
    }
    (margin >= required).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_fields_require_literal_evidence_and_a_unique_subject() {
        let doc = Document {
            title: "供应链看板",
            evidence: "正式看板使用主题代号 DX-5",
            concepts: &[],
        };
        let q = "接手供应链看板，最终确认的主题代号是哪个？";
        let check = |s: &str, docs: &[Document<'_>]| {
            select(s, docs, None, || panic!("no model required"), Vec::new).map(|x| x.0)
        };
        let one = std::slice::from_ref(&doc);
        assert_eq!(check(q, one), Some(0));
        assert_eq!(check("供应链看板，最新的审批人是谁？", one), None);
        assert_eq!(check("供应商看板，最新的主题代号是多少？", one), None);
        assert_eq!(
            check("不要接手供应链看板，最新的主题代号是多少？", one),
            None
        );
        let second = Document {
            title: doc.title,
            evidence: "主题代号 AZ-2",
            concepts: &[],
        };
        assert_eq!(check(q, &[doc, second]), None);
    }

    #[test]
    fn a_unique_explicit_continuation_is_independent_of_ranker_residency() {
        let concepts = ["invoice export".into(), "data export".into()];
        let doc = Document {
            title: "账单",
            evidence: "导出账单",
            concepts: &concepts,
        };
        for query in [
            "Could we pick up the invoice export again",
            "Resume invoice export",
            "please continue the invoice export",
        ] {
            for reranked in [false, true] {
                let result = select(
                    query,
                    std::slice::from_ref(&doc),
                    None,
                    || panic!("exact target"),
                    || {
                        vec![Score {
                            lexical: 6,
                            total: 1.,
                            semantic: Some(0.86),
                            reranked,
                            eligible: true,
                            intersection: false,
                        }]
                    },
                );
                assert_eq!(result.map(|pair| pair.0), Some(0));
            }
        }
        for query in [
            "do not resume invoice export",
            "resume data export",
            "continue export",
            "resume invoice export for another account",
            "pick up invoice export or refund",
        ] {
            assert!(!names_resume_target(query, &doc));
        }
    }

    #[test]
    fn literal_confirmation_requires_an_independent_unshared_decision() {
        let doc = |title, evidence| Document {
            title,
            evidence,
            concepts: &[],
        };
        let ticket = doc("客户工单·申诉", "客户工单·申诉，提交材料后开始复核");
        let other = doc("客户工单·关闭", "客户工单·关闭，客服结束对话");
        let docs = [ticket, other];
        assert!(literal_support("客户工单在提交材料后多久复核", &docs, 0));
        assert!(!literal_support("客户工单什么时候处理", &docs, 0));
        assert!(!literal_support("不是客户工单提交材料的问题", &docs, 0));
        let same = doc("客户工单·登记", "客户工单·登记，提交材料后等待处理");
        let docs = [
            doc("客户工单·申诉", "客户工单·申诉，提交材料后开始复核"),
            same,
        ];
        assert!(!literal_support("客户工单在提交材料后多久复核", &docs, 0));
    }

    #[test]
    fn a_repeated_operation_alone_cannot_override_a_supported_domain() {
        let names = ["工程·审批", "采购·审批", "工程·归档", "采购·验收"];
        let docs = names
            .iter()
            .cycle()
            .take(32)
            .map(|title| Document {
                title,
                concepts: &[],
                evidence: "",
            })
            .collect::<Vec<_>>();
        let q = "Who can approve the purchase?";
        assert!(unsupported_domain(q, &docs, &[0, 1, 2], 1));
        assert!(!unsupported_domain(q, &docs, &[0, 1], 1));
        assert!(!unsupported_domain(q, &docs, &[0, 1, 2, 3], 1));
    }

    #[test]
    fn a_shared_domain_cannot_substitute_another_operation() {
        use crate::task_memory::scope::other_operation;
        let docs = [
            Document {
                title: "场馆预约·取消",
                concepts: &[],
                evidence: "可提前取消申请",
            },
            Document {
                title: "场馆预约·通知",
                concepts: &[],
                evidence: "发送提醒失败时再次尝试",
            },
        ];
        let query = "场馆预约提醒没送到，多久再发";
        assert!(other_operation(query, &docs, &docs[0]));
        assert!(!other_operation(query, &docs, &docs[1]));
        assert!(!other_operation("场馆预约如何取消", &docs, &docs[0]));
    }

    #[test]
    fn a_named_decision_cannot_fall_through_to_a_different_task() {
        let original = Document {
            title: "候鸟售后清单",
            concepts: &[],
            evidence: "候鸟售后清单的代号为Q17",
        };
        let neighbor = Document {
            title: "秋风发货清单",
            concepts: &[],
            evidence: "秋风发货清单使用CSV格式，代号R09",
        };
        let hit = Score {
            intersection: false,
            lexical: 4,
            total: 4.,
            semantic: None,
            eligible: true,
            reranked: false,
        };
        assert_eq!(
            select(
                "候鸟售后清单约定的文件格式是什么？",
                &[neighbor],
                None,
                || panic!("no dense candidates"),
                || vec![hit]
            ),
            None
        );
        assert_eq!(
            select(
                "候鸟售后清单的代号是什么？",
                &[original],
                None,
                || panic!("unique title must skip reranking"),
                || panic!("unique title must skip ranking")
            ),
            Some((0, Reason::NamedField))
        );
        assert_eq!(named_convention("用了两天的东西还能退吗"), None);
    }

    fn choose(priors: [f32; 2], logits: &[f32]) -> Option<usize> {
        let docs: Vec<_> = (0..logits.len())
            .map(|_| Document {
                title: "业务",
                concepts: &[],
                evidence: "规则",
            })
            .collect();
        let scores: Vec<_> = (0..docs.len())
            .map(|i| Score {
                intersection: false,
                lexical: 0,
                semantic: None,
                total: priors.get(i).copied().unwrap_or(0.75),
                reranked: true,
                eligible: false,
            })
            .collect();
        decide(
            "when can I send it back",
            &docs,
            &scores,
            &(0..docs.len()).collect::<Vec<_>>(),
            logits,
        )
    }

    #[test]
    fn disagreement_needs_a_clear_independent_lead() {
        let dense = [0.83, 0.82];
        assert_eq!(choose(dense, &[1., 5., -2., -2., -2.]), Some(1));
        assert_eq!(choose(dense, &[1., 1.7, -2., -2., -2.]), None);
        assert_eq!(choose(dense, &[-7., -2., -7., -8., -8.]), None);
    }

    #[test]
    fn background_and_near_ties_change_confidence() {
        let dense = [0.83, 0.829];
        assert_eq!(choose(dense, &[1., 0., -5., -4., -3.]), Some(0));
        assert_eq!(choose(dense, &[1., 0., -0.3, -0.4, -0.5]), None);
        assert_eq!(choose(dense, &[4., 3.99, -4., -5., -6.]), None);
        assert_eq!(choose(dense, &[1., f32::NAN]), None);
        assert_eq!(choose(dense, &[0.1]), None);
    }

    #[test]
    fn colloquial_language_can_recover_with_two_independent_signals() {
        let logits = [-1., -3., -5., -5., -6.];
        assert_eq!(choose([0.85, 0.82], &logits), Some(0));
        assert_eq!(choose([0.85, 0.849], &logits), None);
        assert_eq!(choose([0.75, 0.72], &logits), None);
        assert!(broad("这个项目有哪些规定"));
        assert!(broad("What are the rules here"));
    }
}
