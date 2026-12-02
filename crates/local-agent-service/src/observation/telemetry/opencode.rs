//! Volatile metadata from OpenCode's authenticated native event stream.
use super::{ChangeError, Failure, Scope, api_failure, session_grant};
use crate::{ApiResult, AppState, routes::Routes, workbench::OpenCodeEventStream};
use axum::{Json, extract::State, routing::get};
use chrono::Utc;
use local_agent_core::{
    observation::telemetry::{Event, EventKind, Sample, valid_session_id},
    providers::files,
    sessions::{ActivityAuthorization, NativeSessions},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::{task::JoinHandle, time};

const TYPES: &[&str] = &[
    "session.execution.started",
    "session.execution.succeeded",
    "session.execution.failed",
    "session.execution.interrupted",
    "session.step.started",
    "session.step.first-token",
    "session.tool.input.started",
    "session.tool.success",
    "session.tool.failed",
];
const WINDOW_LIMIT: usize = 512;
const WINDOW_MS: i64 = 5 * 60 * 1000;
const RETRY: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Consent {
    enabled: bool,
    revision: i64,
}

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Waiting,
    Streaming,
    Unavailable,
}

struct Frame {
    sample: Sample,
    sequence: Option<u64>,
    aggregate: Option<String>,
    message: Option<String>,
    started_ms: Option<i64>,
    call: Option<String>,
}

#[derive(Default)]
struct Live {
    revision: u64,
    worker: Option<JoinHandle<()>>,
    phase: Phase,
    authorization: Option<u64>,
    frames: VecDeque<Frame>,
}

impl Live {
    fn reset(&mut self, phase: Phase) {
        self.phase = phase;
        self.authorization = None;
        self.frames.clear();
    }

    fn stop(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(task) = self.worker.take() {
            task.abort();
        }
        self.reset(Phase::Waiting);
    }

    fn streaming(&self, authorization: u64) -> bool {
        matches!(self.phase, Phase::Streaming) && self.authorization == Some(authorization)
    }

