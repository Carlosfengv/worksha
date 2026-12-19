//! Surgical, comment-preserving YAML configuration adapter for Hermes Agent (`~/.hermes/config.yaml`).
//! Only routing fields under `model:` and Worksha-owned entries under `providers:` are modified.
use super::{ConfigError, config::NativeConfig, fail, files, local_gateway_endpoint};
use crate::{Provider, sessions::sanitize_label};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use zeroize::Zeroize;

const FILE_NAME: &str = "config.yaml";
const HERMES_MIN_CONTEXT_WINDOW: u32 = 64_000;
const MODEL_CLEARED_KEYS: &[&str] = &[
    "model",
    "api_key",
    "api",
    "key_env",
    "api_key_env",
    "key_cmd",
    "transport",
];

pub fn path(home: &Path) -> Result<PathBuf, ConfigError> {
    Ok(home.join(".hermes").join(FILE_NAME))
}

pub(crate) fn group_id(provider_id: &str) -> String {
    format!("local_agent_{}", &files::hash(provider_id.as_bytes())[..16])
}

pub(super) fn managed_group(name: &str) -> bool {
    name.strip_prefix("local_agent_")
        .is_some_and(|tail| tail.len() == 16 && tail.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn invalid(message: &str) -> ConfigError {
    ConfigError::new("invalid_config", message)
}

fn quote_yaml(value: &str) -> String {
    serde_json::to_string(value).expect("JSON string quoting")
}

fn strip_inline_comment(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'#' if idx == 0 || bytes[idx - 1].is_ascii_whitespace() => {
                return raw[..idx].trim_end();
            }
            _ => {}
        }
    }
    raw.trim_end()
}

fn parse_yaml_scalar(raw: &str) -> Result<Option<String>, ConfigError> {
    let trimmed = strip_inline_comment(raw).trim();
    if trimmed.is_empty() || matches!(trimmed, "null" | "~" | "Null" | "NULL") {
        return Ok(None);
    }
    if trimmed.starts_with('"') {
        if !trimmed.ends_with('"') || trimmed.len() < 2 {
            return Err(invalid("Hermes config.yaml 字符串引号未闭合，保留原文件"));
        }
        let parsed: String = serde_json::from_str(trimmed)
            .map_err(|_| invalid("Hermes config.yaml 双引号字符串无效，保留原文件"))?;
        return Ok(Some(parsed));
    }
    if trimmed.starts_with('\'') {
        if !trimmed.ends_with('\'') || trimmed.len() < 2 {
            return Err(invalid("Hermes config.yaml 单引号字符串未闭合，保留原文件"));
        }
        let inner = &trimmed[1..trimmed.len() - 1];
        return Ok(Some(inner.replace("''", "'")));
    }
    if matches!(trimmed.as_bytes().first(), Some(b'&' | b'*')) {
        return Err(invalid("Hermes config.yaml 包含 YAML 锚点或别名，暂不改写"));
    }
    Ok(Some(trimmed.to_owned()))
}

fn split_key_value(trimmed: &str) -> Option<(String, &str)> {
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() || bytes[0] == b'#' || bytes[0] == b'-' {
        return None;
    }
    let (key, rest_idx) = if bytes[0] == b'"' {
        let mut idx = 1;
        let mut escaped = false;
        while idx < bytes.len() {
            if escaped {
                escaped = false;
            } else if bytes[idx] == b'\\' {
                escaped = true;
            } else if bytes[idx] == b'"' {
                break;
            }
            idx += 1;
        }
        if idx >= bytes.len() {
            return None;
        }
        let key: String = serde_json::from_str(&trimmed[..=idx]).ok()?;
        let after = &trimmed[idx + 1..];
        let colon = after.find(':')?;
        if !after[..colon].trim().is_empty() {
            return None;
        }
        (key, idx + 1 + colon + 1)
    } else if bytes[0] == b'\'' {
        let mut idx = 1;
        while idx < bytes.len() {
            if bytes[idx] == b'\'' {
                if idx + 1 < bytes.len() && bytes[idx + 1] == b'\'' {
                    idx += 2;
                    continue;
                }
                break;
            }
            idx += 1;
        }
        if idx >= bytes.len() {
            return None;
        }
        let key = trimmed[1..idx].replace("''", "'");
        let after = &trimmed[idx + 1..];
        let colon = after.find(':')?;
        if !after[..colon].trim().is_empty() {
            return None;
        }
        (key, idx + 1 + colon + 1)
    } else {
        let mut colon = None;
        for (idx, &b) in bytes.iter().enumerate() {
            if b == b':' && (idx + 1 == bytes.len() || bytes[idx + 1].is_ascii_whitespace()) {
                colon = Some(idx);
                break;
            }
        }
        let colon = colon?;
        let key = trimmed[..colon].trim();
        if key.is_empty() {
            return None;
        }
        (key.to_owned(), colon + 1)
    };
    Some((key, trimmed[rest_idx..].trim_start()))
}

fn line_indent(line: &str) -> Result<usize, ConfigError> {
    let mut count = 0;
    for b in line.bytes() {
        if b == b' ' {
            count += 1;
        } else if b == b'\t' {
            return Err(invalid("Hermes config.yaml 包含 Tab 缩进，保留原文件"));
        } else {
            break;
        }
    }
    Ok(count)
}

fn is_blank_or_comment(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#')
}

fn starts_block_scalar(value_part: &str) -> bool {
    let stripped = strip_inline_comment(value_part).trim();
    matches!(stripped.as_bytes().first(), Some(b'|' | b'>'))
        && stripped[1..]
            .bytes()
            .all(|b| matches!(b, b'+' | b'-' | b'1'..=b'9'))
}

fn is_seq_item(trimmed: &str) -> bool {
    trimmed.starts_with('-') && trimmed.get(1..2).is_none_or(|c| c == " " || c == "\t")
}

fn line_starts_block_scalar(trimmed: &str) -> bool {
    if let Some((_, value_part)) = split_key_value(trimmed) {
        return starts_block_scalar(value_part);
    }
    if let Some(rest) = trimmed.strip_prefix('-')
        && rest.starts_with(|c: char| c.is_ascii_whitespace())
    {
        let item = rest.trim_start();
        return starts_block_scalar(item)
            || split_key_value(item)
                .is_some_and(|(_, value_part)| starts_block_scalar(value_part));
    }
    false
}

#[derive(Default)]
struct FlowQuoteState {
    in_single: bool,
    in_double: bool,
    flow_depth: usize,
}

impl FlowQuoteState {
    fn is_open(&self) -> bool {
        self.in_single || self.in_double || self.flow_depth > 0
    }

    fn feed(&mut self, text: &str) {
        let bytes = text.as_bytes();
        let mut idx = 0;
        while idx < bytes.len() {
            let b = bytes[idx];
            if self.in_double {
                if b == b'\\' {
                    idx += 2;
                    continue;
                }
                if b == b'"' {
                    self.in_double = false;
                }
                idx += 1;
                continue;
            }
            if self.in_single {
                if b == b'\'' {
                    if idx + 1 < bytes.len() && bytes[idx + 1] == b'\'' {
                        idx += 2;
                        continue;
                    }
                    self.in_single = false;
                }
                idx += 1;
                continue;
            }
            let token_start =
                idx == 0 || matches!(bytes[idx - 1], b' ' | b'\t' | b'[' | b'{' | b',' | b':');
            match b {
                b'"' if token_start => self.in_double = true,
                b'\'' if token_start => self.in_single = true,
                b'#' if idx == 0 || bytes[idx - 1].is_ascii_whitespace() => break,
                b'[' | b'{' => self.flow_depth += 1,
                b']' | b'}' => self.flow_depth = self.flow_depth.saturating_sub(1),
                _ => {}
            }
            idx += 1;
        }
    }
}

#[derive(Clone, Debug)]
struct TopSection {
    key: Option<String>,
    /// Inclusive start, exclusive end line indices in `lines`.
    start: usize,
    end: usize,
}

struct Document {
    bom: String,
    crlf: bool,
    base_indent: usize,
    lines: Vec<String>,
    sections: Vec<TopSection>,
}

