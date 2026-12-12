//! A live JSONL frame may pair a write with versioned tool evidence. The Wasm
//! fact schema remains unchanged. Only matches in this exact projection count.
use local_agent_core::domain::facts::{
    FactCandidate, FactSnapshot, Outcome, WriteCandidate, publication::object_id,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    fact: FactCandidate,
    write_receipt: Receipt,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    request: Request,
    result: Response,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    session_ref: String,
    project_ref: String,
    call_key: String,
    tool: String,
    relative_path: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Response {
    kind: String,
    session_ref: String,
    call_key: String,
    success: bool,
    occurred_at: String,
}

impl Receipt {
    fn matches(&self, w: &WriteCandidate) -> bool {
        let req = &self.request;
        let res = &self.result;
        self.version == 1
            && req.call_key.len() == 64
            && req
                .call_key
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && req.call_key == res.call_key
            && req.session_ref == w.session_ref
            && res.session_ref == w.session_ref
            && req.project_ref == w.project_ref
            && req.relative_path == w.relative_path
            && matches!(
                req.tool.as_str(),
                "write_file"
                    | "edit_file"
                    | "write_to_file"
                    | "replace_file_content"
                    | "multi_replace_file_content"
                    | "create_file"
                    | "Write"
                    | "Edit"
                    | "MultiEdit"
                    | "NotebookEdit"
                    | "apply_patch"
            )
            && matches!(res.kind.as_str(), "tool-result" | "post-tool-use")
            && res.success
            && w.outcome == Outcome::Success
            && w.occurred_at.as_deref() == Some(res.occurred_at.as_str())
    }
}

pub(super) fn validate(frame: &str, snapshot: &FactSnapshot) -> BTreeMap<String, String> {
    let source = &snapshot.identity.source_id;
    let published: BTreeMap<_, _> = snapshot
        .records
        .iter()
        .filter_map(|r| match &r.value {
            FactCandidate::Write(w) => Some((r.id.as_str(), w)),
            _ => None,
        })
        .collect();
    let mut matches = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut repeated = BTreeSet::new();
    for line in frame
        .lines()
        .filter(|line| line.contains("\"writeReceipt\""))
    {
        let Ok(Row {
            fact: FactCandidate::Write(mut write),
            write_receipt: receipt,
        }) = serde_json::from_str(line)
        else {
            continue;
        };
        let key = (write.session_ref.clone(), receipt.request.call_key.clone());
        if !seen.insert(key.clone()) {
            repeated.insert(key);
            continue;
        }
        if !receipt.matches(&write) {
            continue;
        }
        let id = object_id(source, "write", &write.native_id);
        write.session_ref = object_id(source, "session", &write.session_ref);
        write.project_ref = object_id(source, "project", &write.project_ref);
        write.response_ref = write
            .response_ref
            .map(|v| object_id(source, "response", &v));
        if published.get(id.as_str()) == Some(&&write) {
            matches.insert(key, (id, receipt.request.tool));
        }
    }
    matches
        .into_iter()
        .filter_map(|(key, pair)| (!repeated.contains(&key)).then_some(pair))
        .collect()
}
