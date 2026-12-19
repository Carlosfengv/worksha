//! Per-grant, content-addressed E5 index. New turns can use the existing
//! lexical/native ranker while Core ML is initializing or the library changes.
use super::{
    e5,
    hybrid::{Document, Features, Score},
    store::MAX_TASKS,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, Weak},
    time::Instant,
};

pub(super) type Key = [u8; 32];

mod disk;
mod facets;

pub(super) fn key(doc: &Document<'_>) -> Key {
    Passage::new(doc).key()
}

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
    disk: Option<Arc<disk::Cache>>,
    restoring: bool,
    ready: HashMap<Key, Arc<Record>>,
    pending: HashMap<Key, Arc<Passage>>,
    running: bool,
}

impl State {
    fn retain(&mut self, live: &HashSet<Key>) {
        self.ready.retain(|k, _| live.contains(k));
        // The worker leaves its entry in pending while it encodes. Removing
        // it here also cancels publication of a now-obsolete in-flight result.
        self.pending.retain(|k, _| live.contains(k));
    }
    fn finish(&mut self, key: Key, record: Record) {
        if self.pending.remove(&key).is_some() {
            self.ready.insert(key, Arc::new(record));
        }
    }
}

impl Index {
    // Only a complete, freshly authorized snapshot may evict missing keys.
    // One query can suppress its own excerpts or see a subset of the library.
    pub fn sync(
        self: &Arc<Self>,
        writer: &local_agent_core::StoreWriter,
        snapshot: &super::resident::Snapshot,
        docs: &[Document<'_>],
        features: &[&Features],
        models: &super::Models,
    ) {
        let cache = Arc::new(disk::Cache::new(writer, snapshot));
        let (previous, ready) = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            state.retain(&features.iter().map(|f| f.key).collect());
            state.restoring = true;
            (state.disk.replace(cache.clone()), state.ready.clone())
        };
        // SQLite and checksum work run only on the prewarm worker. A
        // concurrent query falls back rather than starting a duplicate build.
        let restored = cache.restore(previous.as_deref(), &ready);
        if let Ok(mut state) = self.state.lock() {
            for (key, record) in restored {
                state.pending.remove(&key);
                state.ready.insert(key, record);
            }
            state.restoring = false;
            // A restored index can stay on standby. Only missing vectors
            // need the encoder before the next actual search.
            if features.iter().any(|f| !state.ready.contains_key(&f.key)) {
                models.request(false);
            }
            self.enqueue(&mut state, docs, features);
        }
    }