impl Document {
    fn parse(bytes: Option<&[u8]>) -> Result<Self, ConfigError> {
        let Some(bytes) = bytes else {
            return Ok(Self {
                bom: String::new(),
                crlf: false,
                base_indent: 0,
                lines: Vec::new(),
                sections: Vec::new(),
            });
        };
        if bytes.contains(&0) {
            return Err(invalid("Hermes config.yaml 包含空字节，保留原文件"));
        }
        let raw = std::str::from_utf8(bytes)
            .map_err(|_| invalid("Hermes config.yaml 不是有效 UTF-8，保留原文件"))?;
        let (bom, text) = if let Some(stripped) = raw.strip_prefix('\u{feff}') {
            ("\u{feff}".to_owned(), stripped)
        } else {
            (String::new(), raw)
        };
        let crlf = text.contains("\r\n");
        let normalized = text.replace("\r\n", "\n");
        let lines: Vec<String> = if normalized.is_empty() {
            Vec::new()
        } else {
            normalized
                .strip_suffix('\n')
                .unwrap_or(&normalized)
                .split('\n')
                .map(str::to_owned)
                .collect()
        };

        let mut sections = Vec::new();
        let mut idx = 0;
        let mut seen_top_keys: BTreeSet<String> = BTreeSet::new();
        let mut base_indent: Option<usize> = None;
        while idx < lines.len() {
            let line = &lines[idx];
            if is_blank_or_comment(line) {
                let start = idx;
                while idx < lines.len() && is_blank_or_comment(&lines[idx]) {
                    idx += 1;
                }
                sections.push(TopSection {
                    key: None,
                    start,
                    end: idx,
                });
                continue;
            }
            let trimmed = line.trim();
            if trimmed == "---"
                || trimmed == "..."
                || (base_indent.is_none() && trimmed.starts_with('%'))
            {
                sections.push(TopSection {
                    key: None,
                    start: idx,
                    end: idx + 1,
                });
                idx += 1;
                continue;
            }
            let indent = line_indent(line)?;
            let root_indent = *base_indent.get_or_insert(indent);
            if indent != root_indent {
                return Err(invalid("Hermes config.yaml 顶层缩进无效，保留原文件"));
            }
            if is_seq_item(trimmed) {
                return Err(invalid("Hermes config.yaml 顶层必须是 YAML 映射对象"));
            }
            let Some((key, value_part)) = split_key_value(trimmed) else {
                return Err(invalid("Hermes config.yaml 无法解析顶层键值，保留原文件"));
            };
            if matches!(key.as_str(), "model" | "providers") && !seen_top_keys.insert(key.clone()) {
                return Err(invalid(
                    "Hermes config.yaml 存在重复的顶层路由字段，保留原文件",
                ));
            }
            let start = idx;
            let block_scalar = starts_block_scalar(value_part);
            let allow_root_seq = strip_inline_comment(value_part).trim().is_empty();
            let mut flow = FlowQuoteState::default();
            if !block_scalar {
                flow.feed(value_part);
            }
            idx += 1;
            let mut block_indent: Option<usize> = None;
            let mut nested_block: Option<usize> = None;
            while idx < lines.len() {
                let next = &lines[idx];
                if block_scalar {
                    if next.trim().is_empty() {
                        idx += 1;
                        continue;
                    }
                    let next_indent = line_indent(next)?;
                    if next_indent <= root_indent {
                        break;
                    }
                    if let Some(min_indent) = block_indent {
                        if next_indent < min_indent {
                            break;
                        }
                    } else {
                        block_indent = Some(next_indent);
                    }
                    idx += 1;
                    continue;
                }
                if flow.is_open() {
                    flow.feed(next);
                    idx += 1;
                    continue;
                }
                if is_blank_or_comment(next) {
                    // Look past consecutive blank/comment lines (including column-0 comments
                    // embedded inside a section) before deciding whether this section has ended.
                    let mut peek_idx = idx;
                    while peek_idx < lines.len() && is_blank_or_comment(&lines[peek_idx]) {
                        peek_idx += 1;
                    }
                    let continues = if let Some(peek) = lines.get(peek_idx) {
                        let peek_trimmed = peek.trim();
                        if peek_trimmed == "---" || peek_trimmed == "..." {
                            false
                        } else {
                            let peek_indent = line_indent(peek)?;
                            peek_indent > root_indent
                                || (peek_indent == root_indent
                                    && allow_root_seq
                                    && is_seq_item(peek_trimmed))
                        }
                    } else {
                        false
                    };
                    if continues {
                        idx = peek_idx;
                        continue;
                    }
                    // Keep trailing indented comments with this section, but leave blank lines
                    // and column-0 section banners in the neutral gap before the next section.
                    while idx < peek_idx {
                        let candidate = &lines[idx];
                        if candidate.trim().is_empty() {
                            break;
                        }
                        if line_indent(candidate).unwrap_or(0) <= root_indent {
                            break;
                        }
                        idx += 1;
                    }
                    break;
                }
                let next_trimmed = next.trim();
                if next_trimmed == "---" || next_trimmed == "..." {
                    break;
                }
                let next_indent = line_indent(next)?;
                if next_indent <= root_indent {
                    if next_indent == root_indent && allow_root_seq && is_seq_item(next_trimmed) {
                        nested_block =
                            line_starts_block_scalar(next_trimmed).then_some(next_indent);
                        if nested_block.is_none() {
                            flow.feed(next);
                        }
                        idx += 1;
                        continue;
                    }
                    break;
                }
                if let Some(owner_indent) = nested_block {
                    if next_indent > owner_indent {
                        idx += 1;
                        continue;
                    }
                    nested_block = None;
                }
                if line_starts_block_scalar(next_trimmed) {
                    nested_block = Some(next_indent);
                } else {
                    flow.feed(next);
                }
                idx += 1;
            }
            // Trim trailing blank lines out of the section into their own neutral section.
            let mut end = idx;
            while end > start + 1 && lines[end - 1].trim().is_empty() {
                end -= 1;
            }
            sections.push(TopSection {
                key: Some(key),
                start,
                end,
            });
            if end < idx {
                sections.push(TopSection {
                    key: None,
                    start: end,
                    end: idx,
                });
            }
        }
        Ok(Self {
            bom,
            crlf,
            base_indent: base_indent.unwrap_or(0),
            lines,
            sections,
        })
    }

    fn section(&self, key: &str) -> Option<&TopSection> {
        self.sections.iter().find(|s| s.key.as_deref() == Some(key))
    }

    fn section_lines(&self, section: &TopSection) -> &[String] {
        &self.lines[section.start..section.end]
    }

    fn render_bytes(
        &self,
        replacements: &BTreeMap<String, Vec<String>>,
        additions: &[(String, Vec<String>)],
    ) -> Vec<u8> {
        let prefix = " ".repeat(self.base_indent);
        let indent_line = |line: &String| -> String {
            if self.base_indent == 0 || line.is_empty() {
                line.clone()
            } else {
                format!("{prefix}{line}")
            }
        };
        let mut out_lines: Vec<String> = Vec::new();
        let mut replaced_keys = BTreeSet::new();
        for section in &self.sections {
            if let Some(key) = &section.key
                && let Some(new_lines) = replacements.get(key)
            {
                replaced_keys.insert(key.clone());
                out_lines.extend(new_lines.iter().map(&indent_line));
                continue;
            }
            out_lines.extend(self.lines[section.start..section.end].iter().cloned());
        }
        for (key, new_lines) in additions {
            if replaced_keys.contains(key) {
                continue;
            }
            if !out_lines.is_empty() && !out_lines.last().is_some_and(|l| l.trim().is_empty()) {
                out_lines.push(String::new());
            }
            out_lines.extend(new_lines.iter().map(&indent_line));
        }
        let sep = if self.crlf { "\r\n" } else { "\n" };
        let mut rendered = String::new();
        rendered.push_str(&self.bom);
        rendered.push_str(&out_lines.join(sep));
        if !rendered.is_empty() && !rendered.ends_with('\n') {
            rendered.push_str(sep);
        }
        rendered.into_bytes()
    }
}

#[derive(Default, Debug, Clone)]
struct ProviderEntry {
    key: String,
    name: Option<String>,
    base_url: Option<String>,
    api_key: Option<String>,
    key_env: Option<String>,
    key_cmd: Option<String>,
    api_mode: Option<String>,
    default_model: Option<String>,
    enabled: bool,
    start: usize,
    end: usize,
}

