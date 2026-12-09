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
fn index(root: &Path) -> Result<Vec<Entry>> {
    let mut list = Vec::new();
    let add = |list: &mut Vec<Entry>, dir: PathBuf, daemon: bool| {
        let summary = dir.join(if daemon { "meta.json" } else { "summary.json" });
        if let Ok(m) = summary.symlink_metadata()
            && m.is_file()
        {
            list.push(Entry {
                dir,
                daemon,
                modified: m.mtime(),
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
        let names: &[&str] = if e.daemon {
            &[
                "meta.json",
                "session.sqlite",
                "session.sqlite-wal",
                "usage.json",
                "grok-session-model",
            ]
        } else {
            &["summary.json", "updates.jsonl", "signals.json"]
        };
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
    short(&s.split_whitespace().collect::<Vec<_>>().join(" "), n)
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
    let mut out = json!({});
    for (target, names) in [
        (
            "inputTokens",
            &["inputTokens", "input_tokens", "prompt_tokens"][..],
        ),
        (
            "outputTokens",
            &["outputTokens", "output_tokens", "completion_tokens"],
        ),
        ("totalTokens", &["totalTokens", "total_tokens"]),
        (
            "cachedInputTokens",
            &["cachedReadTokens", "cached_input_tokens"],
        ),
        (
            "cacheWriteInputTokens",
            &["cacheCreationTokens", "cache_write_input_tokens"],
        ),
        (
            "reasoningOutputTokens",
            &["reasoningTokens", "reasoning_output_tokens"],
        ),
    ] {
        out[target] = json!(
            names
                .iter()
                .find_map(|k| input[*k].as_u64())
                .map(|v| v.to_string())
        );
    }
    out
}

struct Session {
    id: String,
    title: String,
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
        Self {
            id: id.into(),
            title: label(title.filter(|s| !s.trim().is_empty()).unwrap_or(id), 480),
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
    fn push(&mut self, key: &str, role: &str, kind: &str, text: &str, model: Option<&str>) {
        if text.is_empty() {
            return;
        }
        if self.events.len() >= MAX_EVENTS {
            self.partial = true;
            return;
        }
        let id = format!("{}:{key}", self.id);
        let text_limit = short(text, MAX_TEXT);
        self.partial |= text_limit.len() != text.len();
        self.events.push(json!({
            "id":id, "nativeId":id, "turnId":id, "kind":kind, "role":role,
            "status":"recorded", "text":text_limit, "input":null, "output":null,
            "model":model, "responseId":null, "usage":null
        }));
    }
    fn response(&mut self, key: &str, first: usize, at: Option<String>, model: Option<&str>) {
        if self.events.len() == first {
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
                "occurredAt":at, "model":model, "outcome":"unknown",
                "usage":usage(&Value::Null), "reportedResponseId":null, "durationMs":null
            }),
        ));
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
                .unwrap_or(path);
            group.push(fact(
                "project",
                json!({"nativeId":id,"name":label(name,180),"pathHint":path}),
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
