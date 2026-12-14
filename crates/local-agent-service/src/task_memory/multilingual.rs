//! Per-grant, content-addressed E5 index. New turns can use the existing
//! lexical/native ranker while Core ML is initializing or the library changes.
use super::{
    e5,
    hybrid::{Document, Score},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::Instant,
};

type Key = [u8; 32];

struct Passage {
    title: String,
    text: String,
    // Manual excerpts have an independent intent. Automatic tasks have
    // translated aliases, which should not drown out each other.
    focus: [String; 2],
}

pub(super) fn chinese(s: &str) -> bool {
    s.chars().any(|c| ('一'..='鿿').contains(&c))
}

pub(super) fn without_identifier(body: &str) -> &str {
    body.rsplit_once([',', '，', ';', '；', '\n'])
        .filter(|(_, suffix)| {
            let label = suffix.trim_start().to_ascii_lowercase();
            ["代号", "业务代号", "编号", "policy id", "id "]
                .iter()
                .any(|s| label.starts_with(s))
                && label.chars().any(|c| c.is_ascii_digit())
        })
        .map_or(body, |(head, _)| head)
}

impl Passage {
    fn new(doc: &Document<'_>) -> Self {
        let title = doc.title.to_owned();
        let mut focus = [String::new(), String::new()];
        let text = if doc.concepts.is_empty() {
            let raw = doc.evidence.trim().chars().take(320).collect::<String>();
            // Index opaque identifiers lexically, without letting them shift
            // the semantic representation. Keep them in the actual evidence.
            let body = raw
                .strip_prefix(&title)
                .unwrap_or(&raw)
                .trim_matches(|c: char| c.is_whitespace() || ",，：:。".contains(c));
            let body = without_identifier(body);
            if !body.is_empty() {
                focus[usize::from(chinese(body))] = body.to_owned();
                format!("{title}，{body}")
            } else {
                title.clone()
            }
        } else {
            for alias in doc.concepts {
                let view = &mut focus[usize::from(chinese(alias))];
                if !view.is_empty() {
                    view.push(' ');
                }
                view.push_str(alias);
            }
            format!("{title} {}", doc.concepts.join(" "))
        };
        Self { title, text, focus }
    }

    fn key(&self) -> Key {
        let mut hash = Sha256::new();
        for input in [&self.title, &self.text, &self.focus[0], &self.focus[1]] {
            hash.update(input.len().to_le_bytes());
            hash.update(input.as_bytes());
        }
        hash.finalize().into()
    }

    fn encode(&self) -> Option<Record> {
        let title = e5::embed(&self.title, false)?;
        let text = if self.text == self.title {
            title.clone()
        } else {
            e5::embed(&self.text, false)?
        };
        let mut focus = [None, None];
        for (slot, s) in focus.iter_mut().zip(&self.focus) {
            if !s.is_empty() && s != &self.title {
                *slot = Some(e5::embed(s, false)?);
            }
        }
        Some(Record { title, text, focus })
    }
}

struct Record {
    title: Vec<f32>,
    text: Vec<f32>,
    focus: [Option<Vec<f32>>; 2],
}

#[derive(Default)]
pub(super) struct Index {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    ready: HashMap<Key, Arc<Record>>,
    pending: HashMap<Key, Passage>,
    running: bool,
    disabled: bool,
}

