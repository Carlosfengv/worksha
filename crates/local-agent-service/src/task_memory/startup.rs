//! Read-only first paint. Saved text never enters the live source catalog,
//! a grant, or a model request. The normal list still checks current evidence.
use super::*;

pub(super) fn attach(ctx: &Context<'_>, preferred: &str, data: &mut Value) -> Result<()> {
    let sources = ctx.state.sessions.sources().map_err(native_error)?;
    let pending = sources.iter().any(|s| {
        s.enabled
            && s.runtime_active == Some(true)
            && s.last_scan.is_none()
            && matches!(s.status.as_str(), "pending" | "scanning")
    });
    let id = if preferred.is_empty() {
        data["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["lastSuccess"].is_string())
            .and_then(|r| r["projectId"].as_str())
            .unwrap_or_default()
    } else {
        preferred
    };
    let visible = ctx
        .sources
        .values()
        .any(|s| s.project_id == id && !s.temporary);
    let updating = !visible && pending && !id.is_empty();
    let id = id.to_owned();
    data["updating"] = json!(updating);
    if !updating {
        if visible
            && data["rules"].as_array().is_some_and(|rules| {
                rules
                    .iter()
                    .any(|r| r["projectId"] == id && r["restoring"] == true)
            })
        {
            ctx.state.readonly.memory_automation.request_restore();
        }
        return Ok(());
    }
    let day = maintenance::today();
    // Only explicit saved work and accepted decisions can be previewed.
    // File-derived knowledge, conflicts and historic proposals wait for review.
    let tasks = store::tasks(ctx.state)?
        .into_iter()
        .filter(|t| {
            t.project_id == id
                && !t.auto_use.paused
                && t.eligible(true, true)
                && !t.origins.is_empty()
                && t.has_current_user()
                && matches!(highlights::group(t, day), "agreement" | "progress")
                && highlights::category(t, day) != "temporary"
        })
        .collect::<Vec<_>>();
    if tasks.is_empty() {
        return Ok(());
    }
    let hidden = projects::hidden(ctx.state)?;
    if hidden.iter().any(|p| p.id == id) {
        data["updating"] = json!(false);
        return Ok(());
    }
    let ids = tasks
        .iter()
        .flat_map(|t| t.origins.keys())
        .map(String::as_str)
        .collect::<HashSet<_>>();
    let saved = ctx
        .state
        .sessions
        .saved_memory_sources(&id, &ids, &hidden)
        .map_err(native_error)?;
    let temporary = store::temporary(ctx.state)?;
    let mut progress = None;
    let mut agreements = Vec::new();
    let mut name = None;
    let mut included = Vec::new();
    for task in &tasks {
        if !task.origins.iter().all(|(key, identity)| {
            if temporary.contains(identity) {
                return false;
            }
            if let Some((found, project)) = saved.get(key)
                && found == identity
            {
                name = Some(project);
                true
            } else {
                false
            }
        }) {
            continue;
        }
        let Some(excerpt) = highlights::excerpt(task, day) else {
            continue;
        };
        let row = json!({"id":task.id,"revision":task.revision,"title":task.title,"text":excerpt["text"],"truncated":excerpt["truncated"]});
        if highlights::group(task, day) == "progress" {
            if progress.is_some() || task.progress_state(day) == Some(handoff::Slot::Closed) {
                continue;
            }
            progress = Some(row);
        } else {
            agreements.push(row);
        }
        included.push(task);
    }
    if included.is_empty() {
        return Ok(());
    }
    ctx.publish(|| {
        let db = store::open(ctx.state)?;
        for task in included {
            if store::get_from(&db, &task.id, task.revision)?.auto_use != task.auto_use {
                return Err(changed());
            }
        }
        data["localOverview"] =
            json!({"id":id,"name":name,"progress":progress,"agreements":agreements});
        Ok(())
    })
}
