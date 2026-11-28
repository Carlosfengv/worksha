use super::{NativeActivity, NativeWatch};
use crate::sessions::{NativeSessions, SourceStatus};
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};

fn is_source_current(
    sources: &[SourceStatus],
    revisions: &HashMap<String, u64>,
    agent_id: &str,
) -> bool {
    sources.iter().any(|s| {
        s.enabled
            && s.agent_id == agent_id
            && revisions.get(&s.agent_id) == Some(&s.authorization_revision)
    })
}

pub(super) fn reconcile_source_revisions(watch: &mut NativeWatch, sources: &[SourceStatus]) {
    #[cfg(target_os = "macos")]
    if !is_source_current(sources, &watch.source_revisions, "codex") {
        watch.runtime_evidence = Default::default();
    }
    watch
        .tails
        .retain(|_, tail| is_source_current(sources, &watch.source_revisions, &tail.agent));
    watch.database_recent.retain(|_, activity| {
        is_source_current(sources, &watch.source_revisions, &activity.agent_id)
    });
    watch.input_cache.retain(|row| {
        sources.iter().any(|source| {
            source.enabled
                && source.agent_id == row.agent
                && watch
                    .source_revisions
                    .get(&source.agent_id)
                    .is_none_or(|revision| *revision == source.authorization_revision)
        })
    });
    watch.source_revisions = sources
        .iter()
        .map(|s| (s.agent_id.clone(), s.authorization_revision))
        .collect();
}

pub(super) fn recheck_published_sources(
    watch: &mut NativeWatch,
    sessions: &NativeSessions,
    rows: &mut Vec<NativeActivity>,
) -> Vec<SourceStatus> {
    let latest_sources = sessions.active_sources().unwrap_or_default();
    rows.retain(|row| is_source_current(&latest_sources, &watch.source_revisions, &row.agent_id));
    watch
        .tails
        .retain(|_, tail| is_source_current(&latest_sources, &watch.source_revisions, &tail.agent));
    watch.database_recent.retain(|_, activity| {
        is_source_current(&latest_sources, &watch.source_revisions, &activity.agent_id)
    });
    latest_sources
}

pub(super) fn trim_database_recent(watch: &mut NativeWatch, now: DateTime<Utc>) {
    watch.database_recent.retain(|_, activity| {
        DateTime::parse_from_rfc3339(&activity.event_at).is_ok_and(|at| {
            (0..=86_400_000).contains(&now.signed_duration_since(at).num_milliseconds())
        })
    });
    let mut ordered: Vec<_> = watch.database_recent.values().collect();
    ordered.sort_by(|a, b| b.event_at.cmp(&a.event_at).then_with(|| a.id.cmp(&b.id)));
    let mut counts = HashMap::new();
    let keep: HashSet<_> = ordered
        .into_iter()
        .filter(|activity| {
            let count = counts.entry(&activity.agent_id).or_insert(0);
            *count += 1;
            *count <= 128
        })
        .map(|activity| activity.id.clone())
        .collect();
    watch.database_recent.retain(|id, _| keep.contains(id));
}