    fn receive(&mut self, value: &Value, now: i64, authorization: u64) {
        if value["type"] == "server.connected" {
            self.reset(Phase::Streaming);
            self.authorization = Some(authorization);
            return;
        }
        if !self.streaming(authorization) {
            return;
        }
        let Some(mut frame) = normalize(value, now) else {
            return;
        };
        self.frames
            .retain(|prior| prior.sample.received_ms >= now.saturating_sub(WINDOW_MS));
        if self.frames.iter().rev().any(|prior| {
            prior.sample.event.id == frame.sample.event.id
                || (frame.aggregate.is_some()
                    && prior.aggregate == frame.aggregate
                    && prior.sample.event.session_id == frame.sample.event.session_id
                    && matches!((prior.sequence, frame.sequence), (Some(a), Some(b)) if a >= b))
        }) {
            return;
        }
        let same_message = |prior: &&Frame| {
            frame.message.is_some()
                && prior.message == frame.message
                && prior.sample.event.session_id == frame.sample.event.session_id
        };
        if frame.sample.event.kind == EventKind::FirstToken {
            frame.sample.event.ttft_ms = self
                .frames
                .iter()
                .rev()
                .filter(same_message)
                .find(|prior| {
                    frame.aggregate.is_some()
                        && prior.aggregate == frame.aggregate
                        && matches!((prior.sequence, frame.sequence), (Some(a), Some(b)) if a < b)
                        && matches!(
                            prior.sample.event.kind,
                            EventKind::StepStarted | EventKind::FirstToken
                        )
                })
                .and_then(|prior| {
                    let duration = frame
                        .sample
                        .event
                        .event_ms?
                        .checked_sub(prior.started_ms?)?;
                    (0..=86_400_000)
                        .contains(&duration)
                        .then_some(duration as u64)
                });
        } else if frame.sample.event.kind == EventKind::ToolResult {
            frame.sample.event.tool = self
                .frames
                .iter()
                .rev()
                .filter(same_message)
                .find(|prior| {
                    prior.sample.event.kind == EventKind::ToolStarted
                        && frame.call.is_some()
                        && prior.call == frame.call
                })
                .and_then(|prior| prior.sample.event.tool.clone());
        }
        if self.frames.len() == WINDOW_LIMIT {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }
}

pub(super) struct OpenCodeEvents {
    path: PathBuf,
    live: Mutex<Live>,
}

impl OpenCodeEvents {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            path: root.join("opencode-event-consent.json"),
            live: Mutex::new(Live::default()),
        }
    }

    fn consent(&self) -> Result<Consent, ChangeError> {
        let file = files::read_protected(&self.path).map_err(|_| ChangeError::Unavailable)?;
        match file.bytes {
            Some(bytes) => serde_json::from_slice::<Consent>(&bytes)
                .ok()
                .filter(|value| value.revision > 0)
                .ok_or(ChangeError::Unavailable),
            None => Ok(Consent::default()),
        }
    }

    fn change(&self, input: Consent) -> Result<(), ChangeError> {
        let mut live = self.live.lock().map_err(|_| ChangeError::Unavailable)?;
        let previous = self.consent()?;
        if previous.revision != input.revision || previous.enabled == input.enabled {
            return Err(ChangeError::Changed);
        }
        let next = Consent {
            enabled: input.enabled,
            revision: previous
                .revision
                .checked_add(1)
                .ok_or(ChangeError::Unavailable)?,
        };
        let bytes = serde_json::to_vec(&next).map_err(|_| ChangeError::Unavailable)?;
        if previous.revision == 0 {
            files::atomic_write_new_private(&self.path, &bytes)
                .map_err(|_| ChangeError::Unavailable)?;
        } else {
            files::atomic_write(&self.path, &bytes, 0o600).map_err(|_| ChangeError::Unavailable)?;
        }
        live.stop();
        Ok(())
    }

    pub(super) fn restore(
        self: &Arc<Self>,
        sessions: Arc<NativeSessions>,
        management_host: Arc<String>,
        scope: Scope,
    ) {
        let Ok(mut live) = self.live.lock() else {
            return;
        };
        if !self.consent().is_ok_and(|consent| consent.enabled)
            || scope.lease.ensure_active().is_err()
            || live.worker.as_ref().is_some_and(|task| !task.is_finished())
        {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        live.stop();
        live.worker = Some(runtime.spawn(follow(
            Arc::downgrade(self),
            live.revision,
            sessions,
            management_host,
            scope,
        )));
    }

    pub(super) fn stop(&self) {
        if let Ok(mut live) = self.live.lock() {
            live.stop();
        }
    }

    pub(super) fn forget(&self) {
        if let Ok(mut live) = self.live.lock() {
            live.reset(Phase::Waiting);
        }
    }

    fn publish(&self, revision: u64, apply: impl FnOnce(&mut Live)) -> bool {
        let Ok(mut live) = self.live.lock() else {
            return false;
        };
        if live.revision != revision {
            return false;
        }
        apply(&mut live);
        true
    }

    fn status(&self, paused: bool, authorization: Option<u64>) -> Result<Value, ChangeError> {
        let live = self.live.lock().map_err(|_| ChangeError::Unavailable)?;
        let consent = self.consent()?;
        let streaming = authorization.is_some_and(|revision| live.streaming(revision));
        let visible = consent.enabled && !paused && streaming;
        let cutoff = Utc::now().timestamp_millis().saturating_sub(WINDOW_MS);
        let last = visible
            .then(|| live.frames.back().map(|frame| frame.sample.received_ms))
            .flatten()
            .filter(|at| *at >= cutoff);
        let state = if paused {
            "paused"
        } else if !consent.enabled {
            "disabled"
        } else if authorization.is_none() {
            "source_paused"
        } else if streaming {
            "streaming"
        } else {
            match live.phase {
                Phase::Waiting | Phase::Streaming => "waiting",
                Phase::Unavailable => "unavailable",
            }
        };
        Ok(
            json!({"enabled":consent.enabled,"revision":consent.revision,"state":state,"lastReceivedMs":last}),
        )
    }

    pub(super) fn samples(&self, session: &str, authorization: u64) -> Result<Value, Failure> {
        let live = self
            .live
            .lock()
            .map_err(|_| api_failure(ChangeError::Unavailable))?;
        let consent = self.consent().map_err(api_failure)?;
        let streaming = consent.enabled && live.streaming(authorization);
        let cutoff = Utc::now().timestamp_millis().saturating_sub(WINDOW_MS);
        let samples: Vec<_> = live
            .frames
            .iter()
            .rev()
            .filter(|frame| {
                streaming
                    && frame.sample.received_ms >= cutoff
                    && frame.sample.event.session_id == session
            })
            .take(30)
            .map(|frame| &frame.sample)
            .collect();
        Ok(json!({"enabled":consent.enabled,"samples":samples,"live":streaming}))
    }
}

