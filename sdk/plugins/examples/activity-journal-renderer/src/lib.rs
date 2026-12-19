//! Read-only note and report presentation for the activity journal.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};
use serde::Deserialize;
use serde_json::json;

mod figures;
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
    project_names: Vec<String>,
    #[serde(default)]
    image_info: Vec<ImageInfo>,
    image_status: Option<String>,
    #[serde(default)]
    delivery_info: Vec<DeliveryInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeliveryInfo {
    project: String,
    kind: String,
    time_label: String,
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
    start: usize,
    project: String,
    topic: String,
    after: usize,
    paragraphs: Vec<Paragraph>,
}

struct Paragraph {
    text: String,
    after: usize,
}

fn sections(events: &[Event<'_>]) -> Vec<Section> {
    let mut sections = Vec::<Section>::new();
    let mut depth = 0;
    let mut title = None;
    let mut start = 0;
    let mut paragraph = None;
    for (i, event) in events.iter().enumerate() {
        if matches!(event, Event::End(_)) {
            depth -= 1;
        }
        match event {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H2,
                ..
            }) if depth == 0 => {
                start = i;
                title = Some(String::new());
            }
            Event::End(TagEnd::Heading(HeadingLevel::H2)) if depth == 0 => {
                let Some(title) = title.take() else { continue };
                let (project, topic) = title.split_once('·').unwrap_or((&title, ""));
                sections.push(Section {
                    start,
                    project: project.trim().to_owned(),
                    topic: topic.to_ascii_lowercase(),
                    after: i + 1,
                    paragraphs: Vec::new(),
                });
            }
            Event::Start(Tag::Paragraph) if depth == 0 => paragraph = Some(String::new()),
            Event::End(TagEnd::Paragraph) if depth == 0 => {
                if let (Some(section), Some(text)) = (sections.last_mut(), paragraph.take()) {
                    if section.paragraphs.is_empty() {
                        section.after = i + 1;
                    }
                    section.paragraphs.push(Paragraph { text, after: i + 1 });
                }
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some(heading) = &mut title {
                    heading.push_str(text);
                } else if let Some(text_so_far) = &mut paragraph {
                    text_so_far.push_str(text);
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

// Keep the result of the work next to its explanation. The host owns the
// actual filename or commit URL and replaces only a numbered slot.
fn delivery_rows(
    items: &[DeliveryInfo],
    sections: &[Section],
    end: usize,
) -> Vec<(usize, Event<'static>)> {
    let mut groups = Vec::<(&str, String)>::new();
    for (i, item) in items.iter().take(16).enumerate() {
        let kind = match item.kind.as_str() {
            "html" => "HTML",
            "file" => "文件",
            "commit" => "Git",
            _ => continue,
        };
        if !groups.iter().any(|(project, _)| *project == item.project) {
            groups.push((&item.project, String::new()));
        }
        let Some((_, rows)) = groups.iter_mut().find(|(name, _)| *name == item.project) else {
            continue;
        };
        rows.push_str(&format!(r#"<div class="jr-delivery"><small>{kind} · {}</small><span data-session-delivery="{i}"></span></div>"#,report::text(&item.time_label)));
    }
    groups
        .into_iter()
        .map(|(project, rows)| {
            let mut matching = sections
                .iter()
                .enumerate()
                .filter(|(_, s)| s.project == project);
            let (at, heading) = match (matching.next(), matching.next()) {
                (Some((index, _)), None) => (
                    sections.get(index + 1).map_or(end, |s| s.start),
                    String::new(),
                ),
                _ => (
                    end,
                    format!("<strong>{} · 本时段交付</strong>", report::text(project)),
                ),
            };
            (
                at,
                Event::Html(
                    format!(r#"<section class="jr-deliveries">{heading}{rows}</section>"#).into(),
                ),
            )
        })
        .collect()
}

fn image_position(
    sections: &[Section],
    project: &str,
    info: Option<&ImageInfo>,
    multiple: bool,
) -> Option<usize> {
    let mut matches = sections.iter().filter(|s| s.project == project);
    let first = matches.next()?;
    // Legacy hosts supplied project names only.
    if info.is_none() {
        return Some(first.after);
    }
    let cues: &[&str] = match info.and_then(|i| i.kind.as_deref()) {
        Some("stl" | "3mf") => &["stl", "3mf", "建模", "切片", "模型预览", "3d 打印"],
        Some("screenshot") => &["截图", "截屏", "screenshot"],
        Some("design") => &[
            "设计稿",
            "设计方案",
            "概念稿",
            "对比图",
            "对比稿",
            "图标",
            "封面",
            "logo",
            "插画",
            "海报",
        ],
        Some("preview") => &[
            "效果图",
            "预览",
            "渲染图",
            "正视图",
            "正式版",
            "定稿",
            "logo",
            "图标",
            "标志",
        ],
        _ => &[
            "图标",
            "logo",
            "封面",
            "海报",
            "设计稿",
            "概念稿",
            "对比图",
            "对比稿",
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
    // The same project often has several independent changes under one
    // heading. Place an image beside the only matching paragraph. If two
    // topics could be the subject, keep the figure in the output gallery.
    let related = |text: &str| {
        let lower = text.to_ascii_lowercase();
        cues.iter().any(|term| lower.contains(term))
    };
    let paragraphs = sections
        .iter()
        .filter(|s| s.project == project)
        .flat_map(|s| &s.paragraphs);
    // A comparison and a finished preview can both mention the same icon.
    // A unique stage marker is stronger than a shared subject in that case.
    if multiple {
        let stage: &[&str] = match info.and_then(|i| i.kind.as_deref()) {
            Some("design") => &["对比稿", "对比图", "概念稿", "候选稿", "备选稿"],
            Some("preview") => &["正式版", "最终稿", "最终版", "成品图"],
            _ => &[],
        };
        let mut candidates = paragraphs
            .clone()
            .filter(|p| stage.iter().any(|marker| p.text.contains(marker)));
        if let Some(p) = candidates.next() {
            return candidates.next().is_none().then_some(p.after);
        }
    }
    let mut paragraphs = paragraphs.filter(|p| related(&p.text));
    if let Some(paragraph) = paragraphs.next() {
        return paragraphs.next().is_none().then_some(paragraph.after);
    }
    if matches.next().is_none() {
        return Some(first.after);
    }
    let mut headings = sections
        .iter()
        .filter(|s| s.project == project && related(&s.topic));
    let only = headings.next()?;
    headings.next().is_none().then_some(only.after)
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
    let mut layout: Vec<_> = events.collect();
    let mut sections = sections(&layout);
    // Historical notes may use brand spelling instead of the project directory
    // name. Only attach on a unique full-name match. Prefixes are not aliases.
    let names: std::collections::BTreeSet<_> = input
        .project_names
        .iter()
        .chain(images)
        .chain(input.delivery_info.iter().map(|d| &d.project))
        .collect();
    let key = |name: &str| name.to_lowercase().replace(['-', '_', ' '], "");
    for section in &mut sections {
        let alias = key(&section.project);
        if alias.is_empty() || names.contains(&section.project) {
            continue;
        }
        let mut matches = names.iter().filter(|name| key(name) == alias);
        if let Some(name) = matches.next()
            && matches.next().is_none()
        {
            section.project.clone_from(name);
        }
    }
    let figure = |index: usize| {
        let info = input.image_info.get(index);
        let kind = match info.and_then(|item| item.kind.as_deref()) {
            Some("screenshot") => "产物截图",
            Some("design") => "设计图",
            Some("generated") => "生成图片",
            Some("progress") => "过程预览",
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
        let multiple = images.iter().take(4).filter(|n| *n == name).count() > 1;
        if let Some(at) = image_position(&sections, name, info, multiple) {
            inline.push((at, figure(index)));
        } else if info.is_some() {
            extra.push(index);
        }
    }
    for paragraph in sections.iter().flat_map(|s| &s.paragraphs) {
        if inline.len() >= 8 {
            break;
        }
        if !inline.iter().any(|(at, _)| *at == paragraph.after)
            && let Some(html) = figures::comparison(&paragraph.text)
        {
            inline.push((paragraph.after, Event::Html(html.into())));
        }
    }
    // Add bars only to complete fraction cells. Preserve the exact original
    // Markdown, including code formatting and accessibility text.
    for (i, cell) in layout.windows(3).enumerate() {
        if inline.len() >= 40 {
            break;
        }
        if let [
            Event::Start(Tag::TableCell),
            Event::Text(v) | Event::Code(v),
            Event::End(TagEnd::TableCell),
        ] = cell
            && let Some(html) = figures::fraction(v)
        {
            inline.push((i + 2, Event::Html(html.into())));
        }
    }
    inline.extend(delivery_rows(&input.delivery_info, &sections, layout.len()));
    if input.delivery_info.len() >= 16 {
        inline.push((
            layout.len(),
            Event::Html(
                r#"<p class="jr-hint">本篇最多显示 16 项交付物，其他文件可在原会话里查看。</p>"#
                    .into(),
            ),
        ));
    }
    inline.sort_by_key(|(at, _)| *at);
    for (at, event) in inline.into_iter().rev() {
        layout.insert(at, event);
    }
    if !extra.is_empty() {
        layout.push(Event::Html("<h2>本阶段产物</h2>".into()));
        layout.extend(extra.into_iter().map(figure));
    }
    // Expand only plain paragraphs after all project/attachment positions are
    // resolved. Links, code, emphasis and existing Markdown tables stay intact.
    let tables = layout
        .windows(3)
        .enumerate()
        .filter_map(|(i, events)| {
            if let [
                Event::Start(Tag::Paragraph),
                Event::Text(s),
                Event::End(TagEnd::Paragraph),
            ] = events
            {
                return figures::comparison_table(s).map(|html| (i, html));
            }
            None
        })
        .take(4)
        .collect::<Vec<_>>();
    for (i, html) in tables.into_iter().rev() {
        layout.splice(i..i + 3, [Event::Html(html.into())]);
    }
    html::push_html(&mut body, layout.into_iter());
    if images.is_empty() {
        match input.image_status.as_deref() {
            Some("outside") => body.push_str(r#"<p class="jr-hint">有些配图在已授权目录之外。可在插件设置的「产物快照」中添加图片目录。若已添加，请检查系统是否允许 Worksha 访问该文件夹。</p>"#),
            Some("unavailable") => body.push_str(r#"<p class="jr-hint">找到了配图记录，但未能读取当时的版本。请检查文件是否已被移动或覆盖，以及系统是否允许 Worksha 访问该文件夹。</p>"#),
            _ => {}
        }
    }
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
