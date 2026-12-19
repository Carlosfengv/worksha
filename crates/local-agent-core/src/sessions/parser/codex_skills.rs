//! Evidence from the native transcript only. Never run commands or open the named path.
use super::{Event, safe_text, str_at};
use crate::{plugin::platform::SkillSignal, projects::hash, sessions::SkillEvidence};
use serde_json::Value;
use std::path::{Component, Path};

fn document(path: &str, label: Option<&str>, signal: SkillSignal) -> Option<Box<SkillEvidence>> {
    if path.len() > 2048
        || path.chars().any(char::is_control)
        || path.contains(['$', '*', '?', ';', '|', '&', '\x60', '<', '>', '\\'])
    {
        return None;
    }
    let p = Path::new(path);
    if !p.is_absolute()
        || p.components().any(|c| matches!(c, Component::ParentDir))
        || p.file_name()? != "SKILL.md"
    {
        return None;
    }
    let folder = p.parent()?;
    let name = label.unwrap_or(folder.file_name()?.to_str()?).trim();
    if name.is_empty()
        || name.contains(['<', '>', '/'])
        || name.chars().any(char::is_control)
        || safe_text(name, 200) != (name.to_owned(), false)
    {
        return None;
    }
    if label.is_none()
        && !folder
            .ancestors()
            .skip(1)
            .any(|dir| dir.file_name().is_some_and(|n| n == "skills"))
    {
        return None;
    }
    Some(Box::new(SkillEvidence {
        name: Some(name.into()),
        document: Some(hash(path)),
        version: None,
        signal,
        result_line: None,
    }))
}

pub(super) fn injection(text: &str, line: usize) -> Option<Box<SkillEvidence>> {
    let fragment = text
        .trim()
        .strip_prefix("<skill>")?
        .strip_suffix("</skill>")?
        .trim();
    let (name, rest) = fragment.strip_prefix("<name>")?.split_once("</name>")?;
    let (path, body) = rest
        .trim_start()
        .strip_prefix("<path>")?
        .split_once("</path>")?;
    let mut evidence = document(path.trim(), Some(name), SkillSignal::Injection)?;
    // The path identifies the document for deduplication, never its version.
    if !body.trim().is_empty() {
        evidence.version = Some(crate::plugin::platform::SkillVersion {
            label: hash(body.trim()),
            origin: crate::plugin::platform::SkillVersionOrigin::Fingerprint,
        });
    }
    evidence.result_line = Some(line);
    Some(evidence)
}

// Only a single literal operand proves which document was read. Never split
// arbitrary shell programs, or infer a read from text inside an exec wrapper.
fn cat_path(command: &Value) -> Option<&str> {
    let script = if let Some(argv) = command.as_array() {
        let (program, args) = argv.split_first()?;
        match program.as_str()? {
            "cat" | "/bin/cat" | "/usr/bin/cat" => {
                return match args {
                    [path] => path.as_str(),
                    [separator, path] if separator == "--" => path.as_str(),
                    _ => None,
                };
            }
            "sh" | "bash" | "zsh" | "/bin/sh" | "/bin/bash" | "/bin/zsh" | "/usr/bin/bash"
            | "/usr/bin/zsh" => {
                let [flag, script] = args else { return None };
                if flag != "-c" && flag != "-lc" {
                    return None;
                }
                script.as_str()?
            }
            _ => return None,
        }
    } else {
        command.as_str()?
    };
    let script = script.trim();
    let (program, file) = script.split_once([' ', '\t'])?;
    if !matches!(program, "cat" | "/bin/cat" | "/usr/bin/cat") {
        return None;
    }
    let file = file.trim_start_matches([' ', '\t']);
    let file = file
        .strip_prefix("-- ")
        .unwrap_or(file)
        .trim_start_matches([' ', '\t']);
    if let Some(quote @ ('\'' | '"')) = file.chars().next() {
        let inner = file.strip_prefix(quote)?.strip_suffix(quote)?;
        return (!inner.contains(quote)).then_some(inner);
    }
    (!file.chars().any(char::is_whitespace)
        && !file.contains(['\'', '"', '[', ']', '{', '}', '(', ')']))
    .then_some(file)
}

pub(super) fn read(tool: &str, input: &Value) -> Option<Box<SkillEvidence>> {
    let decoded;
    let input = if let Some(text) = input.as_str() {
        if text.len() > 8192 || !text.contains("SKILL.md") {
            return None;
        }
        decoded = serde_json::from_str::<Value>(text).ok()?;
        &decoded
    } else {
        input
    };
    let path = match tool.strip_prefix("functions.").unwrap_or(tool) {
        "read_file" | "Read" => str_at(input, "file_path").or_else(|| str_at(input, "path"))?,
        "exec_command" | "shell_command" | "命令执行" => {
            cat_path(input.get("cmd").or_else(|| input.get("command"))?)?
        }
        _ => return None,
    };
    document(path, None, SkillSignal::DocumentRead)
}

pub(super) fn receipt(event: &mut Event, envelope: &Value, line: usize) {
    let Some(skill) = event
        .skill
        .as_mut()
        .filter(|s| s.signal == SkillSignal::DocumentRead)
    else {
        return;
    };
    if event.status != "returned"
        || envelope["status"].as_str().is_some_and(|status| {
            matches!(
                status,
                "cancelled"
                    | "canceled"
                    | "timed_out"
                    | "timeout"
                    | "failed"
                    | "error"
                    | "declined"
            )
        })
    {
        skill.result_line = None;
        return;
    }
    let value = &envelope["output"];
    let text = value.as_str().unwrap_or_default();
    let exit = envelope["exit_code"]
        .as_i64()
        .or_else(|| value["exit_code"].as_i64())
        .or_else(|| {
            text.lines().take(5).find_map(|l| {
                l.trim()
                    .strip_prefix("Process exited with code ")?
                    .parse()
                    .ok()
            })
        });
    let ok = exit == Some(0)
        || (exit.is_none()
            && (envelope["status"] == "completed"
                || (matches!(
                    event.name.as_str(),
                    "read_file" | "Read" | "functions.read_file"
                ) && text.trim_start().starts_with("---"))));
    if ok {
        skill.result_line = Some(line);
    } else if exit.is_some() {
        skill.result_line = None;
    }
}
