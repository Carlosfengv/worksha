//! Local sentence vectors supplement lexical retrieval. A document is made
//! only from the task metadata and the excerpts eligible for this request.
use super::{multilingual, retrieval};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(super) struct Document<'a> {
    pub title: &'a str,
    pub concepts: &'a [String],
    pub evidence: &'a str,
}

#[derive(Default)]
pub(super) struct Index {
    // Per project grant, keyed by language and exact text, never by mutable
    // task ID. No user queries, strings, or model vectors are written to disk.
    vectors: Mutex<Cache>,
    pub multilingual: std::sync::Arc<super::multilingual::Index>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Score {
    pub intersection: bool,
    pub lexical: usize,
    pub semantic: Option<f32>,
    pub total: f32,
    pub reranked: bool,
    pub eligible: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Language {
    English,
    Chinese,
}

impl Language {
    fn detect(text: &str) -> Self {
        if text.chars().any(|c| ('一'..='鿿').contains(&c)) {
            Self::Chinese
        } else {
            Self::English
        }
    }

    // The native models use different spaces and have very different
    // background cosine levels. Never compare their raw vectors or cosines.
    fn confidence(self, cosine: f32) -> f32 {
        let (floor, width) = match self {
            Self::Chinese => (0.945, 0.045),
            Self::English => (0.375, 0.32),
        };
        ((cosine - floor) / width).clamp(0., 1.2)
    }
}

#[cfg(target_os = "macos")]
fn encode(text: &str, language: Language) -> Option<Vec<f32>> {
    unsafe extern "C" {
        fn worksha_sentence_vector(
            chinese: bool,
            text: *const u8,
            size: usize,
            out: *mut f32,
            capacity: usize,
        ) -> usize;
    }
    let mut output = vec![0.0; 2048];
    // SAFETY: both slices live through this synchronous call. The bridge checks
    // the model dimension against capacity before writing and retains neither.
    let count = unsafe {
        worksha_sentence_vector(
            language == Language::Chinese,
            text.as_ptr(),
            text.len(),
            output.as_mut_ptr(),
            output.len(),
        )
    };
    if count == 0 || count > output.len() {
        return None;
    }
    output.truncate(count);
    normalize(output)
}

#[cfg(not(target_os = "macos"))]
fn encode(_: &str, _: Language) -> Option<Vec<f32>> {
    None
}

#[cfg(any(test, target_os = "macos"))]
pub(super) fn normalize(mut v: Vec<f32>) -> Option<Vec<f32>> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !norm.is_finite() || norm < f32::EPSILON {
        return None;
    }
    for x in &mut v {
        *x /= norm;
    }
    Some(v)
}

pub(super) fn topic(text: &str) -> String {
    // Trailing response-format instructions should not make otherwise
    // unrelated questions look similar.
    let head = text.trim_matches(['"', '“', '”', ' ', '\n']);
    let s = head
        .rsplit_once(['?', '？'])
        .and_then(|(question, tail)| {
            let tail = tail.trim_start().to_ascii_lowercase();
            // A bare sequence of questions is user content, punctuation
            // included. Strip only an actual trailing format instruction.
            let format = (tail.is_empty() && !question.contains(['?', '？']))
                || [
                    "only ",
                    "give only ",
                    "write ",
                    "if ",
                    "reply ",
                    "answer ",
                    "just ",
                    "按记录",
                    "仅按",
                    "仅依据",
                    "仅根据",
                    "只说",
                    "仅回",
                    "只回",
                    "只列",
                    "只按",
                    "请只",
                    "不明确",
                ]
                .iter()
                .any(|prefix| tail.starts_with(prefix));
            (format && question.chars().count() >= 4).then_some(question)
        })
        .unwrap_or(head);
    s.chars().take(240).collect()
}

// Standardize conversational framing only for model input. Word boundaries
// and original case matter for product names. Never rewrite the wire,
// lexical evidence, negation or the conditions used by disclosure checks.
pub(super) fn spoken(text: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if multilingual::chinese(text) || !text.contains(' ') {
        return Cow::Borrowed(text);
    }
    let ascii = text.replace('’', "'");
    let mut body = ascii.as_str();
    for opener in [
        "could you tell me ",
        "can you remind me ",
        "do you happen to know ",
        "i was wondering ",
        "quick question, ",
        "hey, ",
    ] {
        if let Some(rest) = body.get(opener.len()..)
            && body[..opener.len()].eq_ignore_ascii_case(opener)
            && rest.split_whitespace().count() >= 3
        {
            body = rest;
        }
    }
    let mut out = String::with_capacity(body.len());
    let words = body.split_whitespace().collect::<Vec<_>>();
    let mut i = 0;
    while i < words.len() {
        let token = words[i];
        if i > 0 {
            out.push(' ');
        }
        let pair = words
            .get(i + 1)
            .map(|&next| (token.to_ascii_lowercase(), next.to_ascii_lowercase()));
        let phrase = pair
            .as_ref()
            .and_then(|(a, b)| match (a.as_str(), b.as_str()) {
                ("call", "off") | ("called", "off") => Some("cancel"),
                ("try", "again") => Some("retry"),
                ("runs", "out") => Some("expires"),
                ("look", "up") => Some("retrieve"),
                _ => None,
            });
        if let Some(replacement) = phrase {
            out.push_str(replacement);
            i += 2;
            continue;
        }
        let word = token.to_ascii_lowercase();
        out.push_str(match word.as_str() {
            "i'm" => "I am",
            "i've" => "I have",
            "we're" => "we are",
            "we've" => "we have",
            "what's" => "what is",
            "when's" => "when is",
            "how's" => "how is",
            "can't" => "cannot",
            "won't" => "will not",
            "isn't" => "is not",
            "doesn't" => "does not",
            "didn't" => "did not",
            "don't" => "do not",
            "gonna" => "going to",
            "wanna" => "want to",
            "till" => "until",
            "asap" => "as soon as possible",
            _ => token,
        });
        i += 1;
    }
    if out == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(out)
    }
}

