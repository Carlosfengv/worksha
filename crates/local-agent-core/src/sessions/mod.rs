//! Read-only native transcript adapters. Complete parsed bodies stay in memory;
//! bounded, redacted activity summaries use a separate private cache.
mod activity_history;
#[cfg(test)]
mod activity_history_tests;
pub mod activity_input;
pub mod activity_input_cache;
pub mod activity_performance;
mod calls;
mod codex_attribution;
#[cfg(test)]
mod codex_attribution_tests;
#[cfg(any(target_os = "macos", test))]
mod codex_runtime;
mod context;
mod domain_activity;
mod domain_catalog;
#[cfg(test)]
mod domain_fact_index_tests;
mod domain_facts;
mod domain_mcp;
mod domain_memory;
mod domain_object_summary;
mod domain_query;
mod domain_source;
mod failure;
mod hermes;
mod journal;
mod jsonl;
pub mod live;
#[cfg(test)]
mod live_review_tests;
mod mcp;
mod mcp_metrics;
#[cfg(test)]
mod mcp_tests;
mod memory;
#[cfg(test)]
mod memory_context_tests;
mod opencode;
mod opencode_live;
mod opencode_log;
mod opencode_mcp;
mod opencode_messages;
#[cfg(test)]
mod opencode_tests;
mod parser;
mod project_choices;
#[cfg(test)]
mod scan_bench_tests;
mod skills;
mod source_plugins;
pub mod storage;
pub mod task_memory;
#[cfg(test)]
mod tests;
mod usage_index;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, TryLockError},
    time::UNIX_EPOCH,
};

pub use calls::CallCatalog;
pub(crate) use calls::CallSnapshotIdentity;
pub use context::{ContextUsage, SessionContext};
pub use domain_activity::Scope as ActivityAuthorization;
pub use failure::ModelFailure;
pub use journal::{
    DeliveryTarget, JournalEvent, JournalEvents, JournalSession, OutputImage, OutputKind,
    SessionDelivery, is_commit_url, journal_text,
};
pub use mcp::{McpQuery, McpSnapshot};
pub use memory::MemorySnapshot;
pub use opencode_mcp::{install_reader_worker, read_config_worker};
pub use opencode_messages::RoutingBoundaries;
pub use parser::{Event, SessionSummary, Usage};
pub use parser::{Window as TranscriptWindow, parse_snapshot as read_transcript_snapshot};
pub use project_choices::{SessionProjectPage, SessionProjectQuery};
pub use skills::SkillQuery;
pub use source_plugins::{NativeSourceDefinitions, NativeSourcePlugins};

