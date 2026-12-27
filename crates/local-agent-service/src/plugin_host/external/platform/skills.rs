use super::{AppState, Checked, PlatformStore, Result, Selection, fail, open_store, package};
use crate::domain::consumer::Scope;
use local_agent_core::{
    plugin::platform::{
        MAX_BYTES, MAX_ROWS, PlatformSlotQuery, SKILL_AGENTS, SKILL_PAGE, SkillFeedback,
        SkillFeedbackChange, SkillFilter, SkillObservation, SkillObservationDef,
        SkillQualityChange, SkillResult, SkillTaskChange, SkillTaskFeedback, ViewKind,
    },
    sessions::SkillQuery,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::collections::BTreeMap;

pub(super) fn query(
    state: &AppState,
    request: &PlatformSlotQuery,
    def: &SkillObservationDef,
    selection: &Selection,
    grant: &str,
    db: &Connection,
) -> Result<(SkillObservation, String, Option<String>)> {
    let mut filter: SkillFilter =
        serde_json::from_value(serde_json::json!(request.filter)).checked("invalid_input")?;
    let days = if filter.window.is_some() {
        if filter.days.is_some() || filter.benchmark {
            return Err(fail("invalid_input"));
        }
        0
    } else {
        *filter.days.get_or_insert(def.default_days)
    };
    if request.context.is_some()
        || !matches!(days, 0 | 1 | 7 | 30)
        || filter
            .agent
            .as_deref()
            .is_some_and(|agent| !SKILL_AGENTS[..if def.insights { 4 } else { 2 }].contains(&agent))
        || (!def.insights && filter.result == Some(SkillResult::Observed))
        || filter
            .query
            .as_ref()
            .is_some_and(|s| s.chars().count() > 200 || s.chars().any(char::is_control))
        || filter.skill_id.as_deref().is_some_and(|id| {
            !filter.calls || (id != "unknown" && package::unhex::<32>(id).is_err())
        })
    {
        return Err(fail("invalid_input"));
    }
    if filter.tasks
        && (!def.task_outcomes
            || !filter.calls
            || filter.benchmark
            || filter.verdict.is_some()
            || filter.target_id.is_some()
            || filter.result.is_some())
    {
        return Err(fail("invalid_input"));
    }
    if (!def.quality
        && (filter.benchmark || filter.verdict.is_some() || filter.target_id.is_some()))
        || filter.target_id.as_deref().is_some_and(|id| {
            !filter.calls
                || id.len() != 64
                || !id.starts_with("s_")
                || !id[2..].bytes().all(|c| c.is_ascii_hexdigit())
        })
        || (filter.benchmark
            && (days != 0
                || filter.skill_id.as_deref().is_none_or(|id| id == "unknown")
                || filter.query.is_some()
                || filter.agent.is_some()
                || filter.result.is_some()
                || filter.verdict.is_some()
                || filter.target_id.is_some()))
    {
        return Err(fail("invalid_input"));
    }
    let mut reviews = BTreeMap::new();
    let quality = if def.quality {
        Some(super::quality::load(
            db,
            &request.plugin_id,
            &mut reviews,
            def.task_outcomes,
        )?)
    } else {
        if def.insights {
            reviews = feedback(db, &request.plugin_id)?;
        }
        None
    };
    let scope = Scope::capture(state)?;
    let today = SkillQuery::day(chrono::Utc::now());
    let token = package::hash(
        &serde_json::to_vec(&(
            &request.plugin_id,
            &request.digest,
            &request.slot_or_view_id,
            selection.epoch,
            grant,
            &scope.signature,
            today.to_string(),
            &filter,
            filter.verdict.and(quality.as_ref().map(|q| &q.revision)),
        ))
        .checked("invalid_input")?,
    );
    let offset = match &request.cursor {
        None => 0,
        Some(cursor) => {
            let (key, pos) = cursor.split_once(':').ok_or(fail("invalid_input"))?;
            if key != token {
                return Err(fail("stale_snapshot"));
            }
            pos.parse::<usize>()
                .ok()
                .filter(|n| *n > 0 && n % SKILL_PAGE == 0)
                .ok_or(fail("invalid_input"))?
        }
    };
    let observation = state
        .sessions
        .skill_observation(SkillQuery {
            filter: &filter,
            insights: def.insights,
            feedback: &reviews,
            quality: quality.as_ref(),
            today,
            offset,
            include_writes: def.include_writes,
            authorized: &scope.native,
            hidden: &scope.hidden,
            visible: &|p| scope.visible_path(p),
        })
        .checked("unavailable")?;
    if offset != 0 && offset >= observation.total {
        return Err(fail("stale_snapshot"));
    }
    let end = offset + SKILL_PAGE;
    let next = (end < observation.total).then(|| format!("{token}:{end}"));
    Ok((observation, scope.signature, next))
}

// The host evaluates opaque IDs from the current detail page. Even a forged
// management request cannot write arbitrary KV data or evaluate a hidden target.
pub(super) fn save(
    state: &AppState,
    plugin: String,
    digest: String,
    grant: String,
    change: SkillFeedbackChange,
) -> Result<serde_json::Value> {
    edit(state, plugin, digest, grant, Edit::Feedback(change))
}

pub(super) enum Edit {
    Task(SkillTaskChange),
    Feedback(SkillFeedbackChange),
    Quality(SkillQualityChange),
}

pub(super) fn edit(
    state: &AppState,
    plugin: String,
    digest: String,
    grant: String,
    change: Edit,
) -> Result<serde_json::Value> {
    let (selection, definition) = state.plugins.active_platform(&plugin, &digest)?;
    let def = definition
        .skills
        .as_ref()
        .filter(|def| def.insights)
        .ok_or(fail("permission_denied"))?;
    let (epoch, view, filter, cursor) = match &change {
        Edit::Task(c) if def.task_outcomes => (&c.expected_epoch, &c.view_id, &c.filter, &c.cursor),
        Edit::Task(_) => return Err(fail("permission_denied")),
        Edit::Quality(c) if def.quality => (&c.expected_epoch, &c.view_id, &c.filter, &c.cursor),
        Edit::Quality(_) => return Err(fail("permission_denied")),
        Edit::Feedback(c) => {
            if c.reason
                .as_ref()
                .is_some_and(|s| s.chars().count() > 200 || s.chars().any(char::is_control))
                || (c.rating.is_none() && c.reason.is_some())
            {
                return Err(fail("invalid_input"));
            }
            (&c.expected_epoch, &c.view_id, &c.filter, &c.cursor)
        }
    };
    if selection.epoch.to_string() != *epoch {
        return Err(fail("grant_revoked"));
    }
    let view_id = definition
        .slots
        .iter()
        .find(|s| s.id == *view && s.point.target().is_none())
        .map_or(view, |s| &s.view_id);
    if !definition
        .views
        .get(view_id)
        .is_some_and(|view| view.kind == ViewKind::SkillExplorer)
        || filter.get("calls") != Some(&serde_json::Value::Bool(true))
    {
        return Err(fail("invalid_input"));
    }
    let mut store = open_store(state)?;
    if grant != PlatformStore::revision(&store.0, &plugin, selection.revision)? {
        return Err(fail("grant_revoked"));
    }
    let request = PlatformSlotQuery {
        plugin_id: plugin.clone(),
        digest,
        slot_or_view_id: view.clone(),
        filter: filter.clone(),
        cursor: cursor.clone(),
        context: None,
    };
    let (snapshot, signature, _) = query(state, &request, def, &selection, &grant, &store.0)?;
    let tx = store
        .0
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .checked("unavailable")?;
    if grant != PlatformStore::revision(&tx, &plugin, selection.revision)? {
        return Err(fail("grant_revoked"));
    }
    match change {
        Edit::Task(c) => write_task(&tx, &plugin, &snapshot, c)?,
        Edit::Feedback(c) => write_feedback(&tx, &plugin, &snapshot, c)?,
        Edit::Quality(c) => super::quality::write(&tx, &plugin, &snapshot, def, c)?,
    }
    let (rows, bytes) = PlatformStore::usage(&tx, &plugin)?;
    if rows > MAX_ROWS || bytes > MAX_BYTES {
        return Err(fail("resource_limit"));
    }
    if Scope::capture(state)?.signature != signature {
        return Err(fail("stale_snapshot"));
    }
    let _commit = state
        .plugins
        .platform_commit
        .lock()
        .checked("unavailable")?;
    state.plugins.ensure_platform_current(&plugin, &selection)?;
    tx.commit().checked("unavailable")?;
    Ok(serde_json::json!({"grantRevision":grant}))
}

fn write_task(
    tx: &Connection,
    plugin: &str,
    snapshot: &SkillObservation,
    change: SkillTaskChange,
) -> Result<()> {
    let task = snapshot
        .tasks
        .iter()
        .find(|task| task.target_id == change.target_id)
        .ok_or(fail("stale_snapshot"))?;
    // Check the stored version inside the same write transaction. A review of
    // a shared turn from a different skill or page can race this request.
    let current: Option<String> = tx
        .query_row(
            "SELECT value_json FROM ext_data_kv WHERE plugin_id=?1 AND key=?2",
            params![plugin, task.target_id],
            |r| r.get(0),
        )
        .optional()
        .checked("unavailable")?;
    let version = current
        .map(|s| serde_json::from_str::<SkillTaskFeedback>(&s).map(|f| f.version))
        .transpose()
        .checked("invalid_record")?;
    if version != change.expected_version {
        return Err(fail("stale_snapshot"));
    }
    if let Some(satisfied) = change.satisfied {
        let review = SkillTaskFeedback {
            satisfied,
            version: uuid::Uuid::new_v4().to_string(),
        };
        PlatformStore::put_value(
            tx,
            plugin,
            &task.target_id,
            &serde_json::to_string(&review).checked("invalid_record")?,
        )?;
    } else {
        tx.execute(
            "DELETE FROM ext_data_kv WHERE plugin_id=?1 AND key=?2",
            params![plugin, task.target_id],
        )
        .checked("unavailable")?;
    }
    Ok(())
}

fn write_feedback(
    tx: &Connection,
    plugin: &str,
    snapshot: &SkillObservation,
    change: SkillFeedbackChange,
) -> Result<()> {
    let visible = snapshot.calls.iter().any(|call| {
        call.details.as_ref().is_some_and(|d| {
            d.contribution.target_id == change.target_id
                || d.reply
                    .as_ref()
                    .is_some_and(|r| r.evaluation.target_id == change.target_id)
        }) || call.file_events.iter().any(|f| {
            f.evaluation
                .as_ref()
                .is_some_and(|e| e.target_id == change.target_id)
        })
    });
    if !visible {
        return Err(fail("stale_snapshot"));
    }
    let current: Option<String> = tx
        .query_row(
            "SELECT value_json FROM ext_data_kv WHERE plugin_id=?1 AND key=?2",
            params![plugin, change.target_id],
            |r| r.get(0),
        )
        .optional()
        .checked("unavailable")?;
    let version = current
        .map(|s| serde_json::from_str::<SkillFeedback>(&s).map(|f| f.version))
        .transpose()
        .checked("invalid_record")?;
    if version != change.expected_version {
        return Err(fail("stale_snapshot"));
    }
    if let Some(rating) = change.rating {
        let feedback = SkillFeedback {
            rating,
            reason: change
                .reason
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            version: uuid::Uuid::new_v4().to_string(),
        };
        let json = serde_json::to_string(&feedback).checked("invalid_record")?;
        PlatformStore::put_value(tx, plugin, &change.target_id, &json)?;
    } else {
        tx.execute(
            "DELETE FROM ext_data_kv WHERE plugin_id=?1 AND key=?2",
            params![plugin, change.target_id],
        )
        .checked("unavailable")?;
    }

    Ok(())
}

fn feedback(db: &Connection, plugin: &str) -> Result<BTreeMap<String, SkillFeedback>> {
    let mut statement=db.prepare("SELECT key,value_json FROM ext_data_kv WHERE plugin_id=?1 AND key GLOB 's_*' ORDER BY key").checked("unavailable")?;
    let mut rows = statement.query([plugin]).checked("unavailable")?;
    let mut data = BTreeMap::new();
    while let Some(row) = rows.next().checked("unavailable")? {
        let key: String = row.get(0).checked("invalid_record")?;
        let json: String = row.get(1).checked("invalid_record")?;
        if key.len() == 64
            && let Ok(value) = serde_json::from_str(&json)
        {
            data.insert(key, value);
        }
    }
    Ok(data)
}