impl Document<'_> {
    fn passages(&self, lang: Language) -> Vec<String> {
        let mut texts = Vec::new();
        let mut names: Vec<_> = self
            .concepts
            .iter()
            .map(String::as_str)
            .filter(|a| Language::detect(a) == lang)
            .collect();
        if Language::detect(self.title) == lang && !self.title.is_empty() {
            names.push(self.title);
        }
        if !names.is_empty() {
            texts.push(names.join(" ").chars().take(240).collect());
            // Keep the two most descriptive utterances separate. Averaging
            // them with abbreviations dilutes the meaning of short queries.
            names.sort_by_key(|s| std::cmp::Reverse(s.len()));
            for phrase in names.into_iter().take(2) {
                if texts[0] != phrase {
                    texts.push(phrase.to_owned());
                }
            }
        }
        if Language::detect(self.evidence) == lang && !self.evidence.trim().is_empty() {
            texts.push(self.evidence.chars().take(240).collect());
        }
        texts
    }
}

type Cache = HashMap<[u8; 32], Vec<f32>>;

fn cached<'a>(vectors: &'a mut Cache, lang: Language, passage: &str) -> Option<&'a [f32]> {
    let key: [u8; 32] = Sha256::new()
        .chain_update([lang as u8])
        .chain_update(passage.as_bytes())
        .finalize()
        .into();
    if vectors.len() >= 1024 {
        vectors.clear();
    }
    Some(match vectors.entry(key) {
        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::hash_map::Entry::Vacant(e) => e.insert(encode(passage, lang)?),
    })
}

// A shared project name should not decide between two of its tasks.
// Compute document frequency on the *eligible* set only. In particular, a
// label repeated across translations within one task counts just once.
pub(super) struct Features {
    pub words: retrieval::Words,
    pub key: multilingual::Key,
}
impl Features {
    pub fn new(doc: &Document<'_>) -> Self {
        Self {
            words: retrieval::Words::new(doc.title, doc.concepts, doc.evidence),
            key: multilingual::key(doc),
        }
    }
}

