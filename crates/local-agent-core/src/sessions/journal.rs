//! A bounded view of activity already in the read-only session index.
//! No transcript, project file, command arguments or diagnostic body is opened here.
use super::{NativeResult, NativeSessions, SessionSummary, unique_files};
use chrono::{DateTime, Utc};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum JournalEvent {
    UserMessage,
    ModelCall,
    ModelError,
    ToolCall,
    ToolError,
    WriteConfirmed,
    Interrupted,
    Activity,
}

/// One timestamp per category, so retries do not drown out other work.
#[derive(Default, Debug)]
pub struct JournalEvents(BTreeMap<JournalEvent, DateTime<Utc>>);

impl JournalEvents {
    pub fn record(&mut self, kind: JournalEvent, at: DateTime<Utc>) {
        let latest = self.0.entry(kind).or_insert(at);
        *latest = (*latest).max(at);
    }

    pub fn latest(&self) -> Option<DateTime<Utc>> {
        self.0.values().max().copied()
    }

    pub fn kinds(&self) -> impl Iterator<Item = JournalEvent> + '_ {
        self.0.keys().copied()
    }
}

pub struct JournalSession {
    pub summary: SessionSummary,
    pub updated_at: DateTime<Utc>,
    pub events: JournalEvents,
}

fn time(value: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value?)
        .ok()
        .map(|at| at.to_utc())
}

impl NativeSessions {
    pub fn journal_window(
        &self,
        sources: &BTreeSet<String>,
        window: Range<DateTime<Utc>>,
        limit: usize,
    ) -> NativeResult<Vec<JournalSession>> {
        // Use one catalog generation. Copy only the relevant summaries and
        // immutable call batches; scanning long call lists must not lock refresh.
        let candidates = {
            let state = self.lock()?;
            let enabled: BTreeSet<_> = state
                .sources
                .iter()
                .filter(|s| {
                    s.enabled && sources.contains(&s.agent_id) && self.source_active(&s.agent_id)
                })
                .map(|s| s.agent_id.as_str())
                .collect();
            let mut files: Vec<_> = unique_files(&state)
                .into_iter()
                .filter_map(|file| {
                    let s = &file.summary;
                    if !enabled.contains(s.agent_id.as_str()) {
                        return None;
                    }
                    let created = time(s.created_at.as_deref());
                    let last = time(s.updated_at.as_deref()).or(created)?;
                    (last >= window.start && created.is_none_or(|at| at < window.end))
                        .then_some((last, file))
                })
                .collect();
            files.sort_by_key(|(last, _)| std::cmp::Reverse(*last));
            // Later updates do not prove the session was active in this window.
            let later = files.partition_point(|(last, _)| *last >= window.end);
            files.truncate(later.saturating_add(limit));
            files
                .into_iter()
                .map(|(last, file)| {
                    let mut events = JournalEvents::default();
                    for turn in file.activity_messages.iter() {
                        if let Some(at) = turn
                            .user_input
                            .as_ref()
                            .and_then(|input| time(Some(&input.at)))
                            && window.contains(&at)
                        {
                            events.record(JournalEvent::UserMessage, at);
                        }
                        if let Some(at) =
                            time(Some(&turn.event_at)).filter(|at| window.contains(at))
                        {
                            match turn.phase.as_str() {
                                "cancelled" => events.record(JournalEvent::Interrupted, at),
                                "error" => events.record(JournalEvent::ModelError, at),
                                _ => events.record(JournalEvent::Activity, at),
                            }
                        }
                    }
                    for write in &file.writes {
                        if !write.files.is_empty()
                            && file.summary.project_id.as_ref() == Some(&write.project_id)
                            && let Some(at) =
                                time(write.occurred_at.as_deref()).filter(|at| window.contains(at))
                        {
                            events.record(JournalEvent::WriteConfirmed, at);
                        }
                    }
                    (last, file.summary.clone(), file.calls.clone(), events)
                })
                .collect::<Vec<_>>()
        };
        let mut sessions = Vec::new();
        for (last, summary, calls, mut events) in candidates {
            for call in calls.iter() {
                let (request, failure) = match call.kind.as_str() {
                    "diagnostic" if call.failure.is_some() => {
                        if let Some(at) =
                            time(call.timestamp.as_deref()).filter(|t| window.contains(t))
                        {
                            events.record(JournalEvent::ModelError, at);
                        }
                        continue;
                    }
                    "model" => (JournalEvent::ModelCall, JournalEvent::ModelError),
                    "tool" | "mcp" | "skill" => (JournalEvent::ToolCall, JournalEvent::ToolError),
                    _ => continue,
                };
                let at = time(call.timestamp.as_deref());
                if let Some(started) = at.filter(|t| window.contains(t)) {
                    events.record(request, started);
                }
                if (call.failure.is_some() || matches!(call.status.as_str(), "error" | "failed"))
                    && let Some(failed) = call.result_at.or(at).filter(|t| window.contains(t))
                {
                    events.record(failure, failed);
                }
            }
            // A newer event may already have landed after the window closed.
            // Do not lose the earlier work or use the later event as evidence.
            if let Some(updated_at) = window
                .contains(&last)
                .then_some(last)
                .or_else(|| events.latest())
            {
                sessions.push(JournalSession {
                    summary,
                    updated_at,
                    events,
                });
            }
        }
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        sessions.truncate(limit);
        Ok(sessions)
    }
}