pub fn now() -> String {
    Utc::now().to_rfc3339()
}
pub fn sanitize_label(value: &str, limit: usize) -> String {
    parser::safe_text(value, limit).0
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeError {
    pub code: &'static str,
    pub message: String,
}
impl NativeError {
    pub(crate) fn new(code: &'static str, message: &str) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
pub type NativeResult<T> = Result<T, NativeError>;
type CachedLabel = &'static str;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceStatus {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_active: Option<bool>,
    pub authorization_revision: u64,
    pub client_attribution: Option<codex_attribution::AttributionStatus>,
    pub agent_id: String,
    pub enabled: bool,
    pub locations: Vec<String>,
    pub status: String,
    pub session_count: usize,
    pub scanned_files: usize,
    pub total_files: usize,
    pub last_scan: Option<String>,
    pub last_successful_scan: Option<String>,
    pub error: Option<String>,
    pub versions: Vec<String>,
    pub capabilities: Vec<Capability>,
    pub skipped_files: usize,
    #[serde(skip)]
    partial_sessions_only: bool,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub name: &'static str,
    pub status: &'static str,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionQuery {
    pub agent: Option<String>,
    pub query: Option<String>,
    pub days: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<crate::time_window::TimeWindow>,
    pub status: Option<String>,
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_gateway: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
}
pub struct ExternalSessions<'a> {
    pub items: Vec<SessionSummary>,
    pub allowed_agents: &'a [String],
    pub partial: bool,
    pub revision: &'a str,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CallQuery {
    pub agent: Option<String>,
    pub kind: Option<String>,
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub days: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<crate::time_window::TimeWindow>,
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude_models: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct SkillEvidence {
    name: Option<Box<str>>,
    version: Option<crate::plugin::platform::SkillVersion>,
    signal: crate::plugin::platform::SkillSignal,
    document: Option<String>, // only a digest, never the local SKILL.md path
    // Resolve equal timestamps only when we have ordered records.
    result_line: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallSummary {
    #[serde(skip)]
    pub(crate) skill: Option<Box<SkillEvidence>>,
    pub response_id: Option<String>,
    #[serde(skip)]
    pub(crate) native_agent_product_id: Option<String>,
    // The result may arrive in a later journal window than the call itself.
    #[serde(skip)]
    pub(crate) result_at: Option<DateTime<Utc>>,
    #[serde(deserialize_with = "crate::sessions::storage::snapshot::optional_label")]
    pub agent_attribution: Option<crate::sessions::CachedLabel>,
    pub agent_product_id: Option<String>,
    pub id: String,
    pub session_id: String,
    pub session_title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub agent_id: String,
    pub turn_id: String,
    pub kind: String,
    pub name: String,
    pub status: String,
    pub timestamp: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub model_response_id: Option<String>,
    pub usage: Option<Usage>,
    pub server: Option<String>,
    pub tool_name: Option<String>,
    pub duration_ms: Option<u64>,
    pub tool_source: Option<opencode_mcp::ToolSource>,
    pub failure: Option<ModelFailure>,
}

impl CallSummary {
    /// Project an authorized execution without inferring a gateway or provider.
    pub fn external_mcp(
        id: String,
        agent_id: String,
        agent_product_id: Option<String>,
        call: &crate::domain::facts::McpExecutionCandidate,
    ) -> Self {
        use crate::domain::facts::Outcome;
        Self {
            id,
            agent_id,
            native_agent_product_id: agent_product_id.clone(),
            agent_attribution: agent_product_id.as_ref().map(|_| "native_record"),
            agent_product_id,
            session_id: call.session_ref.clone().unwrap_or_default(),
            session_title: String::new(),
            project_id: None,
            project_name: None,
            turn_id: String::new(),
            kind: "mcp".into(),
            name: call.tool_name.clone(),
            status: match call.outcome {
                Outcome::Success => "returned",
                Outcome::Failure => "error",
                Outcome::Unknown => "recorded",
            }
            .into(),
            timestamp: call.occurred_at.clone(),
            duration_ms: call.duration_ms.as_ref().map(crate::domain::Decimal::value),
            server: call.server_ref.clone(),
            tool_name: Some(call.tool_name.clone()),
            model_response_id: call.response_ref.clone(),
            model: None,
            provider: None,
            usage: None,
            response_id: None,
            tool_source: None,
            skill: None,
            result_at: None,
            failure: None,
        }
    }

    /// Construct a read-only model response record from an authorized external source fact.
    /// External claims never supply a cross-source gateway correlation response ID.
    #[allow(clippy::too_many_arguments)]
    pub fn external_model(
        id: String,
        session_id: String,
        session_title: String,
        project_id: Option<String>,
        project_name: Option<String>,
        agent_id: String,
        agent_product_id: Option<String>,
        turn_id: String,
        status: String,
        timestamp: Option<String>,
        model: Option<String>,
        provider: Option<String>,
        usage: Option<Usage>,
        duration_ms: Option<u64>,
    ) -> Self {
        Self {
            response_id: None,
            native_agent_product_id: agent_product_id.clone(),
            skill: None,
            result_at: None,
            agent_attribution: agent_product_id.as_ref().map(|_| "native_record"),
            agent_product_id,
            id,
            session_id,
            session_title,
            project_id,
            project_name,
            agent_id,
            turn_id,
            kind: "model".into(),
            name: "模型响应".into(),
            status,
            timestamp,
            model,
            provider,
            model_response_id: None,
            usage,
            server: None,
            tool_name: None,
            duration_ms,
            tool_source: None,
            failure: None,
        }
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T: Serialize, Q: Serialize> {
    #[serde(skip)]
    pub selected_session_ids: Vec<String>,
    pub items: Vec<T>,
    pub total: usize,
    pub next_cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_cursor: Option<String>,
    pub as_of: String,
    pub coverage: &'static str,
    pub applied_filter: Q,
    pub missing_counts: usize,
    pub summary: Option<SessionTotals>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cumulative_tokens: Option<u64>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTotals {
    pub usage_scope: &'static str,
    pub model_calls: usize,
    pub tool_calls: usize,
    pub mcp_calls: usize,
    pub skill_calls: usize,
    pub usage: Usage,
    pub usage_unknown_sessions: usize,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub context: SessionContext,
    pub session: SessionSummary,
    pub items: Vec<Event>,
    pub total: usize,
    pub next_cursor: Option<String>,
    pub as_of: String,
    pub coverage: &'static str,
    pub warnings: Vec<String>,
}

impl Conversation {
    /// Continue within this snapshot, skipping older events if the remaining
    /// page budget would otherwise miss the end of the conversation.
    pub fn next_cursor_for_tail(&self, remaining_pages: usize) -> Option<String> {
        if remaining_pages == 0 {
            return None;
        }
        let (revision, offset) = self.next_cursor.as_deref()?.rsplit_once(':')?;
        let next = offset.parse::<usize>().ok()?;
        let capacity = self.items.len().saturating_mul(remaining_pages);
        let start = next.max(self.total.saturating_sub(capacity));
        Some(format!("{revision}:{start}"))
    }
}

#[derive(Clone)]
pub struct DeliverableWritesSnapshot {
    pub sessions: Vec<SessionSummary>,
    pub deliveries: Vec<(String, SessionDelivery)>,
    pub writes: Vec<crate::projects::writes::FileWrite>,
    pub revision: u64,
    pub as_of: String,
    pub coverage: String,
}

#[derive(Clone)]
struct IndexedFile {
    model_usage: Option<Arc<usage_index::SessionUsage>>,
    skill_index: Arc<skills::SkillIndex>,
    output_images: Vec<journal::OutputImage>,
    deliveries: Vec<journal::SessionDelivery>,
    fact_calls: domain_facts::CallIndex,
    activity_messages: Arc<[live::NativeActivity]>,
    context: ContextUsage,
    native_products: Vec<String>,
    native_unknown_non_calls: bool,
    agent: String,
    path: PathBuf,
    stamp: FileStamp,
    title_stamp: Option<FileStamp>,
    subagents: jsonl::SubagentFiles,
    segments: Arc<[jsonl::Segment]>,
    database_revision: Option<String>,
    summary: SessionSummary,
    calls: Arc<Vec<CallSummary>>,
    writes: Vec<crate::projects::writes::FileWrite>,
    deliverable_writes: Vec<crate::projects::writes::FileWrite>,
}
struct Catalog {
    sources: Vec<SourceStatus>,
    files: HashMap<PathBuf, IndexedFile>,
    route_projects: HashMap<String, source_plugins::RouteProjects>,
    revision: u64,
    as_of: String,
}

impl Catalog {
    fn route_project_index(&self, agent: &str) -> Option<&source_plugins::RouteProjects> {
        let index = self.route_projects.get(agent)?;
        self.sources
            .iter()
            .any(|source| {
                source.agent_id == agent
                    && source.enabled
                    && matches!(source.status.as_str(), "ready" | "scanning" | "partial")
            })
            .then_some(index)
    }
}

pub struct NativeSessions {
    source_plugins: NativeSourcePlugins,
    usage_store: Option<usage_index::Store>,
    storage: Option<storage::Cache>,
    hermes_writes: Mutex<hermes::Progress>,
    index_cache: Mutex<parser::IndexCache>,
    codex_evidence: Mutex<codex_attribution::EvidenceCache>,
    mcp_catalog: Mutex<domain_mcp::catalog::Cache>,
    home: PathBuf,
    catalog: Mutex<Catalog>,
    scan_lock: Mutex<()>,
}

impl NativeSessions {
    pub fn home(&self) -> &Path {
        &self.home
    }
    pub(super) fn validate_agent(&self, agent: Option<&str>) -> NativeResult<()> {
        if agent.is_some_and(|id| !self.directory().valid_filter(id)) {
            return Err(NativeError::new("invalid_input", "未知 Agent"));
        }
        Ok(())
    }
    pub fn usage_status(&self, agent: &str) -> NativeResult<(String, String)> {
        self.validate_agent(Some(agent))?;
        let state = self.lock()?;
        Ok(self.usage_status_locked(agent, &state))
    }
    fn usage_status_locked(&self, agent: &str, state: &Catalog) -> (String, String) {
        let family = self.directory().family(agent);
        let status = if agent == "unknown" && state.sources.iter().any(|s| s.enabled) {
            "partial"
        } else {
            state
                .sources
                .iter()
                .find(|s| Some(s.agent_id.as_str()) == family)
                .map(|s| {
                    if s.enabled {
                        s.status.as_str()
                    } else {
                        "disabled"
                    }
                })
                .unwrap_or("disabled")
        };
        (state.as_of.clone(), status.into())
    }
    pub fn usage_records(
        &self,
        agent: &str,
    ) -> NativeResult<(Vec<crate::model_usage::UsageRecord>, String, String)> {
        self.validate_agent(Some(agent))?;
        let state = self.lock()?;
        let family = self.directory().family(agent);
        let (as_of, status) = self.usage_status_locked(agent, &state);
        let rows = unique_files(&state)
            .into_iter()
            .filter(|file| {
                (agent == "unknown" || Some(file.agent.as_str()) == family)
                    && state
                        .sources
                        .iter()
                        .any(|s| s.enabled && s.agent_id == file.agent)
            })
            .flat_map(|file| {
                file.calls
                    .iter()
                    .filter(|call| {
                        call.kind == "model"
                            && self.directory().matches(
                                Some(agent),
                                &call.agent_id,
                                call.agent_product_id.as_deref(),
                            )
                    })
                    .map(usage_record)
            })
            .collect();
        Ok((rows, as_of, status))
    }
    pub fn project_catalog(&self) -> NativeResult<crate::projects::ProjectCatalog> {
        let state = self.lock()?;
        Ok(self.project_catalog_locked(&state))
    }
    /// Returns all confirmed file writes across enabled read-only native sessions,
    /// including cross-cwd writes and Hermes writes, for the Deliverables collector.
    pub fn deliverable_writes(
        &self,
        hidden: &[String],
        authorized: &std::collections::BTreeSet<String>,
        check: &dyn Fn() -> bool,
    ) -> NativeResult<DeliverableWritesSnapshot> {
        let (mut result, profiles, authority) = {
            let state = self.lock()?;
            let mut profiles = std::collections::BTreeMap::new();
            let mut result = DeliverableWritesSnapshot {
                sessions: vec![],
                deliveries: vec![],
                writes: vec![],
                revision: state.revision,
                as_of: state.as_of.clone(),
                coverage: coverage(&state).into(),
            };
            for file in unique_files(&state) {
                let session = &file.summary;
                if !authorized.contains(&session.agent_id)
                    || session
                        .project_id
                        .as_ref()
                        .is_some_and(|id| hidden.contains(id))
                {
                    continue;
                }
                if session.agent_id == "hermes" {
                    profiles
                        .entry((file.path.clone(), (file.stamp.2, file.stamp.3)))
                        .or_insert_with(Vec::new)
                        .push(session.clone());
                }
                result.sessions.push(session.clone());
                result.deliveries.extend(
                    file.deliveries
                        .iter()
                        .filter(|item| {
                            matches!(item.target, DeliveryTarget::File(_))
                                && (item.final_reply || item.export_call.is_some())
                        })
                        .map(|entry| (session.id.clone(), entry.clone())),
                );
                result
                    .writes
                    .extend(file.deliverable_writes.iter().cloned());
            }
            let authority = state
                .sources
                .iter()
                .find(|s| s.agent_id == "hermes" && s.enabled)
                .map(|s| s.authorization_revision);
            (result, profiles, authority)
        };
        if let Some(revision) = authority
            && !profiles.is_empty()
        {
            let lease = self
                .source_plugins
                .lease("hermes")
                .ok_or_else(|| NativeError::new("unauthorized", "Hermes 来源已关闭"))?;
            let current = || {
                check()
                    && lease.ensure_active().is_ok()
                    && self.lock().is_ok_and(|state| {
                        state.sources.iter().any(|s| {
                            s.agent_id == "hermes"
                                && s.enabled
                                && s.authorization_revision == revision
                        })
                    })
            };
            let mut progress = self
                .hermes_writes
                .try_lock()
                .map_err(|_| NativeError::new("busy", "Hermes 写入记录正在读取"))?;
            if !hermes::collect(
                &self.home,
                profiles,
                revision,
                &mut progress,
                &mut result.writes,
                &current,
            )? {
                result.coverage = "partial".into();
            }
        }
        Ok(result)
    }
    /// Looks up an exact native session in the last authorized index. This does
    /// not touch the filesystem or wait for a scan to finish.
    pub fn cached_route_project(&self, agent: &str, native_id: &str) -> Option<String> {
        let lease = self.source_plugins.lease(agent)?;
        let state = self.catalog.try_lock().ok()?;
        let index = state.route_project_index(agent)?;
        lease.ensure_active().ok()?;
        index.by_session.get(native_id)?.clone()
    }
    pub fn routing_project_choices(
        &self,
        authorized: &[String],
    ) -> NativeResult<Vec<crate::projects::routing::RoutingProject>> {
        let state = self.lock()?;
        let mut choices = HashMap::new();
        for agent in authorized {
            if let Some(lease) = self.source_plugins.lease(agent)
                && let Some(index) = state.route_project_index(agent)
            {
                lease
                    .ensure_active()
                    .map_err(|error| NativeError::new(error.code, &error.message))?;
                for (id, choice) in &index.choices {
                    choices.entry(id).or_insert(choice);
                }
            }
        }
        Ok(choices.into_values().cloned().collect())
    }
    fn project_catalog_locked(&self, state: &Catalog) -> crate::projects::ProjectCatalog {
        let files = unique_files(state);
        crate::projects::ProjectCatalog {
            sessions: files.iter().map(|f| f.summary.clone()).collect(),
            writes: files.iter().flat_map(|f| f.writes.clone()).collect(),
            calls: CallCatalog::shared(files.iter().map(|f| f.calls.clone()))
                .with_directory(self.source_plugins.directory.clone()),
            revision: state.revision,
            as_of: state.as_of.clone(),
            coverage: coverage(state).into(),
        }
    }
    pub fn revision(&self) -> NativeResult<u64> {
        Ok(self.lock()?.revision)
    }
    pub fn catalog_status(&self) -> NativeResult<(u64, String)> {
        let s = self.lock()?;
        Ok((s.revision, s.as_of.clone()))
    }
    pub fn analysis_rows(&self) -> NativeResult<Vec<crate::observation::AnalysisRow>> {
        let state = self.lock()?;
        Ok(unique_files(&state)
            .into_iter()
            .flat_map(|f| {
                f.calls.iter().filter(|c| c.kind == "model").map(|c| {
                    crate::observation::AnalysisRow {
                        cost: crate::observation::AnalysisCost {
                            unknown_attempts: 1,
                            ..Default::default()
                        },
                        agent: self
                            .directory()
                            .group(&c.agent_id, c.agent_product_id.as_deref()),
                        model: c.model.clone(),
                        time: c.timestamp.clone(),
                        usage: c.usage.clone().unwrap_or_default(),
                        provisional: false,
                        partial: f.summary.partial,
                    }
                })
            })
            .collect())
    }
    pub fn new(home: PathBuf, enabled: &[String]) -> Self {
        // Fixed built-in descriptors and preparation have no source I/O or user input.
        let plugins = NativeSourcePlugins::builtin().expect("valid built-in source descriptors");
        Self::with_source_plugins(home, enabled, plugins)
    }

    pub fn with_source_plugins(
        home: PathBuf,
        enabled: &[String],
        plugins: NativeSourcePlugins,
    ) -> Self {
        let sources = plugins
            .directory
            .sources()
            .iter()
            .map(|descriptor| descriptor.id.as_str())
            .map(|agent| SourceStatus {
                runtime_active: None,
                authorization_revision: 1,
                client_attribution: None,
                agent_id: agent.into(),
                enabled: enabled.iter().any(|s| s == agent),
                locations: plugins
                    .sources
                    .get(agent)
                    .map(|p| p.locations(&home))
                    .unwrap_or_default()
                    .iter()
                    .map(|p| p.to_string_lossy().into())
                    .collect(),
                status: if enabled.iter().any(|s| s == agent) {
                    "pending"
                } else {
                    "disabled"
                }
                .into(),
                session_count: 0,
                scanned_files: 0,
                total_files: 0,
                last_scan: None,
                last_successful_scan: None,
                error: None,
                versions: vec![],
                skipped_files: 0,
                partial_sessions_only: false,
                capabilities: plugins
                    .sources
                    .get(agent)
                    .map(|p| p.capabilities())
                    .unwrap_or_default(),
            })
            .collect();
        Self {
            source_plugins: plugins,
            usage_store: None,
            storage: None,
            hermes_writes: Default::default(),
            index_cache: Mutex::new(parser::IndexCache::default()),
            codex_evidence: Mutex::new(codex_attribution::EvidenceCache::default()),
            mcp_catalog: Mutex::new(domain_mcp::catalog::Cache::default()),
            home,
            catalog: Mutex::new(Catalog {
                sources,
                files: HashMap::new(),
                route_projects: HashMap::new(),
                revision: 1,
                as_of: now(),
            }),
            scan_lock: Mutex::new(()),
        }
    }

    fn lock(&self) -> NativeResult<std::sync::MutexGuard<'_, Catalog>> {
        self.catalog
            .lock()
            .map_err(|_| NativeError::new("unavailable", "会话索引暂不可用"))
    }
    pub fn sources(&self) -> NativeResult<Vec<SourceStatus>> {
        Ok(self
            .lock()?
            .sources
            .iter()
            .cloned()
            .map(|mut source| {
                source.runtime_active = Some(self.source_active(&source.agent_id));
                source
            })
            .collect())
    }
    pub fn set_enabled(&self, agent: &str, enabled: bool) -> NativeResult<()> {
        if enabled && self.directory().source(agent).is_some() && !self.source_active(agent) {
            return Err(NativeError::new(
                "plugin_disabled",
                "来源插件已停用，请先启用插件",
            ));
        }
        let mut state = self.lock()?;
        let source = state
            .sources
            .iter_mut()
            .find(|s| s.agent_id == agent)
            .ok_or_else(|| NativeError::new("unsupported", "暂不支持此会话来源"))?;
        if source.enabled != enabled {
            source.authorization_revision += 1;
            source.enabled = enabled;
            source.status = if enabled { "pending" } else { "disabled" }.into();
            source.error = None;
            if !enabled {
                source.session_count = 0;
                source.client_attribution = None;
                state.files.retain(|_, f| f.agent != agent);
                state.route_projects.remove(agent);
            }
            state.revision += 1;
            state.as_of = now();
        }
        drop(state);
        // Revocation never waits for a file parser. A parser in flight checks
        // the authorization revision before publishing or retaining its result.
        if !enabled && let Ok(mut cache) = self.index_cache.try_lock() {
            cache.revoke(agent);
        }
        if !enabled && let Some(store) = &self.usage_store {
            store.forget(agent);
        }
        if !enabled && let Some(store) = &self.storage {
            store.forget(agent);
        }
        Ok(())
    }

    /// A single background scan may run at a time. Parsing never holds the catalog lock.
    pub fn refresh(&self) -> NativeResult<()> {
        self.refresh_guarded(&|| true)
    }
    pub fn refresh_guarded(&self, proceed: &dyn Fn() -> bool) -> NativeResult<()> {
        let _guard = match self.scan_lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return Ok(()),
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
        };
        self.scan(proceed)
    }

    /// An explicit refresh must include changes made after an in-flight scan began.
    /// Call on a blocking worker, without holding any catalog or plugin lock.
    pub fn refresh_for_read(&self, proceed: &dyn Fn() -> bool) -> NativeResult<()> {
        let _guard = self.scan_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.scan(proceed)
    }

    fn scan(&self, proceed: &dyn Fn() -> bool) -> NativeResult<()> {
        if !proceed() {
            return Ok(());
        }
        self.refresh_source_plugins(proceed)?;
        if !proceed() {
            return Ok(());
        }
        let enabled = self
            .sources()?
            .iter()
            .any(|s| s.agent_id == "codex" && s.enabled && self.source_active("codex"));
        let mut evidence_cache = self
            .codex_evidence
            .lock()
            .map_err(|_| NativeError::new("unavailable", "客户端来源索引暂不可用"))?;
        let evidence = evidence_cache.snapshot(&self.home, enabled);
        let mut catalog = self.lock()?;
        if proceed()
            && catalog
                .sources
                .iter()
                .any(|s| s.agent_id == "codex" && s.enabled && self.source_active("codex"))
        {
            evidence_cache.apply(&mut catalog, evidence);
        }
        drop(catalog);
        drop(evidence_cache);
        // Publish configuration separately; ordinary fact queries never open configuration files.
        // A configuration failure must not change the existing history refresh outcome.
        self.refresh_domain_mcp_catalog(proceed);
        Ok(())
    }

    pub fn query(&self, query: SessionQuery) -> NativeResult<Page<SessionSummary, SessionQuery>> {
        let state = self.lock()?;
        self.query_locked(query, &state, None, None, &HashMap::new())
    }
    /// The page and fee evidence share the same immutable file batches, even if
    /// the scanner publishes a new generation before the response is serialized.
    pub fn query_with_catalog(
        &self,
        query: SessionQuery,
    ) -> NativeResult<(
        Page<SessionSummary, SessionQuery>,
        crate::projects::ProjectCatalog,
    )> {
        let state = self.lock()?;
        let page = self.query_locked(query, &state, None, None, &HashMap::new())?;
        Ok((page, self.project_catalog_locked(&state)))
    }
    pub fn query_with_gateway(
        &self,
        query: SessionQuery,
        gateway: Vec<SessionSummary>,
        partial: bool,
        activity: &HashMap<String, &'static str>,
    ) -> NativeResult<Page<SessionSummary, SessionQuery>> {
        let state = self.lock()?;
        self.query_locked(query, &state, Some((gateway, partial)), None, activity)
    }
    pub fn query_with_gateway_and_external(
        &self,
        query: SessionQuery,
        gateway: Vec<SessionSummary>,
        partial: bool,
        external: ExternalSessions<'_>,
        activity: &HashMap<String, &'static str>,
    ) -> NativeResult<Page<SessionSummary, SessionQuery>> {
        let state = self.lock()?;
        self.query_locked(
            query,
            &state,
            Some((gateway, partial)),
            Some(external),
            activity,
        )
    }
    fn query_locked(
        &self,
        query: SessionQuery,
        state: &Catalog,
        gateway: Option<(Vec<SessionSummary>, bool)>,
        external: Option<ExternalSessions<'_>>,
        activity: &HashMap<String, &'static str>,
    ) -> NativeResult<Page<SessionSummary, SessionQuery>> {
        let external_agent_allowed = external.as_ref().is_some_and(|ext| {
            query
                .agent
                .as_deref()
                .is_some_and(|id| ext.allowed_agents.iter().any(|allowed| allowed == id))
        });
        if !external_agent_allowed {
            self.validate_agent(query.agent.as_deref())?;
        }
        if query
            .query
            .as_ref()
            .is_some_and(|q| q.chars().count() > 300)
            || query
                .days
                .is_some_and(|d| query.window.is_some() || ![1, 7, 30].contains(&d))
            || query
                .status
                .as_deref()
                .is_some_and(|s| !matches!(s, "imported" | "running" | "ended"))
            || query
                .project
                .as_ref()
                .is_some_and(|p| p.chars().count() > 200)
            || query
                .model
                .as_ref()
                .is_some_and(|m| m.chars().count() > 160)
            || query.sort.as_deref().is_some_and(|s| {
                !matches!(s, "updated" | "tokens" | "calls" | "duration" | "cache")
            })
        {
            return Err(NativeError::new("invalid_input", "会话筛选条件无效"));
        }
        let needle = query.query.as_deref().unwrap_or("").trim().to_lowercase();
        let project_filter = query
            .project
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let model_needle = query.model.as_deref().unwrap_or("").trim().to_lowercase();
        let matches_status = |id: &str| match query.status.as_deref() {
            Some(status @ ("running" | "ended")) => activity.get(id).copied() == Some(status),
            _ => true,
        };
        let matches_project = |session: &SessionSummary| {
            project_filter.is_none_or(|project| {
                let identity = || crate::projects::session_identity(session);
                if project == "unassigned" {
                    session.project_id.is_none() && identity().is_none()
                } else if crate::projects::visibility::valid_id(project)
                    || project.starts_with("domain:")
                {
                    // A picker selection is an identity, even if another directory has that name.
                    session.project_id.as_deref() == Some(project)
                } else {
                    session.project_id.as_deref() == Some(project)
                        || session.project_name.as_deref() == Some(project)
                        || identity().is_some_and(|p| p.id == project || p.name == project)
                }
            })
        };
        let matches_model = |model: Option<&str>| {
            model.is_some_and(|model| model.to_lowercase().contains(&model_needle))
        };
        let start = query.days.map(|d| {
            if d == 1 {
                Utc::now()
                    .with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
                    .date_naive()
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_local_timezone(chrono::FixedOffset::east_opt(8 * 3600).unwrap())
                    .unwrap()
                    .timestamp()
            } else {
                Utc::now().timestamp() - i64::from(d) * 86400
            }
        });
        let in_period = |session: &SessionSummary| {
            if let Some(window) = query.window {
                return window.matches(session.created_at.as_deref());
            }
            start.is_none_or(|cutoff| {
                session
                    .updated_at
                    .as_deref()
                    .or(session.created_at.as_deref())
                    .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                    .is_some_and(|t| t.timestamp() >= cutoff)
            })
        };
        let matches_index = self
            .storage
            .as_ref()
            .and_then(|cache| cache.search(&needle));
        let indexed = unique_files(state);
        let by_id: HashMap<_, _> = indexed
            .iter()
            .map(|file| (file.summary.id.as_str(), *file))
            .collect();
        let mut items: Vec<_> = indexed
            .iter()
            .filter(|f| {
                session_matches(query.agent.as_deref(), &f.summary)
                    && matches_status(&f.summary.id)
                    && matches_project(&f.summary)
                    && (model_needle.is_empty()
                        || f.model_usage.as_ref().map_or_else(
                            || {
                                f.calls
                                    .iter()
                                    .any(|c| c.kind == "model" && matches_model(c.model.as_deref()))
                            },
                            |usage| usage.matches_model(matches_model),
                        ))
                    && (needle.is_empty()
                        || matches_index
                            .as_ref()
                            .and_then(|hits| hits.matches(f))
                            .unwrap_or_else(|| storage::search_text(&f.summary).contains(&needle)))
                    && in_period(&f.summary)
            })
            .map(|f| f.summary.clone())
            .collect();
        let cumulative_tokens =
            cumulative_only_tokens(&items, query.agent.as_deref(), self.directory());
        let mut summary = SessionTotals {
            usage_scope: if query
                .agent
                .as_deref()
                .is_some_and(|id| !self.directory().source(id).is_some_and(|s| s.shared))
            {
                "matched_calls"
            } else {
                "session_cumulative"
            },
            model_calls: 0,
            tool_calls: 0,
            mcp_calls: 0,
            skill_calls: 0,
            usage: Usage::default(),
            usage_unknown_sessions: 0,
        };
        // Gateway-inclusive pages get their totals from the reconciled history.
        let native_items = if gateway.is_none() {
            items.as_slice()
        } else {
            &[]
        };
        for s in native_items {
            if summary.usage_scope == "matched_calls" {
                let mut missing = false;
                // Shared session cumulative usage cannot be allocated to participating clients.
                if let Some(file) = by_id.get(s.id.as_str()) {
                    if query
                        .agent
                        .as_deref()
                        .is_some_and(|id| !id.ends_with("-unknown") && id != "unknown")
                        && file
                            .calls
                            .iter()
                            .any(|call| call.kind == "model" && call.agent_product_id.is_none())
                    {
                        missing = true;
                    }
                    for call in file.calls.iter().filter(|c| {
                        self.directory().matches(
                            query.agent.as_deref(),
                            &c.agent_id,
                            c.agent_product_id.as_deref(),
                        )
                    }) {
                        match call.kind.as_str() {
                            "model" => {
                                summary.model_calls += 1;
                                if let Some(usage) = &call.usage {
                                    summary.usage.add(usage);
                                }
                                if call.usage.as_ref().is_none_or(|u| u.total_tokens.is_none()) {
                                    missing = true;
                                }
                            }
                            "mcp" => summary.mcp_calls += 1,
                            "skill" => summary.skill_calls += 1,
                            "tool" => summary.tool_calls += 1,
                            _ => {}
                        }
                    }
                }
                summary.usage_unknown_sessions += usize::from(missing);
                continue;
            }
            summary.model_calls += s.model_calls;
            summary.tool_calls += s.tool_calls;
            summary.mcp_calls += s.mcp_calls;
            summary.skill_calls += s.skill_calls;
            summary.usage.add(&s.usage);
            if ["unknown", "partial"].contains(&s.usage_quality) {
                summary.usage_unknown_sessions += 1;
            }
        }
        let mut coverage = history_coverage(
            state,
            project_filter,
            None,
            query.agent.as_deref(),
            self.directory(),
        );
        let mut revision = state.revision.to_string();
        let include_gateway = gateway.is_some();
        if let Some((gateway, partial)) = gateway {
            let native_positions: HashMap<_, _> = items
                .iter()
                .enumerate()
                .map(|(index, s)| (s.id.clone(), index))
                .collect();
            for observed in gateway {
                if let Some(&index) = native_positions.get(&observed.id) {
                    merge_gateway_summary(&mut items[index], observed);
                    continue;
                }
                let native = by_id.get(observed.id.as_str());
                let title = native
                    .filter(|file| file.summary.title_source != "fallback")
                    .map_or(observed.title.as_str(), |file| file.summary.title.as_str());
                if session_matches(query.agent.as_deref(), &observed)
                    && matches_status(&observed.id)
                    && matches_project(native.map_or(&observed, |file| &file.summary))
                    && (model_needle.is_empty() || matches_model(observed.primary_model.as_deref()))
                    && (needle.is_empty()
                        || title.to_lowercase().contains(&needle)
                        || observed.native_id.to_lowercase().contains(&needle))
                    && in_period(native.map_or(&observed, |file| &file.summary))
                {
                    if let Some(native) = native {
                        let mut session = native.summary.clone();
                        merge_gateway_summary(&mut session, observed);
                        items.push(session);
                    } else {
                        items.push(observed);
                    }
                }
            }
            coverage = if partial {
                "partial"
            } else if coverage == "not_connected" {
                "gateway_history"
            } else {
                coverage
            };
        }
        let external_revision = external.as_ref().map(|ext| ext.revision);
        if let Some(external) = external {
            let had_external = !external.items.is_empty();
            for ext in external.items {
                let ext_status = activity.get(&ext.id).copied().or(ext.activity_status);
                let status_ok = match query.status.as_deref() {
                    Some(status @ ("running" | "ended")) => ext_status == Some(status),
                    _ => true,
                };
                if session_matches(query.agent.as_deref(), &ext)
                    && status_ok
                    && matches_project(&ext)
                    && (model_needle.is_empty() || matches_model(ext.primary_model.as_deref()))
                    && (needle.is_empty()
                        || format!(
                            "{} {} {} {}",
                            ext.title,
                            ext.project_path.as_deref().unwrap_or(""),
                            ext.project_name.as_deref().unwrap_or(""),
                            ext.native_id
                        )
                        .to_lowercase()
                        .contains(&needle))
                    && in_period(&ext)
                {
                    items.push(ext);
                }
            }
            if external.partial {
                coverage = "partial";
            } else if had_external && coverage == "not_connected" {
                coverage = "native_history";
            }
        }
        for session in &mut items {
            session.activity_status = activity
                .get(&session.id)
                .copied()
                .or(session.activity_status);
        }
        match query.sort.as_deref() {
            Some("tokens") => items.sort_by(|a, b| {
                b.usage
                    .total_tokens
                    .unwrap_or(0)
                    .cmp(&a.usage.total_tokens.unwrap_or(0))
                    .then(b.updated_at.cmp(&a.updated_at))
                    .then(a.id.cmp(&b.id))
            }),
            Some("calls") => items.sort_by(|a, b| {
                (b.model_calls + b.tool_calls + b.mcp_calls + b.skill_calls)
                    .cmp(&(a.model_calls + a.tool_calls + a.mcp_calls + a.skill_calls))
                    .then(b.updated_at.cmp(&a.updated_at))
                    .then(a.id.cmp(&b.id))
            }),
            Some("duration") => items.sort_by_cached_key(|session| {
                use std::cmp::Reverse;
                let timestamp = |value: &Option<String>| {
                    value
                        .as_deref()
                        .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
                };
                let duration = timestamp(&session.created_at)
                    .zip(timestamp(&session.updated_at))
                    .map(|(start, end)| end.signed_duration_since(start).num_milliseconds())
                    .filter(|duration| *duration >= 0);
                (
                    Reverse(duration),
                    Reverse(session.updated_at.clone()),
                    session.id.clone(),
                )
            }),
            Some("cache") => items.sort_by(|a, b| {
                match (a.cache_ratio, b.cache_ratio) {
                    (Some(a), Some(b)) => b.total_cmp(&a),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                }
                .then(
                    b.usage
                        .cached_input_tokens
                        .unwrap_or(0)
                        .cmp(&a.usage.cached_input_tokens.unwrap_or(0)),
                )
                .then(b.updated_at.cmp(&a.updated_at))
                .then(a.id.cmp(&b.id))
            }),
            _ => items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id))),
        }
        if include_gateway
            || query.window.is_some()
            || external_revision.is_some()
            || query.project.is_some()
            || query.model.is_some()
            || query.sort.is_some()
        {
            use std::hash::{Hash, Hasher};
            let mut hash = std::hash::DefaultHasher::new();
            (
                &query.project,
                &query.model,
                &query.sort,
                query.window,
                &query.status,
                external_revision,
            )
                .hash(&mut hash);
            for s in &items {
                (&s.id, &s.updated_at, &s.title).hash(&mut hash);
            }
            revision = format!("{}-{:x}", revision, hash.finish());
        }
        let offset = cursor(query.cursor.as_deref(), &revision)?;
        let total = items.len();
        let missing_counts = items.iter().filter(|s| s.partial).count();
        let selected_session_ids = items.iter().map(|s| s.id.clone()).collect();
        let page = items.into_iter().skip(offset).take(40).collect();
        Ok(Page {
            selected_session_ids,
            items: page,
            total,
            next_cursor: (offset + 40 < total).then(|| format!("{}:{}", revision, offset + 40)),
            first_cursor: None,
            as_of: state.as_of.clone(),
            coverage,
            applied_filter: query,
            missing_counts,
            summary: (!include_gateway).then_some(summary),
            cumulative_tokens,
        })
    }

    pub fn calls(&self, query: CallQuery) -> NativeResult<Page<CallSummary, CallQuery>> {
        self.validate_agent(query.agent.as_deref())?;
        crate::projects::validate(&crate::projects::ProjectQuery {
            days: query.days,
            window: query.window,
            provider: query.provider.clone(),
            ..Default::default()
        })?;
        if query.project.as_ref().is_some_and(|id| {
            !id.strip_prefix("project:")
                .is_some_and(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        }) {
            return Err(NativeError::new("invalid_input", "项目标识无效"));
        }
        if query
            .kind
            .as_deref()
            .is_some_and(|s| !["model", "tool", "mcp", "skill", "diagnostic"].contains(&s))
            || query
                .session_id
                .as_ref()
                .is_some_and(|s| s.chars().count() > 200)
            || query
                .query
                .as_ref()
                .is_some_and(|q| q.chars().count() > 300)
            || query
                .status
                .as_deref()
                .is_some_and(|s| !matches!(s, "ok" | "error"))
            || query.provider.is_some() && query.project.is_none()
        {
            return Err(NativeError::new("invalid_input", "调用筛选条件无效"));
        }
        let call_needle = query.query.as_deref().unwrap_or("").trim().to_lowercase();
        let state = self.lock()?;
        let now = Utc::now();
        let mut provider_matches = HashMap::new();
        let mut items: Vec<_> = unique_files(&state)
            .into_iter()
            .filter(|f| {
                query
                    .session_id
                    .as_deref()
                    .is_none_or(|sid| f.summary.id == sid)
                    && query.project.as_ref().is_none_or(|id| {
                        crate::projects::session_identity(&f.summary).is_some_and(|p| &p.id == id)
                    })
                    && (query.project.is_some()
                        || crate::projects::in_range_at(
                            f.summary.created_at.as_deref(),
                            query.days,
                            now,
                        ))
            })
            .flat_map(|f| f.calls.iter().map(|call| (&f.summary, call)))
            .filter(|(_, c)| {
                self.directory().matches(
                    query.agent.as_deref(),
                    &c.agent_id,
                    c.agent_product_id.as_deref(),
                )
            })
            .filter(|(_, c)| query.kind.as_ref().is_none_or(|k| k == &c.kind))
            .filter(|(_, c)| {
                if let Some(window) = query.window {
                    return window.matches(c.timestamp.as_deref());
                }
                query.project.is_none()
                    || crate::projects::in_range_at(c.timestamp.as_deref(), query.days, now)
            })
            .filter(|(_, c)| {
                query.provider.as_ref().is_none_or(|p| {
                    c.kind == "model"
                        && *provider_matches
                            .entry((c.agent_id.as_str(), c.provider.as_deref()))
                            .or_insert_with(|| {
                                &crate::requests::sources::native_provider(
                                    &c.agent_id,
                                    c.provider.as_deref(),
                                )
                                .0 == p
                            })
                })
            })
            .filter(|(_, c)| {
                query.exclude_models != Some(true)
                    || matches!(c.kind.as_str(), "tool" | "mcp" | "skill")
            })
            .filter(|(_, c)| {
                query.status.as_deref().is_none_or(|st| {
                    let is_err = c.failure.is_some()
                        || matches!(c.status.as_str(), "error" | "failed" | "missing_result");
                    if st == "error" { is_err } else { !is_err }
                })
            })
            .filter(|(_, c)| {
                call_needle.is_empty()
                    || format!(
                        "{} {} {} {} {} {}",
                        c.name,
                        c.session_title,
                        c.model.as_deref().unwrap_or(""),
                        c.provider.as_deref().unwrap_or(""),
                        c.server.as_deref().unwrap_or(""),
                        c.tool_name.as_deref().unwrap_or("")
                    )
                    .to_lowercase()
                    .contains(&call_needle)
            })
            .collect();
        if query.project.is_some() {
            let mut seen = HashSet::new();
            items.retain(|(_, call)| seen.insert(&call.id));
        }
        items.sort_by(|(_, a), (_, b)| b.timestamp.cmp(&a.timestamp).then(a.id.cmp(&b.id)));
        let total = items.len();
        let revision = crate::projects::hash(
            &serde_json::json!([
                state.revision,
                query.agent,
                query.kind,
                query.project,
                crate::time_window::period_key(query.days, query.window),
                query.session_id,
                query.query,
                query.status,
                query.exclude_models,
                query.provider,
                (query.project.is_some() && query.days.is_some())
                    .then(|| items.iter().map(|(_, c)| &c.id).collect::<Vec<_>>())
            ])
            .to_string(),
        );
        let offset = cursor(query.cursor.as_deref(), &revision)?;
        let missing_counts = items
            .iter()
            .filter(|(_, call)| {
                call.status == "missing_result"
                    || (call.kind == "model"
                        && call.usage.as_ref().is_none_or(|u| u.total_tokens.is_none()))
            })
            .count();
        Ok(Page {
            selected_session_ids: vec![],
            items: items
                .into_iter()
                .skip(offset)
                .take(40)
                .map(|(session, call)| {
                    let mut call = call.clone();
                    call.project_id.clone_from(&session.project_id);
                    call.project_name.clone_from(&session.project_name);
                    call
                })
                .collect(),
            total,
            next_cursor: (offset + 40 < total).then(|| format!("{revision}:{}", offset + 40)),
            first_cursor: Some(format!("{revision}:0")),
            as_of: state.as_of.clone(),
            coverage: history_coverage(
                &state,
                query.project.as_deref(),
                query.session_id.as_deref(),
                query.agent.as_deref(),
                self.directory(),
            ),
            applied_filter: query,
            missing_counts,
            summary: None,
            cumulative_tokens: None,
        })
    }

    pub fn contains_session(&self, agent: &str, id: &str) -> NativeResult<bool> {
        let state = self.lock()?;
        Ok(state
            .files
            .values()
            .any(|file| file.agent == agent && file.summary.id == id))
    }

    pub fn conversation(
        &self,
        id: &str,
        page_cursor: Option<&str>,
        anchor: Option<&str>,
    ) -> NativeResult<Conversation> {
        self.read_conversation(
            id,
            page_cursor,
            anchor,
            source_plugins::ConversationWindow::Page,
        )
    }

    fn read_conversation(
        &self,
        id: &str,
        page_cursor: Option<&str>,
        anchor: Option<&str>,
        window: source_plugins::ConversationWindow,
    ) -> NativeResult<Conversation> {
        let (indexed, authorization_revision) = {
            let state = self.lock()?;
            let indexed = unique_files(&state)
                .into_iter()
                .find(|f| f.summary.id == id)
                .cloned()
                .ok_or_else(|| {
                    NativeError::new("not_found", "会话不存在、来源已断开或尚未完成索引")
                })?;
            let revision = state
                .sources
                .iter()
                .find(|source| source.agent_id == indexed.agent)
                .map(|source| source.authorization_revision)
                .ok_or_else(|| NativeError::new("unauthorized", "此会话来源已断开"))?;
            (indexed, revision)
        };
        let mut result = self.plugin_conversation(
            &indexed,
            authorization_revision,
            page_cursor,
            anchor,
            window,
        )?;
        result.session.project_id = indexed.summary.project_id;
        result.session.project_root = indexed.summary.project_root;
        Ok(result)
    }
}

// Only narrow a warning when its provenance is known. A failed scan or an
// unreadable file without a session identity may still affect any project.
fn history_coverage(
    state: &Catalog,
    project: Option<&str>,
    session: Option<&str>,
    agent: Option<&str>,
    directory: &crate::agents::AgentDirectory,
) -> &'static str {
    if project.is_none() && session.is_none() && agent.is_none() {
        return coverage(state);
    }
    let family = agent.and_then(|a| directory.family(a));
    let mut connected = false;
    for source in state
        .sources
        .iter()
        .filter(|s| s.enabled && family.is_none_or(|a| a == s.agent_id))
    {
        if source.error.as_deref() == Some(hermes::MISSING_DATABASE)
            && source.agent_id == "hermes"
            && source.session_count == 0
            && family.is_none()
        {
            continue;
        }
        connected = true;
        if matches!(source.status.as_str(), "pending" | "scanning") {
            return "partial";
        }
        if source.status == "partial"
            && (!source.partial_sessions_only
                || state.files.values().any(|file| {
                    let s = &file.summary;
                    s.agent_id == source.agent_id
                        && s.partial
                        && session.is_none_or(|id| id == s.id)
                        && project.is_none_or(|id| s.project_id.as_deref().is_none_or(|p| p == id))
                }))
        {
            return "partial";
        }
    }
    if connected {
        "native_history"
    } else {
        "not_connected"
    }
}

fn coverage(state: &Catalog) -> &'static str {
    if !state.sources.iter().any(|s| s.enabled) {
        "not_connected"
    } else if state
        .sources
        .iter()
        .any(|s| s.enabled && ["pending", "scanning", "partial"].contains(&s.status.as_str()))
    {
        "partial"
    } else {
        "native_history"
    }
}
fn unique_files(state: &Catalog) -> Vec<&IndexedFile> {
    let mut items: HashMap<&str, &IndexedFile> = HashMap::new();
    for f in state.files.values() {
        if items.get(f.summary.id.as_str()).is_none_or(|old| {
            (f.stamp.1, f.stamp.0, &f.path) > (old.stamp.1, old.stamp.0, &old.path)
        }) {
            items.insert(&f.summary.id, f);
        }
    }
    let mut files: Vec<_> = items.into_values().collect();
    files.sort_by(|a, b| a.summary.id.cmp(&b.summary.id));
    files
}
pub(crate) fn cumulative_only_tokens(
    sessions: &[SessionSummary],
    agent: Option<&str>,
    directory: &crate::agents::AgentDirectory,
) -> Option<u64> {
    sessions
        .iter()
        .filter(|session| {
            session.model_calls == 0
                && session.usage_quality == "native_cumulative"
                && (agent.is_none_or(|id| id == session.agent_id)
                    || !directory
                        .source(&session.agent_id)
                        .is_some_and(|s| s.shared))
        })
        .filter_map(|session| session.usage.total_tokens)
        .reduce(u64::saturating_add)
}

