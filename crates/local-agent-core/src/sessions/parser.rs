use super::{CallSummary, NativeError, NativeResult};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
mod builder;
mod claude;
mod codex;
mod codex_skills;
mod index;
mod opencode;
mod segments;
mod text;
mod usage;
pub use crate::usage::Usage;
#[cfg(test)]
pub use index::parse;
pub use index::parse_snapshot;
pub(super) use index::{
    IndexCache, open_transcript, parse_journal, parse_memory_history, parse_memory_tail,
};
pub(super) use opencode::{opencode, opencode_index};
pub(super) use segments::parse_segments;
pub(super) use text::{content_text, is_context, normalize_time, safe_text, str_at};
const PAGE: usize = 40;
pub(super) const MAX_LINE: u64 = 8 * 1024 * 1024;
const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_TEXT: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    #[serde(skip)]
    pub memory_origin: super::task_memory::MemoryOrigin,
    pub project_hidden: bool,
    pub id: String,
    pub native_id: String,
    pub agent_id: String,
    pub agent_product_id: Option<String>,
    pub agent_products: Vec<String>,
    pub has_unknown_client: bool,
    pub agent_version: Option<String>,
    pub title: String,
    pub title_source: String,
    pub project_path: Option<String>,
    pub project_name: Option<String>,
    pub project_id: Option<String>,
    pub project_root: Option<String>,
    pub git_remote: Option<String>,
    pub git_branch: Option<String>,
    pub primary_model: Option<String>,
    #[serde(deserialize_with = "crate::sessions::storage::snapshot::optional_label")]
    pub activity_status: Option<crate::sessions::CachedLabel>,
    pub gateway_observed: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    #[serde(deserialize_with = "crate::sessions::storage::snapshot::label")]
    pub status: crate::sessions::CachedLabel,
    pub message_count: usize,
    pub turn_count: Option<usize>,
    pub model_calls: usize,
    pub model_error_count: usize,
    pub latest_failure_id: Option<String>,
    pub tool_calls: usize,
    pub mcp_calls: usize,
    pub skill_calls: usize,
    pub usage: Usage,
    #[serde(deserialize_with = "crate::sessions::storage::snapshot::label")]
    pub usage_quality: crate::sessions::CachedLabel,
    pub cache_ratio: Option<f64>,
    pub cache_samples: usize,
    pub disk_bytes: u64,
    pub disk_allocated_bytes: Option<u64>,
    #[serde(deserialize_with = "crate::sessions::storage::snapshot::label")]
    pub disk_scope: crate::sessions::CachedLabel,
    pub source_path: String,
    pub partial: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_source_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    #[serde(skip)]
    pub(super) skill: Option<Box<super::SkillEvidence>>,
    /// Keep intermediate progress distinct from a final reply for local excerpt selection.
    #[serde(skip)]
    pub commentary: bool,
    /// Journal-only corroboration of versions already in this assistant message.
    #[serde(skip)]
    pub runtime_check_at: Option<chrono::DateTime<chrono::Utc>>,
    pub agent_attribution: Option<&'static str>,
    pub agent_product_id: Option<String>,
    pub id: String,
    pub native_id: String,
    pub turn_id: String,
    pub kind: String,
    pub role: Option<String>,
    pub name: String,
    pub timestamp: Option<String>,
    pub end_time: Option<String>,
    pub status: String,
    pub text: Option<String>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub model: Option<String>,
    pub model_response_id: Option<String>,
    pub provider: Option<String>,
    pub usage: Option<Usage>,
    pub raw_usage: Option<String>,
    pub call_id: Option<String>,
    pub server: Option<String>,
    pub tool_source: Option<super::opencode_mcp::ToolSource>,
    pub duration_ms: Option<u64>,
    pub truncated: bool,
    pub source_line: usize,
    pub failure: Option<super::ModelFailure>,
}
pub struct Window<'a> {
    pub offset: usize,
    pub anchor: Option<&'a str>,
}
pub struct Parsed {
    pub(super) skill_index: super::skills::SkillIndex,
    pub(super) output_images: Vec<super::journal::OutputImage>,
    pub(super) deliveries: Vec<super::journal::SessionDelivery>,
    pub(super) activity_messages: Vec<super::live::NativeActivity>,
    pub context: super::context::SessionContext,
    pub unknown_non_calls: bool,
    pub summary: SessionSummary,
    pub calls: Vec<CallSummary>,
    pub events: Vec<Event>,
    pub total: usize,
    pub end: usize,
    pub warnings: Vec<String>,
    pub snapshot_bytes: u64,
    pub fingerprint: String,
    pub writes: Vec<crate::projects::writes::FileWrite>,
    pub deliverable_writes: Vec<crate::projects::writes::FileWrite>,
}

/// One refresh only: avoid repeated filesystem ancestry probes for shared cwd.
/// Never reuse a project identity across scans or detail reads.
#[derive(Default)]
pub(super) struct ProjectCache(HashMap<String, Option<crate::projects::ProjectIdentity>>);
impl ProjectCache {
    pub(super) fn identity(&mut self, path: &str) -> Option<crate::projects::ProjectIdentity> {
        if let Some(identity) = self.0.get(path) {
            return identity.clone();
        }
        let identity = crate::projects::identity(path);
        if self.0.len() < 4096 {
            self.0.insert(path.into(), identity.clone());
        }
        identity
    }
}

#[derive(Clone)]
struct JournalRead {
    range: super::journal::TimeWindow,
    recent: std::collections::VecDeque<usize>,
}

#[derive(Clone)]
struct Builder {
    reply_indices: HashMap<usize, usize>,
    output_images: super::journal::ImageIndex,
    activity_history: super::activity_history::Collector,
    context: super::context::Collector,
    agent: String,
    product: Option<String>,
    product_evidence: Option<&'static str>,
    known_products: HashSet<String>,
    native_id: Option<String>,
    fallback: String,
    version: Option<String>,
    title: Option<String>,
    title_source: String,
    project: Option<String>,
    remote: Option<String>,
    branch: Option<String>,
    model: Option<String>,
    provider: Option<String>,
    created: Option<String>,
    updated: Option<String>,
    turn: String,
    events: Vec<Event>,
    lookup: HashMap<String, usize>,
    seen_rows: HashSet<String>,
    window: Option<usize>,
    page_size: usize,
    memory_origin: super::task_memory::MemoryOrigin,
    memory_messages: Option<usize>,
    // Only present during an authorized journal read, never in the index cache.
    journal: Option<JournalRead>,
    total_usage: Option<Usage>,
    usage_priority: u8,
    foreign_records: usize,
    proposed_writes: HashMap<String, Vec<crate::projects::writes::WriteFile>>,
    proposed_deliverable_writes: HashMap<String, Vec<crate::projects::writes::WriteFile>>,
    confirmed_writes: HashSet<String>,
}