#[derive(Default, Debug, Clone)]
struct ModelSection {
    default_model: Option<String>,
    provider: Option<String>,
    base_url: Option<String>,
    api_mode: Option<String>,
    has_api_key: bool,
    has_key_env: bool,
    has_key_cmd: bool,
}

fn parse_inline_flow_map(raw: &str) -> Result<Vec<(String, String)>, ConfigError> {
    let trimmed = strip_inline_comment(raw).trim();
    let inner = trimmed
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or_else(|| invalid("Hermes config.yaml 内联映射格式无效，保留原文件"))?
        .trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    // Split on top-level commas outside quotes and nested brackets.
    let mut pairs = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let bytes = inner.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                if depth == 0 {
                    return Err(invalid("Hermes config.yaml 内联映射括号不匹配"));
                }
                depth -= 1;
            }
            b',' if depth == 0 => {
                let part = inner[start..idx].trim();
                if !part.is_empty() {
                    let (k, v) = split_key_value(part)
                        .ok_or_else(|| invalid("Hermes config.yaml 内联映射项无效"))?;
                    pairs.push((k, v.trim().to_owned()));
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    if in_single || in_double || depth != 0 {
        return Err(invalid("Hermes config.yaml 内联映射未闭合"));
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        let (k, v) =
            split_key_value(tail).ok_or_else(|| invalid("Hermes config.yaml 内联映射项无效"))?;
        pairs.push((k, v.trim().to_owned()));
    }
    Ok(pairs)
}

fn parse_model_section(lines: &[String]) -> Result<ModelSection, ConfigError> {
    let mut info = ModelSection::default();
    let Some(first) = lines.first() else {
        return Ok(info);
    };
    let (_, value_part) = split_key_value(first.trim())
        .ok_or_else(|| invalid("Hermes model 配置格式无效，保留原文件"))?;
    let stripped = strip_inline_comment(value_part).trim();
    if !stripped.is_empty() {
        if stripped.starts_with('{') {
            for (k, v) in parse_inline_flow_map(stripped)? {
                record_model_field(&mut info, &k, &v)?;
            }
            return Ok(info);
        }
        if stripped.starts_with('[') {
            return Err(invalid("Hermes model 字段不能是列表，保留原文件"));
        }
        if !matches!(stripped, "null" | "~" | "Null" | "NULL") {
            info.default_model = parse_yaml_scalar(stripped)?;
        }
        return Ok(info);
    }

    let mut child_indent: Option<usize> = None;
    let mut flow = FlowQuoteState::default();
    let mut nested_block: Option<usize> = None;
    for line in &lines[1..] {
        if flow.is_open() {
            flow.feed(line);
            continue;
        }
        if is_blank_or_comment(line) {
            continue;
        }
        let indent = line_indent(line)?;
        if let Some(owner_indent) = nested_block {
            if indent > owner_indent {
                continue;
            }
            nested_block = None;
        }
        let expected = *child_indent.get_or_insert(indent);
        if indent < expected {
            return Err(invalid("Hermes model 块缩进不一致，保留原文件"));
        }
        if indent > expected {
            if line_starts_block_scalar(line.trim()) {
                nested_block = Some(indent);
            } else {
                flow.feed(line);
            }
            continue;
        }
        let Some((k, v)) = split_key_value(line.trim()) else {
            return Err(invalid("Hermes model 块包含无效条目，保留原文件"));
        };
        if starts_block_scalar(v) {
            nested_block = Some(indent);
        } else {
            flow.feed(v);
        }
        record_model_field(&mut info, &k, v)?;
    }
    Ok(info)
}

fn record_model_field(
    info: &mut ModelSection,
    key: &str,
    raw_value: &str,
) -> Result<(), ConfigError> {
    match key {
        "default" => info.default_model = parse_yaml_scalar(raw_value)?,
        "model" => {
            let val = parse_yaml_scalar(raw_value)?;
            if info.default_model.is_none() {
                info.default_model = val;
            }
        }
        "provider" => info.provider = parse_yaml_scalar(raw_value)?,
        "base_url" | "baseUrl" => info.base_url = parse_yaml_scalar(raw_value)?,
        "api_mode" | "apiMode" | "transport" => info.api_mode = parse_yaml_scalar(raw_value)?,
        "api_key" | "apiKey" | "api" => {
            if parse_yaml_scalar(raw_value)?
                .as_deref()
                .is_some_and(|s| !s.is_empty())
            {
                info.has_api_key = true;
            }
        }
        "key_env" | "api_key_env" | "keyEnv" | "apiKeyEnv" => {
            if parse_yaml_scalar(raw_value)?
                .as_deref()
                .is_some_and(|s| !s.is_empty())
            {
                info.has_key_env = true;
            }
        }
        "key_cmd" => {
            if parse_yaml_scalar(raw_value)?
                .as_deref()
                .is_some_and(|s| !s.is_empty())
            {
                info.has_key_cmd = true;
            }
        }
        _ => {}
    }
    Ok(())
}

fn parse_providers_section(lines: &[String]) -> Result<(usize, Vec<ProviderEntry>), ConfigError> {
    let Some(first) = lines.first() else {
        return Ok((2, Vec::new()));
    };
    let (_, value_part) = split_key_value(first.trim())
        .ok_or_else(|| invalid("Hermes providers 配置格式无效，保留原文件"))?;
    let stripped = strip_inline_comment(value_part).trim();
    if !stripped.is_empty() {
        if stripped == "{}" || matches!(stripped, "null" | "~" | "Null" | "NULL") {
            return Ok((2, Vec::new()));
        }
        return Err(invalid(
            "Hermes providers 字段必须是普通 YAML 映射块，保留原文件",
        ));
    }

    let mut entry_indent: Option<usize> = None;
    let mut entries: Vec<ProviderEntry> = Vec::new();
    let mut idx = 1;
    while idx < lines.len() {
        let line = &lines[idx];
        if is_blank_or_comment(line) {
            idx += 1;
            continue;
        }
        let indent = line_indent(line)?;
        let expected = *entry_indent.get_or_insert(indent);
        if indent != expected {
            return Err(invalid("Hermes providers 块缩进不一致，保留原文件"));
        }
        let Some((key, val_part)) = split_key_value(line.trim()) else {
            return Err(invalid("Hermes providers 条目格式无效，保留原文件"));
        };
        let entry_start = idx;
        let mut flow = FlowQuoteState::default();
        let mut nested_block: Option<usize> = None;
        if starts_block_scalar(val_part) {
            nested_block = Some(expected);
        } else {
            flow.feed(val_part);
        }
        idx += 1;
        while idx < lines.len() {
            let next = &lines[idx];
            if flow.is_open() {
                flow.feed(next);
                idx += 1;
                continue;
            }
            if is_blank_or_comment(next) {
                idx += 1;
                continue;
            }
            let next_indent = line_indent(next)?;
            if next_indent <= expected {
                break;
            }
            if let Some(owner_indent) = nested_block {
                if next_indent > owner_indent {
                    idx += 1;
                    continue;
                }
                nested_block = None;
            }
            if line_starts_block_scalar(next.trim()) {
                nested_block = Some(next_indent);
            } else {
                flow.feed(next);
            }
            idx += 1;
        }
        let mut entry_end = idx;
        while entry_end > entry_start + 1 {
            let tail = &lines[entry_end - 1];
            if tail.trim().is_empty()
                || (tail.trim_start().starts_with('#')
                    && line_indent(tail).unwrap_or(0) <= expected)
            {
                entry_end -= 1;
            } else {
                break;
            }
        }
        let mut entry = ProviderEntry {
            key,
            enabled: true,
            start: entry_start,
            end: entry_end,
            ..Default::default()
        };
        let inline = strip_inline_comment(val_part).trim();
        if inline.starts_with('{') {
            for (k, v) in parse_inline_flow_map(inline)? {
                record_provider_field(&mut entry, &k, &v)?;
            }
        } else if inline.is_empty() {
            let mut field_indent: Option<usize> = None;
            for sub in &lines[entry_start + 1..entry_end] {
                if is_blank_or_comment(sub) {
                    continue;
                }
                let sub_indent = line_indent(sub)?;
                let expected_sub = *field_indent.get_or_insert(sub_indent);
                if sub_indent != expected_sub {
                    continue;
                }
                if let Some((fk, fv)) = split_key_value(sub.trim()) {
                    record_provider_field(&mut entry, &fk, fv)?;
                }
            }
        }
        entries.push(entry);
    }
    Ok((entry_indent.unwrap_or(2), entries))
}

fn record_provider_field(
    entry: &mut ProviderEntry,
    key: &str,
    raw_value: &str,
) -> Result<(), ConfigError> {
    match key {
        "name" => entry.name = parse_yaml_scalar(raw_value)?,
        "base_url" | "baseUrl" | "url" | "api" => {
            let val = parse_yaml_scalar(raw_value)?;
            if entry.base_url.is_none() {
                entry.base_url = val;
            }
        }
        "api_key" | "apiKey" => entry.api_key = parse_yaml_scalar(raw_value)?,
        "key_env" | "api_key_env" | "keyEnv" | "apiKeyEnv" => {
            entry.key_env = parse_yaml_scalar(raw_value)?
        }
        "key_cmd" => entry.key_cmd = parse_yaml_scalar(raw_value)?,
        "api_mode" | "apiMode" | "transport" => entry.api_mode = parse_yaml_scalar(raw_value)?,
        "default_model" | "defaultModel" | "model" => {
            let val = parse_yaml_scalar(raw_value)?;
            if entry.default_model.is_none() {
                entry.default_model = val;
            }
        }
        "enabled" => {
            if let Some(v) = parse_yaml_scalar(raw_value)?.as_deref()
                && matches!(
                    v.to_ascii_lowercase().as_str(),
                    "false" | "0" | "no" | "off"
                )
            {
                entry.enabled = false;
            }
        }
        _ => {}
    }
    Ok(())
}

fn parse_legacy_custom_providers(lines: &[String]) -> Vec<ProviderEntry> {
    let mut entries = Vec::new();
    let mut current: Option<ProviderEntry> = None;
    for line in lines.iter().skip(1) {
        if is_blank_or_comment(line) {
            continue;
        }
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("- ") {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            let mut entry = ProviderEntry {
                enabled: true,
                ..Default::default()
            };
            if let Some((k, v)) = split_key_value(rest.trim()) {
                let _ = record_provider_field(&mut entry, &k, v);
            }
            current = Some(entry);
        } else if trimmed == "-" {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            current = Some(ProviderEntry {
                enabled: true,
                ..Default::default()
            });
        } else if let Some(entry) = current.as_mut()
            && let Some((k, v)) = split_key_value(trimmed)
        {
            let _ = record_provider_field(entry, &k, v);
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    entries
}

fn normalize_provider_alias(value: &str) -> String {
    value.trim().to_ascii_lowercase().replace(' ', "-")
}

fn entry_matches_provider(entry: &ProviderEntry, requested: &str) -> bool {
    let req = normalize_provider_alias(requested);
    let stripped = req.strip_prefix("custom:").unwrap_or(&req);
    for candidate in [entry.key.as_str(), entry.name.as_deref().unwrap_or("")] {
        if candidate.is_empty() {
            continue;
        }
        let norm = normalize_provider_alias(candidate);
        let norm_stripped = norm.strip_prefix("custom:").unwrap_or(&norm);
        if norm == req || norm == stripped || norm_stripped == stripped {
            return true;
        }
    }
    false
}

fn referenced_fallback_providers(doc: &Document) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Some(section) = doc.section("fallback_model") else {
        return out;
    };
    for line in doc.section_lines(section).iter().skip(1) {
        if is_blank_or_comment(line) {
            continue;
        }
        let trimmed = line.trim().trim_start_matches("- ").trim();
        if let Some((key, val)) = split_key_value(trimmed)
            && key == "provider"
            && let Ok(Some(provider)) = parse_yaml_scalar(val)
        {
            let stripped = provider
                .trim()
                .strip_prefix("custom:")
                .unwrap_or(provider.trim());
            out.insert(stripped.to_owned());
        }
    }
    out
}

pub fn inspect(home: &Path) -> NativeConfig {
    let location = path(home).expect("hermes config path");
    let mut result = NativeConfig {
        agent_id: "hermes".into(),
        path: location.to_string_lossy().into(),
        state: "ready".into(),
        revision: None,
        mode: "native".into(),
        endpoint: None,
        catalog_endpoints: vec![],
        model: None,
        provider_name: "Hermes 原生配置".into(),
        credential: "未读取原生凭据".into(),
        error: None,
        warnings: vec![
            "仅修改本机用户级 ~/.hermes/config.yaml；环境变量、命令行参数或独立 Profile 可能覆盖。应用后请重新启动 Hermes Agent。".into(),
        ],
    };
    let read = files::read(&location).and_then(|snapshot| {
        result.revision = Some(
            snapshot
                .stamp
                .digest
                .clone()
                .unwrap_or_else(|| "absent".into()),
        );
        if snapshot.bytes.is_none() {
            result.state = "absent".into();
            return Ok(());
        }
        let doc = Document::parse(snapshot.bytes.as_deref())?;
        let model = doc
            .section("model")
            .map(|s| parse_model_section(doc.section_lines(s)))
            .transpose()?
            .unwrap_or_default();
        let (_, providers) = doc
            .section("providers")
            .map(|s| parse_providers_section(doc.section_lines(s)))
            .transpose()?
            .unwrap_or((2, Vec::new()));
        let legacy = doc
            .section("custom_providers")
            .map(|s| parse_legacy_custom_providers(doc.section_lines(s)))
            .unwrap_or_default();

        for entry in providers.iter().filter(|e| e.enabled).chain(legacy.iter()) {
            if let Some(raw) = entry.base_url.as_deref()
                && let Ok(ep) = super::config::routing_endpoint(raw)
                && !result.catalog_endpoints.contains(&ep)
            {
                result.catalog_endpoints.push(ep);
            }
        }

        let matched = model.provider.as_deref().and_then(|req| {
            providers
                .iter()
                .filter(|e| e.enabled)
                .find(|e| entry_matches_provider(e, req))
                .or_else(|| legacy.iter().find(|e| entry_matches_provider(e, req)))
        });

        result.model = model
            .default_model
            .as_deref()
            .or_else(|| matched.and_then(|e| e.default_model.as_deref()))
            .map(|s| sanitize_label(s, 200));

        let raw_endpoint = model
            .base_url
            .as_deref()
            .or_else(|| matched.and_then(|e| e.base_url.as_deref()));
        result.endpoint = raw_endpoint
            .map(super::config::routing_endpoint)
            .transpose()?;

        if let Some(entry) = matched {
            result.provider_name = sanitize_label(
                entry
                    .name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&entry.key),
                160,
            );
            if entry.key_cmd.as_deref().is_some_and(|s| !s.is_empty()) {
                result.credential = "配置包含凭据命令 · 未执行".into();
            } else if entry.api_key.as_deref().is_some_and(|s| !s.is_empty()) {
                result.credential = "原生配置中存在凭据 · 不展示".into();
            } else if entry.key_env.as_deref().is_some_and(|s| !s.is_empty()) {
                result.credential = "配置包含环境变量引用 · 未读取".into();
            }
        } else if let Some(provider_name) = model.provider.as_deref().filter(|s| !s.is_empty()) {
            result.provider_name = sanitize_label(provider_name, 160);
            if model.has_key_cmd {
                result.credential = "配置包含凭据命令 · 未执行".into();
            } else if model.has_api_key {
                result.credential = "原生配置中存在凭据 · 不展示".into();
            } else if model.has_key_env {
                result.credential = "配置包含环境变量引用 · 未读取".into();
            }
        }

        if result.endpoint.is_some() || model.provider.is_some() {
            result.mode = "provider".into();
        }
        Ok(())
    });
    if let Err(error) = read {
        result.state = "error".into();
        result.error = Some(error.message);
    }
    result
}

fn build_model_lines(
    existing: Option<&[String]>,
    provider_slug: &str,
    model_id: &str,
    base_url: &str,
) -> Result<Vec<String>, ConfigError> {
    let mut preserved: Vec<Vec<String>> = Vec::new();
    let mut child_indent = 2usize;
    let managed_keys = ["provider", "default", "base_url", "api_mode"];

    if let Some(lines) = existing
        && let Some(first) = lines.first()
    {
        let (_, val_part) = split_key_value(first.trim())
            .ok_or_else(|| invalid("Hermes model 配置格式无效，保留原文件"))?;
        let stripped = strip_inline_comment(val_part).trim();
        if stripped.starts_with('{') {
            for (k, v) in parse_inline_flow_map(stripped)? {
                if !managed_keys.contains(&k.as_str())
                    && !MODEL_CLEARED_KEYS.contains(&k.as_str())
                    && !matches!(
                        k.as_str(),
                        "baseUrl" | "apiMode" | "apiKey" | "keyEnv" | "apiKeyEnv"
                    )
                {
                    preserved.push(vec![format!("  {k}: {v}")]);
                }
            }
        } else if stripped.is_empty() {
            let mut detected_indent: Option<usize> = None;
            let mut idx = 1;
            while idx < lines.len() {
                let line = &lines[idx];
                if is_blank_or_comment(line) {
                    idx += 1;
                    continue;
                }
                let indent = line_indent(line)?;
                let expected = *detected_indent.get_or_insert(indent);
                if indent < expected {
                    return Err(invalid("Hermes model 块缩进不一致，保留原文件"));
                }
                child_indent = expected.saturating_sub(line_indent(first)?).max(2);
                let Some((k, val_part)) = split_key_value(line.trim()) else {
                    return Err(invalid("Hermes model 块包含无效条目，保留原文件"));
                };
                let start = idx;
                let mut flow = FlowQuoteState::default();
                let mut nested_block = starts_block_scalar(val_part).then_some(expected);
                if nested_block.is_none() {
                    flow.feed(val_part);
                }
                idx += 1;
                while idx < lines.len() {
                    let next = &lines[idx];
                    if flow.is_open() {
                        flow.feed(next);
                        idx += 1;
                        continue;
                    }
                    if is_blank_or_comment(next) {
                        idx += 1;
                        continue;
                    }
                    let next_indent = line_indent(next)?;
                    if next_indent <= expected {
                        break;
                    }
                    if let Some(owner_indent) = nested_block {
                        if next_indent > owner_indent {
                            idx += 1;
                            continue;
                        }
                        nested_block = None;
                    }
                    if line_starts_block_scalar(next.trim()) {
                        nested_block = Some(next_indent);
                    } else {
                        flow.feed(next);
                    }
                    idx += 1;
                }
                let mut end = idx;
                while end > start + 1 {
                    let tail = &lines[end - 1];
                    if tail.trim().is_empty()
                        || (tail.trim_start().starts_with('#')
                            && line_indent(tail).unwrap_or(0) <= expected)
                    {
                        end -= 1;
                    } else {
                        break;
                    }
                }
                if !managed_keys.contains(&k.as_str())
                    && !MODEL_CLEARED_KEYS.contains(&k.as_str())
                    && !matches!(
                        k.as_str(),
                        "baseUrl" | "apiMode" | "apiKey" | "keyEnv" | "apiKeyEnv"
                    )
                {
                    let base = line_indent(first)?;
                    let chunk = lines[start..end]
                        .iter()
                        .map(|raw| {
                            if base > 0 && raw.starts_with(&" ".repeat(base)) {
                                raw[base..].to_owned()
                            } else {
                                raw.clone()
                            }
                        })
                        .collect();
                    preserved.push(chunk);
                }
            }
        } else if stripped.starts_with('[') {
            return Err(invalid("Hermes model 字段不能是列表，保留原文件"));
        }
    }

    let pad = " ".repeat(child_indent);
    let mut out = vec![
        "model:".to_owned(),
        format!("{pad}provider: {}", quote_yaml(provider_slug)),
        format!("{pad}default: {}", quote_yaml(model_id)),
        format!("{pad}base_url: {}", quote_yaml(base_url)),
        format!("{pad}api_mode: {}", quote_yaml("chat_completions")),
    ];
    for chunk in preserved {
        out.extend(chunk);
    }
    Ok(out)
}

struct ManagedProviderSpec<'a> {
    group: &'a str,
    display_name: &'a str,
    base_url: &'a str,
    api_key: Option<&'a str>,
    default_model: &'a str,
    models: Vec<ManagedModelSpec>,
}

