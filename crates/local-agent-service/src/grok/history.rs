//! Convert Grok's on-disk sessions to the signed guest's framed fact stream.
mod daemon;
mod jsonl;
#[cfg(test)]
mod tests;

use crate::plugin_host::external::{Checked, Result, fail};
use chrono::{DateTime, Utc};
use local_agent_core::providers::files;
use serde_json::{Value, json};
use std::os::unix::fs::MetadataExt;
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

const MAX_SESSIONS: usize = 96;
const MAX_EVENTS: usize = 200;
const MAX_TEXT: usize = 4096;
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone)]
struct Entry {
    dir: PathBuf,
    daemon: bool,
    modified: i64,
}
fn dirs(path: &Path, limit: usize) -> Result<Vec<PathBuf>> {
    files::checked_path(path).checked("permission_denied")?;
    let entries = match fs::read_dir(path) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(_) => return Err(fail("permission_denied")),
    };
    let mut dirs = Vec::new();
    for (index, entry) in entries.take(limit + 1).enumerate() {
        if index == limit {
            return Err(fail("resource_limit"));
        }
        let e = entry.checked("unavailable")?;
        if e.file_type().checked("unavailable")?.is_dir() {
            dirs.push(e.path());
        }
    }

    Ok(dirs)
}
const DAEMON_FILES: &[&str] = &[
    "meta.json",
    "session.sqlite",
    "session.sqlite-wal",
    "usage.json",
    "grok-session-model",
];
const LEGACY_FILES: &[&str] = &["summary.json", "updates.jsonl", "signals.json"];

fn index(root: &Path) -> Result<Vec<Entry>> {
    let mut list = Vec::new();
    let add = |list: &mut Vec<Entry>, dir: PathBuf, daemon: bool| {
        let summary = dir.join(if daemon { "meta.json" } else { "summary.json" });
        if let Ok(m) = summary.symlink_metadata()
            && m.is_file()
        {
            let files = if daemon { DAEMON_FILES } else { LEGACY_FILES };
            let mut modified = m.mtime();
            for f in files {
                if let Ok(fm) = dir.join(f).symlink_metadata()
                    && fm.is_file()
                {
                    modified = modified.max(fm.mtime());
                }
            }
            list.push(Entry {
                dir,
                daemon,
                modified,
            });
        }
    };
    for session in dirs(&root.join("agent-host/sessions"), 4096)? {
        add(&mut list, session, true);
    }
    for project in dirs(&root.join("sessions"), 1024)? {
        for session in dirs(&project, 4096)? {
            add(&mut list, session, false);
        }
        if list.len() > 8192 {
            return Err(fail("resource_limit"));
        }
    }
    list.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.dir.cmp(&b.dir)));
    Ok(list)
}
pub(crate) fn fingerprint(root: &Path) -> Result<String> {
    let mut key = Vec::new();
    let entries = index(root)?;
    key.extend(entries.len().to_le_bytes());
    for e in entries.into_iter().take(MAX_SESSIONS) {
        key.extend(e.dir.as_os_str().as_encoded_bytes());
        key.push(0);
        let names = if e.daemon { DAEMON_FILES } else { LEGACY_FILES };
        for f in names {
            if let Ok(m) = e.dir.join(f).symlink_metadata() {
                for n in [m.ino(), m.len(), m.mtime() as u64, m.mtime_nsec() as u64] {
                    key.extend(n.to_le_bytes());
                }
            }
        }
    }
    Ok(files::hash(&key))
}
fn json_file(path: &Path) -> Result<Value> {
    let data = files::read(path).checked("permission_denied")?;
    match data.bytes {
        Some(bytes) => serde_json::from_slice(&bytes).checked("invalid_record"),
        None => Ok(Value::Null),
    }
}
fn short(s: &str, n: usize) -> String {
    let mut end = n.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}
