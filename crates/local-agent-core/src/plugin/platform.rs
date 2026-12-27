//! Signed, host-rendered platform declarations and request contracts.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

use super::{contributions::NavigationGroup, external::Manifest};
mod authoring;
mod quality;
mod skills;
pub use authoring::compile_rules;
pub use quality::*;
pub use skills::*;

pub const CAPABILITY: &str = "ui.platform@1";
pub const STORAGE: &str = "storage.plugin-data@1";
pub const DIRECTORY_SOURCE: &str = "source.directory.read";
pub const PROVIDER_ADAPTER: &str = "provider.adapter@1";
pub const ACTIVITY_JOURNAL: &str = "activity.journal@1";
pub const JOURNAL_FEATURE: &str = "host.activity-journal@1";
pub const DELIVERABLES: &str = "deliverables.collector@1";
pub const DELIVERABLES_FEATURE: &str = "host.deliverables@1";
pub const MAX_ROWS: u64 = 10_000;
pub const MAX_BYTES: u64 = 8 * 1_048_576;
pub const MAX_DECLARATION_BYTES: usize = 128 * 1024;

pub type Fields = BTreeMap<String, Value>;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RulePackage {
    pub manifest: Manifest,
    pub platform: PlatformDefinition,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformDefinition {
    pub schema_version: u32,
    #[serde(default)]
    pub collections: BTreeMap<String, CollectionDef>,
    #[serde(default)]
    pub views: BTreeMap<String, PlatformViewDef>,
    #[serde(default)]
    pub slots: Vec<PlatformSlotDef>,
    pub log_sink: Option<LogSinkDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal: Option<JournalDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliverables: Option<DeliverablesDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<SkillObservationDef>,
    pub adapter: Option<AdapterDef>,
    pub wasm: Option<PlatformWasmDef>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformWasmDef {
    /// Dedicated presentation phase with no host callbacks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub journal_document: bool,
    #[serde(default)]
    pub render: bool,
    #[serde(default)]
    pub action: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionDef {
    pub fields: BTreeMap<String, FieldDef>,
    pub group_by: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldDef {
    pub label: String,
    pub kind: FieldKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum FieldKind {
    Text,
    Textarea,
    Number,
    Boolean,
    Enum,
    #[serde(rename = "ref:session")]
    Session,
    #[serde(rename = "ref:project")]
    Project,
    #[serde(rename = "ref:agent")]
    Agent,
    #[serde(rename = "ref:provider")]
    Provider,
}

impl FieldKind {
    pub fn reference(self) -> Option<EntityKind> {
        match self {
            Self::Session => Some(EntityKind::Session),
            Self::Project => Some(EntityKind::Project),
            Self::Agent => Some(EntityKind::Agent),
            Self::Provider => Some(EntityKind::Provider),
            _ => None,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, Ord, PartialEq, PartialOrd,
)]
#[serde(rename_all = "kebab-case")]
pub enum EntityKind {
    Session,
    Project,
    Agent,
    Provider,
    Request,
    Account,
}

impl EntityKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Project => "project",
            Self::Agent => "agent",
            Self::Provider => "provider",
            Self::Request => "request",
            Self::Account => "account",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformViewDef {
    pub title: String,
    pub kind: ViewKind,
    pub collection: Option<String>,
    pub primary_field: Option<String>,
    #[serde(default)]
    pub actions: Vec<PlatformAction>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum ViewKind {
    Kanban,
    DataTable,
    Form,
    StatRow,
    DetailList,
    ActionBar,
    MarkdownTree,
    DeliverablesExplorer,
    SkillExplorer,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformSlotDef {
    pub id: String,
    pub point: SlotPoint,
    pub view_id: String,
    pub filter_by_context: Option<String>,
    pub group: Option<NavigationGroup>,
    pub icon: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
pub enum SlotPoint {
    #[serde(rename = "nav.home-sidebar")]
    NavHomeSidebar,
    #[serde(rename = "overview.section")]
    OverviewSection,
    #[serde(rename = "sessions.toolbar.actions")]
    SessionsToolbarActions,
    #[serde(rename = "requests.toolbar.actions")]
    RequestsToolbarActions,
    #[serde(rename = "session.inspector.card")]
    SessionInspectorCard,
    #[serde(rename = "session.inspector.tab")]
    SessionInspectorTab,
    #[serde(rename = "session.detail.actions")]
    SessionDetailActions,
    #[serde(rename = "project.detail.tab")]
    ProjectDetailTab,
    #[serde(rename = "project.detail.card")]
    ProjectDetailCard,
    #[serde(rename = "project.detail.actions")]
    ProjectDetailActions,
    #[serde(rename = "request.detail.card")]
    RequestDetailCard,
    #[serde(rename = "request.detail.actions")]
    RequestDetailActions,
    #[serde(rename = "agent.detail.tab")]
    AgentDetailTab,
    #[serde(rename = "agent.detail.card")]
    AgentDetailCard,
    #[serde(rename = "agent.detail.actions")]
    AgentDetailActions,
    #[serde(rename = "provider.detail.tab")]
    ProviderDetailTab,
    #[serde(rename = "provider.detail.card")]
    ProviderDetailCard,
    #[serde(rename = "provider.detail.actions")]
    ProviderDetailActions,
    #[serde(rename = "account.detail.tab")]
    AccountDetailTab,
    #[serde(rename = "account.detail.card")]
    AccountDetailCard,
    #[serde(rename = "account.detail.actions")]
    AccountDetailActions,
}

impl SlotPoint {
    pub const fn target(self) -> Option<EntityKind> {
        match self {
            Self::SessionInspectorCard | Self::SessionInspectorTab | Self::SessionDetailActions => {
                Some(EntityKind::Session)
            }
            Self::ProjectDetailTab | Self::ProjectDetailCard | Self::ProjectDetailActions => {
                Some(EntityKind::Project)
            }
            Self::RequestDetailCard | Self::RequestDetailActions => Some(EntityKind::Request),
            Self::AgentDetailTab | Self::AgentDetailCard | Self::AgentDetailActions => {
                Some(EntityKind::Agent)
            }
            Self::ProviderDetailTab | Self::ProviderDetailCard | Self::ProviderDetailActions => {
                Some(EntityKind::Provider)
            }
            Self::AccountDetailTab | Self::AccountDetailCard | Self::AccountDetailActions => {
                Some(EntityKind::Account)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
pub enum PlatformAction {
    #[serde(rename = "records.create")]
    Create,
    #[serde(rename = "records.update")]
    Update,
    #[serde(rename = "records.move")]
    Move,
    #[serde(rename = "records.delete")]
    Delete,
    #[serde(rename = "kv.set")]
    SetValue,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogSinkDef {
    pub format: LogFormat,
    pub rotate_policy: RotatePolicy,
    #[serde(default)]
    pub filter: LogFilter,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LogFormat {
    Jsonl,
    Csv,
    Wasm,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RotatePolicy {
    Daily,
    Hourly,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogFilter {
    pub client_scope: Option<String>,
    pub outcome: Option<String>,
    pub model: Option<String>,
    pub agent: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalDef {
    pub default_cadence: JournalCadence,
    #[serde(default)]
    pub cadences: Vec<JournalCadence>,
    /// Opt in to independent calendar schedules. An empty list is manual-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_schedules: Option<Vec<JournalCadence>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_prompts: Option<JournalPeriodPrompts>,
    pub prompt_template: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalPeriodPrompts {
    pub hourly: String,
    pub daily: String,
    pub weekly: String,
    pub monthly: String,
}

impl JournalDef {
    pub fn valid_schedules(&self, primary: JournalCadence, schedules: &[JournalCadence]) -> bool {
        let mut hourly = false;
        schedules.first().copied().unwrap_or(JournalCadence::Manual) == primary
            && schedules.len() <= 4
            && schedules.iter().enumerate().all(|(index, cadence)| {
                self.cadences.contains(cadence)
                    && !schedules[..index].contains(cadence)
                    && match cadence {
                        JournalCadence::Manual => false,
                        JournalCadence::Hourly1
                        | JournalCadence::Hourly2
                        | JournalCadence::Hourly4 => !std::mem::replace(&mut hourly, true),
                        _ => true,
                    }
            })
    }
}

#[derive(
    Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq, Ord, PartialOrd,
)]
pub enum JournalCadence {
    #[serde(rename = "1h")]
    Hourly1,
    #[serde(rename = "2h")]
    Hourly2,
    #[serde(rename = "4h")]
    Hourly4,
    #[serde(rename = "daily")]
    Daily,
    #[serde(rename = "weekly")]
    Weekly,
    #[serde(rename = "monthly")]
    Monthly,
    #[serde(rename = "manual")]
    Manual,
}

impl JournalCadence {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hourly1 => "1h",
            Self::Hourly2 => "2h",
            Self::Hourly4 => "4h",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
            Self::Manual => "manual",
        }
    }

    pub const fn fixed_seconds(self) -> Option<i64> {
        Some(match self {
            Self::Hourly1 => 3_600,
            Self::Hourly2 => 7_200,
            Self::Hourly4 => 14_400,
            Self::Daily => 86_400,
            Self::Weekly => 7 * 86_400,
            Self::Monthly => return None,
            Self::Manual => 3_600,
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum JournalTargetKind {
    ModelService,
    Provider,
    LocalAgent,
}

impl JournalTargetKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ModelService => "model-service",
            Self::Provider => "provider",
            Self::LocalAgent => "local-agent",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum JournalStorageMode {
    AppDefault,
    CustomDirectory,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalTargetOption {
    pub kind: JournalTargetKind,
    pub id: String,
    pub label: String,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalNoteSummary {
    pub note_id: String,
    pub title: String,
    pub cadence: JournalCadence,
    pub window_start: String,
    pub window_end: String,
    pub date_key: String,
    pub time_label: String,
    pub generator_label: String,
    pub request_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_count: Option<u64>,
    pub relative_path: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalNoteDetail {
    #[serde(skip)]
    pub image_status: Option<&'static str>,
    pub note_id: String,
    pub markdown: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insights: Option<JournalInsights>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<PluginDocument>,
    /// Local JPEG previews, only on explicit document queries. Never passed to the guest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub session_images: Vec<JournalImage>,
    /// Available on explicit document queries. Paths are resolved again on click.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub session_deliveries: Vec<JournalDelivery>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalDelivery {
    pub id: String,
    pub project: String,
    pub kind: String,
    pub label: String,
    pub time_label: String,
    #[serde(skip)]
    pub target: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalImage {
    pub project: String,
    pub jpeg: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_label: Option<String>,
}

/// Untrusted static content. The desktop validates and isolates both fields.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginDocument {
    pub html: String,
    pub css: String,
}

/// Local aggregates captured with the note, never reconstructed from generated prose.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalInsights {
    pub partial: bool,
    pub projects: Vec<JournalProjectCount>,
    pub unassigned_sessions: u64,
    pub sessions_with_writes: u64,
    pub sessions_with_issues: u64,
    pub successful_requests: u64,
    pub failed_requests: u64,
    pub interrupted_requests: u64,
    /// Absent on older notes that counted individual sends as requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_requests: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalProjectCount {
    pub name: String,
    pub sessions: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum JournalSkipReason {
    NoActivity,
    PartialCoverage,
    InsufficientDetail,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalStatus {
    /// Only returned by a run that produced no note. Never stored as an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<JournalSkipReason>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_image_directories: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub snapshot_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_directory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_access: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_access: Option<String>,
    #[serde(default)]
    pub needs_directory: bool,
    #[serde(default)]
    pub send_authorized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_review: Option<String>,
    #[serde(default)]
    pub excerpts: bool,
    #[serde(default)]
    pub diagnostics: bool,
    #[serde(default)]
    pub sources: Vec<String>,
    pub cadence: JournalCadence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedules: Option<Vec<JournalCadence>>,
    pub target_kind: Option<JournalTargetKind>,
    pub target_id: Option<String>,
    pub storage_mode: JournalStorageMode,
    pub storage_path: String,
    pub running: bool,
    pub last_run_at: Option<String>,
    pub last_error: Option<String>,
    pub note_count: u64,
    #[serde(default)]
    pub targets: Vec<JournalTargetOption>,
    #[serde(default)]
    pub notes: Vec<JournalNoteSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_note: Option<JournalNoteDetail>,
}

fn default_deliverables_days() -> u16 {
    30
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverablesDef {
    #[serde(default = "default_deliverables_days")]
    pub default_days: u16,
    #[serde(default = "default_true")]
    pub include_git_commits: bool,
    #[serde(default = "default_true")]
    pub include_uncommitted_git: bool,
    #[serde(default = "default_true")]
    pub separate_non_code_files: bool,
}

#[derive(
    Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq, Ord, PartialOrd,
)]
#[serde(rename_all = "kebab-case")]
pub enum DeliverableScenario {
    GitRepo,
    CodeWorkspace,
    File,
}

#[derive(
    Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq, Ord, PartialOrd,
)]
#[serde(rename_all = "kebab-case")]
pub enum DeliverableFileCategory {
    Code,
    Document,
    Presentation,
    AudioVideo,
    Data,
    Media,
    Config,
    Archive,
    Other,
}

impl DeliverableFileCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Document => "document",
            Self::Presentation => "presentation",
            Self::AudioVideo => "audio-video",
            Self::Data => "data",
            Self::Media => "media",
            Self::Config => "config",
            Self::Archive => "archive",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum DeliverableDiskState {
    Exists,
    Missing,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum DeliverableAttribution {
    ConfirmedWrite,
    UnconfirmedGit,
    ReplyLink,
    ExportReceipt,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverableAgentOption {
    pub id: String,
    pub label: String,
    pub count: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverableFileItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<DeliverableClassification>,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    pub path: String,
    pub file_name: String,
    pub parent_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    pub file_category: DeliverableFileCategory,
    pub scenario: DeliverableScenario,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_root: Option<String>,
    pub operation: String,
    pub attribution: DeliverableAttribution,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u64>,
    pub write_count: u64,
    pub disk_state: DeliverableDiskState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitCommitDeliverable {
    pub hash: String,
    pub short_hash: String,
    pub occurred_at: String,
    pub subject: String,
    pub files_changed: u64,
    pub insertions: u64,
    pub deletions: u64,
    pub attribution: DeliverableAttribution,
    #[serde(default)]
    pub attributed_agents: Vec<String>,
    #[serde(default)]
    pub session_ids: Vec<String>,
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitRepoDeliverable {
    pub id: String,
    pub name: String,
    pub root_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    pub git_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<String>,
    #[serde(default)]
    pub agents: Vec<String>,
    #[serde(default)]
    pub session_ids: Vec<String>,
    #[serde(default)]
    pub commits: Vec<GitCommitDeliverable>,
    #[serde(default)]
    pub uncommitted_files: Vec<DeliverableFileItem>,
    #[serde(default)]
    pub touched_files: Vec<DeliverableFileItem>,
    pub total_added: u64,
    pub total_removed: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceSessionBatch {
    pub session_id: String,
    pub session_title: String,
    pub agent_id: String,
    pub agent_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
    pub file_count: u64,
    pub total_added: u64,
    pub total_removed: u64,
    #[serde(default)]
    pub files: Vec<DeliverableFileItem>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceDeliverable {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub marker: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<String>,
    #[serde(default)]
    pub agents: Vec<String>,
    #[serde(default)]
    pub session_ids: Vec<String>,
    pub file_count: u64,
    pub total_added: u64,
    pub total_removed: u64,
    #[serde(default)]
    pub batches: Vec<WorkspaceSessionBatch>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverablesStats {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory: Option<DeliverableInventory>,
    pub total_deliverables: u64,
    pub git_repo_count: u64,
    pub workspace_count: u64,
    pub file_count: u64,
    pub total_files_touched: u64,
    pub existing_files: u64,
    pub missing_files: u64,
    pub git_commit_count: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverablesSummary {
    pub as_of: String,
    pub coverage: String,
    pub stats: DeliverablesStats,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceWriteReport {
    pub source_id: String,
    pub session_id: String,
    pub agent_label: String,
    pub title: String,
    pub path: String,
    pub occurred_at: Option<String>,
    pub disk_state: DeliverableDiskState,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverableChange {
    pub agent_label: String,
    pub session_id: String,
    pub session_title: String,
    pub source_id: Option<String>,
    pub operation: String,
    pub occurred_at: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum DeliverableNodeKind {
    Repository,
    Commit,
    WorkingTree,
    OtherWrites,
    Workspace,
    Project,
    Task,
    Folder,
    File,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverableReview {
    pub number: u64,
    pub title: String,
    pub description: String,
    pub state: String,
    pub url: String,
    pub source_branch: String,
    pub target_branch: String,
    pub commits: Vec<String>,
}

/// Only present in the response to an explicit host detail request.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverableGitDetail {
    pub reviews: Vec<DeliverableReview>,
    pub diff: Option<String>,
    pub notice: Option<String>,
}

#[derive(
    Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, Ord, PartialEq, PartialOrd,
)]
#[serde(rename_all = "kebab-case")]
pub enum DeliverablePurpose {
    Delivery,
    Project,
    Process,
    Pending,
    History,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DeliverableChoice {
    Deliver,
    Process,
    Separate,
    Superseded { current_id: String },
    Automatic,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverableClassification {
    pub target_id: String,
    pub purpose: DeliverablePurpose,
    pub reason: String,
    pub shared_at: Option<String>,
    pub updated_since_share: bool,
    pub previous_paths: Vec<String>,
    pub choice: Option<DeliverableChoice>,
}

/// All visible paths before selecting a purpose or paging.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverableInventory {
    pub purposes: BTreeMap<DeliverablePurpose, u64>,
    pub write_count: u64,
    pub path_count: u64,
}

/// Computed from all matching files before pagination, including collapsed branches.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverableOverview {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purposes: Option<BTreeMap<DeliverablePurpose, u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_file: Option<String>,
    pub category_counts: BTreeMap<DeliverableFileCategory, u64>,
    pub latest_path: String,
    pub operation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
}

/// Flat parent references keep the wire depth bounded even for deep projects.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverableNode {
    pub id: String,
    pub parent_id: Option<String>,
    pub kind: DeliverableNodeKind,
    pub name: String,
    pub path: String,
    pub file_count: u64,
    pub write_count: u64,
    pub occurred_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview: Option<DeliverableOverview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<DeliverableFileItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<DeliverableChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitRepoDeliverable>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliverablesSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_detail: Option<DeliverableGitDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<DeliverableNode>>,
    #[serde(default)]
    pub source_reports: Vec<SourceWriteReport>,
    #[serde(default)]
    pub issues: Vec<String>,
    #[serde(default)]
    pub write_count: u64,
    pub as_of: String,
    pub coverage: String,
    pub applied_days: u16,
    pub stats: DeliverablesStats,
    #[serde(default)]
    pub available_agents: Vec<DeliverableAgentOption>,
    #[serde(default)]
    pub git_repos: Vec<GitRepoDeliverable>,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceDeliverable>,
    #[serde(default)]
    pub files: Vec<DeliverableFileItem>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AdapterDef {
    AgentAdapter { source_mapper: Box<SourceMapper> },
    ProviderAdapter,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceMapper {
    pub format: SourceFormat,
    pub glob: String,
    pub session_id: String,
    pub title: String,
    pub project: Option<String>,
    pub model: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub usage: Option<UsageMapper>,
    pub activity: Option<SourceActivityMapper>,
    pub conversation: Option<SourceConversationMapper>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceActivityMapper {
    pub phase: String,
    pub occurred_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceConversationMapper {
    pub messages: String,
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsageMapper {
    pub input_tokens: String,
    pub output_tokens: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SourceFormat {
    Json,
    Jsonl,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformContext {
    pub target: EntityKind,
    pub object_id: String,
    pub scope: Option<String>,
    pub unit: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformSlotQuery {
    pub plugin_id: String,
    pub digest: String,
    pub slot_or_view_id: String,
    pub context: Option<PlatformContext>,
    pub cursor: Option<String>,
    #[serde(default)]
    pub filter: Fields,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformActionRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_id: Option<String>,
    pub plugin_id: String,
    pub digest: String,
    pub expected_epoch: String,
    pub expected_grant_revision: String,
    pub action_id: PlatformAction,
    pub collection: Option<String>,
    pub record_id: Option<String>,
    #[serde(default)]
    pub values: Fields,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_values: Option<Fields>,
    pub context: Option<PlatformContext>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DirectoryPurpose {
    SourceRead,
    LogSink,
    JournalOutput,
    JournalImages,
    DeliverableProject,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DirectoryGrantRequest {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub append_images: bool,
    pub plugin_id: String,
    pub digest: String,
    pub purpose: DirectoryPurpose,
    /// Only a new, explicit journal picker choice enables local retention.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub save_snapshots: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformManageRequest {
    pub plugin_id: String,
    pub digest: String,
    pub expected_grant_revision: String,
    pub operation: PlatformManagement,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PlatformManagement {
    SetDeliverable {
        target_id: String,
        choice: DeliverableChoice,
        filter: Fields,
        expected_epoch: String,
    },
    SkillQuality {
        change: Box<SkillQualityChange>,
    },
    SetSkillFeedback {
        change: Box<SkillFeedbackChange>,
    },
    SetSkillTaskFeedback {
        change: Box<SkillTaskChange>,
    },
    GrantEntity {
        target: EntityKind,
    },
    RevokeEntity {
        target: EntityKind,
    },
    RevokeDirectory {
        purpose: DirectoryPurpose,
    },
    ConfigureSink {
        filter: LogFilter,
        rotate_policy: RotatePolicy,
    },
    FlushSink,
    ConfigureJournal {
        cadence: JournalCadence,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schedules: Option<Vec<JournalCadence>>,
        target_kind: Option<JournalTargetKind>,
        target_id: Option<String>,
    },
    AuthorizeJournal {
        review_ref: String,
        excerpts: bool,
        diagnostics: bool,
    },
    RevokeJournal,
    RunJournal {
        cadence: Option<JournalCadence>,
        #[schemars(with = "Option<String>")]
        #[serde(skip_serializing_if = "Option::is_none")]
        window: Option<crate::time_window::TimeWindow>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        previous: bool,
    },
    RegenerateJournal {
        note_id: String,
    },
    ResetJournalDirectory,
    DeleteJournalNote {
        note_id: String,
    },
    RefreshDeliverables,
    ClearData,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformContribution {
    pub plugin_id: String,
    pub digest: String,
    pub epoch: String,
    pub grant_revision: String,
    pub enabled: bool,
    pub definition: Option<PlatformDefinition>,
    pub entity_grants: Vec<EntityKind>,
    pub directory_grants: Vec<DirectoryPurpose>,
    pub used_rows: u64,
    pub used_bytes: u64,
    pub sink: Option<SinkStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal: Option<JournalStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliverables: Option<DeliverablesSummary>,
    pub diagnostic: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SinkStatus {
    #[serde(default)]
    pub legacy_coverage_unknown: bool,
    pub exported_rows: u64,
    pub written_bytes: u64,
    pub quota_bytes: u64,
    pub last_flushed_at: Option<String>,
    pub last_error: Option<String>,
    pub filter: LogFilter,
    pub rotate_policy: RotatePolicy,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformContributionList {
    pub items: Vec<PlatformContribution>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformSlotView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_store_id: Option<String>,
    pub blocks: Vec<PlatformViewDef>,
    pub records: Vec<PlatformRecord>,
    pub next_cursor: Option<String>,
    pub coverage: Coverage,
    pub freshness: Freshness,
    pub authorization: Authorization,
    pub epoch: String,
    pub grant_revision: String,
    pub sink: Option<SinkStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal: Option<JournalStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliverables: Option<DeliverablesSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<SkillObservation>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Coverage {
    Complete,
    Partial,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Freshness {
    Current,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Authorization {
    Authorized,
    Unauthorized,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformRecord {
    pub record_id: String,
    pub values: Fields,
    #[serde(rename = "_hydrated")]
    pub hydrated: BTreeMap<String, HydratedEntity>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HydratedEntity {
    pub authorization: Authorization,
    pub freshness: Freshness,
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    pub activity_state: Option<String>,
    pub model: Option<String>,
    pub total_tokens: Option<u64>,
    pub route_hash: Option<String>,
}

pub fn schemas() -> Value {
    serde_json::json!({
        "definition": schemars::schema_for!(PlatformDefinition),
        "contributions": schemars::schema_for!(PlatformContributionList),
        "slot-query": schemars::schema_for!(PlatformSlotQuery),
        "slot-view": schemars::schema_for!(PlatformSlotView),
        "action": schemars::schema_for!(PlatformActionRequest),
        "directory-grant": schemars::schema_for!(DirectoryGrantRequest),
        "manage": schemars::schema_for!(PlatformManageRequest),
    })
}
