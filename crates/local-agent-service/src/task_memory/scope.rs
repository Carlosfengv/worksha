//! Veto a plausible result when it only supports the action or outcome.
//! Never promote a runner-up after a veto. Controls stay local to the request.
use super::{hybrid::Document, retrieval};

fn contains(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|s| {
        if !s.is_ascii() {
            return text.contains(s);
        }
        text.match_indices(s).any(|(i, _)| {
            let letter = |c: char| c.is_ascii_alphabetic();
            !text[..i].ends_with(letter) && !text[i + s.len()..].starts_with(letter)
        })
    })
}

// Check explicit conditions against user evidence. A generated title or
// translation cannot establish a waiver or change the unit of a limit.
pub(super) fn compatible(query: &str, evidence: &str) -> bool {
    let q = query.to_ascii_lowercase();
    let body = evidence.to_ascii_lowercase();
    if contains(
        &q,
        &[
            "without a fee",
            "without penalty",
            "without paying",
            "free of charge",
            "at no cost",
            "免费",
            "免手续费",
            "不收费",
        ],
    ) && !contains(
        &body,
        &[
            "fee",
            "fees",
            "penalty",
            "free of charge",
            "no cost",
            "免费",
            "费用",
            "手续费",
            "罚金",
            "不收费",
            "免收",
        ],
    ) {
        return false;
    }

    // An admin-only rule cannot be inferred from a similar general policy.
    // Match the actor in the user's evidence, never just a generated alias.
    let admins = [
        "administrator",
        "administrators",
        "admin",
        "admins",
        "管理员",
        "管理人员",
    ];
    if contains(&q, &admins) && !contains(&body, &admins) {
        return false;
    }

    let asks_count = contains(
        &q,
        &[
            "how many files",
            "how many attachments",
            "how many items",
            "几个",
            "几份",
            "多少个",
            "多少份",
            "数量上限",
        ],
    );
    let asks_size = contains(
        &q,
        &[
            "how big",
            "file size",
            "size limit",
            "how large",
            "多大",
            "多少兆",
            "大小上限",
        ],
    );
    if asks_count == asks_size {
        return true;
    }
    let bytes = contains(
        &body,
        &[
            "字节",
            "体积",
            "兆",
            "bytes",
            "kilobytes",
            "megabytes",
            "gigabytes",
            "kb",
            "mb",
            "gb",
            "kib",
            "mib",
            "gib",
        ],
    );
    let count = contains(
        &body,
        &["数量", "件数", "个数", "份数", "number of", "count"],
    ) || body
        .match_indices(|c: char| c.is_ascii_digit())
        .any(|(i, _)| {
            let tail = body[i + 1..].trim_start();
            tail.starts_with(['个', '件', '份', '张'])
                || ["files", "attachments", "items"]
                    .iter()
                    .any(|s| tail.starts_with(s))
        });
    !(bytes && !count && asks_count || count && !bytes && asks_size)
}

pub(super) fn facets(title: &str) -> Option<(&str, &str)> {
    let (subject, action) = title.split_once(['·', '：', ':', '/'])?;
    let (subject, action) = (subject.trim(), action.trim());
    (subject.chars().count() >= 2 && action.chars().count() >= 2).then_some((subject, action))
}

// An exact business name often dominates semantic scores. With no support
// for the chosen operation, a literal hit on a sibling is a veto, not a
// license to disclose that sibling. Apply this on the lexical fallback too.
pub(super) fn other_operation(query: &str, docs: &[Document<'_>], selected: &Document<'_>) -> bool {
    let Some((subject, action)) = facets(selected.title) else {
        return false;
    };
    if !super::multilingual::chinese(query) || !query.contains(subject) || query.contains(action) {
        return false;
    }
    let mut words = retrieval::query_terms(&query.replace(subject, " "));
    words.retain(|w| {
        !retrieval::generic(w)
            && !matches!(
                w.as_str(),
                "多久" | "多长" | "时间" | "多少" | "代号" | "编号" | "规则"
            )
    });
    let supports = |doc: &Document<'_>, op: &str| {
        let evidence = super::multilingual::without_identifier(doc.evidence);
        words.iter().any(|word| {
            op.contains(word)
                || evidence.contains(word)
                || doc.concepts.iter().any(|s| s.contains(word))
        })
    };
    !words.is_empty()
        && !supports(selected, action)
        && docs.iter().any(|d| {
            facets(d.title)
                .is_some_and(|(domain, op)| domain == subject && op != action && supports(d, op))
        })
}