fn label(s: &str, n: usize) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    short(&cleaned.split_whitespace().collect::<Vec<_>>().join(" "), n)
}
fn clean_model(raw: Option<&str>) -> Option<String> {
    raw.map(|m| label(m, 195)).filter(|m| !m.is_empty())
}
fn is_uuid_like(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() == 36
        && bytes[8] == b'-'
        && bytes[13] == b'-'
        && bytes[18] == b'-'
        && bytes[23] == b'-'
    {
        return bytes
            .iter()
            .enumerate()
            .all(|(i, b)| matches!(i, 8 | 13 | 18 | 23) || b.is_ascii_hexdigit());
    }
    bytes.len() == 32 && bytes.iter().all(u8::is_ascii_hexdigit)
}
fn is_placeholder_title(s: &str, id: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty()
        || is_uuid_like(trimmed)
        || (trimmed == id.trim() && (id.len() >= 16 || id.contains('-')))
    {
        return true;
    }
    matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "new session" | "new agent" | "new chat" | "untitled" | "grok session"
    )
}
pub(super) fn extract_user_query(raw: &str) -> Option<String> {
    if let Some(start) = raw.find("<user_query>") {
        let rest = &raw[start + "<user_query>".len()..];
        let inner = rest
            .find("</user_query>")
            .map_or(rest, |end| &rest[..end])
            .trim();
        return (!inner.is_empty()).then(|| inner.to_owned());
    }
    let mut text = raw.trim();
    const WRAPPER_TAGS: &[&str] = &[
        "user_info",
        "environment_context",
        "attached_files",
        "system-reminder",
        "system_instruction",
        "context",
        "instructions",
    ];
    loop {
        let mut stripped = false;
        for tag in WRAPPER_TAGS {
            let open = format!("<{tag}>");
            let close = format!("</{tag}>");
            if let Some(after_open) = text.strip_prefix(&open) {
                if let Some(end) = after_open.find(&close) {
                    text = after_open[end + close.len()..].trim_start();
                    stripped = true;
                    break;
                }
                return None;
            }
        }
        if !stripped {
            break;
        }
    }
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
fn clean_title(raw: Option<&str>, id: &str) -> Option<String> {
    let raw = raw?;
    let unwrapped = extract_user_query(raw)?;
    let cleaned = label(&unwrapped, 480);
    (!is_placeholder_title(&cleaned, id)).then_some(cleaned)
}
fn iso(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.to_rfc3339());
    }
    let n = v.as_i64()?;
    let dt = if n.unsigned_abs() > 100_000_000_000 {
        DateTime::<Utc>::from_timestamp_millis(n)
    } else {
        DateTime::<Utc>::from_timestamp(n, 0)
    };
    dt.map(|dt| dt.to_rfc3339())
}
fn usage(input: &Value) -> Value {
    let pick = |names: &[&str]| names.iter().find_map(|k| input[*k].as_u64());
    let input_tokens = pick(&["inputTokens", "input_tokens", "prompt_tokens"]);
    let output_tokens = pick(&["outputTokens", "output_tokens", "completion_tokens"]);
    let total_tokens = pick(&["totalTokens", "total_tokens"]).or_else(|| {
        input_tokens
            .zip(output_tokens)
            .map(|(i, o)| i.saturating_add(o))
    });
    let cached_input_tokens = pick(&["cachedReadTokens", "cached_input_tokens"])
        .filter(|c| input_tokens.is_none_or(|i| *c <= i));
    let cache_write_input_tokens = pick(&["cacheCreationTokens", "cache_write_input_tokens"]);
    let reasoning_output_tokens = pick(&["reasoningTokens", "reasoning_output_tokens"])
        .filter(|r| output_tokens.is_none_or(|o| *r <= o));
    json!({
        "inputTokens": input_tokens.map(|v| v.to_string()),
        "outputTokens": output_tokens.map(|v| v.to_string()),
        "totalTokens": total_tokens.map(|v| v.to_string()),
        "cachedInputTokens": cached_input_tokens.map(|v| v.to_string()),
        "cacheWriteInputTokens": cache_write_input_tokens.map(|v| v.to_string()),
        "reasoningOutputTokens": reasoning_output_tokens.map(|v| v.to_string()),
    })
}

struct Session {
    id: String,
    title: String,
    has_title: bool,
    first_user_title: Option<String>,
    project: Option<String>,
    created: Option<String>,
    updated: Option<String>,
    model: Option<String>,
    usage: Value,
    events: Vec<Value>,
    responses: Vec<Value>,
    partial: bool,
}
impl Session {
    fn from_meta(
        id: &str,
        title: Option<&str>,
        project: Option<&str>,
        created: Option<String>,
        updated: Option<String>,
    ) -> Self {
        let resolved = clean_title(title, id);
        let has_title = resolved.is_some();
        let title = resolved
            .or_else(|| {
                let fallback = label(id, 480);
                (!fallback.is_empty()).then_some(fallback)
            })
            .unwrap_or_else(|| "Grok Session".to_owned());
        Self {
            id: id.into(),
            title,
            has_title,
            first_user_title: None,
            project: project
                .map(str::to_owned)
                .filter(|p| !p.is_empty() && p.len() <= 2048 && !p.chars().any(char::is_control)),
            created,
            updated,
            model: None,
            usage: usage(&Value::Null),
            events: vec![],
            responses: vec![],
            partial: false,
        }
    }
    fn set_title(&mut self, raw: Option<&str>) {
        if let Some(title) = clean_title(raw, &self.id) {
            self.title = title;
            self.has_title = true;
        }
    }
    fn finalize_title(&mut self) {
        if !self.has_title
            && let Some(title) = self.first_user_title.take()
        {
            self.title = title;
            self.has_title = true;
        }
    }
    fn push(&mut self, key: &str, role: &str, kind: &str, text: &str, model: Option<&str>) {
        if text.is_empty() {
            return;
        }
        if role == "user"
            && kind == "message"
            && self.first_user_title.is_none()
            && let Some(extracted) = extract_user_query(text)
        {
            let first_line = extracted
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or(&extracted);
            let candidate = label(first_line, 120);
            if !is_placeholder_title(&candidate, &self.id) {
                self.first_user_title = Some(candidate);
            }
        }
        let id = format!("{}:{key}", self.id);
        let text_limit = short(text, MAX_TEXT);
        self.partial |= text_limit.len() != text.len();
        self.events.push(json!({
            "id":id, "nativeId":id, "turnId":id, "kind":kind, "role":role,
            "status":"recorded", "text":text_limit, "input":null, "output":null,
            "model":clean_model(model), "responseId":null, "usage":null
        }));
    }
    fn response(&mut self, key: &str, first: usize, at: Option<String>, model: Option<&str>) {
        if self.events.len() <= first {
            return;
        }
        let id = format!("{}:{key}", self.id);
        for event in &mut self.events[first..] {
            event["responseId"] = json!(id);
            event["turnId"] = json!(id);
        }
        self.responses.push(fact(
            "response",
            json!({
                "nativeId":id, "sessionRef":self.id, "productId":super::PRODUCT,
                "occurredAt":at, "model":clean_model(model), "outcome":"unknown",
                "usage":usage(&Value::Null), "reportedResponseId":null, "durationMs":null
            }),
        ));
    }
    fn trim_front(&mut self, limit: usize) {
        if self.events.len() <= limit {
            return;
        }
        let drop_count = self.events.len() - limit;
        self.events.drain(..drop_count);
        self.partial = true;
        let kept: HashSet<String> = self
            .events
            .iter()
            .filter_map(|e| e["responseId"].as_str().map(str::to_owned))
            .collect();
        self.responses.retain(|r| {
            r["fact"]["value"]["nativeId"]
                .as_str()
                .is_some_and(|id| kept.contains(id))
        });
    }
}
fn fact(kind: &str, value: Value) -> Value {
    json!({"fact":{"kind":kind,"value":value}})
}