    fn enqueue(self: &Arc<Self>, state: &mut State, docs: &[Document<'_>], features: &[&Features]) {
        if !e5::ready() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        // The second bank allows transient session-specific views. On
        // overflow keep matches for this view instead of clearing the index.
        if state.pending.len() + state.ready.len() >= 2 * MAX_TASKS {
            state.retain(&features.iter().map(|f| f.key).collect());
        }
        for (doc, f) in docs.iter().zip(features) {
            if state.pending.len() + state.ready.len() >= 2 * MAX_TASKS {
                break;
            }
            if !state.ready.contains_key(&f.key) {
                state
                    .pending
                    .entry(f.key)
                    .or_insert_with(|| Arc::new(Passage::new(doc)));
            }
        }
        if !state.running && !state.pending.is_empty() {
            state.running = true;
            let weak = Arc::downgrade(self);
            runtime.spawn_blocking(move || Self::build(weak));
        }
    }

    fn records(
        self: &Arc<Self>,
        docs: &[Document<'_>],
        features: &[&Features],
    ) -> Option<Vec<Arc<Record>>> {
        if docs.is_empty() || docs.len() > MAX_TASKS || docs.len() != features.len() {
            return None;
        }
        let mut state = self.state.try_lock().ok()?;
        let records = features
            .iter()
            .map(|f| state.ready.get(&f.key).cloned())
            .collect::<Option<Vec<_>>>();
        if records.is_none() && !state.restoring {
            self.enqueue(&mut state, docs, features);
        }
        records
    }

    fn build(weak: Weak<Self>) {
        while let Some(index) = weak.upgrade() {
            let Ok(mut state) = index.state.lock() else {
                return;
            };
            let Some((&key, passage)) = state.pending.iter().next() else {
                state.running = false;
                return;
            };
            let passage = passage.clone();
            drop(state);
            let record = passage.encode();
            let Ok(mut state) = index.state.lock() else {
                return;
            };
            let Some(record) = record else {
                state.pending.clear();
                state.running = false;
                return;
            };
            state.finish(key, record);
            if let (Some(cache), Some(record)) =
                (state.disk.clone(), state.ready.get(&key).cloned())
            {
                drop(state);
                cache.publish(&key, &record);
            }
        }
    }

    pub fn rank(
        self: &Arc<Self>,
        query: &str,
        docs: &[Document<'_>],
        features: &[&Features],
        lexical: &[usize],
        until: Instant,
    ) -> Option<Vec<Score>> {
        let records = self.records(docs, features)?;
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

// A colloquial query can match the action on one card and the business
// subject on another. Compare support from *other* titles on each axis,
// so the same strong passage cannot supply both votes by itself.
fn corroboration(docs: &[Document<'_>], dense: &[f32]) -> Vec<f32> {
    let mut subjects = HashMap::new();
    let mut actions = HashMap::new();
    let mut names = Vec::with_capacity(docs.len());
    for (doc, &value) in docs.iter().zip(dense) {
        let facets = super::scope::facets(doc.title);
        if let Some((subject, action)) = facets {
            for group in [
                subjects.entry(subject).or_insert([f32::NEG_INFINITY; 3]),
                actions.entry(action).or_insert([f32::NEG_INFINITY; 3]),
            ] {
                if value > group[2] {
                    group[2] = value;
                    group.sort_unstable_by(|a, b| b.total_cmp(a));
                }
            }
        }
        names.push(facets);
    }
    let peer = |group: [f32; 3], own: f32| {
        // Require at least two peers on either side of an intersection.
        if !group[2].is_finite() {
            return None;
        }
        Some((group[0] + group[1] + group[2] - own.max(group[2])) * 0.5)
    };
    let support = |i: usize| {
        let (s, a) = names[i]?;
        Some((peer(subjects[s], dense[i])? + peer(actions[a], dense[i])?) * 0.5)
    };
    let mean = dense.iter().sum::<f32>() / dense.len().max(1) as f32;
    (0..docs.len())
        .map(|i| support(i).map_or(0., |score| ((score - mean) * 0.25).clamp(0., 0.01)))
        .collect()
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
    let english = !chinese(query);
    let votes = if english && docs.len() >= 32 {
        corroboration(docs, &dense)
    } else {
        vec![0.; docs.len()]
    };
    let mut intersection = None;
    let mut order: Vec<_> = (0..records.len()).collect();
    order.sort_unstable_by(|&a, &b| dense[b].total_cmp(&dense[a]));
    let mut pool = order.iter().take(16).copied().collect::<Vec<_>>();
    if english && docs.len() >= 32 {
        // Rescue candidates hidden by a repeated phrase in the excerpt.
        // Only inject after the independent cross-encoder and scope tests.
        let business: Vec<_> = records
            .iter()
            .enumerate()
            .map(|(i, r)| 0.55 * dense[i] + 0.45 * cosine(vector, &r.title))
            .collect();
        let intent: Vec<_> = records
            .iter()
            .zip(&dense)
            .map(|(r, &d)| {
                r.focus[0]
                    .as_ref()
                    .or(r.focus[1].as_ref())
                    .map_or(d, |f| 0.5 * d + 0.5 * cosine(vector, f))
            })
            .collect();
        intersection = facets::intersection(docs, &business, &intent);
        pool.extend(intersection);
        let combined = business
            .iter()
            .zip(&votes)
            .map(|(b, v)| b + v)
            .collect::<Vec<_>>();
        let mut by_title = order.clone();
        // Equal combined scores keep dense order. An arbitrary tie must
        // not displace a passage or introduce an extra contender.
        by_title.sort_by(|&a, &b| combined[b].total_cmp(&combined[a]));
        pool.extend_from_slice(&by_title[..6]);
    }
    order.sort_by_key(|&i| std::cmp::Reverse(lexical[i]));
    pool.extend(order.into_iter().take(8).filter(|&i| lexical[i] > 0));
    pool.sort_unstable();
    pool.dedup();
    let mut scores: Vec<_> = dense
        .iter()
        .enumerate()
        .map(|(i, &d)| Score {
            intersection: intersection == Some(i),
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
        scores[i].total = semantic + 0.0015 * exact + votes[i];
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
    fn an_isolated_winner_cannot_vote_for_both_facets() {
        let docs = [
            doc("出勤·排班", ""),
            doc("出勤·记录", ""),
            doc("出勤·请假", ""),
            doc("商店·排班", ""),
            doc("销售·排班", ""),
            doc("天气", ""),
        ];
        let only_one = corroboration(&docs, &[0.91, 0.75, 0.75, 0.75, 0.75, 0.75]);
        assert_eq!(only_one[0], 0.);
        let supported = corroboration(&docs, &[0.81, 0.91, 0.89, 0.88, 0.92, 0.77]);
        assert!(supported[0] > 0.);
        assert_eq!(supported[5], 0.);
    }

    #[test]
    fn a_thousand_records_survive_one_edit_and_one_in_flight_deletion() {
        let mut state = State::default();
        let keys: Vec<Key> = (0..MAX_TASKS)
            .map(|i| Sha256::digest(i.to_le_bytes()).into())
            .collect();
        let passage = Arc::new(Passage::new(&doc("读者卡", "30 天")));
        for &k in &keys {
            state.pending.insert(k, passage.clone());
            state.finish(k, Arc::into_inner(record(0.6, 0.7)).unwrap());
        }
        assert_eq!(state.ready.len(), MAX_TASKS);
        let unchanged = state.ready[&keys[1]].clone();
        let edited = key(&doc("读者卡", "35 天"));
        let removed = key(&doc("读者卡", "36 天"));
        state.pending.insert(removed, passage);
        let mut live: HashSet<_> = keys[1..].iter().copied().collect();
        live.insert(edited);
        state.retain(&live);
        state.finish(removed, Arc::into_inner(record(0.4, 0.5)).unwrap());
        assert!(!state.ready.contains_key(&removed));
        assert!(!state.ready.contains_key(&keys[0]));
        assert_eq!(
            live.iter()
                .filter(|k| !state.ready.contains_key(*k))
                .count(),
            1
        );
        assert!(Arc::ptr_eq(&unchanged, &state.ready[&keys[1]]));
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
        let original = Features::new(&stored);
        assert_eq!(index.records(&[stored], &[&original]).unwrap().len(), 1);
        let edited = doc("设备维护", "每两个月维护");
        let next = Features::new(&edited);
        assert!(index.records(&[edited], &[&next]).is_none());
        if !e5::ready() {
            let state = index.state.lock().unwrap();
            assert!(state.pending.is_empty() && !state.running);
        }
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