async fn follow(
    reader: Weak<OpenCodeEvents>,
    revision: u64,
    sessions: Arc<NativeSessions>,
    management_host: Arc<String>,
    scope: Scope,
) {
    loop {
        let Some(current) = reader.upgrade() else {
            return;
        };
        if scope.lease.ensure_active().is_err() {
            return;
        }
        let source = sessions
            .domain_activity_authorizations()
            .ok()
            .and_then(|sources| {
                sources
                    .into_iter()
                    .find(|source| source.source_id() == "opencode")
            });
        if let Some(source) = source {
            if let Ok(mut stream) =
                OpenCodeEventStream::connect(sessions.home(), &management_host, TYPES).await
            {
                read_events(&current, revision, &sessions, &source, &scope, &mut stream).await;
            }
            if !current.publish(revision, |live| live.reset(Phase::Unavailable)) {
                return;
            }
        } else if !current.publish(revision, |live| live.reset(Phase::Waiting)) {
            return;
        }
        drop(current);
        time::sleep(RETRY).await;
    }
}

async fn read_events(
    current: &OpenCodeEvents,
    revision: u64,
    sessions: &NativeSessions,
    source: &ActivityAuthorization,
    scope: &Scope,
    stream: &mut OpenCodeEventStream,
) {
    let mut last = Instant::now();
    let mut check = time::interval(RETRY);
    loop {
        tokio::select! {
            _ = check.tick() => {
                if last.elapsed() > Duration::from_secs(45) || !stream.is_current()
                    || scope.lease.ensure_active().is_err() || source.ensure_current(sessions).is_err() {
                    return;
                }
            }
            event = stream.next() => {
                let Ok(event) = event else { return };
                last = Instant::now();
                if scope.lease.ensure_active().is_err() || source.ensure_current(sessions).is_err()
                    || !current.publish(revision, |live| {
                        live.receive(&event, Utc::now().timestamp_millis(), source.authorization_revision());
                    }) {
                    return;
                }
            }
        }
    }
}

fn normalize(value: &Value, now: i64) -> Option<Frame> {
    let data = &value["data"];
    let session = data["sessionID"]
        .as_str()
        .filter(|id| valid_session_id("opencode", id))?;
    let id = native_id(&value["id"], "evt_")?;
    let kind = match value["type"].as_str()? {
        "session.execution.started" => EventKind::ExecutionStarted,
        "session.execution.succeeded" => EventKind::ExecutionSucceeded,
        "session.execution.failed" => EventKind::ExecutionFailed,
        "session.execution.interrupted" => EventKind::ExecutionInterrupted,
        "session.step.started" => EventKind::StepStarted,
        "session.step.first-token" => EventKind::FirstToken,
        "session.tool.input.started" => EventKind::ToolStarted,
        "session.tool.success" | "session.tool.failed" => EventKind::ToolResult,
        _ => return None,
    };
    let success = match value["type"].as_str()? {
        "session.execution.succeeded" | "session.tool.success" => Some(true),
        "session.execution.failed" | "session.tool.failed" => Some(false),
        _ => None,
    };
    let bounded_time = |value: &Value| {
        value
            .as_i64()
            .filter(|at| (0..=now.saturating_add(WINDOW_MS)).contains(at))
    };
    Some(Frame {
        sample: Sample {
            received_ms: now,
            event: Event {
                id: files::hash(id.as_bytes()),
                session_id: session.into(),
                kind,
                event_ms: bounded_time(&value["created"]),
                client_version: None,
                status_code: None,
                attempt: None,
                duration_ms: None,
                ttft_ms: None,
                success,
                input_tokens: None,
                output_tokens: None,
                tool: (kind == EventKind::ToolStarted)
                    .then(|| label(&data["name"]))
                    .flatten()
                    .map(str::to_owned),
            },
        },
        sequence: value["durable"]["seq"].as_u64(),
        aggregate: label(&value["durable"]["aggregateID"]).map(str::to_owned),
        message: native_id(&data["assistantMessageID"], "msg_").map(str::to_owned),
        call: label(&data["id"]).map(str::to_owned),
        started_ms: (kind == EventKind::StepStarted)
            .then(|| bounded_time(&data["started"]))
            .flatten(),
    })
}