pub(crate) fn snapshot(root: &Path) -> Result<Vec<u8>> {
    let entries = index(root)?;
    let mut partial = entries.len() > MAX_SESSIONS;
    let mut projects = BTreeMap::new();
    let mut rows = vec![];
    let mut seen = HashSet::new();
    let mut bytes = 0;
    for entry in entries.iter().take(MAX_SESSIONS) {
        let read = if entry.daemon {
            daemon::read(&entry.dir)
        } else {
            jsonl::read(&entry.dir)
        };
        let Ok(s) = read else {
            partial = true;
            continue;
        };
        if !seen.insert(s.id.clone()) {
            continue;
        }
        let project = s
            .project
            .as_ref()
            .map(|p| format!("project-{}", &files::hash(p.as_bytes())[..24]));
        let mut group = Vec::new();
        if let (Some(id), Some(path)) = (&project, &s.project)
            && !projects.contains_key(id)
        {
            let name = Path::new(path)
                .file_name()
                .and_then(|p| p.to_str())
                .map(|n| label(n, 180))
                .filter(|n| !n.is_empty())
                .or_else(|| {
                    let fallback = label(path, 180);
                    (!fallback.is_empty()).then_some(fallback)
                })
                .unwrap_or_else(|| "project".to_owned());
            group.push(fact(
                "project",
                json!({"nativeId":id,"name":name,"pathHint":path}),
            ));
        }
        let mut row = fact(
            "session",
            json!({"nativeId":s.id,"productIds":[super::PRODUCT],"unknownClient":false,"title":s.title,"createdAt":s.created,"updatedAt":s.updated,"projectRef":project,"usage":s.usage,"partial":s.partial}),
        );
        row["conversation"] = json!(s.events);
        group.push(row);
        group.push(fact("activity",json!({"nativeId":format!("{}:activity",s.id),"sessionRef":s.id,"responseRef":null,"occurredAt":s.updated,"phase":"unknown","durationMs":null})));
        group.extend(s.responses);
        let size = serde_json::to_vec(&group).checked("invalid_record")?.len();
        if bytes + size > MAX_BYTES || rows.len() + group.len() > 4096 {
            partial = true;
            break;
        }
        if let Some(p) = project {
            projects.insert(p, ());
        }
        bytes += size;
        rows.extend(group);
    }
    if partial {
        let first = rows
            .iter_mut()
            .find(|r| r["fact"]["kind"] == "session")
            .ok_or(fail("partial_source"))?;
        first["fact"]["value"]["partial"] = json!(true);
    }
    let mut body = Vec::with_capacity(bytes);
    for row in &rows {
        serde_json::to_writer(&mut body, row).checked("invalid_record")?;
        body.push(b'\n');
    }
    let rev = files::hash(&body);
    let mut out = serde_json::to_vec(&json!({"snapshot":rev,"records":rows.len()}))
        .checked("invalid_record")?;
    out.push(b'\n');
    out.extend(body);
    out.extend(serde_json::to_vec(&json!({"commit":rev})).checked("invalid_record")?);
    out.push(b'\n');
    Ok(out)
}
