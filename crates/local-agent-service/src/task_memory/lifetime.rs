//! Inclusive local calendar deadlines. Derived from user evidence, never from
//! model-generated topics, the time of a scan or the last retrieval.
use super::{Entry, Kind, Task, decisions::Review};
use chrono::{Days, NaiveDate};

pub(super) fn source_day(at: Option<&str>) -> Option<NaiveDate> {
    Some(
        chrono::DateTime::parse_from_rfc3339(at?)
            .ok()?
            .with_timezone(&chrono::Local)
            .date_naive(),
    )
}

fn calendar_date(raw: &str) -> Option<NaiveDate> {
    let raw = raw.trim_start_matches([' ', ':', '：']);
    let date = raw
        .split(|c: char| !c.is_ascii_digit() && !matches!(c, '-' | '/' | '年' | '月' | '日'))
        .next()?;
    if !date.get(4..)?.starts_with(['-', '/', '年'])
        || raw[date.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
    {
        return None;
    }
    ["%Y-%m-%d", "%Y/%m/%d", "%Y年%m月%d日"]
        .iter()
        .find_map(|fmt| NaiveDate::parse_from_str(date, fmt).ok())
}

// Match a standalone lifetime clause. "优惠券有效期为 7 天" and "tokens
// are valid for 7 days" describe the business object, not this decision.
fn duration(clause: &str) -> Option<u64> {
    let s = clause
        .trim()
        .trim_matches('"')
        .trim_end_matches(['.', '!', '！']);
    let raw = if let Some(tail) = s
        .strip_prefix("valid for ")
        .or_else(|| s.strip_prefix("this decision is valid for "))
    {
        tail.strip_suffix(" days")
            .or_else(|| tail.strip_suffix(" day"))?
    } else {
        let s = s
            .strip_prefix("本约定")
            .or_else(|| s.strip_prefix("本决定"))
            .unwrap_or(s);
        s.strip_prefix("有效期为")
            .or_else(|| s.strip_prefix("有效期："))?
            .strip_suffix('天')?
    };
    let raw = raw.trim();
    if !raw.bytes().all(|v| v.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u64>().ok().filter(|n| *n > 0)
}

pub(super) fn until(text: &str, at: Option<&str>) -> Option<NaiveDate> {
    if !text.as_bytes().iter().any(u8::is_ascii_digit) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let dates = [
        "有效至",
        "有效期至",
        "有效期到",
        "有效期截至",
        "仅限至",
        "valid through ",
        "valid until ",
        "expires on ",
    ]
    .into_iter()
    .flat_map(|prefix| {
        lower.match_indices(prefix).filter_map(move |(index, _)| {
            if prefix.is_ascii() && text[..index].ends_with(|c: char| c.is_ascii_alphabetic()) {
                return None;
            }
            calendar_date(&text[index + prefix.len()..])
        })
    });
    let relative = lower
        .split(['，', ',', '。', '；', ';', '\n'])
        .filter_map(duration)
        .filter_map(|days| source_day(at)?.checked_add_days(Days::new(days - 1)));
    dates.chain(relative).min()
}

pub(super) fn deadline(text: &str, at: Option<&str>) -> Option<String> {
    until(text, at).map(|day| day.to_string())
}

// Never increase relevance. In particular a receipt (the system's own
// prediction) is not an endorsement and cannot refresh an aging record.
pub(super) fn penalty(task: &Task, entry: &Entry, day: NaiveDate) -> f32 {
    if !task.automatic
        || entry.valid_through.is_some()
        || until(&entry.text, entry.at.as_deref()).is_some()
    {
        return 0.;
    }
    let age = source_day(entry.at.as_deref()).map(|at| (day - at).num_days().max(0) as f32);
    if entry.kind == Kind::FollowUp {
        return age.map_or(0.5, |days| (days / 30.).clamp(0., 1.));
    }
    let stale = age.map_or(0.5, |days| ((days - 90.) / 275.).clamp(0., 1.));
    if task.review == Some(Review::Applied) {
        stale * 0.5
    } else {
        0.5 + stale * 0.5
    }
}

pub(super) fn search_penalty(task: &Task, day: NaiveDate) -> f32 {
    if task.review == Some(Review::Withdrawn) {
        return 2.;
    }
    task.entries
        .iter()
        .filter(|e| e.author == "用户" && !task.expired(e, day))
        .map(|e| penalty(task, e, day))
        .reduce(f32::min)
        .map_or(2., |p| p * 0.06)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inclusive_duration_uses_source_calendar_day_and_never_refreshes_on_read() {
        let stamp = Some("2024-02-27T12:30:00+08:00");
        let start = source_day(stamp).unwrap();
        for s in [
            "报表采用 CSV，有效期为 3 天。",
            "Use CSV, VALID FOR 3 days.",
            "本决定有效期为3天",
        ] {
            assert_eq!(until(s, stamp), start.checked_add_days(Days::new(2)));
            assert_eq!(until(s, None), None);
        }
        assert_eq!(until("valid for 1 day", stamp), Some(start));
        assert_eq!(
            until("有效期为7天，另有效至2024年2月28日", stamp),
            "2024-02-28".parse().ok()
        );
    }
    #[test]
    fn parse_calendar_dates_without_mistaking_product_facts_for_deadlines() {
        for s in [
            "有效期截至2024/2/29",
            "有效至：2024年2月29日",
            "valid until 2024-02-29",
        ] {
            assert_eq!(deadline(s, None).as_deref(), Some("2024-02-29"));
        }
        for s in [
            "优惠券有效期为7天",
            "tickets are valid for 30 days",
            "重试7天",
            "invalid until 2024-02-29",
            "有效期为0天",
            "有效期为2天左右",
            "发布日2024年2月28日",
            "有效至2023年2月29日",
            "有效至2024-02-290",
            "有效期为18446744073709551616天",
        ] {
            assert_eq!(until(s, Some("2024-01-01T03:00:00Z")), None, "{s}");
        }
    }
}
