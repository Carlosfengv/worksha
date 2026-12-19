//! Versioned, offline acceptance rules and selected observations. No transcript,
//! file contents, model requests or executable expressions in this contract.
use super::skills::SkillRating;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub const SKILL_QUALITY: &str = "host.skill-quality@1";
pub const MAX_BENCH_SAMPLES: usize = 32;
pub const MAX_BENCH_RUNS: usize = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SkillVerdict {
    Pass,
    Fail,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ExpectedOutput {
    #[default]
    Any,
    Reply,
    File,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SkillAcceptance {
    #[default]
    Adopted,
    Direct,
    Evidence,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillRules {
    pub output: ExpectedOutput,
    pub acceptance: SkillAcceptance,
    pub file_suffix: Option<String>,
    pub min_reply_chars: Option<u32>,
    pub max_turn_tokens: Option<u32>,
    pub max_duration_ms: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillCounts {
    pub pass: usize,
    pub fail: usize,
    pub unknown: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SkillCheckKind {
    Execution,
    Output,
    Filename,
    ReplyLength,
    Feedback,
    TurnTokens,
    Duration,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillCheck {
    pub kind: SkillCheckKind,
    pub verdict: SkillVerdict,
    pub evidence: String,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum SkillVersionOrigin {
    Recorded,
    Fingerprint,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillVersion {
    pub label: String,
    pub origin: SkillVersionOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillCase {
    pub scenario: String,
    pub environment: String,
    pub version: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillAssessment {
    pub skill_id: String,
    pub version: Option<SkillVersion>,
    pub sample: Option<SkillCase>,
    pub verdict: SkillVerdict,
    pub checks: Vec<SkillCheck>,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillCohort {
    pub version: Option<SkillVersion>,
    pub counts: SkillCounts,
    pub selected: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillSample {
    pub target_id: String,
    pub session_id: String,
    pub event_id: String,
    pub turn_id: Option<String>,
    pub agent: String,
    pub profile: Option<String>,
    pub model: Option<String>,
    pub occurred_at: Option<String>,
    pub scenario: String,
    pub environment: String,
    pub version: SkillVersion,
    pub contribution: Option<SkillRating>,
    pub point: SkillPoint,
}

// Freeze the verdict and measured quantities. Labels and navigation targets
// are resolved against current visibility on every read, never copied into KV.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillPoint {
    pub target_id: String,
    pub group: String,
    pub fingerprint: String,
    pub verdict: SkillVerdict,
    pub issues: Vec<SkillCheckKind>,
    pub tokens: Option<String>,
    pub duration_ms: Option<u64>,
    pub candidate: bool,
    pub comparable: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillBenchmark {
    pub id: String,
    pub skill_id: String,
    pub created_at: String,
    pub baseline: SkillVersion,
    pub candidate: Option<SkillVersion>,
    pub rules: SkillRules,
    pub points: Vec<SkillPoint>,
    pub stale: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillLab {
    pub skill_id: String,
    pub rules: SkillRules,
    pub cohorts: Vec<SkillCohort>,
    pub samples: Vec<SkillSample>,
    pub runs: Vec<SkillBenchmark>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillQualityChange {
    pub expected_epoch: String,
    pub revision: String,
    pub view_id: String,
    pub filter: super::Fields,
    pub cursor: Option<String>,
    pub action: SkillQualityAction,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SkillQualityAction {
    SetCase {
        target_id: String,
        fingerprint: String,
        sample: Option<SkillCase>,
    },
    SetRules {
        rules: SkillRules,
    },
    Run {
        baseline: SkillVersion,
        candidate: Option<SkillVersion>,
        targets: BTreeMap<String, String>,
    },
    DeleteRun {
        id: String,
    },
}

#[derive(Default)]
pub struct SkillQualityData {
    pub task_feedback: Option<BTreeMap<String, super::SkillTaskFeedback>>,
    pub revision: String,
    pub rules: BTreeMap<String, SkillRules>,
    pub cases: BTreeMap<String, SkillCase>,
    pub runs: Vec<SkillBenchmark>,
}
