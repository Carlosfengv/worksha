//! Posting lists are owned by a particular, already-authorized snapshot.
//! Row numbers never escape it. Always project into the current session's
//! candidate set before computing leads or testing for competing matches.
use super::{Hints, hybrid, words};
use std::collections::HashMap;

#[derive(Default)]
pub(in crate::task_memory) struct Index {
    phrases: super::spoken::Phrases,
    terms: HashMap<String, Vec<Posting>>,
    len: usize,
}

struct Posting {
    row: usize,
    subject: bool,
    anchor: bool,
    repeated: bool,
}

pub(in crate::task_memory) struct View<'a> {
    pub index: &'a Index,
    pub slots: Vec<Option<(usize, &'a Hints)>>,
}

#[derive(Default, Clone, Copy)]
struct Hit {
    terms: usize,
    anchor: bool,
    repeated: bool,
}

impl Hit {
    fn score(self) -> usize {
        self.terms.min(4) * 3 + usize::from(self.anchor) + usize::from(self.repeated)
    }
    fn supported(self) -> bool {
        self.terms >= 2 || self.anchor || self.repeated
    }
}

#[derive(Default, Clone, Copy)]
struct Support {
    subject: Hit,
    action: Hit,
    spoken: bool,
}

#[derive(Default)]
pub(in crate::task_memory) struct Matches {
    pub exact: Option<usize>,
    pub ambiguous: bool,
    simple: bool,
    dense_candidate: Option<usize>,
    support: Vec<Support>,
    strongest: usize,
}

impl Index {
    pub fn build<'a>(hints: impl Iterator<Item = Option<&'a Hints>>) -> Self {
        let mut index = Self::default();
        for (row, hint) in hints.enumerate() {
            index.len += 1;
            let Some(h) = hint else { continue };
            index.phrases.add(row, h);
            for (subject, terms) in [(true, &h.subject), (false, &h.action)] {
                for term in terms {
                    index.terms.entry(term.clone()).or_default().push(Posting {
                        row,
                        subject,
                        anchor: if subject {
                            h.primary.contains(term)
                        } else {
                            h.anchors.contains(term)
                        },
                        repeated: h
                            .names
                            .confirmed
                            .as_ref()
                            .is_some_and(|seen| seen.contains(term)),
                    });
                }
            }
        }
        index
    }

    pub fn find(&self, query: &str, slots: &[Option<(usize, &Hints)>]) -> Matches {
        if self.terms.is_empty() || slots.is_empty() {
            return Matches::default();
        }
        let mut hits = vec![Support::default(); self.len];
        for word in words(query) {
            let Some(postings) = self.terms.get(&word) else {
                continue;
            };
            for p in postings {
                let h = &mut hits[p.row];
                let hit = if p.subject {
                    &mut h.subject
                } else {
                    &mut h.action
                };
                hit.terms += 1;
                hit.anchor |= p.anchor;
                hit.repeated |= p.repeated;
            }
        }
        // A complete paraphrase can supply operation evidence, never a
        // business. Don't double count words already matched by the title.
        for row in self.phrases.find(query) {
            hits[row].spoken = true;
            let hit = &mut hits[row].action;
            hit.terms = hit.terms.max(2);
            hit.anchor = true;
        }
        let mut result = Matches {
            support: Vec::with_capacity(slots.len()),
            ..Default::default()
        };
        let mut lead = 0;
        let mut contenders = 0;
        for (i, slot) in slots.iter().enumerate() {
            let pair = slot.map_or(Support::default(), |(row, _)| hits[row]);
            result.support.push(pair);
            let Support {
                subject, action, ..
            } = pair;
            result.strongest = result.strongest.max(subject.terms);
            if subject.terms == 0 || action.terms == 0 {
                continue;
            }
            if subject.supported() && action.supported() {
                contenders += 1;
            }
            let score = subject.score() + action.score();
            if score > lead {
                lead = score;
                result.exact = Some(i);
            } else if score == lead {
                result.exact = None;
            }
        }
        let lower = query.to_ascii_lowercase();
        let alternatives = lower
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|w| matches!(w, "or" | "versus" | "vs"))
            || lower.contains("还是");
        let excluded = lower
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|w| matches!(w, "not" | "except" | "instead" | "excluding"))
            || ["不是", "排除", "不要", "除了"]
                .iter()
                .any(|s| lower.contains(s));
        result.ambiguous = alternatives && contenders > 1;
        result.simple = !alternatives && !excluded;
        // The independently ranked E5 winner can settle a weak domain cue
        // when it also identifies the operation. Never promote scores before
        // checking this agreement.
        result.dense_candidate = result.exact.filter(|&i| {
            let Support {
                subject: s,
                action: a,
                ..
            } = result.support[i];
            !alternatives
                && !excluded
                && s.terms == result.strongest
                && s.supported()
                && a.supported()
                && s.terms + a.terms >= 3
                && result.support.iter().all(|p| p.action.terms <= a.terms)
        });
        result.exact = result.exact.filter(|&i| {
            let Support {
                subject: s,
                action: a,
                ..
            } = result.support[i];
            // A single business term must be canonical and independently
            // repeated. A single action then needs the same corroboration.
            let business = s.terms >= 2 && (s.anchor || s.repeated)
                || (s.repeated && s.anchor && (a.terms >= 2 || (a.anchor && a.repeated)));
            !alternatives
                && !excluded
                && business
                && a.supported()
                && s.terms == result.strongest
                && result.support.iter().enumerate().all(|(j, other)| {
                    if i == j {
                        return true;
                    }
                    let ds = other.subject;
                    let da = other.action;
                    if ds.score() > s.score() || da.score() > a.score() {
                        return false;
                    }
                    // A shared word can be canonical in just one of two
                    // operations. Its position is not a tie-breaker.
                    if ds.terms == s.terms && da.terms == a.terms {
                        return false;
                    }
                    ds.score() < s.score() || da.score() < a.score()
                })
        });
        result
    }
}

impl Matches {
    pub fn spoken(&self, i: usize) -> bool {
        self.simple
            && self
                .support
                .get(i)
                .is_some_and(|s| s.spoken && s.subject.supported())
    }

    // Semantic groups alone cannot establish a business. Require an
    // independent domain cue and don't bypass a stronger competing operation.
    pub fn corroborates(&self, i: usize) -> bool {
        self.simple
            && self.support.get(i).is_some_and(|p| {
                let s = p.subject;
                let a = p.action;
                s.terms == self.strongest
                    && s.supported()
                    && (a.terms > 0 || (s.terms >= 2 && s.anchor))
                    && !self
                        .support
                        .iter()
                        .any(|other| other.action.terms > a.terms && other.action.supported())
            })
    }

    pub fn agrees(&self, i: usize) -> bool {
        self.dense_candidate == Some(i)
    }
    pub fn conflicts(&self, i: usize) -> bool {
        self.strongest >= 2 && self.support.get(i).is_some_and(|p| p.subject.terms == 0)
    }
    pub fn promote(&self, scores: &mut [hybrid::Score]) {
        for (i, (score, pair)) in scores.iter_mut().zip(&self.support).enumerate() {
            let s = pair.subject.terms;
            let a = pair.action;
            if s == 0 {
                continue;
            }
            if score.total > 0. {
                score.total += 0.004 * s.min(3) as f32
                    + 0.006 * (a.terms + usize::from(a.anchor)).min(2) as f32;
                if score.intersection && self.corroborates(i) {
                    score.total += 0.009;
                }
            } else if a.terms > 0
                && let Some(dense) = score.semantic
            {
                score.total = dense + 0.01;
            }
        }
    }
}
