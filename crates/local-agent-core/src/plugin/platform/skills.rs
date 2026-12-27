//! Host-rendered observations. Never serialize tool arguments, results or transcript paths.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const SKILLS: &str = "skills.observation@1";
pub const SKILLS_FEATURE: &str = "host.skill-observation@1";
pub const SKILL_INSIGHTS: &str = "host.skill-insights@1";
pub const SKILL_OUTCOMES: &str = "host.skill-outcomes@1";
pub const SKILL_AGENTS: [&str; 4] = ["claude", "opencode", "codex", "hermes"];
pub const SKILL_PAGE: usize = 25;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillObservationDef {
    pub default_days: u16,
    #[serde(default)]
    pub include_writes: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub insights: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quality: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub task_outcomes: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SkillResult {
    Observed,
    Returned,
    Error,
    Unknown,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillFilter {
    pub days: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<crate::time_window::TimeWindow>,
    pub query: Option<String>,
    pub agent: Option<String>,
    pub skill_id: Option<String>,
    pub result: Option<SkillResult>,
    #[serde(default)]
    pub calls: bool,
    #[serde(default)]
    pub tasks: bool,
    #[serde(default)]
    pub benchmark: bool,
    pub verdict: Option<super::SkillVerdict>,
    pub target_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillSource {
    pub agent: String,
    pub status: String,
    pub readable: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillTotals {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<super::SkillCounts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub insights: Option<SkillMetrics>,
    pub attempts: usize,
    pub returned: usize,
    pub errors: usize,
    pub unknown: usize,
    pub sessions: usize,
    pub turns: usize,
    pub unknown_turns: usize,
    pub unnamed: usize,
    pub writes: Option<usize>,
    pub files: Option<usize>,
    pub last_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillRow {
    pub id: String,
    pub name: Option<String>,
    pub agents: std::collections::BTreeMap<String, usize>,
    pub totals: SkillTotals,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evaluation: Option<SkillEvaluation>,
    pub write_id: String,
    pub tool: String,
    pub occurred_at: Option<String>,
    pub operation: String,
    pub path: String,
    pub shared: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillInvocation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assessment: Option<super::SkillAssessment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<SkillDetails>,
    pub id: String,
    pub name: Option<String>,
    pub agent: String,
    pub product_id: Option<String>,
    pub session_id: String,
    pub session_title: String,
    pub project: Option<String>,
    pub turn_id: Option<String>,
    pub model: Option<String>,
    pub response_id: Option<String>,
    pub occurred_at: Option<String>,
    pub result: SkillResult,
    pub duration_ms: Option<u64>,
    pub file_count: Option<usize>,
    pub file_events: Vec<SkillFile>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillObservation {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<SkillTask>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lab: Option<super::SkillLab>,
    pub as_of: String,
    pub sources: Vec<SkillSource>,
    pub totals: SkillTotals,
    pub undated: usize,
    pub rows: Vec<SkillRow>,
    pub calls: Vec<SkillInvocation>,
    pub total: usize,
    pub offset: usize,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SkillSignal {
    #[default]
    Tool,
    SkillView,
    Injection,
    DocumentRead,
    InjectionAndRead,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillMetrics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tasks: Option<SkillTaskCounts>,
    pub observed: usize,
    pub response_tokens: Option<String>,
    pub response_count: usize,
    pub covered_calls: usize,
    pub turn_tokens: Option<String>,
    pub covered_turns: usize,
    pub measured_responses: usize,
    pub turn_responses: usize,
    pub replies: usize,
    pub shared_files: usize,
    pub contributions: SkillRatingCounts,
    pub outcomes: SkillRatingCounts,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillDetails {
    pub signal: SkillSignal,
    pub profile: Option<String>,
    pub read_id: Option<String>,
    pub response_tokens: Option<String>,
    pub turn_tokens: Option<String>,
    pub measured_responses: usize,
    pub turn_responses: usize,
    pub participants: Vec<String>,
    pub participant_count: usize,
    pub reply: Option<SkillReply>,
    pub contribution: SkillEvaluation,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillReply {
    pub id: String,
    pub at: String,
    pub shared: bool,
    pub references: Vec<String>,
    pub evaluation: SkillEvaluation,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SkillRating {
    Direct,
    Modified,
    Rejected,
    Unsure,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillRatingCounts {
    pub eligible: usize,
    pub direct: usize,
    pub modified: usize,
    pub rejected: usize,
    pub unsure: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillEvaluation {
    pub target_id: String,
    pub feedback: Option<SkillFeedback>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillFeedback {
    pub rating: SkillRating,
    pub reason: Option<String>,
    pub version: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillFeedbackChange {
    pub expected_epoch: String,
    pub target_id: String,
    pub expected_version: Option<String>,
    pub rating: Option<SkillRating>,
    pub reason: Option<String>,
    pub view_id: String,
    pub filter: super::Fields,
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillTaskCounts {
    pub total: usize,
    pub shared: usize,
    pub satisfied: usize,
    pub dissatisfied: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillTaskFeedback {
    pub satisfied: bool,
    pub version: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillTaskChange {
    pub expected_epoch: String,
    pub target_id: String,
    pub expected_version: Option<String>,
    pub satisfied: Option<bool>,
    pub view_id: String,
    pub filter: super::Fields,
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillProcess {
    pub name: String,
    pub event_id: String,
    pub observed: usize,
    pub returned: usize,
    pub errors: usize,
    pub unknown: usize,
    pub recovered: bool,
    pub subsequent_reply: bool,
    pub subsequent_files: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillTask {
    pub target_id: String,
    pub feedback: Option<SkillTaskFeedback>,
    pub session_id: String,
    pub session_title: String,
    pub project: Option<String>,
    pub agent: String,
    pub occurred_at: String,
    pub reply_id: Option<String>,
    pub file_count: Option<usize>,
    pub rewritten_files: Option<usize>,
    pub files: Vec<SkillTaskFile>,
    pub processes: Vec<SkillProcess>,
    pub skill_count: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkillTaskFile {
    pub path: String,
    pub write_id: String,
    pub changes: usize,
}
