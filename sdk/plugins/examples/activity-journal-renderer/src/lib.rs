//! Read-only note and report presentation for the activity journal.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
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
}

// Keep the visible text of links and images. No model-supplied markup,
// destinations, local file references or interactive form controls.
fn prose(markdown: &str) -> String {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let events = Parser::new_ext(markdown, options).filter_map(|event| match event {
        Event::Html(_)
        | Event::InlineHtml(_)
        | Event::Start(Tag::Link { .. } | Tag::Image { .. })
        | Event::End(TagEnd::Link | TagEnd::Image) => None,
        Event::SoftBreak => Some(Event::HardBreak),
        Event::TaskListMarker(done) => Some(Event::Text(if done { "☑ " } else { "☐ " }.into())),
        event => Some(event),
    });
    let mut body = String::new();
    html::push_html(&mut body, events);
    body
}

fn render(payload: &str) -> Result<String, String> {
    let input: Document = serde_json::from_str(payload).map_err(|_| "invalid_input")?;
    let body = prose(&input.markdown);
    let html = match input.mode.as_str() {
        "note" => format!(
            r#"<div class="journal-report"><div class="jr-prose jr-note">{body}</div></div>"#
        ),
        "report" => report::page(&input, &body),
        _ => return Err("invalid_input".into()),
    };
    Ok(json!({"html":html, "css":include_str!("document.css")}).to_string())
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