pub(crate) fn usage_record(call: &CallSummary) -> crate::model_usage::UsageRecord {
    crate::model_usage::UsageRecord {
        cost: crate::provider_cost::Cost::unknown("native_price_unconfirmed"),
        id: call.id.clone(),
        model: call.model.clone(),
        provider: call.provider.clone(),
        endpoint: None,
        route_revision: None,
        time: call.timestamp.clone(),
        usage: call.usage.clone().unwrap_or_default(),
        session_id: Some(call.session_id.clone()),
        request_id: None,
    }
}
pub(crate) fn session_matches(filter: Option<&str>, session: &SessionSummary) -> bool {
    match filter {
        Some("unknown") => session.has_unknown_client,
        Some(id) if id.strip_suffix("-unknown") == Some(session.agent_id.as_str()) => {
            session.has_unknown_client
        }
        Some(id) if id == session.agent_id => true,
        Some(id) if session.external_source_id.as_deref() == Some(id) => true,
        Some(id) => session.agent_products.iter().any(|product| product == id),
        None => true,
    }
}

fn merge_gateway_summary(native: &mut SessionSummary, observed: SessionSummary) {
    native.gateway_observed = true;
    if native.primary_model.is_none() {
        native.primary_model = observed.primary_model;
    }
    if observed.updated_at > native.updated_at {
        native.updated_at = observed.updated_at;
    }
    if native.title_source == "fallback" && observed.title_source != "fallback" {
        native.title = observed.title;
        native.title_source = observed.title_source;
    }
}