fn lexical_scores(
    terms: &HashSet<String>,
    docs: &[Document<'_>],
    features: &[&Features],
) -> Vec<usize> {
    let mut seen = HashSet::new();
    let mut shared = HashSet::new();
    let mut hits = Vec::new();
    for f in features {
        let words = &f.words.subject;
        let mut overlap = Vec::new();
        for word in terms.intersection(words) {
            if retrieval::generic(word) {
                continue;
            }
            if !seen.insert(word.clone()) {
                shared.insert(word.clone());
            }
            overlap.push(word.clone());
        }
        hits.push(overlap);
    }
    let distinct = terms.difference(&shared).cloned().collect();
    docs.iter()
        .zip(features)
        .zip(hits)
        .map(|((doc, f), words)| {
            let unique = words.iter().filter(|w| !shared.contains(*w)).count();
            if !words.is_empty() && unique == 0 {
                // Keep an independent match in the user's actual decision.
                return f.words.literal(&distinct);
            }
            // A single word buried in a longer alias ("refund" in two
            // unrelated policies) needs semantic support. An exact name
            // or standalone alias is a stronger signal.
            if words.len() == 1
                && words[0].is_ascii()
                && terms.len() > 1
                && !doc.concepts.iter().any(|c| {
                    // "invoice export" has just one subject. A generic
                    // modifier must not weaken an otherwise complete match.
                    let alias = retrieval::terms(c);
                    alias.contains(&words[0])
                        && alias
                            .iter()
                            .all(|w| w == &words[0] || retrieval::generic(w))
                })
                && !retrieval::terms(doc.title).contains(&words[0])
                && doc
                    .concepts
                    .iter()
                    .filter(|c| {
                        c.split_whitespace().count() <= 3 && retrieval::terms(c).contains(&words[0])
                    })
                    .take(3)
                    .count()
                    < 3
            {
                return 1;
            }
            // Two independent hints can occur in different paraphrases.
            f.words.relevance(terms).max(unique.min(3))
        })
        .collect()
}

impl Index {
    // Called on the organizer's blocking worker outside the write transaction.
    pub fn warm(&self, doc: &Document<'_>) {
        for lang in [Language::English, Language::Chinese] {
            for passage in doc.passages(lang) {
                let Ok(mut cache) = self.vectors.try_lock() else {
                    return;
                };
                if cached(&mut cache, lang, &passage).is_none() {
                    break;
                }
            }
        }
    }

    fn similarities(&self, text: &str, docs: &[Document<'_>], until: Instant) -> Option<Vec<f32>> {
        if docs.is_empty() || docs.len() > 128 || Instant::now() >= until {
            return None;
        }
        let lang = Language::detect(text);
        let mut vectors = self.vectors.try_lock().ok()?;
        let query = encode(text, lang)?;
        let mut values = Vec::with_capacity(docs.len());
        for doc in docs {
            let mut best = 0.0_f32;
            for passage in doc.passages(lang) {
                if Instant::now() >= until {
                    return None;
                }
                let vector = cached(&mut vectors, lang, &passage)?;
                if vector.len() != query.len() {
                    return None;
                }
                let cosine = vector.iter().zip(&query).map(|(x, y)| x * y).sum::<f32>();
                best = best.max(lang.confidence(cosine));
            }
            values.push(best);
        }
        (Instant::now() < until).then_some(values)
    }

    pub fn rank(
        &self,
        raw: &str,
        terms: &HashSet<String>,
        docs: &[Document<'_>],
        budget: Duration,
    ) -> Vec<Score> {
        let features = docs.iter().map(Features::new).collect::<Vec<_>>();
        self.rank_with(
            raw,
            terms,
            docs,
            &features.iter().collect::<Vec<_>>(),
            budget,
        )
    }

    pub fn rank_with(
        &self,
        raw: &str,
        terms: &HashSet<String>,
        docs: &[Document<'_>],
        features: &[&Features],
        budget: Duration,
    ) -> Vec<Score> {
        let until = Instant::now() + budget.min(Duration::from_millis(110));
        let text = topic(raw);
        let mut focus = if raw.chars().count() <= 240 {
            retrieval::query_terms(&text)
        } else {
            terms.clone()
        };
        focus.retain(|s| {
            !matches!(
                s.as_str(),
                "days"
                    | "minute"
                    | "hour"
                    | "second"
                    | "week"
                    | "month"
                    | "year"
                    | "long"
                    | "much"
                    | "many"
                    | "should"
                    | "could"
                    | "would"
                    | "when"
                    | "need"
                    | "want"
                    | "get"
                    | "after"
                    | "before"
                    | "other"
                    | "another"
                    | "still"
            )
        });
        let lexical = lexical_scores(&focus, docs, features);
        if !focus.is_empty()
            && text.chars().count() >= 3
            && Instant::now() < until
            && let Some(scores) =
                self.multilingual
                    .rank(&spoken(&text), docs, features, &lexical, until)
        {
            return scores;
        }
        // Abort the whole vector pass on contention, timeout or missing assets.
        // A partially scored library would favor earlier tasks.
        let semantic = if focus.len() >= 2 && text.chars().count() >= 5 {
            self.similarities(&text, docs, until)
        } else {
            None
        };
        lexical
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                let semantic = semantic.as_ref().map(|s| s[i]);
                Score {
                    intersection: false,
                    lexical: n,
                    reranked: false,
                    eligible: true,
                    semantic,
                    total: n as f32 + semantic.unwrap_or_default() * 5.,
                }
            })
            .collect()
    }
}

// Return at most one result. A weak lead or a close semantic neighbor is
// insufficient evidence to disclose another session's contents.
pub(super) fn winner(scores: &[Score]) -> Option<usize> {
    let (index, best) = scores
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total.total_cmp(&b.1.total))?;
    if best.reranked {
        let gap = if best.lexical >= 2 { 0.004 } else { 0.006 };
        return (best.eligible
            && scores
                .iter()
                .enumerate()
                .all(|(i, s)| i == index || best.total - s.total >= gap))
        .then_some(index);
    }
    let confidence = best.semantic.unwrap_or_default();
    if (best.lexical == 0 && confidence < 0.78) || (best.lexical == 1 && confidence < 0.4) {
        return None;
    }
    for (i, other) in scores.iter().enumerate() {
        if index == i {
            continue;
        }
        if best.total - other.total < 0.95 {
            return None;
        }
        if best.lexical <= other.lexical
            && (confidence < 0.57 || confidence - other.semantic.unwrap_or_default() < 0.2)
        {
            return None;
        }
    }
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(lexical: usize, confidence: f32) -> Score {
        Score {
            intersection: false,
            lexical,
            semantic: Some(confidence),
            reranked: false,
            eligible: true,
            total: lexical as f32 + 5. * confidence,
        }
    }

    #[test]
    fn spoken_query_keeps_negation_product_names_and_word_boundaries() {
        assert_eq!(
            spoken("Can you remind me when AcmePro won’t try again"),
            "when AcmePro will not retry"
        );
        assert_eq!(spoken("Recall office backups"), "Recall office backups");
        assert_eq!(spoken("问一下 Worksha 的设置"), "问一下 Worksha 的设置");
        assert_eq!(
            spoken("What’s the rule for callers"),
            "what is the rule for callers"
        );
    }

    #[test]
    fn reject_weak_or_ambiguous_neighbors_in_any_order() {
        assert_eq!(winner(&[]), None);
        assert_eq!(winner(&[score(0, 0.5)]), None);
        let a = score(2, 0.85);
        let b = score(2, 0.72);
        assert_eq!(winner(&[a, b]), None);
        assert_eq!(winner(&[b, a]), None);
        assert_eq!(winner(&[score(0, 0.8), score(0, 0.2)]), Some(0));
        assert_eq!(winner(&[score(3, 0.2), score(3, 0.85)]), Some(1));
        assert_eq!(winner(&[score(14, 0.), score(0, 1.)]), Some(0));
    }

    #[test]
    fn response_units_and_shared_subject_do_not_choose_a_sibling() {
        let index = Index::default();
        let docs = [
            Document {
                title: "客服中心退款",
                concepts: &["客服".into(), "退款".into()],
                evidence: "三天",
            },
            Document {
                title: "客服中心换货",
                concepts: &["换货".into()],
                evidence: "两周",
            },
            Document {
                title: "Lighthouse archive",
                concepts: &[],
                evidence: "keep for nine days",
            },
        ];
        let pick = |q| winner(&index.rank(q, &retrieval::query_terms(q), &docs, Duration::ZERO));
        assert_eq!(pick("客服中心是哪条规定？"), None);
        assert_eq!(pick("客服中心换货"), Some(1));
        assert_eq!(
            pick("Where is the office? Give only the number of days."),
            None
        );
        assert_eq!(pick("archive"), None);
        assert_eq!(pick("Lighthouse"), Some(2));
        assert_eq!(
            topic("客服怎么联系？换货怎么处理？"),
            "客服怎么联系？换货怎么处理？"
        );
    }

    #[test]
    fn a_complete_subject_survives_generic_modifiers_without_vectors() {
        let tags = ["invoice export".into()];
        let docs = [Document {
            title: "账务",
            concepts: &tags,
            evidence: "",
        }];
        for q in ["Resume the invoices", "Resume the invoice export"] {
            let scores =
                Index::default().rank(q, &retrieval::query_terms(q), &docs, Duration::ZERO);
            assert_eq!(winner(&scores), Some(0));
        }
    }

    #[test]
    fn a_partial_alias_requires_corroboration() {
        let tags = ["claim status".into(), "travel claim".into()];
        let doc = Document {
            title: "旅行报销",
            concepts: &tags,
            evidence: "",
        };
        let terms = retrieval::query_terms("insurance claim deadline");
        let features = Features::new(&doc);
        assert_eq!(lexical_scores(&terms, &[doc], &[&features]), vec![1]);
        assert_eq!(winner(&[score(1, 0.1)]), None);
        assert_eq!(winner(&[score(1, 0.7), score(0, 0.3)]), Some(0));
    }

    #[test]
    fn time_budget_and_busy_cache_preserve_lexical_ranking() {
        let index = Index::default();
        let docs = [
            Document {
                title: "报表归档",
                concepts: &[],
                evidence: "报表留存期",
            },
            Document {
                title: "头像上传",
                concepts: &[],
                evidence: "头像尺寸",
            },
        ];
        let q = "报表归档期限";
        let terms = retrieval::query_terms(q);
        let check = |budget| {
            let scores = index.rank(q, &terms, &docs, budget);
            assert!(scores.iter().all(|s| s.semantic.is_none()));
            assert_eq!(winner(&scores), Some(0));
        };
        check(Duration::ZERO);
        let _guard = index.vectors.lock().unwrap();
        check(Duration::from_millis(50));
    }

    #[test]
    fn bilingual_aliases_stay_in_their_own_vector_space() {
        let tags = [
            "电商售后".into(),
            "damaged goods".into(),
            "replace a broken item".into(),
        ];
        let doc = Document {
            title: "破损补发",
            concepts: &tags,
            evidence: "补发一次",
        };
        let en = doc.passages(Language::English);
        assert!(en.iter().all(|s| s.is_ascii()));
        assert!(en.iter().any(|s| s == "replace a broken item"));
        assert!(
            doc.passages(Language::Chinese)
                .iter()
                .all(|s| !s.contains("goods"))
        );
        assert_eq!(topic("Is it broken? Write unknown."), "Is it broken");
        assert_eq!(
            topic("报表何时生成？仅按项目记录给出代号。"),
            "报表何时生成"
        );
        assert_eq!(
            topic("Can I send it back? How long do I have? Give only the number."),
            "Can I send it back? How long do I have"
        );
        assert!(normalize(vec![f32::NAN]).is_none());
        assert!(normalize(vec![0.; 8]).is_none());
        assert_eq!(normalize(vec![0., 2.]).unwrap(), vec![0., 1.]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_vectors_are_normalized_when_installed() {
        for text in ["Restore the original photo", "恢复相册原图"] {
            if let Some(v) = encode(text, Language::detect(text)) {
                assert!((v.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 0.0001);
            }
        }
    }
}
