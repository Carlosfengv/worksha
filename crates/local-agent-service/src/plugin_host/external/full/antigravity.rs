//! The bridge stores facts and chronological events in one granted file.
//! Keep the signed reader's input bounded without granting a second path.
use super::super::{Checked, Result, fail};
use super::runtime::{Context, Job, bundled_source};
use local_agent_core::domain::{ConversationEvent, ConversationPage};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};

const ID: &str = "net.worksha.antigravity.source";
// Leave room for framing and escaping inside the worker's 512 KiB reply.
const PAGE_BYTES: usize = 320 * 1024;

pub(super) fn enabled(c: &Context) -> bool {
    c.package.manifest.id == ID
        && c.source.as_ref().is_some_and(|s| {
            s.text
                .lines()
                .next()
                .filter(|v| v.len() <= 256)
                .and_then(|v| serde_json::from_str::<Value>(v).ok())
                .is_some_and(|v| v["conversationPages"] == 1)
        })
        && bundled_source(&c.package.digest) == Some(ID)
}

#[derive(Deserialize)]
struct Row<'a> {
    #[serde(borrow)]
    fact: &'a RawValue,
    #[serde(borrow)]
    conversation: Option<&'a RawValue>,
}

pub(super) struct Window {
    count: usize,
    next: Option<String>,
}

impl Window {
    pub(super) fn finish(self, page: &mut ConversationPage) -> Result<()> {
        if !page.complete || page.next_cursor.is_some() || page.events.len() != self.count {
            return Err(fail("invalid_record"));
        }
        page.complete = self.next.is_none();
        page.next_cursor = self.next;
        Ok(())
    }
}

pub(super) fn project(mut c: Context, mut job: Job) -> Result<(Context, Job, Option<Window>)> {
    let source = c.source.as_mut().ok_or(fail("permission_denied"))?;
    let (input, window) = project_frame(&source.text, &mut job)?;
    source.text = input.into();
    Ok((c, job, window))
}

fn project_frame(frame: &str, job: &mut Job) -> Result<(String, Option<Window>)> {
    let mut lines = frame.lines();
    let header = lines.next().ok_or(fail("stale_snapshot"))?;
    let footer = lines.next_back().ok_or(fail("stale_snapshot"))?;
    if !frame.ends_with('\n') || footer.len() > 128 {
        return Err(fail("stale_snapshot"));
    }
    let head: Value = serde_json::from_str(header).checked("stale_snapshot")?;
    let tail: Value = serde_json::from_str(footer).checked("stale_snapshot")?;
    if !head["snapshot"].is_string()
        || head["snapshot"] != tail["commit"]
        || head["records"].as_u64() != Some(lines.clone().count() as u64)
    {
        return Err(fail("stale_snapshot"));
    }
    let mut scan = format!("{header}\n");
    for line in lines {
        let row: Row<'_> = serde_json::from_str(line).checked("invalid_record")?;
        match job {
            Job::Scan => {
                scan.push_str("{\"fact\":");
                scan.push_str(row.fact.get());
                scan.push_str("}\n");
            }
            Job::Conversation {
                native_id,
                cursor,
                anchor,
                ..
            } => {
                let Some(raw) = row.conversation else {
                    continue;
                };
                let fact: Value = serde_json::from_str(row.fact.get()).checked("invalid_record")?;
                if fact["kind"] != "session" || fact["value"]["nativeId"] != *native_id {
                    continue;
                }
                let events: Vec<&RawValue> =
                    serde_json::from_str(raw.get()).checked("invalid_record")?;
                let (page, next) = select(&events, cursor.take(), anchor.take())?;
                let window = Window {
                    count: page.len(),
                    next,
                };
                // The signed reader applies its normal page validation to this
                // one-row view. File revision and lease still cover the full frame.
                let input = json!({"fact":fact,"conversation":page}).to_string() + "\n";
                return Ok((input, Some(window)));
            }
            Job::Preflight => return Err(fail("invalid_input")),
        }
    }
    if !matches!(job, Job::Scan) {
        return Err(fail("not_found"));
    }
    scan.push_str(footer);
    scan.push('\n');
    Ok((scan, None))
}

fn select(
    events: &[&RawValue],
    cursor: Option<String>,
    anchor: Option<String>,
) -> Result<(Vec<ConversationEvent>, Option<String>)> {
    let (start, offset) = if let Some(id) = anchor {
        #[derive(Deserialize)]
        struct Anchor {
            #[serde(rename = "nativeId")]
            id: String,
        }
        let pos = events
            .iter()
            .position(|raw| serde_json::from_str::<Anchor>(raw.get()).is_ok_and(|e| e.id == id))
            .ok_or(fail("not_found"))?;
        (pos, 0)
    } else {
        let value = cursor.as_deref().unwrap_or("0");
        let (index, offset) = value.split_once(':').unwrap_or((value, "0"));
        (
            index.parse::<usize>().checked("invalid_input")?,
            offset.parse::<usize>().checked("invalid_input")?,
        )
    };
    let rest = events.get(start..).ok_or(fail("stale_snapshot"))?;
    if offset != 0 && rest.first().is_none_or(|e| e.get().len() <= PAGE_BYTES) {
        return Err(fail("invalid_input"));
    }
    let mut page = Vec::new();
    let mut remaining = PAGE_BYTES;
    for raw in rest.iter().take(40) {
        if raw.get().len() > remaining && !page.is_empty() {
            break;
        }
        let mut event: ConversationEvent =
            serde_json::from_str(raw.get()).checked("invalid_record")?;
        if raw.get().len() > PAGE_BYTES {
            // A single message can exceed a whole worker reply. Continue on
            // UTF-8 boundaries, attributing the invocation and usage only once.
            let text = event.text.take().ok_or(fail("resource_limit"))?;
            if offset >= text.len() || !text.is_char_boundary(offset) {
                return Err(fail("invalid_input"));
            }
            let end = text.floor_char_boundary((offset + 48 * 1024).min(text.len()));
            event.text = Some(text[offset..end].to_owned());
            if offset != 0 {
                event.native_id = format!("{}:{offset}", event.native_id);
                event.kind = "message-part".into();
                event.role = None;
                event.usage = None;
                event.response_id = None;
            }
            if serde_json::to_vec(&event).checked("invalid_record")?.len() > PAGE_BYTES {
                return Err(fail("resource_limit"));
            }
            page.push(event);
            if end < text.len() {
                return Ok((page, Some(format!("{start}:{end}"))));
            }
            break;
        }
        remaining -= raw.get().len();
        page.push(event);
    }
    let end = start + page.len();
    Ok((page, (end < events.len()).then(|| end.to_string())))
}
