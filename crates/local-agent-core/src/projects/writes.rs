use super::{canonical, identity};
use crate::sessions::sanitize_label;
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteFile {
    pub path: String,
    #[serde(skip)]
    pub previous_path: Option<String>,
    pub operation: String,
    pub added: Option<usize>,
    pub removed: Option<usize>,
}
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileWrite {
    pub id: String,
    pub project_id: String,
    pub session_id: String,
    pub agent_id: String,
    pub agent_product_id: Option<String>,
    pub turn_id: String,
    pub call_id: String,
    pub tool: String,
    pub occurred_at: Option<String>,
    pub source_line: usize,
    pub evidence: String,
    pub files: Vec<WriteFile>,
}
fn resolve_file(
    cwd: Option<&str>,
    path: &str,
    operation: &str,
    added: Option<usize>,
    removed: Option<usize>,
    restrict_to_project: bool,
) -> Option<WriteFile> {
    if path.is_empty() || path.contains('\0') {
        return None;
    }
    let raw = Path::new(path);
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        Path::new(cwd?).join(raw)
    };
    let path = if restrict_to_project {
        canonical(&candidate)?
    } else {
        if !candidate.is_absolute()
            || candidate
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return None;
        }
        candidate
    };
    if restrict_to_project {
        let root = identity(cwd?)?;
        if !path.starts_with(&root.path) {
            return None;
        }
    }
    Some(WriteFile {
        path: sanitize_label(&path.to_string_lossy(), 2048),
        previous_path: None,
        operation: operation.into(),
        added,
        removed,
    })
}

fn file(
    cwd: &str,
    path: &str,
    operation: &str,
    added: Option<usize>,
    removed: Option<usize>,
) -> Option<WriteFile> {
    resolve_file(Some(cwd), path, operation, added, removed, true)
}

fn first_path_field<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| v.get(*key).and_then(Value::as_str))
        .filter(|s| !s.trim().is_empty())
}

fn parse_apply_patch(v: &Value, cwd: Option<&str>, restrict_to_project: bool) -> Vec<WriteFile> {
    let text = v
        .as_str()
        .or_else(|| v["patch"].as_str())
        .or_else(|| v["input"].as_str())
        .or_else(|| v["diff"].as_str())
        .unwrap_or("");
    let mut files = Vec::<WriteFile>::new();
    let mut updated = None;
    for line in text.lines() {
        let header = [
            ("*** Add File: ", "add"),
            ("*** Update File: ", "edit"),
            ("*** Delete File: ", "delete"),
            ("*** Move to: ", "rename"),
        ]
        .into_iter()
        .find_map(|(prefix, operation)| line.strip_prefix(prefix).map(|p| (p, operation)));
        if let Some((path, operation)) = header {
            let from = updated.take();
            if let Some(mut f) = resolve_file(
                cwd,
                path.trim(),
                operation,
                if operation == "delete" { None } else { Some(0) },
                if operation == "delete" { None } else { Some(0) },
                restrict_to_project,
            ) {
                if !restrict_to_project && operation == "rename" && from.is_some() {
                    f.previous_path = files.pop().map(|file| file.path);
                }
                if operation == "edit" {
                    updated = Some(());
                }
                files.push(f);
            }
        } else if let Some(f) = files.last_mut() {
            updated = None;
            if line.starts_with('+') {
                f.added = f.added.map(|n| n + 1);
            }
            if line.starts_with('-') {
                f.removed = f.removed.map(|n| n + 1);
            }
        }
    }
    files.truncate(1000);
    files
}

fn count_unified_diff(diff: &str) -> (usize, usize) {
    let mut added = 0usize;
    let mut removed = 0usize;
    for line in diff.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            added += 1;
        } else if line.starts_with('-') {
            removed += 1;
        }
    }
    (added, removed)
}