struct ManagedModelSpec {
    id: String,
    display_name: Option<String>,
    context_length: Option<u32>,
    max_tokens: Option<u32>,
    tools: Option<bool>,
}

fn build_managed_provider_lines(indent: usize, spec: &ManagedProviderSpec<'_>) -> Vec<String> {
    let p1 = " ".repeat(indent);
    let p2 = " ".repeat(indent + 2);
    let p3 = " ".repeat(indent + 4);
    let p4 = " ".repeat(indent + 6);
    let p5 = " ".repeat(indent + 8);
    let mut out = vec![
        format!("{p1}{}:", spec.group),
        format!("{p2}name: {}", quote_yaml(spec.display_name)),
        format!("{p2}base_url: {}", quote_yaml(spec.base_url)),
        format!("{p2}api_mode: {}", quote_yaml("chat_completions")),
    ];
    if let Some(key) = spec.api_key {
        out.push(format!("{p2}api_key: {}", quote_yaml(key)));
    }
    out.push(format!(
        "{p2}default_model: {}",
        quote_yaml(spec.default_model)
    ));
    if !spec.models.is_empty() {
        out.push(format!("{p2}models:"));
        for model in &spec.models {
            if model.display_name.is_none()
                && model.context_length.is_none()
                && model.max_tokens.is_none()
                && model.tools.is_none()
            {
                out.push(format!("{p3}{}: {{}}", quote_yaml(&model.id)));
            } else {
                out.push(format!("{p3}{}:", quote_yaml(&model.id)));
                if let Some(name) = model.display_name.as_deref() {
                    out.push(format!("{p4}name: {}", quote_yaml(name)));
                    out.push(format!("{p4}display_name: {}", quote_yaml(name)));
                }
                if let Some(ctx) = model.context_length {
                    out.push(format!("{p4}context_length: {ctx}"));
                }
                if let Some(max_out) = model.max_tokens {
                    out.push(format!("{p4}max_tokens: {max_out}"));
                }
                if let Some(tools) = model.tools {
                    out.push(format!("{p4}capabilities:"));
                    out.push(format!("{p5}tools: {tools}"));
                    out.push(format!("{p5}reasoning: false"));
                }
            }
        }
    }
    out
}

