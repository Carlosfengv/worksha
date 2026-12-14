//! Automatic injection only. Reconcile independent query/passage logits
//! with first-stage evidence, retaining the conservative fallback on failure.
use super::{
    bge,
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
    text.extend(body.trim_start_matches(['，', ',', ' ']).chars().take(240));
    // Include curated aliases only after the evidence, never in outgoing text.
    for alias in doc.concepts {
        text.push(' ');
        text.push_str(alias);
    }
    text
}

pub(super) fn select(raw: &str, docs: &[Document<'_>], scores: &[Score]) -> Option<usize> {
    let query = hybrid::topic(raw);
    if scores.is_empty() || query.is_empty() || broad(&query) {
        return None;
    }
    let fallback = || {
        let i = hybrid::winner(scores)?;
        super::scope::compatible(&query, docs[i].evidence).then_some(i)
    };
    if !scores[0].reranked {
        return fallback();
    }
    let mut pool: Vec<_> = (0..scores.len())
        .filter(|&i| scores[i].total > 0.)
        .collect();
    pool.sort_by(|&a, &b| scores[b].total.total_cmp(&scores[a].total));
    pool.truncate(bge::BATCH);
    let texts: Vec<_> = pool.iter().map(|&i| passage(&docs[i])).collect();
    let Some(logits) = bge::score(&query, &texts) else {
        return fallback();
    };
    let best = decide(&query, docs, scores, &pool, &logits)?;
    let position = pool.iter().position(|&i| i == best)?;
    if !super::scope::compatible(&query, docs[best].evidence) {
        return None;
    }
    super::scope::supported(
        &query,
        docs,
        best,
        logits[position],
        position != 0,
        bge::score,
    )
    .then_some(best)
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
