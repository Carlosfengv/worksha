//! Preserve a sequence of user revisions when the same object is identifiable
//! without the model. The sequence is a discussion, never an inferred decision.
use super::*;

const SUFFIX: &str = "的连续调整";

fn safe(c: &Candidate) -> bool {
    let text = &c.text;
    !c.truncated
        && text.chars().count() <= 260
        && !text.contains(['/', '\\', '@', '\n'])
        && !intent::plan_instruction(text)
        && !intent::temporary(text)
        && !intent::progress(text)
        && alternatives(text).is_none()
        && protocol(text).is_none()
        && ![
            "[Worksha",
            "[已隐藏",
            "commit",
            "提交",
            "推送",
            "部署",
            "发布到",
        ]
        .iter()
        .any(|word| text.contains(word))
}

// Require three consecutive mentions and a concrete change request. A shared
// noun on its own ("button", "status", etc.) is not a grouping key.
fn subject(turns: &[Candidate]) -> Option<String> {
    let first = &turns[0].text;
    if !turns
        .iter()
        .all(|t| t.session_id == turns[0].session_id && safe(t))
        || !turns.iter().any(|t| {
            [
                "去掉", "改成", "改为", "移除", "换成", "统一", "instead", "replace ",
            ]
            .iter()
            .any(|w| t.text.contains(w))
        })
    {
        return None;
    }
    let ids = first
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| {
            word.len() >= 3
                && word.starts_with(|c: char| c.is_ascii_uppercase())
                && word.chars().any(|c| c.is_ascii_lowercase())
                && turns[1..].iter().all(|t| {
                    t.text
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|v| v == *word)
                })
        })
        .collect::<std::collections::BTreeSet<_>>();
    if (3..=5).contains(&ids.len()) {
        let name = ids.into_iter().collect::<Vec<_>>().join("、");
        return (name.chars().count() <= 62).then_some(name);
    }
    let name = first.chars().take(4).collect::<String>();
    (name.chars().count() == 4
        && name.chars().all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
        && ![
            "请", "我", "帮", "这个", "需要", "现在", "对于", "是否", "继续", "可以", "默认",
            "我们", "按照", "然后",
        ]
        .iter()
        .any(|p| name.starts_with(p))
        && turns[1..].iter().all(|c| c.text.contains(&name))
        && turns[1..].iter().any(|c| c.text.starts_with(&name)))
    .then_some(name)
}

pub(super) fn dedicated(title: &str) -> bool {
    title.ends_with(SUFFIX) || title.ends_with(" · 边框") || title.ends_with(" · 入口与弹层")
}

pub(super) fn preserve(facts: &mut Vec<Fact>, rows: &[Candidate]) {
    let mut i = 0;
    while i + 3 <= rows.len() {
        let Some(name) = subject(&rows[i..i + 3]) else {
            i += 1;
            continue;
        };
        // If two subjects span the first three turns, prefer the one
        // mentioned throughout the next turn as well.
        let name = rows
            .get(i + 1..i + 4)
            .and_then(subject)
            .filter(|next| {
                !name.contains('、')
                    && !next.contains('、')
                    && rows[i].text.contains(next)
                    && !rows[i + 3].text.contains(&name)
            })
            .unwrap_or(name);
        let compatible = |c: &Candidate| c.session_id == rows[i].session_id && safe(c);
        let mut end = i + 3;
        while end < rows.len()
            && compatible(&rows[end])
            && name.split('、').all(|w| rows[end].text.contains(w))
        {
            end += 1;
        }
        // A short final amendment often repeats only the verb, not the object.
        if let Some(after) = rows.get(end).filter(|c| compatible(c))
            && after.text.chars().count() <= 42
            && ["我希望默认", "改成", "改为", "更正为", "默认改"]
                .iter()
                .any(|p| after.text.starts_with(p))
            && retrieval::terms(&after.text)
                .intersection(&retrieval::terms(&rows[end - 1].text))
                .any(|t| {
                    !retrieval::generic(t)
                        && !matches!(t.as_str(), "默认" | "希望" | "改为" | "改成")
                })
        {
            end += 1;
        }
        let mut start = i;
        if i > 0 && !name.contains('、') && compatible(&rows[i - 1]) {
            let prefix = name.chars().take(2).collect::<String>();
            let prev = &rows[i - 1].text;
            if prev.contains(&prefix)
                && ["增加", "添加", "新增"].iter().any(|s| prev.contains(s))
                && retrieval::terms(prev)
                    .intersection(&retrieval::terms(&rows[i].text))
                    .filter(|t| !retrieval::generic(t))
                    .count()
                    >= 3
            {
                start -= 1;
            }
        }
        facts.retain(|f| f.n <= start || f.n > end);
        let mentions = |terms: &[&str]| {
            rows[start..end]
                .iter()
                .filter(|c| {
                    terms
                        .iter()
                        .any(|s| c.text.to_ascii_lowercase().contains(s))
                })
                .count()
        };
        let title = if mentions(&["border", "边框"]) >= 3 {
            format!("{name} · 边框")
        } else if mentions(&["入口", "菜单", "设置", "弹出", "popover"]) >= 3 {
            format!("{name} · 入口与弹层")
        } else {
            format!("{name}{SUFFIX}")
        };
        for (n, row) in rows.iter().enumerate().take(end).skip(start) {
            facts.push(Fact {
                title: title.clone(),
                field: format!("第 {} 轮要求", n + 1),
                kind: "inquiry".into(),
                n: n + 1,
                quote: row.text.clone(),
                summary: "按时间核对后续修改和仍适用的条件。".into(),
            });
        }
        i = end;
    }
}