fn parse_file_changes(v: &Value, cwd: Option<&str>, restrict_to_project: bool) -> Vec<WriteFile> {
    if let Some(changes) = v.as_array() {
        return changes
            .iter()
            .filter_map(|c| {
                resolve_file(
                    cwd,
                    c["path"].as_str()?,
                    c["kind"]
                        .as_str()
                        .or_else(|| c["kind"]["type"].as_str())
                        .unwrap_or("change"),
                    None,
                    None,
                    restrict_to_project,
                )
            })
            .take(1000)
            .collect();
    }
    if let Some(map) = v.as_object() {
        return map
            .iter()
            .filter_map(|(path, entry)| {
                let move_path = entry["move_path"].as_str().filter(|p| !p.trim().is_empty());
                let target_path = move_path.unwrap_or(path.as_str());
                let raw_kind = entry["type"]
                    .as_str()
                    .or_else(|| entry["kind"].as_str())
                    .or_else(|| entry["kind"]["type"].as_str())
                    .unwrap_or("change");
                let operation = if move_path.is_some() {
                    "rename"
                } else {
                    match raw_kind {
                        "update" => "edit",
                        "add" | "create" => "add",
                        "delete" | "remove" => "delete",
                        other => other,
                    }
                };
                let (added, removed) = if let Some(diff) = entry["unified_diff"].as_str() {
                    let (a, r) = count_unified_diff(diff);
                    (Some(a), Some(r))
                } else if let Some(content) = entry["content"].as_str() {
                    if operation == "delete" {
                        (None, Some(content.lines().count()))
                    } else {
                        (Some(content.lines().count()), None)
                    }
                } else {
                    (None, None)
                };
                let mut target = resolve_file(
                    cwd,
                    target_path,
                    operation,
                    added,
                    removed,
                    restrict_to_project,
                )?;
                if move_path.is_some() && !restrict_to_project {
                    target.previous_path =
                        resolve_file(cwd, path, "edit", None, None, false).map(|f| f.path);
                }
                Some(target)
            })
            .take(1000)
            .collect();
    }
    vec![]
}

// A file is identified only by structured write tools or an apply_patch header.
// Shell commands, natural-language claims and opaque wrapper code are never inferred as writes.
pub fn proposed(name: &str, input: &Value, cwd: &str) -> Vec<WriteFile> {
    let parsed = input
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let v = parsed.as_ref().unwrap_or(input);
    let name = name.rsplit('.').next().unwrap_or(name);
    match name {
        "Write" => v["file_path"]
            .as_str()
            .and_then(|p| file(cwd, p, "write", None, None))
            .into_iter()
            .collect(),
        "Edit" | "MultiEdit" => v["file_path"]
            .as_str()
            .and_then(|p| file(cwd, p, "edit", None, None))
            .into_iter()
            .collect(),
        "apply_patch" => parse_apply_patch(v, Some(cwd), true),
        "文件修改" => parse_file_changes(v, Some(cwd), true),
        _ => vec![],
    }
}

/// Extracts confirmed deliverable file targets from structured write tools across agents,
/// including absolute paths outside the session's `cwd` project root (e.g., reports written
/// to `~/Desktop` or `~/Documents`).
pub fn proposed_any(name: &str, input: &Value, cwd: Option<&str>) -> Vec<WriteFile> {
    let parsed = input
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let v = parsed.as_ref().unwrap_or(input);
    let short = name.rsplit('.').next().unwrap_or(name);
    match short {
        "Write" | "write" | "write_file" | "write_to_file" | "create_file" => {
            let added = v["content"]
                .as_str()
                .or_else(|| v["Content"].as_str())
                .or_else(|| v["CodeContent"].as_str())
                .map(|s| s.lines().count());
            first_path_field(
                v,
                &[
                    "file_path",
                    "filePath",
                    "path",
                    "Path",
                    "TargetFile",
                    "target_file",
                ],
            )
            .and_then(|p| resolve_file(cwd, p, "write", added, None, false))
            .into_iter()
            .collect()
        }
        "Edit"
        | "MultiEdit"
        | "edit"
        | "edit_file"
        | "replace_file_content"
        | "multi_replace_file_content" => first_path_field(
            v,
            &[
                "file_path",
                "filePath",
                "path",
                "Path",
                "TargetFile",
                "target_file",
            ],
        )
        .and_then(|p| resolve_file(cwd, p, "edit", None, None, false))
        .into_iter()
        .collect(),
        "NotebookEdit" | "notebook_edit" => {
            first_path_field(v, &["notebook_path", "file_path", "filePath", "path"])
                .and_then(|p| resolve_file(cwd, p, "edit", None, None, false))
                .into_iter()
                .collect()
        }
        "apply_patch" | "patch" => {
            let patched = parse_apply_patch(v, cwd, false);
            if !patched.is_empty() {
                patched
            } else {
                first_path_field(v, &["file_path", "filePath", "path", "Path"])
                    .and_then(|p| resolve_file(cwd, p, "edit", None, None, false))
                    .into_iter()
                    .collect()
            }
        }
        "文件修改" => parse_file_changes(v, cwd, false),
        _ => vec![],
    }
}
#[test]
fn deliverable_patch_move_keeps_only_the_destination_and_a_valid_origin() {
    let patch = Value::String("*** Update File: a.ts\n*** Move to: b.ts\n@@\n-old\n+new".into());
    let files = proposed_any("apply_patch", &patch, Some("/work"));
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].operation, "rename");
    assert_eq!(files[0].previous_path.as_deref(), Some("/work/a.ts"));
    assert_eq!(files[0].path, "/work/b.ts");
}