fn native_id<'a>(value: &'a Value, prefix: &str) -> Option<&'a str> {
    label(value).filter(|id| id.starts_with(prefix) && id.len() > prefix.len())
}

fn label(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| valid_label(id))
}

fn valid_label(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.'))
}

pub(super) fn routes() -> Routes {
    Routes::global()
        .permanent("/api/native-telemetry/opencode/status", get(status))
        .permanent("/api/native-telemetry/opencode", axum::routing::put(change))
}

async fn status(State(state): State<AppState>) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || current_status(&state)).await
}

fn current_status(state: &AppState) -> ApiResult {
    let result = state
        .observation
        .telemetry
        .opencode
        .status(
            state.readonly.telemetry_scope().is_err(),
            session_grant(state, "opencode").ok(),
        )
        .map_err(api_failure)?;
    crate::json_value(result)
}

async fn change(State(state): State<AppState>, Json(input): Json<Consent>) -> ApiResult {
    crate::blocking::management(move || {
        let source = &state.observation.telemetry.opencode;
        let scope = if input.enabled {
            Some(
                state
                    .readonly
                    .telemetry_scope()
                    .map_err(|_| api_failure(ChangeError::Unavailable))?,
            )
        } else {
            None
        };
        let _permit = scope
            .as_ref()
            .map(Scope::admit)
            .transpose()
            .map_err(api_failure)?;
        source.change(input).map_err(api_failure)?;
        if let Some(scope) = scope {
            source.restore(state.sessions.clone(), state.host.clone(), scope);
        }
        current_status(&state)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    const AUTHORIZATION: u64 = 1;

    fn frame(kind: &str, id: &str, seq: u64, message: &str) -> Value {
        json!({
            "type":kind,
            "id":id,
            "created":NOW + 120,
            "durable":{"aggregateID":"ses_workshop","seq":seq},
            "data":{
                "sessionID":"ses_workshop","assistantMessageID":message,"started":NOW,
                "input":{"command":"PRIVATE_INPUT"},"content":[{"text":"PRIVATE_OUTPUT"}],
            },
        })
    }

    #[test]
    fn step_timing_requires_a_same_message_start_in_the_current_stream() {
        let mut live = Live::default();
        live.receive(
            &frame("session.step.started", "evt_a", 2, "msg_a"),
            NOW,
            AUTHORIZATION,
        );
        assert!(live.frames.is_empty());
        live.receive(&json!({"type":"server.connected"}), NOW, AUTHORIZATION);
        live.receive(
            &frame("session.step.started", "evt_a", 2, "msg_a"),
            NOW,
            AUTHORIZATION,
        );
        live.receive(
            &frame("session.step.first-token", "evt_b", 5, "msg_a"),
            NOW,
            AUTHORIZATION,
        );
        assert_eq!(live.frames.back().unwrap().sample.event.ttft_ms, Some(120));
        live.receive(
            &frame("session.step.first-token", "evt_c", 3, "msg_a"),
            NOW,
            AUTHORIZATION,
        );
        assert_eq!(live.frames.len(), 2);
        assert!(
            !serde_json::to_string(&live.frames.back().unwrap().sample)
                .unwrap()
                .contains("PRIVATE_")
        );
        live.reset(Phase::Unavailable);
        assert!(live.frames.is_empty());
        live.receive(&json!({"type":"server.connected"}), NOW, AUTHORIZATION);
        live.receive(
            &frame("session.step.first-token", "evt_d", 8, "msg_a"),
            NOW,
            AUTHORIZATION,
        );
        assert_eq!(live.frames.back().unwrap().sample.event.ttft_ms, None);
        live.receive(
            &frame("session.step.started", "evt_e", 9, "msg_a"),
            NOW,
            AUTHORIZATION,
        );
        live.receive(
            &frame("session.step.first-token", "evt_f", 10, "msg_b"),
            NOW,
            AUTHORIZATION,
        );
        assert_eq!(live.frames.back().unwrap().sample.event.ttft_ms, None);
    }

    #[test]
    fn consent_is_independent_and_revoke_discards_the_connection_window() {
        let folder = tempfile::tempdir().unwrap();
        let directory = folder.path().canonicalize().unwrap();
        let source = OpenCodeEvents::new(&directory);
        assert_eq!(source.status(false, None).unwrap()["state"], "disabled");
        assert!(!source.path.exists());
        source
            .change(Consent {
                enabled: true,
                revision: 0,
            })
            .unwrap();
        source.live.lock().unwrap().receive(
            &json!({"type":"server.connected"}),
            NOW,
            AUTHORIZATION,
        );
        source.live.lock().unwrap().receive(
            &frame("session.execution.started", "evt_a", 1, "msg_a"),
            NOW,
            AUTHORIZATION,
        );
        assert_eq!(
            source.status(false, Some(AUTHORIZATION)).unwrap()["state"],
            "streaming"
        );
        assert_eq!(
            source.change(Consent {
                enabled: false,
                revision: 0
            }),
            Err(ChangeError::Changed)
        );
        source
            .change(Consent {
                enabled: false,
                revision: 1,
            })
            .unwrap();
        assert!(source.live.lock().unwrap().frames.is_empty());
        let reopened = OpenCodeEvents::new(&directory);
        assert_eq!(reopened.status(false, None).unwrap()["revision"], 2);
        assert_eq!(reopened.status(false, None).unwrap()["state"], "disabled");
    }

    #[test]
    fn delayed_cleanup_cannot_publish_before_source_reauthorization() {
        let folder = tempfile::tempdir().unwrap();
        let directory = folder.path().canonicalize().unwrap();
        let source = OpenCodeEvents::new(&directory);
        source
            .change(Consent {
                enabled: true,
                revision: 0,
            })
            .unwrap();
        let now = Utc::now().timestamp_millis();
        let mut live = source.live.lock().unwrap();
        live.receive(&json!({"type":"server.connected"}), now, 1);
        live.receive(
            &frame("session.execution.started", "evt_old", 1, "msg_a"),
            now,
            1,
        );
        drop(live);
        assert_eq!(
            source.samples("ses_workshop", 1).unwrap()["samples"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // The native source has been revoked and reauthorized, but the cleanup
        // worker hasn't cleared the old stream yet.
        let status = source.status(false, Some(3)).unwrap();
        assert_eq!(status["state"], "waiting");
        assert!(status["lastReceivedMs"].is_null());
        let samples = source.samples("ses_workshop", 3).unwrap();
        assert_eq!(samples["live"], false);
        assert_eq!(samples["samples"], json!([]));

        let mut live = source.live.lock().unwrap();
        live.receive(&json!({"type":"server.connected"}), now, 3);
        live.receive(
            &frame("session.execution.started", "evt_delayed", 2, "msg_a"),
            now,
            1,
        );
        live.receive(
            &frame("session.execution.started", "evt_current", 3, "msg_b"),
            now,
            3,
        );
        drop(live);
        let samples = source.samples("ses_workshop", 3).unwrap();
        assert_eq!(samples["live"], true);
        assert_eq!(samples["samples"].as_array().unwrap().len(), 1);
        assert_eq!(samples["samples"][0]["id"], files::hash(b"evt_current"));
    }
}
