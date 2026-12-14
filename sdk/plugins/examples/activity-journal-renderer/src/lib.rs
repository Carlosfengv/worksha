//! Read-only note and report presentation for the activity journal.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};
use serde::Deserialize;
use serde_json::json;

mod report;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    mode: String,
    title: String,
    time_label: String,
    markdown: String,
    request_count: Option<u64>,
    session_count: Option<u64>,
    insights: Option<report::Insights>,
    #[serde(default)]
    trend: Vec<report::Point>,
    #[serde(default)]
    image_projects: Vec<String>,
    #[serde(default)]
    image_info: Vec<ImageInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImageInfo {
    kind: Option<String>,
    time_label: Option<String>,
}

// The host verifies which project owns a picture. Older notes can have
// several topics for that project, and the first one may be unrelated.
struct Section {
    project: String,
    text: String,
    after: usize,
}

fn sections(events: &[Event<'_>]) -> Vec<Section> {
    let mut sections = Vec::<Section>::new();
    let mut depth = 0;
    let mut title = None;
    let mut in_paragraph = false;
    let mut first_paragraph = false;
    for (i, event) in events.iter().enumerate() {
        if matches!(event, Event::End(_)) {
            depth -= 1;
        }
        match event {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H2,
                ..
            }) if depth == 0 => {
                title = Some(String::new());
            }
            Event::End(TagEnd::Heading(HeadingLevel::H2)) if depth == 0 => {
                let Some(title) = title.take() else { continue };
                let (project, topic) = title.split_once('·').unwrap_or((&title, ""));
                sections.push(Section {
                    project: project.trim().to_owned(),
                    text: topic.to_owned(),
                    after: i + 1,
                });
                first_paragraph = true;
            }
            Event::Start(Tag::Paragraph) if depth == 0 => in_paragraph = true,
            Event::End(TagEnd::Paragraph) if depth == 0 => {
                if first_paragraph && let Some(section) = sections.last_mut() {
                    section.after = i + 1;
                    first_paragraph = false;
                }
                in_paragraph = false;
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some(heading) = &mut title {
                    heading.push_str(text);
                } else if in_paragraph && let Some(section) = sections.last_mut() {
                    section.text.push_str(text);
                }
            }
            _ => {}
        }
        if matches!(event, Event::Start(_)) {
            depth += 1;
        }
    }
    sections
}

fn image_position(sections: &[Section], project: &str, info: Option<&ImageInfo>) -> Option<usize> {
    let mut matches = sections.iter().filter(|s| s.project == project);
    let first = matches.next()?;
    // Legacy hosts supplied project names only.
    if info.is_none() || matches.next().is_none() {
        return Some(first.after);
    }
    let cues: &[&str] = match info.and_then(|i| i.kind.as_deref()) {
        Some("stl" | "3mf") => &["stl", "3mf", "建模", "切片", "模型预览", "3d 打印"],
        Some("screenshot") => &["截图", "截屏", "screenshot"],
        Some("preview") => &["效果图", "预览", "渲染图", "正视图"],
        _ => &[
            "截图",
            "截屏",
            "效果图",
            "渲染图",
            "配图",
            "插画",
            "图片",
            "screenshot",
        ],
    };
    let mut related = sections.iter().filter(|s| {
        if s.project != project {
            return false;
        }
        let text = s.text.to_ascii_lowercase();
        cues.iter().any(|term| text.contains(term))
    });
    let only = related.next()?;
    related.next().is_none().then_some(only.after)
}

// The document has no inline styles. Only literal colors may be used in
// plugin-owned rules, never CSS expressions or arbitrary Markdown text.
fn literal_color(value: &str) -> bool {
    if let Some(hex) = value.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|c| c.is_ascii_hexdigit());
    }
    let Some(rgb) = value.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) else {
        return false;
    };
    if rgb.len() > 40
        || !rgb
            .bytes()
            .all(|c| c.is_ascii_digit() || b". /%".contains(&c))
    {
        return false;
    }
    let channels = if let Some((channels, alpha)) = rgb.split_once('/') {
        let alpha = alpha.trim();
        let (number, limit) = alpha.strip_suffix('%').map_or((alpha, 1.0), |p| (p, 100.0));
        if !number.parse::<f64>().is_ok_and(|v| v <= limit) {
            return false;
        }
        channels
    } else {
        rgb
    };
    let mut parts = channels.split_ascii_whitespace();
    (0..3).all(|_| parts.next().is_some_and(|s| s.parse::<u8>().is_ok())) && parts.next().is_none()
}