impl Index {
    // Only hashes and vectors survive processing. Coalesce work across
    // requests and never hold a project or DB lock during inference.
    fn records(self: &Arc<Self>, docs: &[Document<'_>]) -> Option<Vec<Arc<Record>>> {
        if docs.is_empty() || docs.len() > 500 {
            return None;
        }
        let mut state = self.state.try_lock().ok()?;
        if state.disabled {
            return None;
        }
        let mut result = Vec::with_capacity(docs.len());
        for doc in docs {
            let passage = Passage::new(doc);
            let key = passage.key();
            if let Some(record) = state.ready.get(&key) {
                result.push(record.clone());
            } else if state.pending.len() < 500 {
                state.pending.entry(key).or_insert(passage);
            }
        }
        if !state.running && !state.pending.is_empty() {
            let runtime = tokio::runtime::Handle::try_current().ok()?;
            state.running = true;
            let weak = Arc::downgrade(self);
            runtime.spawn_blocking(move || Self::build(weak));
        }
        (result.len() == docs.len()).then_some(result)
    }

    pub fn prepare(self: &Arc<Self>, docs: &[Document<'_>]) {
        let _ = self.records(docs);
    }

    fn build(weak: Weak<Self>) {
        if !e5::start() {
            if let Some(index) = weak.upgrade()
                && let Ok(mut state) = index.state.lock()
            {
                state.disabled = true;
                state.pending.clear();
                state.running = false;
            }
            return;
        }
        super::bge::warm();
        while let Some(index) = weak.upgrade() {
            let Ok(mut state) = index.state.lock() else {
                return;
            };
            let Some(&key) = state.pending.keys().next() else {
                state.running = false;
                return;
            };
            let Some(passage) = state.pending.remove(&key) else {
                return;
            };
            drop(state);
            let record = passage.encode();
            let Ok(mut state) = index.state.lock() else {
                return;
            };
            state.pending.remove(&key);
            let Some(record) = record else {
                state.pending.clear();
                state.running = false;
                return;
            };
            if state.ready.len() >= 1024 {
                state.ready.clear();
            }
            state.ready.insert(key, Arc::new(record));
        }
    }

    pub fn rank(
        self: &Arc<Self>,
        query: &str,
        docs: &[Document<'_>],
        lexical: &[usize],
        until: Instant,
    ) -> Option<Vec<Score>> {
        let records = self.records(docs)?;
        if Instant::now() >= until {
            return None;
        }
        let vector = e5::embed(query, true)?;
        let scores = rerank(query, &vector, &records, lexical, docs);
        (Instant::now() < until).then_some(scores)
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

// Retrieve by passage and by keyword independently. The second pass uses
// the task name as a separate view of the domain. Do not let a repeated
// keyword or a long quote dominate both stages.
fn rerank(
    query: &str,
    vector: &[f32],
    records: &[Arc<Record>],
    lexical: &[usize],
    docs: &[Document<'_>],
) -> Vec<Score> {
    let dense: Vec<_> = records.iter().map(|r| cosine(vector, &r.text)).collect();
    let mut order: Vec<_> = (0..records.len()).collect();
    order.sort_unstable_by(|&a, &b| dense[b].total_cmp(&dense[a]));
    let mut pool = order.iter().take(16).copied().collect::<Vec<_>>();
    order.sort_by_key(|&i| std::cmp::Reverse(lexical[i]));
    pool.extend(order.into_iter().take(8).filter(|&i| lexical[i] > 0));
    pool.sort_unstable();
    pool.dedup();
    let mut scores: Vec<_> = dense
        .iter()
        .enumerate()
        .map(|(i, &d)| Score {
            lexical: lexical[i],
            semantic: Some(d),
            total: 0.,
            reranked: true,
            eligible: true,
        })
        .collect();
    let language = usize::from(chinese(query));
    for &i in &pool {
        let record = &records[i];
        let title = cosine(vector, &record.title);
        let focus = record.focus[language]
            .as_ref()
            .or(record.focus[1 - language].as_ref());
        let semantic = match focus {
            Some(detail) => 0.20 * title + 0.40 * dense[i] + 0.40 * cosine(vector, detail),
            None => 0.38 * title + 0.62 * dense[i],
        };
        let exact = lexical[i].min(5) as f32;
        scores[i].total = semantic + 0.0015 * exact;
        scores[i].semantic = Some(semantic);
    }
    let Some(&best) = pool
        .iter()
        .max_by(|&&a, &&b| scores[a].total.total_cmp(&scores[b].total))
    else {
        return scores;
    };
    let mean = dense.iter().sum::<f32>() / dense.len() as f32;
    let std = (dense.iter().map(|d| (d - mean).powi(2)).sum::<f32>() / dense.len() as f32).sqrt();
    let floor = if chinese(query) { 0.85 } else { 0.79 };
    let weak = lexical[best] < 2;
    let ambiguous = shared_subject(query, docs, best) || incidental_title(query, &docs[best]);
    let low_signal = weak
        && (scores[best].total < floor || (dense.len() >= 32 && dense[best] < mean + 3.1 * std));
    if low_signal || ambiguous {
        // Keep the ordering for explicit search but veto automatic disclosure.
        scores[best].eligible = false;
    }
    scores
}

// A long question mentioning just one noun from a compound name can
// concern a different action on the same object. Look for corroborating
// words in the actual excerpt or translations before disclosing it.
pub(super) fn incidental_title(query: &str, doc: &Document<'_>) -> bool {
    if chinese(query) {
        return false;
    }
    let mut words = super::retrieval::query_terms(query);
    words.retain(|w| {
        !super::retrieval::generic(w)
            && !matches!(
                w.as_str(),
                "how"
                    | "long"
                    | "what"
                    | "have"
                    | "got"
                    | "after"
                    | "would"
                    | "could"
                    | "before"
                    | "when"
                    | "want"
                    | "about"
            )
    });
    if words.len() < 3 {
        return false;
    }
    let title = super::retrieval::terms(doc.title);
    let rest = super::retrieval::terms(&format!("{} {}", doc.concepts.join(" "), doc.evidence));
    // Preserve an explicit product name in a multi-part request. Do not
    // silently transfer a similarly worded policy from another product.
    if query
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| {
            token.len() >= 4
                && token.bytes().skip(1).any(|b| b.is_ascii_uppercase())
                && token.bytes().any(|b| b.is_ascii_lowercase())
                && !title.contains(&token.to_ascii_lowercase())
                && !rest.contains(&token.to_ascii_lowercase())
        })
    {
        return true;
    }
    let mut hits = words
        .iter()
        .filter(|w| title.contains(*w) || rest.contains(*w));
    let Some(word) = hits.next() else {
        return false;
    };
    hits.next().is_none()
        && ((title.len() > 1 && title.contains(word)) || doc.concepts.iter().any(|c| c == word))
}

pub(super) fn shared_subject(query: &str, docs: &[Document<'_>], best: usize) -> bool {
    let subject = docs[best]
        .title
        .split(['·', '/', '：', ':'])
        .next()
        .unwrap_or_default()
        .trim();
    if subject.chars().count() < 2 || !query.contains(subject) {
        return false;
    }
    let tail = query.replace(subject, "");
    let terms = super::retrieval::query_terms(&tail);
    let mut siblings = 0;
    for d in docs.iter().filter(|d| d.title.starts_with(subject)) {
        let words = super::retrieval::terms(&d.title[subject.len()..]);
        if !terms.is_disjoint(&words) {
            return false;
        }
        siblings += 1;
    }
    siblings > 1 && tail.chars().count() <= 8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_memory::hybrid::winner;

    fn doc<'a>(title: &'a str, text: &'a str) -> Document<'a> {
        Document {
            title,
            concepts: &[],
            evidence: text,
        }
    }

    fn record(title: f32, text: f32) -> Arc<Record> {
        Arc::new(Record {
            title: vec![title, (1. - title * title).sqrt()],
            text: vec![text, (1. - text * text).sqrt()],
            focus: [None, None],
        })
    }

    #[test]
    fn intent_excludes_opaque_ids_and_separates_alias_languages() {
        let p = Passage::new(&doc("仓库", "仓库，收货登记，编号XY123"));
        assert_eq!(p.text, "仓库，收货登记");
        assert_eq!(p.focus[1], "收货登记");
        let tags = ["receiving".into(), "登记".into(), "check in".into()];
        let automatic = Document {
            title: "仓库",
            concepts: &tags,
            evidence: "编号XY123",
        };
        let p = Passage::new(&automatic);
        assert_eq!(p.focus, ["receiving check in", "登记"]);
        assert!(!p.text.contains("XY123"));
    }

    #[test]
    fn a_shared_noun_or_different_product_does_not_establish_intent() {
        let d = doc("Gallery photo backup", "offsite originals");
        assert!(incidental_title(
            "I trashed a photo by mistake and need to undo it",
            &d
        ));
        assert!(incidental_title(
            "Can BlueBox backup my photo originals",
            &d
        ));
        assert!(!incidental_title(
            "Can Gallery backup my photo originals",
            &d
        ));
    }

    #[test]
    fn text_and_alias_changes_prevent_reuse_of_obsolete_vectors() {
        let stored = doc("设备维护", "每三个月维护");
        let old = Passage::new(&stored).key();
        let index = Arc::new(Index::default());
        index
            .state
            .lock()
            .unwrap()
            .ready
            .insert(old, record(0.9, 0.9));
        assert_eq!(index.records(&[stored]).unwrap().len(), 1);
        assert!(index.records(&[doc("设备维护", "每两个月维护")]).is_none());
        let aliases = ["device service".to_string()];
        let named = Document {
            title: "设备维护",
            concepts: &aliases,
            evidence: "",
        };
        assert_ne!(old, Passage::new(&named).key());
    }

    #[test]
    fn domain_can_reverse_a_misleading_passage_in_a_large_library() {
        let mut records = vec![record(0.64, 0.65); 300];
        let mut docs: Vec<_> = (0..300).map(|_| doc("说明", "")).collect();
        records[0] = record(0.65, 0.94);
        docs[0] = doc("预订取消", "");
        records[299] = record(0.96, 0.91);
        docs[299] = doc("更换尺码", "");
        let s = rerank(
            "these shoes are too small",
            &[1., 0.],
            &records,
            &[0; 300],
            &docs,
        );
        assert_eq!(winner(&s), Some(299));
        assert_eq!(s.iter().filter(|x| x.total > 0.).count(), 16);
        records.swap(0, 299);
        docs.swap(0, 299);
        assert_eq!(
            winner(&rerank(
                "these shoes are too small",
                &[1., 0.],
                &records,
                &[0; 300],
                &docs
            )),
            Some(0)
        );
    }

    #[test]
    fn short_shared_domain_and_uncertain_leads_abstain() {
        let docs = [doc("出行·退票", ""), doc("出行·改签", "")];
        let rank = |q, b| {
            rerank(
                q,
                &[1., 0.],
                &[record(0.95, 0.95), record(b, b)],
                &[3, 3],
                &docs,
            )
        };
        assert_eq!(winner(&rank("出行的规则", 0.82)), None);
        assert_eq!(winner(&rank("出行退票", 0.82)), Some(0));
        assert_eq!(winner(&rank("出行退票", 0.949)), None);
        assert_eq!(
            winner(&rerank(
                "different business",
                &[1., 0.],
                &[record(0.62, 0.72), record(0.5, 0.6)],
                &[0, 0],
                &docs
            )),
            None
        );
    }
}
