use super::Document;
use serde::Deserialize;
use std::fmt::Write;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Insights {
    projects: Vec<Project>,
    unassigned_sessions: u64,
    sessions_with_writes: u64,
    sessions_with_issues: u64,
    successful_requests: u64,
    failed_requests: u64,
    interrupted_requests: u64,
    attempt_count: Option<u64>,
    recovered_requests: Option<u64>,
    partial: bool,
}

#[derive(Deserialize)]
struct Project {
    name: String,
    sessions: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Point {
    date_key: String,
    time_label: String,
    session_count: u64,
    request_count: u64,
}

// All interpolated strings except generated Markdown go into text nodes.
pub(super) fn text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn trend(series: &[Point], page: &mut String) {
    if series.len() < 2 {
        return;
    }
    let sessions = series.iter().any(|p| p.session_count > 0);
    let value = |p: &Point| {
        if sessions {
            p.session_count
        } else {
            p.request_count
        }
    };
    let max = series.iter().map(value).max().unwrap_or(0);
    if max == 0 {
        return;
    }
    let label = if sessions {
        "活跃会话"
    } else {
        "网关请求"
    };
    write!(
        page,
        r#"<figure class="jr-trend"><figcaption>{label} · 最近 {} 篇</figcaption><ol>"#,
        series.len()
    )
    .unwrap();
    for point in series {
        let count = value(point);
        let height = 75.0 * count as f64 / max as f64;
        let date = text(point.date_key.get(5..).unwrap_or(&point.date_key));
        let time = point
            .time_label
            .split_whitespace()
            .last()
            .filter(|s| s.contains(':'))
            .map(|s| format!("<br>{}", text(s)))
            .unwrap_or_default();
        write!(page, r#"<li><div><b>{count}</b><span style="height:{height:.2}%"></span></div><small>{date}{time}</small></li>"#).unwrap();
    }
    page.push_str("</ol><p>从左到右按时间排列，最右是本篇。只比较同一整理频率下不重叠的时段，每篇单独计数，时段长短可能不同。</p></figure>");
}

fn projects(facts: &Insights, total: u64) -> Vec<(&str, u64)> {
    let mut rows = vec![];
    let mut other = total.saturating_sub(facts.unassigned_sessions);
    for p in &facts.projects {
        rows.push((p.name.as_str(), p.sessions));
        other = other.saturating_sub(p.sessions);
    }
    if other > 0 {
        rows.push(("其他项目", other));
    }
    if facts.unassigned_sessions > 0 {
        rows.push(("未归属项目", facts.unassigned_sessions));
    }
    rows
}

fn insights(input: &Document, out: &mut String) {
    let Some(requests) = input.request_count else {
        return;
    };
    let Some(total) = input.session_count else {
        write!(out, r#"<p class="jr-hint">这篇旧笔记共记录 {requests} 条活动，当时未区分会话和网关请求。</p>"#).unwrap();
        return;
    };
    let facts = input.insights.as_ref();
    let rows = facts.map(|d| projects(d, total)).unwrap_or_default();
    out.push_str(r#"<div class="jr-summary">"#);
    if let Some(d) = facts
        && let Some(p) = d.projects.first()
        && p.sessions > 0
        && rows.iter().skip(1).all(|(_, n)| *n < p.sessions)
    {
        write!(
            out,
            "<p>这段时间，{total} 个活跃会话中有 <strong>{} 个来自 {}</strong>。</p>",
            p.sessions,
            text(&p.name)
        )
        .unwrap();
    } else {
        write!(
            out,
            "<p>这段时间记录到 <strong>{total} 个活跃会话</strong>。</p>"
        )
        .unwrap();
    }
    if let Some(d) = facts {
        if d.sessions_with_writes > 0 {
            write!(
                out,
                "<p>{} 个会话有文件写入成功的记录。</p>",
                d.sessions_with_writes
            )
            .unwrap();
        }
        if d.sessions_with_issues > 0 {
            write!(
                out,
                "<p>{} 个会话出现过调用报错或中断。</p>",
                d.sessions_with_issues
            )
            .unwrap();
        }
    }
    if requests == 0 {
        out.push_str("<p>这个时段没有记录到网关请求。</p>");
    } else {
        write!(out, "<p>网关收到 {requests} 条请求").unwrap();
        if let Some(d) = facts {
            write!(
                out,
                "，其中 {} 条成功、{} 条失败、{} 条中断",
                d.successful_requests, d.failed_requests, d.interrupted_requests
            )
            .unwrap();
            let unknown = requests
                .saturating_sub(d.successful_requests)
                .saturating_sub(d.failed_requests)
                .saturating_sub(d.interrupted_requests);
            if unknown > 0 {
                write!(out, "，另有 {unknown} 条状态未分类").unwrap();
            }
            if let Some(attempts) = d.attempt_count.filter(|&n| n > requests) {
                write!(out, "。共尝试 {attempts} 次").unwrap();
                if let Some(recovered) = d.recovered_requests.filter(|&n| n > 0) {
                    write!(out, "，成功请求中有 {recovered} 条经重试恢复").unwrap();
                }
            }
        }
        out.push_str("。</p>");
    }
    out.push_str("</div>");
    if facts.is_some_and(|d| d.partial) {
        out.push_str(
            r#"<p class="jr-hint">部分来源或记录未覆盖，以下统计只包含已观测的活动。</p>"#,
        );
    }
    if facts.is_none() {
        out.push_str(
            r#"<p class="jr-hint">这篇笔记没有保存项目和事件明细，报告只使用留存的总数。</p>"#,
        );
    }
    out.push_str(r#"<div class="jr-figures">"#);
    if !rows.is_empty() {
        out.push_str(
            r#"<figure class="jr-projects"><figcaption>按项目看活跃会话</figcaption><ol>"#,
        );
        for (name, count) in rows {
            let width = 100.0 * count as f64 / total.max(1) as f64;
            write!(out,r#"<li><span>{}</span><span class="jr-track"><span style="width:{width:.2}%"></span></span><b>{count}</b></li>"#,text(name)).unwrap();
        }
        out.push_str(
            "</ol><p>按项目名称归类。同一会话只计一次，条形长度表示会话占比。</p></figure>",
        );
    }
    trend(&input.trend, out);
    out.push_str("</div>");
}

pub(super) fn page(input: &Document, body: &str) -> String {
    let mut out = format!(
        r#"<article class="journal-report"><header><span>活动洞察</span><span>{}</span></header><h1>{}</h1>"#,
        text(&input.time_label),
        text(&input.title)
    );
    write!(
        out,
        r#"<figure class="jr-image" data-illustration></figure><div class="jr-prose">{body}</div>"#
    )
    .unwrap();
    // Start with the actual work even when no illustration was delivered.
    insights(input, &mut out);
    out.push_str("</article>");
    out
}