// On borderline matches, ask the same pinned cross-encoder which part
// of the document supports the query. Raw logits are model-specific.
pub(super) fn supported(
    query: &str,
    docs: &[Document<'_>],
    best: usize,
    relevance: f32,
    disagreed: bool,
    score: impl FnOnce(&str, &[String]) -> Option<Vec<f32>>,
) -> bool {
    let Some(probe) = probe(query, docs, best, relevance, disagreed) else {
        return true;
    };
    let Some(logits) = score(&probe.query, &probe.passages) else {
        return false;
    };
    if logits.len() != probe.passages.len() || !logits.iter().all(|v| v.is_finite()) {
        return false;
    }
    match probe.check {
        Check::Domain => logits[0] >= -5. && relevance - logits[1] >= 0.5,
        Check::Operation => logits.iter().any(|&value| value >= 0.),
        Check::Title => logits[0] >= -6.,
    }
}

enum Check {
    Domain,
    Operation,
    Title,
}
pub(super) struct Probe {
    pub query: String,
    pub passages: Vec<String>,
    check: Check,
}
impl Probe {
    fn new(query: &str, passages: Vec<String>, check: Check) -> Self {
        Self {
            query: query.into(),
            passages,
            check,
        }
    }
}

// The scope test only changes at the two logit thresholds. Plan its
// inputs separately so free rows of a fixed-size inference can be reused.
pub(super) fn probe(
    query: &str,
    docs: &[Document<'_>],
    best: usize,
    relevance: f32,
    disagreed: bool,
) -> Option<Probe> {
    if relevance >= 5.0 {
        return None;
    }
    let doc = &docs[best];
    if let Some((subject, action)) = facets(doc.title) {
        let subject = subject.to_ascii_lowercase();
        let lower = query.to_ascii_lowercase();
        let named = contains(&lower, &[&subject]);
        let detail = doc
            .evidence
            .trim()
            .strip_prefix(doc.title)
            .unwrap_or(doc.evidence.trim())
            .trim_start_matches(['，', ',', ' ']);
        let body = super::multilingual::without_identifier(detail);
        let without_subject = |text: &str| {
            format!(
                "{action} {}",
                text.to_ascii_lowercase().replace(&subject, "")
            )
        };

        // A shared product name (or a long shared premise) can swamp a
        // different question. Check the remaining operation on its own.
        // In a large multilingual catalogue even a high score may come
        // entirely from a common operation. Do not bypass the domain check.
        let cross_language = docs.len() >= 32
            && !super::multilingual::chinese(query)
            && super::multilingual::chinese(&subject);
        if relevance >= 3.0 && !cross_language {
            let residual = lower.replace(&subject, "");
            let residual = residual.trim_matches(['的', '，', ',', ' ']);
            let clause = residual
                .rsplit_once(['，', ',', '；', ';'])
                .map(|(_, tail)| tail.trim())
                .filter(|tail| {
                    tail.chars().count() >= 7 && retrieval::query_terms(tail).len() >= 3
                });
            // Do not discard the action if it was in the lead-in and
            // the follow-up only asks a generic "how long?".
            let action_terms = retrieval::terms(action);
            let focus = clause
                .filter(|tail| {
                    action_terms.is_disjoint(&retrieval::query_terms(residual))
                        || !action_terms.is_disjoint(&retrieval::query_terms(tail))
                })
                .or_else(|| named.then_some(residual));
            if let Some(focus) = focus.filter(|s| !s.is_empty()) {
                return Some(Probe::new(
                    focus,
                    vec![without_subject(body)],
                    Check::Operation,
                ));
            }
            return None;
        }
        let repeated = docs.iter().any(|d| {
            facets(d.title).is_some_and(|(other, intent)| {
                !subject.eq_ignore_ascii_case(other) && action.eq_ignore_ascii_case(intent)
            })
        });
        if repeated && !named {
            // For a repeated operation, the actual domain must help.
            // Both sides exclude the same opaque suffix.
            return Some(Probe::new(
                query,
                vec![subject.clone(), without_subject(body)],
                Check::Domain,
            ));
        }
        if relevance < 3. && disagreed && !named && !repeated && !body.is_empty() {
            // When overturning the dense leader, require the action or
            // the excerpt to stand up without the combined title.
            return Some(Probe::new(
                query,
                vec![action.to_owned(), body.to_owned()],
                Check::Operation,
            ));
        }
    }
    if relevance >= 3.0 {
        return None;
    }
    // A question may share the outcome in the body (e.g. a refund) but
    // none of the event that triggers it. Check the title independently
    // when those literal hits would otherwise raise confidence.
    let words = retrieval::query_terms(query);
    if words.is_disjoint(&retrieval::terms(doc.title))
        && words
            .intersection(&retrieval::terms(doc.evidence))
            .nth(1)
            .is_some()
    {
        return Some(Probe::new(query, vec![doc.title.to_owned()], Check::Title));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguish_units_in_both_languages() {
        assert!(!compatible("一次能传多少个文件", "上传限制为 8MB"));
        assert!(!compatible("How big can the file be", "最多 3 份"));
        assert!(!compatible("文件大小上限", "Up to 4 attachments"));
        assert!(compatible(
            "How many files can I add",
            "2 files of 10 MiB each"
        ));
        assert!(compatible("最大多大", "12 megabytes"));
        assert!(compatible("How many files", "See project documentation"));
    }

    #[test]
    fn explicit_actor_is_not_a_generic_permission() {
        assert!(!compatible(
            "Can admins approve this?",
            "审批交由业务部门处理"
        ));
        assert!(compatible("Can admins approve this?", "只有管理员可以审批"));
        assert!(compatible("Can I administer this?", "审批交由业务部门处理"));
    }

    #[test]
    fn unsupported_waiver_is_not_an_ordinary_deadline() {
        assert!(!compatible(
            "Can I reschedule without penalty",
            "报名提前两天可以调整"
        ));
        assert!(!compatible("免费改签", "Coffee break in two hours"));
        assert!(compatible(
            "How late can I cancel without a fee",
            "出发前两小时免手续费"
        ));
        assert!(compatible("取消还要等多久", "报名提前两天取消"));
    }

    fn doc(title: &'static str, evidence: &'static str) -> Document<'static> {
        Document {
            title,
            evidence,
            concepts: &[],
        }
    }

    #[test]
    fn repeated_intent_needs_the_domain_to_add_information() {
        let docs = [
            doc("考勤·导入", "考勤每批二十行"),
            doc("排班·导入", "排班每批十行"),
        ];
        let check = |scores| {
            supported("Upload the roster", &docs, 1, 1., false, |_, controls| {
                assert_eq!(controls, ["排班", "导入 每批十行"]);
                scores
            })
        };
        assert!(!check(Some(vec![-9., -4.])));
        assert!(!check(Some(vec![1., 0.9])));
        assert!(!check(Some(vec![1., f32::NAN])));
        assert!(!check(None));
        assert!(check(Some(vec![1., -2.])));
        assert!(supported(
            "排班导入限制",
            &docs,
            1,
            1.,
            false,
            |_, _| unreachable!()
        ));
        assert!(supported(
            "upload the roster",
            &docs,
            1,
            4.,
            false,
            |_, _| unreachable!()
        ));
    }

    #[test]
    fn repeated_premise_does_not_mask_a_new_question() {
        let docs = [doc(
            "图像处理·导出",
            "图像处理导出的文件最大为 2 MB，编号X312",
        )];
        let check = |result| {
            supported(
                "图像处理，导出后自动归档多久",
                &docs,
                0,
                4.,
                false,
                |q, controls| {
                    assert_eq!(q, "导出后自动归档多久");
                    assert_eq!(controls, ["导出 导出的文件最大为 2 mb"]);
                    result
                },
            )
        };
        assert!(!check(None));
        assert!(!check(Some(vec![-1.])));
        assert!(check(Some(vec![2.])));
    }

    #[test]
    fn short_follow_up_preserves_the_action_in_the_lead_in() {
        let docs = [doc("资料：归档处理", "盘点后归档")];
        assert!(supported(
            "想归档，最晚什么时候要完成",
            &docs,
            0,
            4.,
            false,
            |_, _| unreachable!()
        ));
    }

    #[test]
    fn weak_override_needs_action_or_excerpt() {
        let docs = [doc("Storage: restore", "Restore old snapshots")];
        let check = |v| {
            supported("Bring my files back", &docs, 0, 0.8, true, |_, controls| {
                assert_eq!(controls, ["restore", "Restore old snapshots"]);
                Some(v)
            })
        };
        assert!(!check(vec![-4., -0.2]));
        assert!(check(vec![-1., 2.]));
        assert!(!check(vec![1., f32::NAN]));
    }

    #[test]
    fn incidental_overlap_needs_support_for_the_event() {
        let docs = [doc("仓库·盘点", "核对后可以自动恢复使用")];
        let check = |title| {
            supported(
                "维修后多久自动恢复使用",
                &docs,
                0,
                2.,
                false,
                |_, controls| {
                    assert_eq!(controls, ["仓库·盘点"]);
                    Some(vec![title])
                },
            )
        };
        assert!(!check(-9.));
        assert!(check(1.));
    }
}
