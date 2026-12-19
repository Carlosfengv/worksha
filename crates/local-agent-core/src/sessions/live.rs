//! Recent activity from native tails and bounded database metadata.
//! A file write is never treated as a streamed token.
use super::activity_input::UserInput;
use super::activity_input_cache::InputCache;
use super::activity_performance::{ActivitySampling, MessageUsage};
use super::{ContextUsage, NativeSessions, context::Collector, safe_path};
#[cfg(test)]
use chrono::DateTime;
use chrono::Utc;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

mod events_claude;
mod events_codex;
mod prune;
mod reconcile;
mod tail_scanner;
pub(super) mod timeline;
pub(super) use timeline::ActivitySpan;

#[derive(Debug, Clone, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeActivity {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<ActivitySpan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_usage: Option<MessageUsage>,
    #[serde(rename = "messageId", serialize_with = "serialize_message_id")]
    pub(super) turn_id: Option<String>,
    #[serde(skip)]
    #[cfg(any(target_os = "macos", test))]
    pub(super) call_id: Option<String>,
    pub agent_product_id: Option<String>,
    pub agent_attribution: Option<String>,
    pub id: String,
    pub agent_id: String,
    pub session_id: String,
    pub title: String,
    pub project: Option<String>,
    pub model: Option<String>,
    pub phase: String,
    pub step: String,
    pub user_input: Option<UserInput>,
    pub tool_names: Vec<String>,
    pub message_started_at: Option<String>,
    pub event_at: String,
    pub turn_ttft_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(skip_deserializing)]
    pub realtime: Option<NativeRealtime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(skip_deserializing)]
    pub telemetry: Option<NativeTelemetryMetrics>,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTelemetryMetrics {
    pub ttft_ms: Option<f64>,
    pub tokens_per_second: Option<f64>,
    pub rate_kind: Option<String>,
    pub latest_at: Option<i64>,
    pub samples: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeRealtime {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sampling: Option<ActivitySampling>,
    pub state: String,
    pub first_token_ms: Option<f64>,
    pub first_token_missed: bool,
    pub first_text_ms: Option<f64>,
    pub first_output_ms: Option<f64>,
    pub text_tokens_per_second: Option<f64>,
    pub output_tokens_per_second: Option<f64>,
    pub average_text_tokens_per_second: Option<f64>,
}

impl NativeActivity {
    pub fn message_id(&self) -> Option<&str> {
        public_message_id(&self.turn_id)
    }
}

struct Tail {
    message_usages: HashMap<String, MessageUsage>,
    message_started_at: Option<String>,
    user_input: Option<UserInput>,
    tool_calls: HashMap<String, String>,
    turn_id: Option<String>,
    exec_turn_id: Option<String>,
    turn_closed: bool,
    agent: String,
    context: Collector,
    activity_call_id: Option<String>,
    product: Option<String>,
    offset: u64,
    identity: Option<String>,
    activity: Option<NativeActivity>,
    modified: std::time::SystemTime,
    changed_at: u128,
    file_identity: (u64, u64),
}

impl Tail {
    fn tracks_tool(&self) -> bool {
        !self.tool_calls.is_empty()
            || self
                .activity
                .as_ref()
                .is_some_and(|row| matches!(row.phase.as_str(), "tool_requested" | "tool_returned"))
    }
}

fn public_message_id(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|id| {
        !id.is_empty()
            && id.len() <= 512
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b":._-+".contains(&b))
    })
}

fn changed_at(metadata: &std::fs::Metadata) -> u128 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (i128::from(metadata.ctime()) * 1_000_000_000 + i128::from(metadata.ctime_nsec())) as u128
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        0
    }
}

fn serialize_message_id<S: serde::Serializer>(
    value: &Option<String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    public_message_id(value).serialize(serializer)
}

