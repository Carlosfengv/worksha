//! Rebuild pointers from the authorized, in-window session index, including
//! for existing notes. This does not look for files, open them or contact Git.
use super::{
    AppState, BTreeMap, BTreeSet, JournalEvent, JournalStatus, Local, Scope, journal_project,
    parse_rfc3339_utc,
};
use local_agent_core::{plugin::platform::JournalDelivery, sessions::DeliveryTarget};

pub(super) fn visible<'a>(
    target: &'a DeliveryTarget,
    scope: &Scope,
) -> Option<(JournalEvent, &'a str, &'a str)> {
    match target {
        DeliveryTarget::Commit(url) => Some((JournalEvent::CommitShared, url, url)),
        DeliveryTarget::File(path) if scope.visible_path(path) => {
            let ext = path.extension()?.to_str()?;
            let kind = if ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm") {
                JournalEvent::HtmlShared
            } else {
                JournalEvent::FileShared
            };
            Some((kind, path.file_name()?.to_str()?, path.to_str()?))
        }
        _ => None,
    }
}

pub(in crate::plugin_host::external::platform) fn attach(
    state: &AppState,
    status: &mut JournalStatus,
    scope: &Scope,
) {
    let Some(detail) = status.selected_note.as_mut() else {
        return;
    };
    let Some(insights) = &detail.insights else {
        return;
    };
    let Some(note) = status.notes.iter().find(|n| n.note_id == detail.note_id) else {
        return;
    };
    let (Some(start), Some(end)) = (
        parse_rfc3339_utc(Some(&note.window_start)),
        parse_rfc3339_utc(Some(&note.window_end)),
    ) else {
        return;
    };
    if start >= end || insights.projects.is_empty() {
        return;
    }
    let Ok(sessions) = state.sessions.journal_window(&scope.native, start..end, 40) else {
        return;
    };
    let mut roots = BTreeMap::<String, BTreeSet<String>>::new();
    let mut candidates = Vec::new();
    for item in sessions {
        let Some(name) = journal_project(&item.summary, scope) else {
            continue;
        };
        let Some(id) = item.summary.project_id else {
            continue;
        };
        if !insights.projects.iter().any(|p| p.name == name) {
            continue;
        }
        roots.entry(name.clone()).or_default().insert(id);
        candidates.extend(item.deliveries.into_iter().map(|d| (name.clone(), d)));
    }
    candidates.sort_by_key(|(_, d)| std::cmp::Reverse(d.at));
    let format =
        if start.with_timezone(&Local).date_naive() == end.with_timezone(&Local).date_naive() {
            "%H:%M"
        } else {
            "%m-%d %H:%M"
        };
    let mut seen = BTreeSet::new();
    let mut results = Vec::new();
    for (project, d) in &candidates {
        if roots[project].len() != 1 || !seen.insert((project, &d.target)) {
            continue;
        }
        let Some((event, label, target)) = visible(&d.target, scope) else {
            continue;
        };
        let kind = match event {
            JournalEvent::CommitShared => "commit",
            JournalEvent::HtmlShared => "html",
            _ => "file",
        };
        let id = super::super::package::hash(
            serde_json::json!([scope.journal_access, detail.note_id, roots[project], target])
                .to_string()
                .as_bytes(),
        );
        results.push(JournalDelivery {
            id,
            project: project.clone(),
            kind: kind.into(),
            label: label.into(),
            target: target.into(),
            time_label: d.at.with_timezone(&Local).format(format).to_string(),
        });
    }
    // One of each kind per project before additional revisions or files.
    let mut kinds = BTreeSet::new();
    let (first, rest): (Vec<_>, Vec<_>) = results
        .into_iter()
        .partition(|item| kinds.insert((item.project.clone(), item.kind.clone())));
    // Give other projects a turn before filling any free slots with
    // additional commits. Never synthesize a URL from a count in the prose.
    let mut counts = BTreeMap::new();
    let mut extra = Vec::new();
    for item in first.into_iter().chain(rest) {
        let count = counts.entry(item.project.clone()).or_insert(0);
        if *count < 5 {
            *count += 1;
            detail.session_deliveries.push(item);
            if detail.session_deliveries.len() == 16 {
                return;
            }
        } else if item.kind == "commit" {
            extra.push(item);
        }
    }
    detail
        .session_deliveries
        .extend(extra.into_iter().take(16 - detail.session_deliveries.len()));
}
