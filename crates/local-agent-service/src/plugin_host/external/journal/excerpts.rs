//! Select only user/assistant text already admitted by the session reader.
//! A match affects which words fit, never the status or meaning of a decision.
use std::collections::BTreeSet;

const LIMIT: usize = 180;
const MAX_MESSAGES: usize = 6;

pub(super) struct Excerpt {
    user: bool,
    progress: bool,
    priority: u8,
    anchor: usize,
    output: u8,
    outcome: u8,
    text: String,
    stamp: Option<String>,
    checked: Option<String>,
    context: Option<String>,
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

// The score selects a passage. It never turns an intention or a partial
// check into a completed action. The model sees the speaker's original words.
// The final UI check can arrive as a short assistant status after a plan.
// Never forward the directive itself, a path, or an arbitrary embedded payload.
pub(super) fn interface_result(text: &str) -> Option<String> {
    let title = text
        .strip_prefix("::browser-complete{title=\"")?
        .strip_suffix("\"}")?;
    if title.chars().count() > 72
        || !title
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '·'))
        || ![
            "Verified ",
            "Checked ",
            "Confirmed ",
            "Tested ",
            "已验证",
            "已核对",
            "已检查",
            "已测试",
        ]
        .iter()
        .any(|prefix| title.starts_with(prefix) && title.len() > prefix.len())
    {
        return None;
    }
    Some(format!("界面核对结果（只涉及所列操作）：{title}"))
}