pub(super) fn message_key(activity: &NativeActivity) -> String {
    format!(
        "{}:message:{}",
        activity.session_id,
        public_message_id(&activity.turn_id)
            .or(activity.message_started_at.as_deref())
            .unwrap_or("unknown")
    )
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextSample {
    pub session_id: String,
    pub context: Option<ContextUsage>,
    pub state: &'static str,
    pub checked_at: Option<String>,
}

#[derive(Default)]
pub struct NativeWatch {
    input_cache: InputCache,
    source_epochs: HashMap<String, u64>,
    source_revisions: HashMap<String, u64>,
    database_recent: HashMap<String, NativeActivity>,
    #[cfg(target_os = "macos")]
    runtime_evidence: super::codex_runtime::RuntimeEvidence,
    tails: HashMap<PathBuf, Tail>,
    pub checked_at: Option<String>,
    pub error: Option<String>,
}

impl NativeWatch {
    pub fn with_cache_directory(directory: PathBuf) -> Self {
        Self {
            input_cache: InputCache::open(directory.join("native-activity-inputs.json")),
            ..Default::default()
        }
    }

    pub fn forget_inputs(&mut self, agent: &str) {
        self.input_cache.retain(|row| row.agent != agent);
        if let Err(message) = self.input_cache.commit() {
            self.error = Some(message);
        }
    }

    #[cfg(test)]
    fn trim_database_recent(&mut self, now: DateTime<Utc>) {
        prune::trim_database_recent(self, now);
    }

    fn canonical_tails(&self) -> HashMap<String, (&PathBuf, &Tail)> {
        let mut rows: HashMap<String, (&PathBuf, &Tail)> = HashMap::new();
        for (path, tail) in &self.tails {
            let Some(identity) = &tail.identity else {
                continue;
            };
            let id = format!("{}:{identity}", tail.agent);
            if rows.get(&id).is_none_or(|(old_path, old)| {
                (tail.modified, tail.offset, path) > (old.modified, old.offset, *old_path)
            }) {
                rows.insert(id, (path, tail));
            }
        }
        rows
    }

    pub fn poll(&mut self, sessions: &NativeSessions) -> Vec<NativeActivity> {
        let scopes = match super::domain_activity::scopes(sessions) {
            Ok(scopes) => scopes,
            Err(_) => {
                self.error = Some("原生采集状态不可用".into());
                return vec![];
            }
        };
        for scope in &scopes {
            if self
                .source_epochs
                .get(&scope.source_id)
                .is_some_and(|epoch| *epoch != scope.lease.epoch)
            {
                self.tails.retain(|_, tail| tail.agent != scope.source_id);
                self.database_recent
                    .retain(|_, row| row.agent_id != scope.source_id);
                self.input_cache.retain(|row| row.agent != scope.source_id);
                #[cfg(target_os = "macos")]
                if scope.source_id == "codex" {
                    self.runtime_evidence = Default::default();
                }
            }
        }
        self.source_epochs = scopes
            .iter()
            .map(|s| (s.source_id.clone(), s.lease.epoch))
            .collect();
        let observed_at = Utc::now().to_rfc3339();
        let started = std::time::Instant::now();
        let rows = self.poll_native(sessions);
        let duration = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let (rows, failed) = super::domain_activity::publish(
            sessions,
            &scopes,
            rows,
            &observed_at,
            duration,
            self.error.is_some(),
        );
        if failed {
            self.error = Some("部分原生活动来源不可读取".into());
        }
        rows
    }

    fn poll_native(&mut self, sessions: &NativeSessions) -> Vec<NativeActivity> {
        let Ok(sources) = sessions.active_sources() else {
            self.error = Some("原生采集状态不可用".into());
            return vec![];
        };
        prune::reconcile_source_revisions(self, &sources);
        let Some(snapshot) = reconcile::build_catalog_snapshot(sessions) else {
            return vec![];
        };
        let (seen, failed) = tail_scanner::scan_file_tails(self, sessions, &sources, &snapshot);
        reconcile::reconcile_activities(self, sessions, &sources, snapshot, seen, failed)
    }

    /// Reuses index metadata and the bounded append-only tail; never reparses a
    /// conversation per overview request. Consent and file changes are rechecked.
    pub fn context_samples(
        &self,
        sessions: &NativeSessions,
        ids: impl IntoIterator<Item = String>,
    ) -> super::NativeResult<Vec<SessionContextSample>> {
        let catalog = sessions.lock()?;
        let files = super::unique_files(&catalog);
        let files: HashMap<_, _> = files
            .into_iter()
            .map(|f| (f.summary.id.as_str(), f))
            .collect();
        let tails = self.canonical_tails();
        let mut ids: Vec<_> = ids
            .into_iter()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        ids.sort();
        Ok(ids
            .into_iter()
            .map(|id| {
                let mut sample = SessionContextSample {
                    session_id: id.clone(),
                    context: None,
                    state: "unknown",
                    checked_at: None,
                };
                let family = id.split(':').next().unwrap_or("");
                let Some(source) = catalog
                    .sources
                    .iter()
                    .find(|s| s.agent_id == family && s.enabled && sessions.source_active(family))
                else {
                    sample.state = "unavailable";
                    return sample;
                };
                if let Some((path, tail)) = tails.get(&id).filter(|(path, _)| {
                    files
                        .get(id.as_str())
                        .is_none_or(|file| file.path == **path)
                }) {
                    let valid = safe_path(&sessions.home, path)
                        && std::fs::symlink_metadata(path)
                            .is_ok_and(|m| m.is_file() && m.modified().ok() == Some(tail.modified));
                    sample.checked_at = self.checked_at.clone();
                    if valid {
                        sample.context = Some(tail.context.data.usage_summary());
                        sample.state = if self.error.is_some()
                            || super::stamp(path).is_some_and(|mark| mark.0 != tail.offset)
                        {
                            "partial"
                        } else {
                            "ready"
                        };
                    } else {
                        sample.state = "pending";
                    }
                    return sample;
                }
                if let Some(file) = files.get(id.as_str()) {
                    sample.checked_at = source.last_scan.clone();
                    if !safe_path(&sessions.home, &file.path) {
                        sample.state = "unavailable";
                    } else if file.database_revision.is_none()
                        && super::stamp(&file.path) != Some(file.stamp)
                    {
                        sample.state = "pending";
                    } else {
                        sample.context = Some(file.context.clone());
                        sample.state = if file.summary.partial
                            || source.status == "partial"
                            || source.error.is_some()
                        {
                            "partial"
                        } else {
                            "ready"
                        };
                    }
                }
                sample
            })
            .collect())
    }
}

#[cfg(test)]
mod retention_tests {
    use super::*;

    fn activity(agent: &str, id: &str, event_at: String) -> NativeActivity {
        NativeActivity {
            spans: vec![],
            message_usage: None,
            turn_id: None,
            call_id: None,
            agent_product_id: Some(agent.into()),
            agent_attribution: Some("native_record".into()),
            id: format!("{agent}:{id}"),
            agent_id: agent.into(),
            session_id: format!("{agent}:{id}"),
            title: "metadata only".into(),
            project: None,
            model: None,
            phase: "tool_requested".into(),
            step: "正在执行工具".into(),
            user_input: None,
            tool_names: Vec::new(),
            message_started_at: None,
            event_at,
            turn_ttft_ms: None,
            realtime: None,
            telemetry: None,
            stale: false,
        }
    }

    #[test]
    fn database_recent_keeps_newest_128_per_family_without_retiming() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let mut watch = NativeWatch::default();
        for agent in ["opencode", "fixture-database"] {
            for i in 0..140 {
                let a = activity(
                    agent,
                    &i.to_string(),
                    (now - chrono::Duration::seconds(i)).to_rfc3339(),
                );
                watch.database_recent.insert(a.id.clone(), a);
            }
        }
        watch.trim_database_recent(now);
        assert_eq!(watch.database_recent.len(), 256);
        for agent in ["opencode", "fixture-database"] {
            for i in 0..140 {
                let row = watch.database_recent.get(&format!("{agent}:{i}"));
                assert_eq!(row.is_some(), i < 128);
                if let Some(row) = row {
                    assert_eq!(
                        row.event_at,
                        (now - chrono::Duration::seconds(i)).to_rfc3339()
                    );
                }
            }
        }
    }

    #[test]
    fn database_recent_expires_old_future_and_invalid_events() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let mut watch = NativeWatch::default();
        for (id, timestamp) in [
            ("boundary", (now - chrono::Duration::hours(24)).to_rfc3339()),
            (
                "old",
                (now - chrono::Duration::hours(24) - chrono::Duration::milliseconds(1))
                    .to_rfc3339(),
            ),
            ("future", (now + chrono::Duration::seconds(1)).to_rfc3339()),
            ("invalid", "unknown".into()),
        ] {
            let a = activity("opencode", id, timestamp);
            watch.database_recent.insert(a.id.clone(), a);
        }
        watch.trim_database_recent(now);
        assert_eq!(watch.database_recent.len(), 1);
        assert!(watch.database_recent.contains_key("opencode:boundary"));
        watch.trim_database_recent(now + chrono::Duration::milliseconds(1));
        assert!(watch.database_recent.is_empty());
    }
}