fn cursor(value: Option<&str>, revision: &str) -> NativeResult<usize> {
    let Some(value) = value else {
        return Ok(0);
    };
    let Some((rev, offset)) = value.rsplit_once(':') else {
        return Err(NativeError::new("invalid_input", "分页位置无效"));
    };
    if rev != revision {
        return Err(NativeError::new(
            "stale_snapshot",
            "会话记录已更新，请刷新后继续阅读",
        ));
    }
    offset
        .parse()
        .ok()
        .filter(|v| *v <= 1_000_000)
        .ok_or_else(|| NativeError::new("invalid_input", "分页位置无效"))
}
fn roots(home: &Path, agent: &str) -> Vec<PathBuf> {
    match agent {
        "claude" => vec![home.join(".claude/projects")],
        "codex" => vec![
            home.join(".codex/sessions"),
            home.join(".codex/archived_sessions"),
        ],
        _ => vec![],
    }
}
fn source_locations(home: &Path, agent: &str) -> Vec<PathBuf> {
    if agent == "opencode" {
        let mut paths = vec![opencode::path(home), opencode_log::path(home)];
        paths.extend(opencode_mcp::global_paths(home));
        return paths;
    }
    let mut paths = roots(home, agent);
    if agent == "codex" {
        paths.push(home.join(".codex/session_index.jsonl"));
        paths.push(home.join(".codex/logs_2.sqlite"));
        paths.push(home.join("Library/Logs/com.openai.codex"));
    }
    paths
}
fn native_titles(home: &Path, agent: &str, paths: &[PathBuf]) -> (HashMap<String, String>, bool) {
    use std::io::Read;
    let files: HashSet<PathBuf> = if agent == "codex" {
        [home.join(".codex/session_index.jsonl")]
            .into_iter()
            .collect()
    } else {
        paths
            .iter()
            .filter_map(|p| p.parent().map(|p| p.join("sessions-index.json")))
            .collect()
    };
    let mut titles = HashMap::new();
    let mut failed = false;
    for path in files {
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                failed = true;
                continue;
            }
            _ => {}
        }
        if !safe_path(home, &path) {
            failed = true;
            continue;
        }
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let Ok(file) = options.open(path) else {
            failed = true;
            continue;
        };
        let Ok(meta) = file.metadata() else {
            failed = true;
            continue;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() > 1 {
                failed = true;
                continue;
            }
        }
        if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
            failed = true;
            continue;
        }
        let mut text = String::new();
        if file
            .take(16 * 1024 * 1024 + 1)
            .read_to_string(&mut text)
            .is_err()
            || text.len() > 16 * 1024 * 1024
        {
            failed = true;
            continue;
        }
        if agent == "codex" {
            for line in text.lines() {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(line)
                    && let (Some(id), Some(title)) =
                        (value["id"].as_str(), value["thread_name"].as_str())
                    && !title.trim().is_empty()
                {
                    titles.insert(id.into(), parser::safe_text(title, 200).0);
                }
            }
        } else if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(entries) = value["entries"].as_array()
        {
            for entry in entries {
                let title = entry["customTitle"]
                    .as_str()
                    .or_else(|| entry["summary"].as_str())
                    .or_else(|| entry["title"].as_str());
                if let (Some(id), Some(title)) = (entry["sessionId"].as_str(), title)
                    && !title.trim().is_empty()
                {
                    titles.insert(id.into(), parser::safe_text(title, 200).0);
                }
            }
        }
    }
    (titles, failed)
}
fn safe_path(home: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(home) else {
        return false;
    };
    let mut current = home.to_path_buf();
    for part in relative.components() {
        if !matches!(part, std::path::Component::Normal(_)) {
            return false;
        }
        current.push(part);
        if fs::symlink_metadata(&current).map_or(true, |m| m.file_type().is_symlink()) {
            return false;
        }
    }
    true
}
type FileStamp = (u64, u128, u64, u64, u128);