fn build_providers_lines(
    existing: Option<&[String]>,
    upsert: Option<&ManagedProviderSpec<'_>>,
    remove: &BTreeSet<String>,
) -> Result<Vec<String>, ConfigError> {
    let base = existing
        .and_then(|lines| lines.first())
        .map(|first| line_indent(first))
        .transpose()?
        .unwrap_or(0);
    let (raw_indent, entries) = match existing {
        Some(lines) => parse_providers_section(lines)?,
        None => (2, Vec::new()),
    };
    let indent = raw_indent.saturating_sub(base).max(2);
    let mut out = vec!["providers:".to_owned()];
    let mut inserted = false;
    if let Some(lines) = existing {
        let base_pad = " ".repeat(base);
        for entry in &entries {
            if remove.contains(&entry.key) {
                continue;
            }
            if let Some(spec) = upsert
                && entry.key == spec.group
            {
                out.extend(build_managed_provider_lines(indent, spec));
                inserted = true;
                continue;
            }
            out.extend(lines[entry.start..entry.end].iter().map(|raw| {
                if base > 0 && raw.starts_with(&base_pad) {
                    raw[base..].to_owned()
                } else {
                    raw.clone()
                }
            }));
        }
    }
    if let Some(spec) = upsert
        && !inserted
    {
        out.extend(build_managed_provider_lines(indent, spec));
    }
    Ok(out)
}