fn outcome(text: &str) -> u8 {
    // A plan to review "what has been completed" isn't an update.
    if text.starts_with("我会") || text.starts_with("接下来我会") || text.contains("后我会")
    {
        return 0;
    }
    if [
        "界面核对结果",
        "已经生成",
        "已安装",
        "已更新",
        "已启用",
        "已切换",
        "已替换",
        "已合入",
        "已推送",
        "已完成",
        "已导出",
        "已交付",
        "已修复",
        "修好了",
        "已接上",
        "已生成",
        "已验证",
        "全部通过",
        "实际没有",
        "已回滚",
        "没通过",
        "仍有",
        "现在会",
        "现在改",
        "仍需",
        "已经修",
        "已改",
        "改成了",
        "从原来",
        "改为",
        "现在可以",
        "现在能",
        "已回退",
        "未通过",
        "验证通过",
        "验收通过",
        "已确认",
        "已发布",
        "已打包",
        "已上线",
        "→",
        " -> ",
        "rolled back",
        "merged into",
        "deployed",
        "changed from",
    ]
    .iter()
    .any(|word| text.contains(word))
    {
        2
    } else if [
        "通过了",
        "失败了",
        "已经",
        "目前只",
        "还没有",
        "还没",
        "保留了",
        "找到原因",
        "测试通过",
        "没有替换",
        "已定位",
        "仍然",
        "仍未",
        "暂时保留",
        "代价是",
        "对比图",
    ]
    .iter()
    .any(|word| text.contains(word))
    {
        1
    } else {
        0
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
    // A fixed tail can turn “next I suggest ...” into a claim that the
    // feature already shipped. Keep the qualifier with short closing proposals.
    if let Some(offset) = [
        "下一步建议",
        "后续建议",
        "下一步计划",
        "后续计划",
        "下一阶段计划",
        "Next steps",
        "I recommend",
    ]
    .iter()
    .filter_map(|marker| text.rfind(marker))
    .max()
    {
        let needed = text[offset..].chars().count();
        if (TAIL + 1..LIMIT - LEAD).contains(&needed) {
            return edges(needed.max(OLD_TAIL));
        }
    }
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

// A long final answer often has the actual changes in the middle. Keep
// complete rows with their header, plus the speaker's opening and qualification.
// Never split a value or join columns across a missing cell.
fn table_excerpt(text: &str) -> Option<String> {
    let lines: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let cells = |line: &str| {
        line.strip_prefix('|')
            .and_then(|inner| inner.strip_suffix('|'))
            .unwrap_or_default()
            .split('|')
            .map(|s| {
                s.trim()
                    .trim_matches('*')
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
    };
    for (i, pair) in lines.windows(2).enumerate() {
        if !pair[0].starts_with('|') || !pair[1].contains("---") {
            continue;
        }
        let header = cells(pair[0]);
        let rule = cells(pair[1]);
        if header.iter().any(String::is_empty)
            || rule.len() != header.len()
            || !rule.iter().all(|v| {
                let dashes = v.trim_matches(':');
                dashes.len() >= 3 && dashes.bytes().all(|b| b == b'-')
            })
        {
            continue;
        }
        let commits = header.len() == 2
            && matches!(
                header[0].to_ascii_lowercase().as_str(),
                "commit" | "提交" | "提交号"
            );
        let comparison = header.len() >= 3
            && header.iter().any(|h| {
                h.ends_with('前')
                    || h.starts_with("旧版")
                    || h == "原版"
                    || matches!(
                        h.to_ascii_lowercase().as_str(),
                        "原值" | "上轮" | "原来" | "before"
                    )
            })
            && header.iter().any(|h| {
                h.ends_with('后')
                    || h.starts_with("新版")
                    || h.strip_prefix(['v', 'V'])
                        .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                    || matches!(
                        h.to_ascii_lowercase().as_str(),
                        "新值" | "本轮" | "现在" | "after"
                    )
            });
        if !commits && !comparison {
            continue;
        }
        let start = i + 2;
        let end = start
            + lines[start..]
                .iter()
                .take_while(|s| s.starts_with('|') && s.ends_with('|'))
                .count();
        let prefix = lines[..i].join(" ");
        let suffix = lines[end..].join(" ");
        let lead: String = prefix.chars().take(44).collect();
        let lead = if lead.len() < prefix.len()
            && lead.ends_with(|c: char| c.is_ascii_alphanumeric())
            && prefix[lead.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
        {
            lead.rsplit_once(' ')
                .map_or(lead.as_str(), |(before, _)| before)
        } else {
            &lead
        };
        let tail: String = suffix
            .chars()
            .skip(suffix.chars().count().saturating_sub(44))
            .collect();
        // Prefer a clause boundary to a fragment that could lose a negation.
        let tail = if tail.len() < suffix.len() {
            tail.split_once(['，', '。', '！', '？'])
                .map(|(_, rest)| rest)
                .filter(|rest| rest.chars().count() >= 30)
                .unwrap_or(&tail)
        } else {
            &tail
        };
        // Drop redundant opening prose before losing a final comparison row.
        let brief = lead
            .split_inclusive(['。', '，', '！'])
            .next()
            .unwrap_or(lead);
        let mut lead = lead;
        let mut body = header.join("|");
        let mut kept = false;
        for line in &lines[start..end] {
            let mut row = cells(line);
            if row.len() != header.len() || row.iter().any(String::is_empty) || line.contains("\\|")
            {
                break;
            }
            let id = row[0].trim_matches('`');
            if commits && (7..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
            {
                row.remove(0);
            }
            let value = row.join("|");
            let size = body.chars().count() + value.chars().count() + tail.chars().count() + 3;
            if size + lead.chars().count() > LIMIT {
                if size + brief.chars().count() > LIMIT {
                    break;
                }
                lead = brief;
            }
            body.push('\n');
            body.push_str(&value);
            kept = true;
        }
        if kept {
            return Some(format!("{lead}…{body}…{tail}"));
        }
    }
    None
}

// Spend an unused excerpt slot on the reason or limit behind a table.
// Pick complete clauses from the same sanitized reply in their original order.
fn table_context(text: &str, main: &str) -> Option<String> {
    let mut lines = text
        .split_inclusive(['\n', '。', '！', '？'])
        .map(|line| line.trim().trim_start_matches(['-', '*', ' ']))
        .enumerate()
        .filter_map(|(i, line)| {
            if line.contains('|')
                || line.starts_with('#')
                || main.contains(line)
                || !(8..=LIMIT).contains(&line.chars().count())
            {
                return None;
            }
            let has = |terms: &[&str]| terms.iter().any(|term| line.contains(term));
            let priority = if has(&[
                "同时", "限制", "只有", "不能", "不变", "保留", "只改", "避免", "取舍", "原因",
                "因为", "为了", "代价", "尚未", "仍需", "但", "because", "instead",
            ]) {
                2
            } else if focus(line).0 > 0
                || has(&[
                    "新增", "补充", "强化", "修正", "支持", "增加", "对比", "切换", "更新", "导出",
                    "移除", "取消",
                ])
            {
                1
            } else {
                return None;
            };
            Some((std::cmp::Reverse(priority), i, line))
        })
        .collect::<Vec<_>>();
    lines.sort_unstable();
    let mut selected = Vec::new();
    let mut left = LIMIT;
    for (_, i, line) in lines {
        let cost = line.chars().count() + usize::from(!selected.is_empty());
        if cost <= left {
            left -= cost;
            selected.push((i, line));
        }
    }
    selected.sort_unstable();
    (!selected.is_empty()).then(|| {
        selected
            .into_iter()
            .map(|(_, s)| s)
            .collect::<Vec<_>>()
            .join("…")
    })
}

impl Excerpt {
    pub(super) fn new(role: &str, progress: bool, text: &str) -> Self {
        let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let (mut priority, mut at) = if progress { (0, 0) } else { focus(&clean) };
        // These words only affect selection, never the status of an output.
        let delivery = if role == "助手" && !progress {
            let lower = clean.to_ascii_lowercase();
            [
                "生成了",
                "已生成",
                "已导出",
                "导出了",
                "已交付",
                "已打包",
                "对比图",
                "安装包",
                "效果图",
                "设计稿",
                "交付物",
                "download",
                "exported",
            ]
            .iter()
            .filter_map(|word| lower.find(word))
            .min()
        } else {
            None
        };
        if priority == 0
            && let Some(offset) = delivery
        {
            priority = 1;
            at = offset;
        }
        let outcome = if role == "助手" { outcome(&clean) } else { 0 };
        let mut body = clean;
        let mut context = None;
        if role == "助手"
            && !progress
            && priority < 3
            && body.chars().nth(LIMIT).is_some()
            && text.contains('|')
            && let Some(summary) = table_excerpt(text)
        {
            priority = priority.max(1);
            context = table_context(text, &summary);
            body = summary;
        }
        Self {
            outcome,
            user: role == "用户",
            progress,
            priority,
            anchor: at,
            output: u8::from(delivery.is_some()),
            text: body,
            stamp: None,
            checked: None,
            context,
        }
    }

    pub(super) fn stamp(&mut self, time: String) {
        self.stamp = Some(time);
    }

    pub(super) fn checked(&mut self, time: String) {
        self.checked = Some(time);
    }

    pub(super) fn mark_output(&mut self) {
        self.output = 2;
    }

    fn render(&self, reply: Option<&Self>) -> String {
        // A follow-up often names one row from a long comparison. Retain
        // that row with the author's own description, without inferring a vote.
        let mentioned = reply
            .filter(|_| self.output > 0 && self.text.contains('|'))
            .and_then(|reply| {
                self.text
                    .split('|')
                    .map(|cell| cell.trim().trim_matches(['*', '`']))
                    .filter(|name| {
                        (2..=40).contains(&name.chars().count()) && reply.text.contains(name)
                    })
                    .max_by_key(|name| name.len())
            })
            .and_then(|name| self.text.find(name));
        let (priority, at) = mentioned.map_or((self.priority, self.anchor), |at| (1, at));
        let role = if self.user {
            "用户"
        } else if self.progress && (self.stamp.is_some() || self.outcome > 0) {
            "助手进展"
        } else {
            "助手"
        };
        let body = compact(&self.text, priority, at);
        if let (Some(time), Some(at)) = (&self.stamp, &self.checked) {
            return format!(
                "本机核对：[{at}] 已确认下句中的应用版本正在运行、插件版本已启用。原{role}：[{time}] {body}"
            );
        }
        match &self.stamp {
            Some(time) => format!("{role}：[{time}] {body}"),
            None => format!("{role}：{body}"),
        }
    }
}

pub(super) fn select(entries: Vec<Excerpt>) -> Vec<String> {
    let mut selected = BTreeSet::new();
    selected.extend(entries.iter().rposition(|m| m.checked.is_some()));
    let first = entries.iter().position(|m| m.user);
    let last = entries.iter().rposition(|m| m.user);
    selected.extend(first.filter(|&i| {
        let m = &entries[i];
        let tail = m
            .text
            .trim_end_matches(['。', '.', '！', '!'])
            .rsplit(['，', ','])
            .next()
            .unwrap_or_default()
            .trim();
        Some(i) == last
            || m.stamp.is_none()
            || m.priority > 0
            || m.text.chars().count() > 14
            || !matches!(
                tail,
                "继续"
                    | "下一步"
                    | "继续优化"
                    | "开始"
                    | "好的"
                    | "同意"
                    | "开始修复"
                    | "开始实施"
                    | "开始执行"
            )
    }));
    selected.extend(last);
    // Never promote an old answer to a result for a newer unanswered question.
    selected.extend(entries.iter().rposition(|m| !m.progress));
    // A late request for a review often arrives after delivery and before
    // the next final answer. Keep the actual result, even in that gap.
    selected.extend(entries.iter().rposition(|m| !m.user && !m.progress));
    let progress = entries.iter().rposition(|m| m.progress && m.outcome > 0);
    if entries.last().is_some_and(|m| m.progress) {
        selected.insert(progress.unwrap_or(entries.len() - 1));
    }
    // Save one place for an earlier choice that a sequence of short follow-ups
    // would push out. Ties go to the latest message. Emit in source order.
    if let Some((i, _)) = entries
        .iter()
        .enumerate()
        .filter(|(i, m)| {
            !m.progress
                && m.priority > 0
                && !selected.contains(i)
                && selected.len() < MAX_MESSAGES - 1
        })
        .max_by_key(|(_, m)| m.priority)
    {
        selected.insert(i);
    }
    // Keep the result and the response to it together, even after many
    // later follow-ups. Indexed picture references outrank wording alone.
    let follow_up = |i: usize| {
        entries
            .iter()
            .enumerate()
            .skip(i + 1)
            .find(|(_, m)| !m.progress)
            .filter(|(_, m)| m.user)
    };
    if let Some((i, _)) = entries
        .iter()
        .enumerate()
        .filter(|(_, m)| m.output > 0)
        .max_by_key(|(i, m)| (m.output, !selected.contains(i)))
    {
        if selected.len() < MAX_MESSAGES {
            selected.insert(i);
        }
        if selected.len() < MAX_MESSAGES
            && let Some((next, _)) = follow_up(i)
        {
            selected.insert(next);
        }
    }
    if selected.len() < MAX_MESSAGES
        && let Some(i) = progress
        && entries[i].stamp.is_some()
    {
        selected.insert(i);
    }
    // A short go-ahead can be followed by both an implementation decision
    // and its verification. Keep the change as well as the later check.
    // Never discard a new constraint, a veto or an unanswered question.
    if let (Some(request), Some(check)) = (last, progress)
        && request < check
        && entries[request].stamp.is_some()
        && entries[request]
            .text
            .trim_end_matches(['。', '.', '！', '!'])
            .split(['，', ','])
            .all(|s| {
                matches!(
                    s.trim(),
                    "好" | "好的" | "同意" | "继续" | "开始" | "开始修复" | "开始实施" | "开始执行"
                )
            })
        && let Some(change) = (request + 1..check).rev().find(|&i| {
            let m = &entries[i];
            m.progress && m.outcome > 0 && !selected.contains(&i) && focus(&m.text).0 > 0
        })
    {
        let context = selected
            .iter()
            .filter(|&&i| entries[i].context.is_some())
            .count();
        if selected.len() + context >= MAX_MESSAGES {
            selected.remove(&request);
        }
        selected.insert(change);
    }
    // Retain the explanation of the delivered comparison ahead of incidental
    // chatter. All supplementary passages consume one ordinary slot each.
    let supplements = selected
        .iter()
        .filter(|&&i| {
            let m = &entries[i];
            m.stamp.is_some() && m.context.is_some()
        })
        .count()
        .min(MAX_MESSAGES.saturating_sub(selected.len()));
    let limit = MAX_MESSAGES - supplements;
    // Preserve in-progress changes even when the last message was a plan.
    // Spend spare slots on decisions and concrete work before routine chatter.
    let mut evidence = entries
        .iter()
        .enumerate()
        .filter(|(i, m)| !selected.contains(i) && (m.outcome > 0 || m.priority > 0))
        .map(|(i, m)| (std::cmp::Reverse((m.outcome, m.priority, i)), i))
        .collect::<Vec<_>>();
    evidence.sort_unstable();
    for (_, i) in evidence {
        if selected.len() >= limit {
            break;
        }
        selected.insert(i);
    }
    for (i, entry) in entries.iter().enumerate().rev() {
        if selected.len() >= limit {
            break;
        }
        if !entry.progress {
            selected.insert(i);
        }
    }
    let mut spare = MAX_MESSAGES.saturating_sub(selected.len());
    let mut result = Vec::new();
    for i in selected {
        let entry = &entries[i];
        result.push(entry.render(follow_up(i).map(|(_, reply)| reply)));
        if spare > 0
            && let (Some(time), Some(context)) = (&entry.stamp, &entry.context)
        {
            result.push(format!("助手补充：[{time}] {context}"));
            spare -= 1;
        }
    }
    result
}
