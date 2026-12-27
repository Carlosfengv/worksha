use super::text::{content_text, is_context, normalize_time, safe_text, str_at};
use super::{
    Builder, CallSummary, Event, MAX_TEXT, NativeResult, PAGE, Parsed, ProjectCache, SessionSummary,
};
use chrono::DateTime;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

impl Builder {
    pub(super) fn weight(&self) -> usize {
        self.events.len()
            + self.seen_rows.len()
            + self.lookup.len()
            + self.proposed_writes.values().map(Vec::len).sum::<usize>()
            + self
                .proposed_deliverable_writes
                .values()
                .map(Vec::len)
                .sum::<usize>()
    }
    pub(super) fn new(agent: &str, fallback: &str, window: Option<usize>) -> Self {
        Self {
            reply_indices: Default::default(),
            output_images: Default::default(),
            activity_history: Default::default(),
            context: crate::sessions::context::Collector::new(window.is_some()),
            agent: agent.into(),
            product: None,
            product_evidence: None,
            known_products: HashSet::new(),
            native_id: None,
            fallback: fallback.into(),
            version: None,
            title: None,
            title_source: "fallback".into(),
            project: None,
            remote: None,
            branch: None,
            model: None,
            provider: None,
            created: None,
            updated: None,
            turn: "unknown".into(),
            events: vec![],
            lookup: HashMap::new(),
            seen_rows: HashSet::new(),
            window,
            page_size: PAGE,
            memory_origin: Default::default(),
            memory_messages: None,
            journal: None,
            total_usage: None,
            usage_priority: 0,
            foreign_records: 0,
            proposed_writes: HashMap::new(),
            proposed_deliverable_writes: HashMap::new(),
            confirmed_writes: HashSet::new(),
        }
    }
    pub(super) fn content(&self, index: usize) -> bool {
        self.window
            .is_some_and(|start| (start..start + self.page_size).contains(&index))
    }
    pub(super) fn event(
        &mut self,
        key: &str,
        kind: &str,
        name: &str,
        ts: Option<&str>,
        line: usize,
    ) -> usize {
        if let Some(index) = self.lookup.get(key) {
            return *index;
        }
        let index = self.events.len();
        self.events.push(Event {
            skill: None,
            commentary: false,
            runtime_check_at: None,
            agent_attribution: self.product_evidence,
            agent_product_id: self.product.clone(),
            id: key.into(),
            native_id: key.into(),
            turn_id: self.turn.clone(),
            kind: kind.into(),
            role: None,
            name: safe_text(name, 300).0,
            timestamp: ts.and_then(normalize_time),
            end_time: None,
            status: "recorded".into(),
            text: None,
            input: None,
            output: None,
            model: self.model.clone(),
            model_response_id: None,
            provider: self.provider.clone(),
            usage: None,
            raw_usage: None,
            call_id: None,
            server: None,
            tool_source: None,
            duration_ms: None,
            truncated: false,
            source_line: line,
            failure: None,
        });
        self.lookup.insert(key.into(), index);
        index
    }
    pub(super) fn failure_event(
        &mut self,
        key: &str,
        mut failure: crate::sessions::ModelFailure,
        ts: Option<&str>,
        line: usize,
    ) -> usize {
        let index = self.event(key, "diagnostic", "模型 / Agent 调用异常", ts, line);
        self.events[index].status = if failure.category == "cancelled" {
            "cancelled"
        } else {
            "error"
        }
        .into();
        if !self.content(index) {
            failure.message = None;
        }
        self.events[index].failure = Some(failure);
        index
    }
    pub(super) fn title_from(&mut self, text: &str) {
        let text = text
            .split_once("## My request:")
            .map_or(text, |(_, request)| request)
            .trim();
        if self.title.is_none() && !is_context(text) && !text.trim().is_empty() {
            self.title = Some(
                safe_text(
                    text.split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .as_str(),
                    100,
                )
                .0,
            );
            self.title_source = "first_user_message".into();
        }
    }
    pub(super) fn write_text(&mut self, index: usize, field: &str, text: &str) {
        if field == "text" && matches!(self.events[index].kind.as_str(), "message" | "model") {
            if self.events[index].role.as_deref() == Some("assistant")
                && !self.events[index].commentary
                && !text.trim().is_empty()
            {
                *self.reply_indices.entry(index).or_default() += text.trim().chars().count();
            }
            self.output_images
                .message(&self.events[index], text, self.project.as_deref());
        }
        if text.is_empty() {
            return;
        }
        let limit = if let Some(remaining) = &mut self.memory_messages {
            let event = &self.events[index];
            if field != "text"
                || event.commentary
                || !matches!(event.kind.as_str(), "message" | "model")
                || !matches!(event.role.as_deref(), Some("user" | "assistant"))
            {
                return;
            }
            if event.text.is_none() {
                if *remaining == 0 {
                    return;
                }
                *remaining -= 1;
            }
            2048
        } else if let Some(read) = &mut self.journal {
            // Keep only dated message text. Neither tool bodies nor later pages
            // are needed to reconstruct an older hour from a long conversation.
            let event = &self.events[index];
            if field != "text"
                || !matches!(event.kind.as_str(), "message" | "model")
                || !event
                    .timestamp
                    .as_deref()
                    .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                    .is_some_and(|t| read.range.contains(&t.to_utc()))
            {
                return;
            }
            if event.text.is_none() {
                read.recent.push_back(index);
                // Retain the first message and the most recent 159.
                if read.recent.len() > 160
                    && let Some(old) = read.recent.remove(1)
                {
                    self.events[old].text = None;
                }
            }
            4096
        } else if self.content(index) {
            MAX_TEXT
        } else {
            return;
        };
        let event = &mut self.events[index];
        let existing = match field {
            "input" => &mut event.input,
            "output" => &mut event.output,
            _ => &mut event.text,
        };
        let mut combined = existing.take().unwrap_or_default();
        if !combined.is_empty() {
            combined.push('\n');
        }
        let remaining = limit.saturating_sub(combined.chars().count());
        let (addition, truncated) = safe_text(text, remaining);
        combined.push_str(&addition);
        event.truncated |= truncated;
        *existing = Some(combined);
    }
    pub(super) fn tool(
        &mut self,
        id: &str,
        name: &str,
        input: &Value,
        ts: Option<&str>,
        line: usize,
    ) -> usize {
        let (kind, server) = if name == "Skill" {
            ("skill", None)
        } else if let Some(tail) = name
            .strip_prefix("mcp__")
            .or_else(|| name.strip_prefix("functions.mcp__"))
        {
            ("mcp", tail.split_once("__").map(|(s, _)| s.to_string()))
        } else {
            ("tool", None)
        };
        let index = self.event(&format!("call:{id}"), kind, name, ts, line);
        self.output_images.deliveries.tool(id, name, input);
        self.output_images
            .screenshot_request(id, name, input, self.project.as_deref());
        if let Some(cwd) = self.project.as_deref() {
            let files = crate::projects::writes::proposed(name, input, cwd);
            if !files.is_empty() {
                self.proposed_writes.entry(id.into()).or_insert(files);
            }
        }
        let any_files = crate::projects::writes::proposed_any(name, input, self.project.as_deref());
        if !any_files.is_empty() {
            self.proposed_deliverable_writes
                .entry(id.into())
                .or_insert(any_files);
        }
        let call = &mut self.events[index];
        call.call_id = Some(id.into());
        if self.agent == "codex" && kind == "tool" && call.skill.is_none() {
            call.skill = super::codex_skills::read(name, input);
        }
        call.server = server;
        if call.output.is_none() && call.end_time.is_none() {
            call.status = "missing_result".into();
        }
        if kind == "skill" {
            let keys: &[&str] = if self.agent == "opencode" {
                &["skill", "id", "name"]
            } else {
                &["skill"]
            };
            let evidence = call.skill.get_or_insert_with(Default::default);
            evidence.version = crate::sessions::skills::recorded_version(input);
            if let Some(skill) = keys
                .iter()
                .find_map(|key| str_at(input, key).map(str::trim).filter(|s| !s.is_empty()))
            {
                let (label, clipped) = safe_text(skill, 200);
                call.name = format!("Skill · {label}");
                // Never group two truncated or redacted identifiers under one name.
                evidence.name =
                    (!clipped && label == skill && !skill.chars().any(char::is_control))
                        .then(|| label.into_boxed_str());
            }
        }
        if self.content(index) && !input.is_null() {
            let text = if let Some(s) = input.as_str() {
                s.into()
            } else {
                serde_json::to_string_pretty(input).unwrap_or_default()
            };
            // Repeated native begin/response records describe one invocation.
            if self.events[index].input.is_none() {
                self.write_text(index, "input", &text);
            }
        }
        index
    }
    pub(super) fn has_write_proposal(&self, id: &str) -> bool {
        self.proposed_writes.contains_key(id) || self.proposed_deliverable_writes.contains_key(id)
    }
    pub(super) fn result(
        &mut self,
        id: &str,
        output: &Value,
        envelope: &Value,
        error: bool,
        ts: Option<&str>,
        line: usize,
    ) {
        let key = format!("call:{id}");
        let index = self.lookup.get(&key).copied().unwrap_or_else(|| {
            self.event(
                &format!("orphan:{id}"),
                "event",
                "未关联的工具结果",
                ts,
                line,
            )
        });
        if let Some(read) = &self.journal
            && !error
            && !id.is_empty()
            && self.events[index].kind == "tool"
            && self.events[index].status == "missing_result"
            && matches!(
                self.events[index].name.as_str(),
                "exec"
                    | "functions.exec"
                    | "exec_command"
                    | "functions.exec_command"
                    | "Bash"
                    | "bash"
            )
            && let Some(time) = ts
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.to_utc())
            && read.range.contains(&time)
            && self.events[index]
                .timestamp
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|t| read.range.contains(&t.to_utc()) && t <= time)
            && let Some(index) = super::super::journal::matching_runtime_reply(
                &self.events,
                &read.recent,
                output,
                time,
            )
        {
            self.events[index].runtime_check_at = Some(time);
        }
        self.events[index].status = if error { "error" } else { "returned" }.into();
        self.output_images
            .screenshot_result(id, ts, output, false, error);
        self.output_images
            .deliveries
            .result(id, ts, output, error, envelope);
        if !error
            && matches!(self.events[index].kind.as_str(), "tool" | "mcp")
            && (output.is_object() || output.is_string())
            && !crate::projects::writes::explicit_failure(envelope)
        {
            self.output_images
                .deliveries
                .export(id, ts, output, self.project.as_deref());
        }
        // Execution/result provenance can differ from the client that proposed a tool.
        self.events[index].agent_product_id = self.product.clone();
        self.events[index].agent_attribution = self.product_evidence;
        self.events[index].end_time = ts.and_then(normalize_time);
        if self.agent == "codex" {
            super::codex_skills::receipt(&mut self.events[index], envelope, line);
        }
        if self.agent == "claude"
            && let Some(skill) = &mut self.events[index].skill
        {
            skill.result_line = Some(line);
        }
        // A tool may return arbitrary text. Only inspect receipt evidence for a proposed write.
        if self.has_write_proposal(id) {
            if error || crate::projects::writes::explicit_failure(envelope) {
                self.confirmed_writes.remove(id);
                self.proposed_writes.remove(id);
                self.proposed_deliverable_writes.remove(id);
            } else if !id.trim().is_empty()
                && crate::projects::writes::explicit_success(
                    &self.events[index].name,
                    output,
                    false,
                )
            {
                self.confirmed_writes.insert(id.into());
            }
        }
        if self.events[index].output.is_none() {
            self.write_text(index, "output", &content_text(output));
        }
    }
    pub(super) fn consume(&mut self, v: Value, line: usize) {
        let incoming = if self.agent == "claude" {
            str_at(&v, "sessionId")
        } else if str_at(&v, "type") == Some("session_meta") {
            str_at(&v["payload"], "id").or_else(|| str_at(&v["payload"], "session_id"))
        } else {
            None
        };
        if incoming
            .zip(self.native_id.as_deref())
            .is_some_and(|(incoming, current)| incoming != current)
        {
            self.foreign_records += 1;
            return;
        }
        let product = crate::agents::native_client(&self.agent, &v).flatten();
        if let Some(product) = &product {
            self.known_products.insert(product.clone());
        }
        // Session creation metadata identifies a participant, not later execution.
        self.product = if v["type"] == "session_meta" {
            None
        } else {
            product
        };
        self.product_evidence = if self.agent == "claude" {
            crate::agents::claude_client_evidence(&v)
        } else {
            self.product.as_ref().map(|_| "native_record")
        };
        let ts = str_at(&v, "timestamp");
        if let Some(time) = ts.and_then(normalize_time) {
            if self.created.as_ref().is_none_or(|t| &time < t) {
                self.created = Some(time.clone());
            }
            if self.updated.as_ref().is_none_or(|t| &time > t) {
                self.updated = Some(time);
            }
        }
        self.context
            .observe(&self.agent, &v, ts, line, self.product.as_deref());
        self.activity_history.observe(&self.agent, &v);
        if self.agent == "claude" {
            self.claude(&v, ts, line);
        } else {
            self.codex(&v, ts, line);
        }
    }
    pub(super) fn finish(
        mut self,
        path: &Path,
        bytes: u64,
        allocated: Option<u64>,
        warnings: Vec<String>,
        paged: bool,
        projects: Option<&mut ProjectCache>,
    ) -> NativeResult<Parsed> {
        let native = self.native_id.take().unwrap();
        let id = format!("{}:{}", self.agent, native);
        let title = self.title.unwrap_or_else(|| {
            format!(
                "未命名会话 · {}",
                self.fallback.chars().take(12).collect::<String>()
            )
        });
        let mut usage = self.total_usage.clone().unwrap_or_default();
        if self.total_usage.is_none() {
            for e in self.events.iter().filter(|e| e.kind == "model") {
                if let Some(u) = &e.usage {
                    usage.add(u);
                }
            }
        }
        let mut cache_in = 0u128;
        let mut cache_read = 0u128;
        let mut cache_samples = 0usize;
        for e in self.events.iter().filter(|e| e.kind == "model") {
            if let Some((input, cached)) = e
                .usage
                .as_ref()
                .and_then(|u| u.input_tokens.zip(u.cached_input_tokens))
                .filter(|(i, c)| c <= i)
            {
                cache_in += u128::from(input);
                cache_read += u128::from(cached);
                cache_samples += 1;
            }
        }
        let cache_ratio = if cache_samples > 0 {
            (cache_in > 0).then(|| cache_read as f64 / cache_in as f64)
        } else if self.total_usage.is_some() {
            usage
                .input_tokens
                .zip(usage.cached_input_tokens)
                .filter(|(i, c)| *i > 0 && c <= i)
                .map(|(i, c)| c as f64 / i as f64)
        } else {
            None
        };
        let model_count = self.events.iter().filter(|e| e.kind == "model").count();
        let mut models = HashMap::<&str, (usize, usize)>::new();
        for (position, event) in self
            .events
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == "model")
        {
            if let Some(model) = event.model.as_deref().filter(|model| !model.is_empty()) {
                let (count, last) = models.entry(model).or_default();
                *count += 1;
                *last = position;
            }
        }
        let primary_model = models
            .into_iter()
            .max_by_key(|(_, evidence)| *evidence)
            .map(|(model, _)| model.to_owned());
        let known_usage = self
            .events
            .iter()
            .filter(|e| {
                e.kind == "model" && e.usage.as_ref().is_some_and(|u| u.total_tokens.is_some())
            })
            .count();
        let project_identity = self.project.as_deref().and_then(|path| match projects {
            Some(cache) => cache.identity(path),
            None => crate::projects::identity(path),
        });
        let mut products: Vec<String> = self
            .events
            .iter()
            .filter_map(|event| event.agent_product_id.clone())
            .collect();
        if let Some(product) = &self.product {
            products.push(product.clone());
        }
        products.extend(self.known_products);
        products.sort();
        products.dedup();
        let has_unknown_client = self
            .events
            .iter()
            .any(|event| event.agent_product_id.is_none())
            || products.is_empty();
        let mut summary = SessionSummary {
            memory_origin: self.memory_origin,
            project_hidden: false,
            agent_product_id: (!has_unknown_client && products.len() == 1)
                .then(|| products[0].clone()),
            agent_products: products,
            has_unknown_client,
            id: id.clone(),
            native_id: native,
            agent_id: self.agent.clone(),
            agent_version: self.version,
            title: title.clone(),
            title_source: self.title_source,
            project_path: self.project.clone(),
            project_name: self
                .project
                .as_ref()
                .and_then(|p| Path::new(p).file_name())
                .map(|s| s.to_string_lossy().into()),
            project_id: project_identity.as_ref().map(|p| p.id.clone()),
            project_root: project_identity.map(|p| p.path),
            git_remote: self.remote,
            git_branch: self.branch,
            primary_model,
            activity_status: None,
            gateway_observed: false,
            created_at: self.created,
            updated_at: self.updated,
            status: "imported",
            message_count: self
                .events
                .iter()
                .filter(|e| e.kind == "message" || (e.kind == "model" && e.role.is_some()))
                .count(),
            turn_count: {
                let turns: HashSet<_> = self
                    .events
                    .iter()
                    .map(|e| e.turn_id.as_str())
                    .filter(|id| *id != "unknown")
                    .collect();
                (!turns.is_empty()).then_some(turns.len())
            },
            model_calls: model_count,
            model_error_count: self.events.iter().filter(|e| e.failure.is_some()).count(),
            latest_failure_id: None,
            tool_calls: self.events.iter().filter(|e| e.kind == "tool").count(),
            mcp_calls: self.events.iter().filter(|e| e.kind == "mcp").count(),
            skill_calls: self.events.iter().filter(|e| e.kind == "skill").count(),
            usage,
            usage_quality: if self.total_usage.is_some() {
                "native_cumulative"
            } else if known_usage > 0 && known_usage == model_count {
                "native_requests"
            } else if known_usage > 0 {
                "partial"
            } else {
                "unknown"
            },
            cache_ratio,
            cache_samples,
            disk_bytes: bytes,
            disk_allocated_bytes: allocated,
            disk_scope: "native_transcript_file",
            source_path: path.to_string_lossy().into(),
            partial: !warnings.is_empty(),
            external_source_id: None,
        };
        if summary.updated_at.is_none() {
            summary.partial = true;
        }
        let mut calls = vec![];
        let mut skill_index = super::super::skills::SkillIndex::default();
        for (position, event) in self.events.iter_mut().enumerate() {
            event.id = format!("{id}:{}", event.id);
            event.model_response_id = event
                .model_response_id
                .take()
                .map(|response| format!("{id}:{response}"));
            event.turn_id = format!("{id}:turn:{}", event.turn_id);
            if let Some(&chars) = self.reply_indices.get(&position)
                && event.failure.is_none()
            {
                skill_index.reply(event, chars);
            } else if matches!(event.kind.as_str(), "tool" | "mcp" | "skill") {
                skill_index.replies.remove(&event.turn_id);
            }
            let injection = event
                .skill
                .as_ref()
                .is_some_and(|s| s.signal == crate::plugin::platform::SkillSignal::Injection);
            if injection
                || ["model", "tool", "mcp", "skill", "diagnostic"].contains(&event.kind.as_str())
            {
                let dest = if injection {
                    &mut skill_index.injections
                } else {
                    &mut calls
                };
                dest.push(CallSummary {
                    skill: event.skill.clone(),
                    // OpenCode message IDs are local transcript identities, not upstream response IDs.
                    response_id: (self.agent != "opencode")
                        .then(|| event.native_id.strip_prefix("model:").map(str::to_owned))
                        .flatten(),
                    native_agent_product_id: event.agent_product_id.clone(),
                    result_at: event.end_time.as_deref().and_then(|at| at.parse().ok()),
                    agent_attribution: event.agent_attribution,
                    agent_product_id: event.agent_product_id.clone(),
                    id: event.id.clone(),
                    session_id: id.clone(),
                    session_title: title.clone(),
                    project_id: None,
                    project_name: None,
                    agent_id: self.agent.clone(),
                    turn_id: event.turn_id.clone(),
                    kind: event.kind.clone(),
                    name: event.name.clone(),
                    status: event.status.clone(),
                    timestamp: event
                        .failure
                        .as_ref()
                        .and_then(|f| f.last_observed_at.clone())
                        .or_else(|| event.timestamp.clone()),
                    model: event.model.clone(),
                    provider: event.provider.clone(),
                    model_response_id: event.model_response_id.clone(),
                    usage: event.usage.clone(),
                    server: event.server.clone(),
                    tool_name: event
                        .tool_source
                        .as_ref()
                        .and_then(|s| s.tool_name.clone())
                        .or_else(|| {
                            event
                                .name
                                .strip_prefix("mcp__")
                                .or_else(|| event.name.strip_prefix("functions.mcp__"))
                                .and_then(|s| {
                                    event
                                        .server
                                        .as_ref()
                                        .and_then(|server| s.strip_prefix(&format!("{server}__")))
                                        .or_else(|| s.split_once("__").map(|(_, tool)| tool))
                                })
                                .map(str::to_owned)
                        }),
                    duration_ms: event.duration_ms,
                    tool_source: event.tool_source.clone(),
                    failure: event.failure.clone(),
                });
            }
        }
        summary.latest_failure_id = self
            .events
            .iter()
            .filter(|e| e.failure.is_some())
            .max_by_key(|e| {
                e.failure
                    .as_ref()
                    .and_then(|f| f.last_observed_at.as_ref())
                    .or(e.timestamp.as_ref())
                    .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| t.timestamp_millis())
            })
            .map(|e| e.id.clone());
        let total = self.events.len();
        let writes = self
            .events
            .iter()
            .filter_map(|event| {
                let call = event.call_id.as_ref()?;
                if !self.confirmed_writes.contains(call) || event.status == "error" {
                    return None;
                }
                let files = self.proposed_writes.get(call)?.clone();
                Some(crate::projects::writes::FileWrite {
                    id: event.id.clone(),
                    project_id: summary.project_id.clone()?,
                    session_id: id.clone(),
                    agent_id: self.agent.clone(),
                    agent_product_id: event.agent_product_id.clone(),
                    turn_id: event.turn_id.clone(),
                    call_id: call.clone(),
                    tool: event.name.clone(),
                    occurred_at: event.end_time.clone().or_else(|| event.timestamp.clone()),
                    source_line: event.source_line,
                    evidence:
                        "明确写入工具及同一 call_id 的成功结果；不代表当前文件仍由该 Agent 保持"
                            .into(),
                    files,
                })
            })
            .collect();
        let deliverable_writes: Vec<_> = self
            .events
            .iter()
            .filter_map(|event| {
                let call = event.call_id.as_ref()?;
                if !self.confirmed_writes.contains(call) || event.status == "error" {
                    return None;
                }
                let files = self.proposed_deliverable_writes.get(call)?.clone();
                Some(crate::projects::writes::FileWrite {
                    id: event.id.clone(),
                    project_id: summary.project_id.clone().unwrap_or_default(),
                    session_id: id.clone(),
                    agent_id: self.agent.clone(),
                    agent_product_id: event.agent_product_id.clone(),
                    turn_id: event.turn_id.clone(),
                    call_id: call.clone(),
                    tool: event.name.clone(),
                    occurred_at: event.end_time.clone().or_else(|| event.timestamp.clone()),
                    source_line: event.source_line,
                    evidence:
                        "明确写入工具及同一 call_id 的成功结果；不代表当前文件仍由该 Agent 保持"
                            .into(),
                    files,
                })
            })
            .collect();
        let unknown_non_calls = self.events.iter().any(|e| {
            e.agent_product_id.is_none()
                && !["model", "tool", "mcp", "skill", "diagnostic"].contains(&e.kind.as_str())
        });
        let start = self.window.unwrap_or(0);
        let end = (start + self.page_size).min(total);
        let events = if paged {
            self.events
                .into_iter()
                .skip(start)
                .take(self.page_size)
                .collect()
        } else {
            self.events
        };
        let mut deliveries = self
            .output_images
            .deliveries
            .finish(&deliverable_writes, summary.project_path.as_deref());
        // Use the last successful response per turn. An intervening tool call
        // invalidates an earlier narration, even on clients without phases.
        if deliveries.iter().any(|d| d.reply.is_some()) {
            let final_replies: std::collections::HashSet<_> = skill_index
                .replies
                .values()
                .map(|r| r.native.as_str())
                .collect();
            for delivery in &mut deliveries {
                delivery.final_reply = delivery
                    .reply
                    .as_deref()
                    .is_some_and(|id| final_replies.contains(id));
            }
        }
        if skill_index.injections.is_empty() && !calls.iter().any(|e| e.skill.is_some()) {
            skill_index.replies.clear();
        }
        Ok(Parsed {
            skill_index,
            deliveries,
            output_images: self.output_images.finish(&deliverable_writes),
            activity_messages: self.activity_history.finish(&summary),
            context: self.context.finish(),
            unknown_non_calls,
            summary,
            calls,
            events,
            total,
            end,
            warnings,
            snapshot_bytes: 0,
            fingerprint: String::new(),
            writes,
            deliverable_writes,
        })
    }
}