fn verify_roundtrip(
    bytes: &[u8],
    expected_group: &str,
    expected_model: &str,
    expected_url: &str,
    expected_key: Option<&str>,
) -> Result<(), ConfigError> {
    let doc = Document::parse(Some(bytes))?;
    let model = doc
        .section("model")
        .map(|s| parse_model_section(doc.section_lines(s)))
        .transpose()?
        .ok_or_else(|| invalid("无法验证 Hermes model 配置"))?;
    let expected_slug = format!("custom:{expected_group}");
    if model.provider.as_deref() != Some(expected_slug.as_str())
        || model.default_model.as_deref() != Some(expected_model)
        || model.base_url.as_deref() != Some(expected_url)
        || model.api_mode.as_deref() != Some("chat_completions")
    {
        return Err(invalid("生成的 Hermes model 配置未通过自检，保留原文件"));
    }
    let (_, providers) = doc
        .section("providers")
        .map(|s| parse_providers_section(doc.section_lines(s)))
        .transpose()?
        .ok_or_else(|| invalid("无法验证 Hermes providers 配置"))?;
    let entry = providers
        .iter()
        .find(|e| e.key == expected_group)
        .ok_or_else(|| invalid("生成的 Hermes provider 分组缺失，保留原文件"))?;
    if entry.base_url.as_deref() != Some(expected_url)
        || entry.api_mode.as_deref() != Some("chat_completions")
        || entry.default_model.as_deref() != Some(expected_model)
        || (expected_key.is_some() && entry.api_key.as_deref() != expected_key)
    {
        return Err(invalid("生成的 Hermes provider 分组未通过自检，保留原文件"));
    }
    Ok(())
}

fn apply_sections(
    doc: &Document,
    model_lines: Option<Vec<String>>,
    providers_lines: Option<Vec<String>>,
) -> Vec<u8> {
    let mut replacements = BTreeMap::new();
    let mut additions = Vec::new();
    if let Some(lines) = model_lines {
        if doc.section("model").is_some() {
            replacements.insert("model".to_owned(), lines);
        } else {
            additions.push(("model".to_owned(), lines));
        }
    }
    if let Some(lines) = providers_lines {
        if doc.section("providers").is_some() {
            replacements.insert("providers".to_owned(), lines);
        } else {
            additions.push(("providers".to_owned(), lines));
        }
    }
    doc.render_bytes(&replacements, &additions)
}

pub fn render(before: Option<&[u8]>, provider: Option<&Provider>) -> Result<Vec<u8>, ConfigError> {
    let p = provider.ok_or_else(|| {
        ConfigError::new(
            "unsupported",
            "此客户端通过恢复备份回到原配置；请选择已配置的供应商",
        )
    })?;
    if !url::Url::parse(&p.endpoint).is_ok_and(|u| super::is_loopback_url(&u)) {
        return fail(
            "incompatible",
            "Hermes Agent 使用本机受保护网关，避免把上游 API Key 写入客户端配置",
        );
    }
    let doc = Document::parse(before)?;
    let group = group_id(&p.id);
    let slug = format!("custom:{group}");
    let base_url = p.endpoint.trim_end_matches('/');
    let display_name = super::desktop_clients::provider_label(p);
    let model_lines = build_model_lines(
        doc.section("model").map(|s| doc.section_lines(s)),
        &slug,
        &p.model,
        base_url,
    )?;
    let spec = ManagedProviderSpec {
        group: &group,
        display_name: &display_name,
        base_url,
        api_key: None,
        default_model: &p.model,
        models: vec![ManagedModelSpec {
            id: p.model.clone(),
            display_name: None,
            context_length: None,
            max_tokens: None,
            tools: None,
        }],
    };
    let providers_lines = build_providers_lines(
        doc.section("providers").map(|s| doc.section_lines(s)),
        Some(&spec),
        &BTreeSet::new(),
    )?;
    let rendered = apply_sections(&doc, Some(model_lines), Some(providers_lines));
    verify_roundtrip(&rendered, &group, &p.model, base_url, None)?;
    Ok(rendered)
}

pub fn credential_and_models(
    rendered: &mut Vec<u8>,
    provider: &Provider,
    key: &str,
    models: &[String],
) -> Result<(), ConfigError> {
    let doc = Document::parse(Some(rendered))?;
    let group = group_id(&provider.id);
    let base_url = provider.endpoint.trim_end_matches('/');
    let display_name = super::desktop_clients::provider_label(provider);
    let model_specs =
        if provider.id.starts_with("dynamic-") && provider.model == crate::routing::ALIAS {
            vec![ManagedModelSpec {
                id: crate::routing::ALIAS.to_owned(),
                display_name: Some(crate::routing::DYNAMIC_MODEL_NAME.to_owned()),
                context_length: Some(HERMES_MIN_CONTEXT_WINDOW),
                max_tokens: Some(8192),
                tools: Some(true),
            }]
        } else if !models.is_empty() {
            models
                .iter()
                .map(|id| ManagedModelSpec {
                    id: id.clone(),
                    display_name: None,
                    context_length: None,
                    max_tokens: None,
                    tools: None,
                })
                .collect()
        } else {
            vec![ManagedModelSpec {
                id: provider.model.clone(),
                display_name: None,
                context_length: None,
                max_tokens: None,
                tools: None,
            }]
        };
    let spec = ManagedProviderSpec {
        group: &group,
        display_name: &display_name,
        base_url,
        api_key: Some(key),
        default_model: &provider.model,
        models: model_specs,
    };
    let providers_lines = build_providers_lines(
        doc.section("providers").map(|s| doc.section_lines(s)),
        Some(&spec),
        &BTreeSet::new(),
    )?;
    let updated = apply_sections(&doc, None, Some(providers_lines));
    verify_roundtrip(&updated, &group, &provider.model, base_url, Some(key))?;
    rendered.zeroize();
    *rendered = updated;
    Ok(())
}

/// Read the default alias from the active managed group, including a group
/// retained by preserve_service. Ignore custom models and unrelated YAML.
pub(super) fn service_window(bytes: &[u8], endpoint: &str) -> Option<u32> {
    let doc = Document::parse(Some(bytes)).ok()?;
    let model = parse_model_section(doc.section_lines(doc.section("model")?)).ok()?;
    let active = model.provider.as_deref()?;
    let group = active.strip_prefix("custom:").unwrap_or(active);
    let lines = doc.section_lines(doc.section("providers")?);
    let (indent, providers) = parse_providers_section(lines).ok()?;
    let entry = providers.iter().find(|entry| entry.key == group)?;
    if entry.base_url.as_deref()?.trim_end_matches('/') != endpoint.trim_end_matches('/') {
        return None;
    }
    // Worksha renders managed entries with two spaces per level.
    let mut models = false;
    let mut default_alias = false;
    for line in &lines[entry.start + 1..entry.end] {
        if is_blank_or_comment(line) {
            continue;
        }
        let depth = line_indent(line).ok()?.checked_sub(indent)?;
        let Some((key, raw)) = split_key_value(line.trim()) else {
            continue;
        };
        match depth {
            2 => {
                models = key == "models";
                default_alias = false;
            }
            4 => default_alias = models && key == crate::routing::ALIAS,
            6 if default_alias && key == "context_length" => {
                return parse_yaml_scalar(raw).ok()??.parse().ok();
            }
            _ => {}
        }
    }
    None
}

fn service_model_specs(
    catalog: &crate::model_services::ServiceAttachment,
) -> Vec<ManagedModelSpec> {
    catalog
        .catalog()
        .into_iter()
        .map(|(alias, name, caps)| ManagedModelSpec {
            id: catalog.client_model_id_for("hermes", &alias),
            display_name: Some(name),
            context_length: Some(caps.context_window),
            max_tokens: Some(caps.max_output_tokens),
            tools: Some(caps.tools),
        })
        .collect()
}

pub fn service_models(
    bytes: &mut Vec<u8>,
    provider: &Provider,
    catalog: &crate::model_services::ServiceAttachment,
) -> Result<(), ConfigError> {
    let doc = Document::parse(Some(bytes))?;
    let group = group_id(&provider.id);
    let (_, existing_providers) = doc
        .section("providers")
        .map(|s| parse_providers_section(doc.section_lines(s)))
        .transpose()?
        .unwrap_or((2, Vec::new()));
    let existing_key = existing_providers
        .iter()
        .find(|e| e.key == group)
        .and_then(|e| e.api_key.clone());
    let base_url = provider.endpoint.trim_end_matches('/');
    let display_name = format!("Worksha · {}", catalog.installed.name);
    let model_specs = service_model_specs(catalog);
    let spec = ManagedProviderSpec {
        group: &group,
        display_name: &display_name,
        base_url,
        api_key: existing_key.as_deref(),
        default_model: &provider.model,
        models: model_specs,
    };
    let providers_lines = build_providers_lines(
        doc.section("providers").map(|s| doc.section_lines(s)),
        Some(&spec),
        &BTreeSet::new(),
    )?;
    let updated = apply_sections(&doc, None, Some(providers_lines));
    verify_roundtrip(
        &updated,
        &group,
        &provider.model,
        base_url,
        existing_key.as_deref(),
    )?;
    bytes.zeroize();
    *bytes = updated;
    Ok(())
}