fn stamp(path: &Path) -> Option<FileStamp> {
    let m = fs::symlink_metadata(path).ok()?;
    if !m.is_file() || m.file_type().is_symlink() {
        return None;
    }
    #[cfg(unix)]
    let (device, inode, changed) = {
        use std::os::unix::fs::MetadataExt;
        (
            m.dev(),
            m.ino(),
            (i128::from(m.ctime()) * 1_000_000_000 + i128::from(m.ctime_nsec())) as u128,
        )
    };
    #[cfg(not(unix))]
    let (device, inode, changed) = (0, 0, 0);
    Some((
        m.len(),
        m.modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos(),
        device,
        inode,
        changed,
    ))
}
fn collect(
    root: &Path,
    archives: bool,
    depth: u8,
    paths: &mut Vec<PathBuf>,
    skipped: &mut usize,
    error: &mut bool,
) {
    let Ok(entries) = fs::read_dir(root) else {
        *error = true;
        return;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            *error = true;
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            *error = true;
            continue;
        };
        if kind.is_symlink() {
            *skipped += 1;
            continue;
        }
        let path = entry.path();
        if kind.is_dir() && depth > 0 && entry.file_name() != "subagents" {
            collect(&path, archives, depth - 1, paths, skipped, error);
        } else if kind.is_file()
            && (path.extension().is_some_and(|s| s == "jsonl")
                || archives && jsonl::compressed(&path))
            && !entry.file_name().to_string_lossy().starts_with("agent-")
        {
            if paths.len() < 10_000 {
                paths.push(path);
            } else {
                *skipped += 1;
                *error = true;
            }
        }
    }
}

fn source_capabilities() -> Vec<Capability> {
    vec![
        Capability {
            name: "Session / 消息",
            status: "supported",
            reason: "只读原生 JSONL / OpenCode SQLite；正文按需读取，不另存副本",
        },
        Capability {
            name: "工具 / MCP",
            status: "partial",
            reason: "按原生 call_id 关联；OpenCode 支持当前本机 / 项目配置关联，歧义保留未知",
        },
        Capability {
            name: "Skill",
            status: "partial",
            reason: "仅展示明确 Skill 工具调用；不从工具名或指令正文猜测",
        },
        Capability {
            name: "Token",
            status: "partial",
            reason: "仅使用原生 usage；累计与单次记录互斥去重",
        },
        Capability {
            name: "模型异常",
            status: "partial",
            reason: "读取明确原生错误；OpenCode 补充当前日志末尾的 Session 关联错误。未落盘 / 未经入口的异常可能缺失，不把错误日志条数当 HTTP 请求数",
        },
        Capability {
            name: "实时 TTFT / 速度 / 费用",
            status: "unsupported",
            reason: "本通道读取历史会话，不等于网关流式计时或 API 账单",
        },
    ]
}
