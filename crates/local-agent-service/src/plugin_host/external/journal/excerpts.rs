//! Select only user/assistant text already admitted by the session reader.
//! A match affects which words fit, never the status or meaning of a decision.
use std::collections::BTreeSet;

const LIMIT: usize = 180;
const MAX_MESSAGES: usize = 6;

pub(super) struct Excerpt {
    user: bool,
    progress: bool,
    priority: u8,
    text: String,
}

// Prefer an explicit choice and its rationale over incidental numeric changes.
// Searching for a byte offset is safe here because ASCII case folding preserves it.
fn focus(text: &str) -> (u8, usize) {
    let lower = text.to_ascii_lowercase();
    let last = |terms: &[&str]| terms.iter().filter_map(|word| lower.rfind(word)).max();
    let choice = last(&[
        "决定",
        "改用",
        "采用",
        "选择",
        "选了",
        "放弃",
        "保留",
        "回退",
        "改回",
        "暂缓",
        "不再",
        "取舍",
        "decided",
        "chose ",
        "instead of",
        "rolled back",
    ]);
    let reason = last(&[
        "因为",
        "为了",
        "原因是",
        "考虑到",
        "因此",
        "代价",
        "换来",
        "权衡",
        "否则",
        "受限于",
        "避免",
        "because",
        "trade-off",
        "tradeoff",
        "to avoid",
    ]);
    match (choice, reason) {
        (Some(at), Some(why)) if at.abs_diff(why) <= LIMIT => (3, at.min(why)),
        (Some(at), _) | (None, Some(at)) => (2, at),
        _ => last(&[
            "改为",
            "改成",
            "调整为",
            "降至",
            "提高到",
            "→",
            " -> ",
            "changed from",
        ])
        .map_or((0, 0), |at| (1, at)),
    }
}

fn compact(text: &str, priority: u8, at: usize) -> String {
    if text.chars().nth(LIMIT).is_none() {
        return text.to_owned();
    }
    const LEAD: usize = 36;
    const TAIL: usize = 40;
    const MIDDLE: usize = LIMIT - LEAD - TAIL - 2;
    const OLD_TAIL: usize = 60;
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let slice = |start, end| chars[start..end].iter().collect::<String>();
    let edges = |tail| format!("{}…{}", slice(0, LIMIT - tail - 1), slice(len - tail, len));
    let anchor = text[..at].chars().count();
    // Keep the original lead and closing qualification whenever the relevant
    // passage fits. Merge overlapping spans rather than duplicating text.
    let start = anchor.saturating_sub(MIDDLE / 3);
    let end = start + MIDDLE;
    if priority == 0 || end < LIMIT - OLD_TAIL || anchor >= len - OLD_TAIL {
        return edges(OLD_TAIL);
    }
    if start <= LEAD {
        return edges(TAIL);
    }
    if end >= len - TAIL {
        return edges(LIMIT - LEAD - 1);
    }
    format!(
        "{}…{}…{}",
        slice(0, LEAD),
        slice(start, end),
        slice(len - TAIL, len)
    )
}

impl Excerpt {
    pub(super) fn new(role: &str, progress: bool, text: &str) -> Self {
        let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let (priority, at) = if progress { (0, 0) } else { focus(&clean) };
        Self {
            user: role == "用户",
            progress,
            priority,
            text: format!("{role}：{}", compact(&clean, priority, at)),
        }
    }
}

pub(super) fn select(entries: Vec<Excerpt>) -> Vec<String> {
    let mut selected = BTreeSet::new();
    selected.extend(entries.iter().position(|m| m.user));
    selected.extend(entries.iter().rposition(|m| m.user));
    // Never promote an old answer to a result for a newer unanswered question.
    selected.extend(entries.iter().rposition(|m| !m.progress));
    if entries.last().is_some_and(|m| !m.user && m.progress) {
        selected.insert(entries.len() - 1);
    }
    // Save one place for an earlier choice that a sequence of short follow-ups
    // would push out. Ties go to the latest message. Emit in source order.
    if let Some((i, _)) = entries
        .iter()
        .enumerate()
        .filter(|(i, m)| !m.progress && m.priority > 0 && !selected.contains(i))
        .max_by_key(|(_, m)| m.priority)
    {
        selected.insert(i);
    }
    for (i, entry) in entries.iter().enumerate().rev() {
        if selected.len() >= MAX_MESSAGES {
            break;
        }
        if !entry.progress {
            selected.insert(i);
        }
    }
    selected
        .into_iter()
        .map(|i| entries[i].text.clone())
        .collect()
}