pub(super) fn preserve_service(
    before: &[u8],
    after: &mut Vec<u8>,
    catalog: &crate::model_services::ServiceAttachment,
    endpoint: &str,
) -> Result<(), ConfigError> {
    let old_doc = Document::parse(Some(before))?;
    let old_model = old_doc
        .section("model")
        .map(|s| parse_model_section(old_doc.section_lines(s)))
        .transpose()?
        .unwrap_or_default();
    let Some(old_provider) = old_model.provider.as_deref() else {
        return Ok(());
    };
    let old_group = old_provider.strip_prefix("custom:").unwrap_or(old_provider);
    if !managed_group(old_group) {
        return Ok(());
    }
    let (_, old_providers) = old_doc
        .section("providers")
        .map(|s| parse_providers_section(old_doc.section_lines(s)))
        .transpose()?
        .unwrap_or((2, Vec::new()));
    let old_endpoint = old_providers
        .iter()
        .find(|e| e.key == old_group)
        .and_then(|e| e.base_url.as_deref())
        .or(old_model.base_url.as_deref());
    if old_endpoint.map(|u| u.trim_end_matches('/')) != Some(endpoint.trim_end_matches('/')) {
        return fail("conflict", "原分组入口已改变，未覆盖模型选择");
    }

    let next_doc = Document::parse(Some(after))?;
    let next_model = next_doc
        .section("model")
        .map(|s| parse_model_section(next_doc.section_lines(s)))
        .transpose()?
        .ok_or_else(|| invalid("新服务配置缺失"))?;
    let new_group = next_model
        .provider
        .as_deref()
        .and_then(|p| p.strip_prefix("custom:"))
        .ok_or_else(|| invalid("新服务分组缺失"))?
        .to_owned();
    let (_, next_providers) = next_doc
        .section("providers")
        .map(|s| parse_providers_section(next_doc.section_lines(s)))
        .transpose()?
        .ok_or_else(|| invalid("新服务目录缺失"))?;
    let next_entry = next_providers
        .iter()
        .find(|e| e.key == new_group)
        .ok_or_else(|| invalid("新服务目录缺失"))?;
    let chosen_alias = old_model
        .default_model
        .as_deref()
        .and_then(|model| catalog.alias_for_client_model("hermes", model))
        .unwrap_or_else(|| crate::routing::ALIAS.to_owned());
    let chosen_client_model = catalog.client_model_id_for("hermes", &chosen_alias);
    let base_url = next_entry
        .base_url
        .as_deref()
        .or(next_model.base_url.as_deref())
        .ok_or_else(|| invalid("新服务入口缺失"))?;
    let display_name = next_entry.name.as_deref().unwrap_or("Worksha");
    let model_specs = service_model_specs(catalog);
    let spec = ManagedProviderSpec {
        group: old_group,
        display_name,
        base_url,
        api_key: next_entry.api_key.as_deref(),
        default_model: &chosen_client_model,
        models: model_specs,
    };
    let mut remove = BTreeSet::new();
    if new_group != old_group {
        remove.insert(new_group);
    }
    let slug = format!("custom:{old_group}");
    let model_lines = build_model_lines(
        next_doc.section("model").map(|s| next_doc.section_lines(s)),
        &slug,
        &chosen_client_model,
        base_url,
    )?;
    let providers_lines = build_providers_lines(
        next_doc
            .section("providers")
            .map(|s| next_doc.section_lines(s)),
        Some(&spec),
        &remove,
    )?;
    let updated = apply_sections(&next_doc, Some(model_lines), Some(providers_lines));
    verify_roundtrip(
        &updated,
        old_group,
        &chosen_client_model,
        base_url,
        next_entry.api_key.as_deref(),
    )?;
    after.zeroize();
    *after = updated;
    Ok(())
}

pub(super) fn owns_in_plan(bytes: Option<&[u8]>, group: &str, key: &str) -> bool {
    let Ok(doc) = Document::parse(bytes) else {
        return false;
    };
    let Some(model_section) = doc.section("model") else {
        return false;
    };
    let Ok(model) = parse_model_section(doc.section_lines(model_section)) else {
        return false;
    };
    let expected_slug = format!("custom:{group}");
    if model.provider.as_deref() != Some(expected_slug.as_str()) {
        return false;
    }
    let Some(providers_section) = doc.section("providers") else {
        return false;
    };
    let Ok((_, providers)) = parse_providers_section(doc.section_lines(providers_section)) else {
        return false;
    };
    providers
        .iter()
        .any(|e| e.key == group && e.api_key.as_deref() == Some(key))
}

