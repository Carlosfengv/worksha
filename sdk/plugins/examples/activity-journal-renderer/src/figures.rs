//! Inline comparisons use only the values already visible in a saved note.
//! The host admits a numeric percentage for width; never interpolate CSS text.
use crate::report::text;

fn bar(value: f64, scale: f64) -> String {
    let width = value * 100.0 / scale;
    format!(r#"<span class="jr-track"><span style="width:{width:.2}%"></span></span>"#)
}

pub(super) fn fraction(cell: &str) -> Option<String> {
    let (n, d) = cell.trim().split_once('/')?;
    let n = n.parse::<u32>().ok()?;
    let d = d.parse::<u32>().ok()?;
    (d != 0 && n <= d).then(|| bar(n as f64, d as f64))
}

fn measure(raw: &str) -> Option<(&str, f64, &str, &str)> {
    let raw = raw.trim_start();
    let end = raw.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    if end > 14 || raw[..end].starts_with('.') || raw[..end].ends_with('.') {
        return None;
    }
    let value = raw[..end].parse::<f64>().ok()?;
    let suffix = raw[end..].trim_start();
    let unit = [
        "MiB", "GiB", "KiB", "MB", "GB", "KB", "ms", "s", "秒", "分钟", "小时", "毫米", "mm", "px",
        "%",
    ]
    .into_iter()
    .find(|u| suffix.starts_with(u))?;
    let tail = &suffix[unit.len()..];
    let label = &raw[..raw.len() - tail.len()];
    Some((label, value, unit, tail.trim_start()))
}

// Require two explicit, comparable measurements in a single statement.
// Do not turn a target, a range or an uncertain change into a result.
pub(super) fn comparison(paragraph: &str) -> Option<String> {
    for sentence in paragraph.split(['。', '！', '？', '；', '\n']) {
        if [
            "目标", "预计", "计划", "打算", "尝试", "希望", "可能", "如果", "建议", "拟从", "将从",
            "没有", "尚未", "未能", "不再", "回退", "撤销", "…",
        ]
        .iter()
        .any(|word| sentence.contains(word))
        {
            continue;
        }
        let Some((subject, pair)) = sentence.split_once('从') else {
            continue;
        };
        let Some((old, a, unit, verb)) = measure(pair) else {
            continue;
        };
        let Some(change) = [
            "降到",
            "降至",
            "减少到",
            "缩小到",
            "缩短到",
            "减至",
            "升至",
            "增加到",
            "增至",
            "提高到",
            "提高至",
            "改为",
            "改成",
            "调整为",
            "变成",
            "调整到",
        ]
        .into_iter()
        .find(|v| verb.starts_with(v)) else {
            continue;
        };
        let Some((new, b, other, tail)) = measure(&verb[change.len()..]) else {
            continue;
        };
        if a == b
            || other != unit
            || (!tail.is_empty() && !tail.starts_with(['，', ',', '、', '（', '。', ')', '）']))
        {
            continue;
        }
        let label = if subject.ends_with("安装包") && unit.ends_with('B') {
            "<figcaption>安装包体积</figcaption>"
        } else {
            ""
        };
        let scale = a.max(b);
        return Some(format!(
            r#"<figure class="jr-change">{label}<div><span>调整前</span>{}<b>{}</b></div><div><span>调整后</span>{}<b>{}</b></div></figure>"#,
            bar(a, scale),
            text(old),
            bar(b, scale),
            text(new)
        ));
    }
    None
}

// Expand a complete set of comparisons in plain prose only. A measurement
// stays exactly as written. Never supply units for adjacent bare numbers.
pub(super) fn comparison_table(paragraph: &str) -> Option<String> {
    let ratios = paragraph.matches('/').take(4).count() >= 4;
    if paragraph.len() > 4096 || (!ratios && paragraph.matches('→').take(2).count() < 2) {
        return None;
    }
    for sentence in paragraph.split_inclusive('。') {
        let cells = sentence.trim().trim_end_matches('。');
        if [
            "目标",
            "预期",
            "计划",
            "预计",
            "尚未",
            "如果",
            "希望",
            "建议",
            "可能",
            "没有",
            "未能",
            "否",
            "假设",
            "争取",
            "并非",
            "…",
            "撤销",
            "回退",
            "未定",
            "备选",
            "尝试",
            "待确认",
            "准备",
            "拟将",
            "尚待",
            "打算",
            "撤回",
            "暂缓",
            "未采用",
            "没改",
            "未改",
            "已取消",
            "后来取消",
        ]
        .iter()
        .any(|w| cells.contains(w))
        {
            continue;
        }
        let scores = if ratios {
            cells
                .split(['，', '；'])
                .take(9)
                .map(ratio_row)
                .collect::<Option<Vec<_>>>()
        } else {
            None
        };
        let (section, rows, bars) = if let Some(rows) = scores {
            (sentence, rows, true)
        } else {
            let part = sentence.split_inclusive('；').next()?;
            let Some(rows) = dimensions(part.trim_end_matches(['。', '；'])) else {
                continue;
            };
            (part, rows, false)
        };
        if !(2..=8).contains(&rows.len()) || rows.iter().filter(|(_, a, b)| a != b).count() < 2 {
            continue;
        }
        let (before, after) = paragraph.split_once(section)?;
        let mut html = String::new();
        let prose = |s: &str| {
            if s.trim().is_empty() {
                String::new()
            } else {
                format!("<p>{}</p>", text(s.trim()))
            }
        };
        html.push_str(&prose(before));
        html.push_str(
            "<table><thead><tr><th>对比项</th><th>之前</th><th>现在</th></tr></thead><tbody>",
        );
        for (label, a, b) in rows {
            html.push_str(&format!(
                "<tr><td>{}</td><td>{}{}</td><td>{}{}</td></tr>",
                text(label),
                text(a),
                if bars { fraction(a)? } else { String::new() },
                text(b),
                if bars { fraction(b)? } else { String::new() }
            ));
        }
        html.push_str("</tbody></table>");
        html.push_str(&prose(after));
        return Some(html);
    }
    None
}

fn dimensions(part: &str) -> Option<Vec<(&str, &str, &str)>> {
    fn value_unit(v: &str) -> Option<&str> {
        let n = v
            .trim_end_matches(|c: char| c.is_ascii_alphabetic())
            .trim_end();
        if n.is_empty()
            || n.len() > 14
            || n.starts_with('.')
            || n.ends_with('.')
            || !n.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            return None;
        }
        n.parse::<f64>().ok()?;
        let unit = v[n.len()..].trim();
        matches!(unit, "" | "mm" | "cm" | "px" | "rem").then_some(unit)
    }
    let mut rows = Vec::new();
    let mut unit = "";
    for item in part.split('，').take(9) {
        let (left, b) = item.split_once('→')?;
        let left = left.trim();
        let offset = left
            .rmatch_indices(char::is_whitespace)
            .take(2)
            .find_map(|(i, _)| value_unit(left[i..].trim()).map(|_| i))?;
        let (label, a, b) = (left[..offset].trim(), left[offset..].trim(), b.trim());
        if !(1..=18).contains(&label.chars().count())
            || !label
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '/' | ' ' | '-' | '_'))
            || !label.chars().any(char::is_alphabetic)
        {
            return None;
        }
        let u = value_unit(b)?;
        if rows.is_empty() {
            if u.is_empty() {
                return None;
            }
            unit = u;
        }
        if !u.is_empty() && u != unit {
            return None;
        }
        let before = value_unit(a)?;
        if !before.is_empty() && before != u {
            return None;
        }
        rows.push((label, a, b));
    }
    Some(rows)
}

fn ratio_row(part: &str) -> Option<(&str, &str, &str)> {
    let (label, a, b) = if let Some((left, right)) = part.split_once('→') {
        let (label, value) = left.trim_end().rsplit_once(char::is_whitespace)?;
        (label.trim_end_matches('从'), value, right)
    } else if let Some((label, values)) = part.rsplit_once('从') {
        let (a, b) = ["提升到", "提高到", "降到", "变成", "到"]
            .into_iter()
            .find_map(|verb| values.split_once(verb))?;
        (label, a, b)
    } else {
        let (label, value) = part.rsplit_once("仍为")?;
        (label, value, value)
    };
    let (label, a, b) = (label.trim(), a.trim(), b.trim());
    let denominator = |s: &str| s.split_once('/')?.1.parse::<u32>().ok();
    if !(1..=24).contains(&label.chars().count())
        || !label.chars().any(char::is_alphabetic)
        || label.contains(['/', '→', '：', '？', '<', '>'])
        || denominator(a)? != denominator(b)?
    {
        return None;
    }
    Some((label, a, b))
}