// Keep the visible text of links and images. No model-supplied markup,
// destinations, local file references or interactive form controls.
fn prose(input: &Document, css: &mut String) -> String {
    let images = &input.image_projects;
    let markdown = &input.markdown;
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut in_cell = false;
    let mut swatches = 0;
    let events = Parser::new_ext(markdown, options).filter_map(|event| match event {
        Event::Html(_)
        | Event::InlineHtml(_)
        | Event::Start(Tag::Link { .. } | Tag::Image { .. })
        | Event::End(TagEnd::Link | TagEnd::Image) => None,
        Event::Start(Tag::TableCell) | Event::End(TagEnd::TableCell) => {
            in_cell = matches!(event, Event::Start(_));
            Some(event)
        }
        Event::Code(ref value) if in_cell && swatches < 32 && literal_color(value) => {
            // Split the backing into light and dark halves so alpha is visible.
            swatches += 1;
            css.push_str(&format!("\n.journal-report .jr-color-{swatches} b {{ background-color: {value}; }}"));
            Some(Event::Html(format!(
                r#"<span class="jr-swatch jr-color-{swatches}"><i><b></b></i><i><b></b></i></span><code>{value}</code>"#
            ).into()))
        }
        Event::SoftBreak => Some(Event::HardBreak),
        Event::TaskListMarker(done) => Some(Event::Text(if done { "☑ " } else { "☐ " }.into())),
        event => Some(event),
    });
    // Only the plugin chooses layout. Image slots contain numeric indexes into
    // the current note, never URLs or HTML taken from a conversation.
    let mut body = String::new();
    if images.is_empty() {
        html::push_html(&mut body, events);
        return body;
    }
    let mut layout: Vec<_> = events.collect();
    let sections = sections(&layout);
    let figure = |index: usize| {
        let info = input.image_info.get(index);
        let kind = match info.and_then(|item| item.kind.as_deref()) {
            Some("screenshot") => "产物截图",
            Some("preview") => "效果预览",
            Some("3mf") => "3MF 文件内的预览图",
            Some("stl") => "STL 模型预览",
            _ => "会话图片",
        };
        let time = info
            .and_then(|item| item.time_label.as_deref())
            .map(|label| format!(" · {}", report::text(label)))
            .unwrap_or_default();
        let project = report::text(&images[index]);
        Event::Html(format!(
            r#"<figure class="jr-image jr-output" data-session-image="{index}"><figcaption>{project} · {kind}{time}</figcaption></figure>"#
        ).into())
    };
    let mut inline = Vec::new();
    let mut extra = Vec::new();
    for (index, name) in images.iter().take(4).enumerate() {
        let info = input.image_info.get(index);
        if let Some(at) = image_position(&sections, name, info) {
            inline.push((at, index));
        } else if info.is_some() {
            extra.push(index);
        }
    }
    // Insert backwards so earlier Markdown positions remain valid.
    inline.sort_unstable();
    for (at, index) in inline.into_iter().rev() {
        layout.insert(at, figure(index));
    }
    if !extra.is_empty() {
        layout.push(Event::Html("<h2>本阶段产物</h2>".into()));
        layout.extend(extra.into_iter().map(figure));
    }
    html::push_html(&mut body, layout.into_iter());
    body
}

fn render(payload: &str) -> Result<String, String> {
    let input: Document = serde_json::from_str(payload).map_err(|_| "invalid_input")?;
    let mut css = include_str!("document.css").to_owned();
    let body = prose(&input, &mut css);
    let html = match input.mode.as_str() {
        "note" => format!(
            r#"<div class="journal-report"><div class="jr-prose jr-note">{body}</div></div>"#
        ),
        "report" => report::page(&input, &body),
        _ => return Err("invalid_input".into()),
    };
    Ok(json!({"html":html, "css":css}).to_string())
}

#[cfg(target_arch = "wasm32")]
mod component {
    wit_bindgen::generate!({path:"../../wit",world:"plugin"});
    struct Journal;

    impl Guest for Journal {
        fn invoke(method: String, payload: String) -> Result<String, String> {
            match method.as_str() {
                "plugin.initialize" => Ok(payload),
                "plugin.prepare" | "plugin.activate" | "plugin.health" | "plugin.deactivate"
                | "plugin.dispose" => Ok(r#"{"ready":true}"#.into()),
                "journal.render" => super::render(&payload),
                _ => Err("unsupported".into()),
            }
        }
    }

    export!(Journal);
}

#[cfg(test)]
mod tests;