pub(super) fn prune_routes(
    after: &mut Vec<u8>,
    mut owns: impl FnMut(&str, &str, &str) -> bool,
) -> Result<usize, ConfigError> {
    let doc = Document::parse(Some(after))?;
    let active_group = doc
        .section("model")
        .and_then(|s| parse_model_section(doc.section_lines(s)).ok())
        .and_then(|m| m.provider)
        .map(|p| p.strip_prefix("custom:").unwrap_or(&p).to_owned());
    let pinned = referenced_fallback_providers(&doc);
    let Some(providers_section) = doc.section("providers") else {
        return Ok(0);
    };
    let (_, entries) = parse_providers_section(doc.section_lines(providers_section))?;
    let mut remove = BTreeSet::new();
    for entry in &entries {
        if !managed_group(&entry.key)
            || active_group.as_deref() == Some(entry.key.as_str())
            || pinned.contains(&entry.key)
        {
            continue;
        }
        let Some((_, route)) = entry.base_url.as_deref().and_then(local_gateway_endpoint) else {
            continue;
        };
        let Some(key) = entry.api_key.as_deref().filter(|k| !k.is_empty()) else {
            continue;
        };
        if owns(&entry.key, &route, key) {
            remove.insert(entry.key.clone());
        }
    }
    if remove.is_empty() {
        return Ok(0);
    }
    let providers_lines =
        build_providers_lines(Some(doc.section_lines(providers_section)), None, &remove)?;
    let updated = apply_sections(&doc, None, Some(providers_lines));
    let removed = remove.len();
    after.zeroize();
    *after = updated;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_provider(id: &str, endpoint: &str, model: &str) -> Provider {
        serde_json::from_value(json!({
            "id": id,
            "name": "DeepSeek",
            "vendor": "deepseek",
            "protocol": "chat-completions",
            "endpoint": endpoint,
            "model": model,
            "configured": true,
            "credentialRef": "11111111-1111-4111-8111-111111111111"
        }))
        .unwrap()
    }

    #[test]
    fn render_and_inspect_preserve_unrelated_sections_and_comments() {
        let original = concat!(
            "# User Hermes config\n",
            "terminal:\n",
            "  backend: local\n",
            "  timeout: 120\n",
            "\n",
            "model:\n",
            "  provider: openrouter\n",
            "  default: anthropic/claude-sonnet-4\n",
            "  api_key: stale-secret-should-clear\n",
            "  temperature: 0.2\n",
            "\n",
            "providers:\n",
            "  my_ollama:\n",
            "    name: Local Ollama\n",
            "    base_url: http://127.0.0.1:11434/v1\n",
            "    default_model: qwen2.5:32b\n",
            "\n",
            "mcp_servers:\n",
            "  filesystem:\n",
            "    command: npx\n",
        );
        let provider = sample_provider(
            "deepseek-main",
            "http://127.0.0.1:41234/gateway/00000000-0000-4000-8000-000000000001/v1",
            "deepseek-chat",
        );
        let mut rendered = render(Some(original.as_bytes()), Some(&provider)).unwrap();
        credential_and_models(
            &mut rendered,
            &provider,
            "local-token-xyz",
            &["deepseek-chat".into(), "deepseek-reasoner".into()],
        )
        .unwrap();
        let text = std::str::from_utf8(&rendered).unwrap();
        assert!(text.contains("# User Hermes config"));
        assert!(text.contains("backend: local"));
        assert!(text.contains("temperature: 0.2"));
        assert!(!text.contains("stale-secret-should-clear"));
        assert!(text.contains("my_ollama:"));
        assert!(text.contains("Local Ollama"));
        assert!(text.contains("mcp_servers:"));
        assert!(text.contains("api_key: \"local-token-xyz\""));
        assert!(text.contains("\"deepseek-reasoner\": {}"));

        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let cfg_path = path(&home).unwrap();
        std::fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
        std::fs::write(&cfg_path, &rendered).unwrap();
        let inspected = inspect(&home);
        assert_eq!(inspected.state, "ready");
        assert_eq!(inspected.mode, "provider");
        assert_eq!(inspected.model.as_deref(), Some("deepseek-chat"));
        assert_eq!(
            inspected.endpoint.as_deref(),
            Some("http://127.0.0.1:41234/gateway/00000000-0000-4000-8000-000000000001/v1")
        );
        assert_eq!(inspected.provider_name, "DeepSeek · Worksha");
        assert_eq!(inspected.catalog_endpoints.len(), 2);
    }

    #[test]
    fn render_from_empty_and_legacy_string_model_works() {
        let provider = sample_provider(
            "p1",
            "http://127.0.0.1:50000/gateway/00000000-0000-4000-8000-000000000002/v1",
            "gpt-4o",
        );
        for before in [
            None,
            Some(b"".as_slice()),
            Some(b"model: \"old-model\"\n".as_slice()),
        ] {
            let mut bytes = render(before, Some(&provider)).unwrap();
            credential_and_models(&mut bytes, &provider, "tok-1", &["gpt-4o".into()]).unwrap();
            assert!(owns_in_plan(Some(&bytes), &group_id("p1"), "tok-1"));
        }
    }

    #[test]
    fn rejects_non_loopback_and_invalid_yaml_without_mutating() {
        let remote = sample_provider("p1", "https://api.deepseek.com/v1", "deepseek-chat");
        assert_eq!(
            render(None, Some(&remote)).unwrap_err().code,
            "incompatible"
        );
        let local = sample_provider(
            "p1",
            "http://127.0.0.1:50000/gateway/00000000-0000-4000-8000-000000000002/v1",
            "deepseek-chat",
        );
        assert_eq!(
            render(Some(b"- top-level-list\n"), Some(&local))
                .unwrap_err()
                .code,
            "invalid_config"
        );
        assert_eq!(
            render(Some(b"providers: { inline: true }\n"), Some(&local))
                .unwrap_err()
                .code,
            "invalid_config"
        );
        assert_eq!(
            render(
                Some(b"model:\n  default: a\nmodel:\n  default: b\n"),
                Some(&local)
            )
            .unwrap_err()
            .code,
            "invalid_config"
        );
    }

    #[test]
    fn prunes_retired_managed_groups_but_keeps_active_user_and_fallback_groups() {
        let first = sample_provider(
            "first",
            "http://127.0.0.1:50000/gateway/00000000-0000-4000-8000-000000000010/v1",
            "m1",
        );
        let second = sample_provider(
            "second",
            "http://127.0.0.1:50000/gateway/00000000-0000-4000-8000-000000000020/v1",
            "m2",
        );
        let mut step1 = render(None, Some(&first)).unwrap();
        credential_and_models(&mut step1, &first, "tok-first", &["m1".into()]).unwrap();
        let mut step2 = render(Some(&step1), Some(&second)).unwrap();
        credential_and_models(&mut step2, &second, "tok-second", &["m2".into()]).unwrap();

        let removed = prune_routes(&mut step2, |group, route, key| {
            route == "00000000-0000-4000-8000-000000000010"
                && owns_in_plan(Some(&step1), group, key)
        })
        .unwrap();
        assert_eq!(removed, 1);
        let text = std::str::from_utf8(&step2).unwrap();
        assert!(!text.contains(&group_id("first")));
        assert!(text.contains(&group_id("second")));
    }

    #[test]
    fn parses_real_world_hermes_yaml_with_embedded_column0_comments_flows_and_blocks() {
        let original = concat!(
            "# =============================================================================\n",
            "# Model Settings\n",
            "# =============================================================================\n",
            "model:\n",
            "  provider: openrouter\n",
            "#  api_key: commented-out-at-col0\n",
            "  model: anthropic/claude-sonnet-4\n",
            "  extra_body: {\n",
            "    \"reasoning\": {\"effort\": \"high\"}\n",
            "  }\n",
            "\n",
            "# =============================================================================\n",
            "# Terminal Settings\n",
            "# =============================================================================\n",
            "terminal:\n",
            "  backend: local\n",
            "# Uncomment for docker:\n",
            "#   docker_image: ubuntu:22.04\n",
            "  timeout: 180\n",
            "  note: Don't break on apostrophe\n",
            "\n",
            "disabled_tools: [\n",
            "  \"browser\"\n",
            "]\n",
            "\n",
            "agent:\n",
            "  system_prompt: |\n",
            "    # Markdown heading inside block scalar\n",
            "    Unclosed \"quote and [bracket inside block scalar\n",
            "  max_turns: 40\n",
            "\n",
            "custom_providers:\n",
            "- name: first-legacy\n",
            "  base_url: https://legacy-a.example/v1\n",
            "# comment between root sequence items\n",
            "- name: second-legacy\n",
            "  base_url: https://legacy-b.example/v1\n",
        );
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let cfg_path = path(&home).unwrap();
        std::fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
        std::fs::write(&cfg_path, original).unwrap();
        let inspected = inspect(&home);
        assert_eq!(inspected.state, "ready", "{:?}", inspected.error);
        assert_eq!(
            inspected.model.as_deref(),
            Some("anthropic/claude-sonnet-4")
        );
        assert_eq!(inspected.provider_name, "openrouter");

        let provider = sample_provider(
            "deepseek-main",
            "http://127.0.0.1:41234/gateway/00000000-0000-4000-8000-000000000033/v1",
            "deepseek-chat",
        );
        let mut rendered = render(Some(original.as_bytes()), Some(&provider)).unwrap();
        credential_and_models(
            &mut rendered,
            &provider,
            "tok-real",
            &["deepseek-chat".into()],
        )
        .unwrap();
        let text = std::str::from_utf8(&rendered).unwrap();
        assert!(text.contains("# Terminal Settings"));
        assert!(
            text.contains(
                "# Uncomment for docker:\n#   docker_image: ubuntu:22.04\n  timeout: 180"
            )
        );
        assert!(text.contains("disabled_tools: [\n  \"browser\"\n]"));
        assert!(text.contains("Unclosed \"quote and [bracket inside block scalar"));
        assert!(text.contains("- name: second-legacy"));
        assert!(text.contains("extra_body: {"));
        assert!(!text.contains("\n  model: anthropic/claude-sonnet-4"));
        assert!(text.contains("default: \"deepseek-chat\""));
    }

    #[test]
    fn supports_uniform_top_level_indent_and_rejects_inconsistent_indent() {
        let provider = sample_provider(
            "p1",
            "http://127.0.0.1:50000/gateway/00000000-0000-4000-8000-000000000044/v1",
            "gpt-4o",
        );
        let uniform = "  model:\n    default: old\n  terminal:\n    backend: local\n";
        let mut rendered = render(Some(uniform.as_bytes()), Some(&provider)).unwrap();
        credential_and_models(&mut rendered, &provider, "tok-u", &["gpt-4o".into()]).unwrap();
        let text = std::str::from_utf8(&rendered).unwrap();
        assert!(text.contains("  model:\n    provider:"));
        assert!(text.contains("  providers:\n    local_agent_"));
        assert!(text.contains("  terminal:\n    backend: local"));

        let broken = "  orphan: 1\nmodel:\n  default: old\n";
        assert_eq!(
            render(Some(broken.as_bytes()), Some(&provider))
                .unwrap_err()
                .code,
            "invalid_config"
        );
    }
}
