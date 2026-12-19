//! Read usage from Claude's session-owned subagent transcripts without indexing their bodies.
use super::*;
use parser::{MAX_LINE, Parsed, normalize_time, open_transcript, safe_text, str_at};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
};

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize)]
pub(in crate::sessions) struct SubagentFiles {
    files: Vec<(PathBuf, FileStamp)>,
    partial: bool,
}

pub(super) fn is_response_id(session: &str, id: &str) -> bool {
    id.strip_prefix(session)
        .is_some_and(|id| id.starts_with(":subagent-model:"))
}

impl SubagentFiles {
    pub(super) fn readable(&self, home: &Path) -> bool {
        !self.partial
            && self
                .files
                .iter()
                .all(|(path, _)| open_transcript(home, path).is_ok())
    }
    pub(super) fn discover(home: &Path, parent: &Path, budget: &mut usize) -> Self {
        let root = parent.with_extension("").join("subagents");
        let mut sources = Self::default();
        match fs::symlink_metadata(&root) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return sources,
            Ok(meta) if meta.is_dir() && safe_path(home, &root) => {}
            _ => {
                sources.partial = true;
                return sources;
            }
        }
        let Ok(entries) = fs::read_dir(root) else {
            sources.partial = true;
            return sources;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                sources.partial = true;
                continue;
            };
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "jsonl")
                || !entry.file_name().to_string_lossy().starts_with("agent-")
            {
                continue;
            }
            if *budget == 0 {
                sources.partial = true;
                break;
            }
            *budget -= 1;
            if let Some(stamp) = stamp(&path) {
                sources.files.push((path, stamp));
            } else {
                sources.partial = true;
            }
        }
        sources.files.sort_unstable();
        sources
    }

    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub(super) fn append_usage(
        &mut self,
        context: &SourceContext<'_>,
        parsed: &mut Parsed,
    ) -> NativeResult<()> {
        let summary = &mut parsed.summary;
        if self.files.is_empty() {
            summary.partial |= self.partial;
            return Ok(());
        }
        let mut seen: HashSet<String> = parsed
            .calls
            .iter()
            .filter_map(|call| call.response_id.clone())
            .collect();
        let before = parsed.calls.len();
        for (path, mark) in &self.files {
            context.check()?;
            let result = read_responses(context.home, path, summary);
            let Ok((responses, partial)) = result else {
                self.partial = true;
                continue;
            };
            if stamp(path) != Some(*mark) || !safe_path(context.home, path) {
                self.partial = true;
                continue;
            }
            self.partial |= partial;
            for (response, call) in responses {
                if seen.insert(response) {
                    if let Some(usage) = &call.usage {
                        summary.usage.add(usage);
                    }
                    if let Some(agent) = &call.agent_product_id {
                        summary.agent_products.push(agent.clone());
                    } else {
                        summary.has_unknown_client = true;
                    }
                    parsed.calls.push(call);
                }
            }
        }
        summary.partial |= self.partial;
        let added = parsed.calls.len() - before;
        if added == 0 {
            return Ok(());
        }
        summary.model_calls += added;
        summary.agent_products.sort_unstable();
        summary.agent_products.dedup();
        summary.agent_product_id = (!summary.has_unknown_client
            && summary.agent_products.len() == 1)
            .then(|| summary.agent_products[0].clone());
        let mut known = 0;
        let mut input = 0u128;
        let mut cached = 0u128;
        let mut samples = 0;
        for usage in parsed
            .calls
            .iter()
            .filter(|call| call.kind == "model")
            .filter_map(|call| call.usage.as_ref())
        {
            known += usize::from(usage.total_tokens.is_some());
            if let Some((total, hits)) = usage
                .input_tokens
                .zip(usage.cached_input_tokens)
                .filter(|(total, hits)| hits <= total)
            {
                input += u128::from(total);
                cached += u128::from(hits);
                samples += 1;
            }
        }
        summary.cache_samples = samples;
        summary.cache_ratio = (input > 0).then(|| cached as f64 / input as f64);
        summary.usage_quality = match known {
            0 => "unknown",
            n if n == summary.model_calls => "native_requests",
            _ => "partial",
        };
        Ok(())
    }
}

fn read_responses(
    home: &Path,
    path: &Path,
    session: &SessionSummary,
) -> NativeResult<(BTreeMap<String, CallSummary>, bool)> {
    let (file, metadata) = open_transcript(home, path)?;
    let mut reader = BufReader::new(file.take(metadata.len()));
    let mut line = Vec::new();
    let mut calls = BTreeMap::new();
    let mut partial = false;
    loop {
        line.clear();
        let n = Read::by_ref(&mut reader)
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| NativeError::new("unavailable", "无法读取 Claude 子代理用量"))?;
        if n == 0 {
            break;
        }
        if n as u64 > MAX_LINE || !line.ends_with(b"\n") {
            partial = true;
            break;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(row) = serde_json::from_slice::<Value>(&line) else {
            partial = true;
            continue;
        };
        if row["type"] != "assistant" || row["isApiErrorMessage"] == true {
            continue;
        }
        if row["sessionId"].as_str() != Some(session.native_id.as_str()) {
            partial = true;
            continue;
        }
        let message = &row["message"];
        let Some(response) =
            str_at(message, "id").filter(|id| id.len() <= 300 && !id.chars().any(char::is_control))
        else {
            continue;
        };
        let Some(model) = str_at(message, "model").filter(|model| *model != "<synthetic>") else {
            continue;
        };
        let Some(timestamp) = str_at(&row, "timestamp").and_then(normalize_time) else {
            partial = true;
            continue;
        };
        let call = calls.entry(response.to_owned()).or_insert_with(|| {
            let product = crate::agents::native_client("claude", &row).flatten();
            CallSummary {
                id: format!("{}:subagent-model:{response}", session.id),
                response_id: Some(response.into()),
                native_agent_product_id: product.clone(),
                skill: None,
                result_at: None,
                agent_attribution: crate::agents::claude_client_evidence(&row),
                agent_product_id: product,
                session_id: session.id.clone(),
                session_title: session.title.clone(),
                project_id: None,
                project_name: None,
                agent_id: "claude".into(),
                turn_id: format!("{}:turn:unknown", session.id),
                kind: "model".into(),
                name: "Claude 子代理响应".into(),
                status: "recorded".into(),
                timestamp: Some(timestamp),
                model: Some(safe_text(model, 200).0),
                provider: None,
                model_response_id: None,
                usage: None,
                server: None,
                tool_name: None,
                duration_ms: None,
                tool_source: None,
                failure: None,
            }
        });
        if message["usage"].is_object() {
            call.usage
                .get_or_insert_with(Usage::default)
                .merge_max(&Usage::parse(&message["usage"], true));
        }
    }
    Ok((calls, partial))
}