fn edit_count(text: &str) -> Option<u64> {
    let mut words = text.split_whitespace();
    match (words.next()?, words.next()?, words.next()?) {
        ("applied", n, "edit" | "edits") | ("made", n, "replacement" | "replacements") => {
            n.parse().ok()
        }
        _ => None,
    }
}

pub(crate) fn explicit_failure(output: &Value) -> bool {
    if let Some(text) = output.as_str() {
        let text = text.trim();
        if text.starts_with('{')
            && let Ok(decoded) = serde_json::from_str::<Value>(text)
        {
            return explicit_failure(&decoded);
        }
        let text = text.to_lowercase();
        return [
            "error",
            "failed",
            "failure",
            "rejected",
            "cancelled",
            "canceled",
            "denied",
            "permission",
            "declined",
            "aborted",
        ]
        .iter()
        .any(|prefix| text.starts_with(prefix))
            || edit_count(&text) == Some(0)
            || text.contains("permission denied")
            || text.contains("operation cancelled");
    }
    if let Some(items) = output.as_array() {
        return items.iter().any(explicit_failure);
    }
    let nonzero = |v: &Value| {
        v.as_i64()
            .or_else(|| v.as_str()?.parse().ok())
            .is_some_and(|n| n != 0)
    };
    ["success", "ok"].iter().any(|k| output[*k] == false)
        || [
            "is_error",
            "isError",
            "cancelled",
            "canceled",
            "denied",
            "rejected",
        ]
        .iter()
        .any(|k| output[*k] == true)
        || ["exit_code", "exitCode"]
            .iter()
            .any(|k| nonzero(&output[*k]))
        || output
            .get("error")
            .is_some_and(|e| !e.is_null() && e != false && e != "")
        || ["status", "metadata", "result", "output", "text", "content"]
            .iter()
            .any(|k| output.get(*k).is_some_and(explicit_failure))
}

pub fn explicit_success(tool: &str, output: &Value, error: bool) -> bool {
    if error || explicit_failure(output) {
        return false;
    }
    // Claude can return a list of text blocks. Check failures across the whole
    // result before accepting any one block as a receipt.
    if let Some(blocks) = output.as_array() {
        return blocks.iter().any(|block| {
            block["type"] == "text"
                && block["text"].is_string()
                && explicit_success(tool, &block["text"], false)
        });
    }
    let parsed = output
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let value = parsed.as_ref().unwrap_or(output);
    let s = value
        .as_str()
        .or_else(|| value["output"].as_str())
        .or_else(|| value["text"].as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let short = tool.rsplit('.').next().unwrap_or(tool);
    if short == "apply_patch" {
        return s.starts_with("success") || value["success"].as_bool() == Some(true);
    }
    [
        "Write",
        "Edit",
        "MultiEdit",
        "NotebookEdit",
        "write",
        "edit",
        "write_file",
        "edit_file",
        "write_to_file",
        "replace_file_content",
        "multi_replace_file_content",
        "create_file",
        "notebook_edit",
        "patch",
    ]
    .contains(&short)
        && (value["success"] == true
            || value["ok"] == true
            || matches!(
                s.as_str(),
                "ok" | "written" | "edited" | "updated" | "success"
            )
            || [
                "file created successfully",
                "file updated successfully",
                "file edited successfully",
                "edit applied successfully",
                "successfully wrote",
                "successfully edited",
                "successfully updated",
                "wrote ",
                "created file",
                "successfully patched",
                "write successful",
                "edit successful",
                "updated cell",
                "inserted cell",
                "deleted cell",
                "replaced cell",
            ]
            .iter()
            .any(|prefix| s.starts_with(prefix))
            || s.contains("has been updated")
            || s.contains("has been created")
            || edit_count(&s).is_some_and(|n| n > 0))
}
