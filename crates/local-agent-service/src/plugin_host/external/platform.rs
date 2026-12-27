use std::collections::{BTreeMap, BTreeSet};

use axum::{
    Json, Router,
    extract::State,
    routing::{get, post},
};
use local_agent_core::plugin::platform::*;
use rusqlite::{TransactionBehavior, params};
use serde::Deserialize;

use crate::{ApiResult, AppState};

use super::{
    Checked, Manager, Result,
    api::response,
    fail, package, platform_package,
    platform_store::{PlatformStore, valid_object_id, validate_values},
    run_sync,
    store::Selection,
};

#[cfg(test)]
mod authorization_tests;
mod directory;
mod entity;
pub(super) mod guest;
mod quality;
mod skills;
mod source_adapter;
pub(crate) use source_adapter::refresh_if_directory;
pub(crate) use source_adapter::{DirectoryView, run_sources, source_views};
pub(super) use source_adapter::{Snapshot as DirectorySnapshot, validate_mapper};
#[path = "sink.rs"]
mod sink;
pub(crate) use sink::run as run_sinks;
#[path = "journal.rs"]
mod journal;
pub(crate) use journal::run as run_journals;
#[path = "deliverables.rs"]
mod deliverables;
pub(super) use deliverables::CachedSnapshot;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/plugins/platform/contributions", get(list))
        .route("/api/plugins/platform/slot", post(query))
        .route("/api/plugins/platform/action", post(action))
        .route("/api/plugins/platform/directory", post(grant_directory))
        .route("/api/plugins/platform/manage", post(manage))
}

async fn list(State(state): State<AppState>) -> ApiResult {
    response(
        run_sync(move || {
            let status = state.plugins.list()?;
            let store = if status
                .iter()
                .any(|p| platform_package::opted_in(&p.manifest))
            {
                open_store(&state).map(Some)
            } else {
                Ok(None)
            };
            let (items, _) = list_contributions(&state, &status, store);
            serde_json::to_value(PlatformContributionList { items }).checked("invalid_record")
        })
        .await,
    )
}

/// Fault-isolated read-only platform contribution view.
/// When `platform.sqlite3` fails permission, `main_store_id`, or open checks,
/// returns an explicit store-level error code alongside per-item diagnostics
/// without blocking other external host catalogs.
pub(super) fn list_contributions(
    state: &AppState,
    status: &[local_agent_core::plugin::external::Status],
    store: Result<Option<PlatformStore>>,
) -> (Vec<PlatformContribution>, Option<&'static str>) {
    let mut items = Vec::new();
    let store_error = store.as_ref().err().map(|error| error.code);
    for plugin in status
        .iter()
        .filter(|p| platform_package::opted_in(&p.manifest))
    {
        let mut item = PlatformContribution {
            plugin_id: plugin.manifest.id.clone(),
            digest: plugin.digest.clone(),
            epoch: plugin.activation_epoch.clone(),
            grant_revision: String::new(),
            enabled: false,
            definition: None,
            entity_grants: vec![],
            directory_grants: vec![],
            used_rows: 0,
            used_bytes: 0,
            sink: None,
            journal: None,
            deliverables: None,
            diagnostic: plugin.error_code.clone(),
        };
        let result = store.as_ref().map_err(Clone::clone).and_then(|store| {
            let selection = state.plugins.selection(&item.plugin_id)?;
            let definition = state
                .plugins
                .platform_definition(&item.plugin_id, &item.digest)?;
            if let Some(store) = store {
                let db = &store.0;
                let (rows, bytes) = PlatformStore::usage(db, &item.plugin_id)?;
                item.used_rows = rows;
                item.used_bytes = bytes;
                item.grant_revision =
                    PlatformStore::revision(db, &item.plugin_id, selection.revision)?;
                item.entity_grants = PlatformStore::entity_grants(
                    db,
                    &item.plugin_id,
                    &item.digest,
                    selection.revision,
                )?;
                if selection.digest == item.digest {
                    item.directory_grants = directory::purposes(db, &item.plugin_id, &selection)?;
                    item.sink = sink::status(db, &item.plugin_id, &selection)?;
                    if let Some(def) = &definition.journal {
                        item.journal = Some(journal::status_summary(
                            state,
                            db,
                            &item.plugin_id,
                            &selection,
                            def,
                        )?);
                    }
                    if definition.deliverables.is_some()
                        && plugin.enabled
                        && plugin.runtime_status == "active"
                        && item.epoch == selection.epoch.to_string()
                    {
                        item.deliverables = deliverables::summary(
                            state,
                            db,
                            &item.plugin_id,
                            &selection,
                            &item.grant_revision,
                        )?;
                    }
                }
            } else {
                item.grant_revision = format!("{}.0", selection.revision);
            }
            item.enabled = plugin.enabled && plugin.runtime_status == "active";
            item.definition = Some(definition);
            Ok(())
        });
        if let Err(error) = result {
            item.diagnostic = Some(error.code.into());
        }
        items.push(item);
    }
    (items, store_error)
}

async fn query(State(state): State<AppState>, Json(request): Json<PlatformSlotQuery>) -> ApiResult {
    response(query_slot(state, request).await)
}

async fn query_slot(state: AppState, request: PlatformSlotQuery) -> Result<serde_json::Value> {
    let plugin = request.plugin_id.clone();
    let selector = request.slot_or_view_id.clone();
    let document = request.filter.get("document").cloned();
    // A desktop click re-resolves one opaque ID under the current grants.
    let delivery = request.filter.get("deliveryId").cloned();
    let snapshot = state.clone();
    let (selection, definition, mut view, grants, signature, git_job) = run_sync(move || {
        let state = snapshot;
        let mut request = request;
        let mut git_job = None;
        let (selection, definition) = state
            .plugins
            .active_platform(&request.plugin_id, &request.digest)?;
        let mut store = open_store(&state)?;
        let transaction = store.0.transaction().checked("unavailable")?;
        let revision =
            PlatformStore::revision(&transaction, &request.plugin_id, selection.revision)?;
        let grants = PlatformStore::entity_grants(
            &transaction,
            &request.plugin_id,
            &request.digest,
            selection.revision,
        )?;
        let sink_status = if definition.log_sink.is_some() {
            sink::status(&transaction, &request.plugin_id, &selection)?
        } else {
            None
        };
        let slot = definition
            .slots
            .iter()
            .find(|slot| slot.id == request.slot_or_view_id);
        let view_id = if let Some(slot) = slot {
            if slot.point.target() != request.context.as_ref().map(|context| context.target) {
                return Err(fail("object_context_required"));
            }
            &slot.view_id
        } else {
            &request.slot_or_view_id
        };
        let view = definition.views.get(view_id).ok_or(fail("not_found"))?;
        let detail = if view.kind == ViewKind::DeliverablesExplorer {
            request
                .filter
                .remove("gitDetail")
                .map(serde_json::from_value::<deliverables::git_detail::Request>)
                .transpose()
                .checked("invalid_input")?
        } else {
            None
        };
        let (mut records, mut next_cursor) = if let Some(collection_id) = &view.collection {
            let collection = &definition.collections[collection_id];
            validate_values(collection, &request.filter, false)?;
            if request
                .cursor
                .as_ref()
                .is_some_and(|cursor| !package::local_id(cursor))
            {
                return Err(fail("invalid_input"));
            }
            let reference = match slot.and_then(|slot| slot.filter_by_context.as_deref()) {
                Some(field) => {
                    let context = request
                        .context
                        .as_ref()
                        .filter(|context| valid_object_id(&context.object_id))
                        .ok_or(fail("object_context_required"))?;
                    Some((field, context.target, context.object_id.as_str()))
                }
                None => None,
            };
            PlatformStore::records(
                &transaction,
                &request.plugin_id,
                collection_id,
                request.cursor.as_deref(),
                &request.filter,
                reference,
            )?
        } else if view.kind == ViewKind::MarkdownTree {
            if request.cursor.is_some()
                || request
                    .filter
                    .keys()
                    .any(|key| !matches!(key.as_str(), "noteId" | "document" | "deliveryId"))
                || request.filter.get("deliveryId").is_some_and(|id| {
                    !id.as_str()
                        .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                        || request.filter.get("document").and_then(|v| v.as_str()) != Some("note")
                })
                || request.filter.get("document").is_some_and(|mode| {
                    !matches!(mode.as_str(), Some("note" | "report"))
                        || !definition.wasm.as_ref().is_some_and(|w| w.journal_document)
                        || !request.filter.get("noteId").is_some_and(|v| v.is_string())
                })
            {
                return Err(fail("invalid_input"));
            }
            (vec![], None)
        } else if view.kind == ViewKind::DeliverablesExplorer {
            let _ = deliverables::parse_filter(&request.filter)?;
            (vec![], None)
        } else if view.kind == ViewKind::SkillExplorer {
            (vec![], None)
        } else {
            if request.cursor.is_some() || !request.filter.is_empty() {
                return Err(fail("invalid_input"));
            }
            (vec![], None)
        };
        let mut journal_status = if let Some(def) = &definition.journal {
            if view.kind == ViewKind::MarkdownTree {
                let selected_note = request
                    .filter
                    .get("noteId")
                    .and_then(serde_json::Value::as_str);
                let status = journal::slot_status(
                    &state,
                    &transaction,
                    &request.plugin_id,
                    &selection,
                    def,
                    selected_note,
                )?;
                if request.filter.contains_key("document")
                    && status.selected_note.as_ref().map(|n| n.note_id.as_str()) != selected_note
                {
                    return Err(fail("not_found"));
                }
                Some(status)
            } else {
                Some(journal::status_summary(
                    &state,
                    &transaction,
                    &request.plugin_id,
                    &selection,
                    def,
                )?)
            }
        } else {
            None
        };
        transaction.commit().checked("unavailable")?;
        let mut data_signature = None;
        let skills = if view.kind == ViewKind::SkillExplorer {
            let def = definition
                .skills
                .as_ref()
                .ok_or(fail("permission_denied"))?;
            let (snapshot, signature, next) =
                skills::query(&state, &request, def, &selection, &revision, &store.0)?;
            next_cursor = next;
            data_signature = Some(signature);
            Some(snapshot)
        } else {
            None
        };
        if request.filter.contains_key("document")
            && let Some(status) = &mut journal_status
        {
            let scope = crate::domain::consumer::Scope::capture(&state)?;
            if status.session_access.as_ref() != Some(&scope.journal_access) {
                return Err(fail("grant_revoked"));
            }
            journal::deliveries::attach(&state, status, &scope);
            if !request.filter.contains_key("deliveryId") {
                journal::images::attach(
                    &state,
                    &store.0,
                    &request.plugin_id,
                    &selection,
                    status,
                    &scope,
                );
            }
            if status.selected_note.as_ref().is_some_and(|n| {
                !n.session_deliveries.is_empty()
                    || !n.session_images.is_empty()
                    || n.image_status.is_some()
            }) {
                data_signature = Some(scope.signature);
            }
        }
        let deliverables_snapshot = if let Some(def) = &definition.deliverables {
            if view.kind == ViewKind::DeliverablesExplorer {
                let parsed = deliverables::parse_filter(&request.filter)?;
                let reader = deliverables::Reader::new(
                    &state,
                    &store.0,
                    &request.plugin_id,
                    &selection,
                    &revision,
                );
                let (mut snapshot, signature, token) = reader.query(def, &parsed, false)?;
                if let Some(detail) = detail {
                    if request.cursor.is_some()
                        || request.filter.get("arrangement").and_then(|m| m.as_str())
                            != Some("outcome")
                    {
                        return Err(fail("invalid_input"));
                    }
                    git_job = Some(reader.git_job(detail, &snapshot)?);
                    snapshot.nodes = None;
                    snapshot.source_reports.clear();
                } else {
                    next_cursor =
                        deliverables::page(&mut snapshot, &token, request.cursor.as_deref())?;
                }
                data_signature = Some(signature);
                Some(snapshot)
            } else {
                None
            }
        } else {
            None
        };
        let summary_grants = if let Some(collection) = view
            .collection
            .as_ref()
            .and_then(|key| definition.collections.get(key))
        {
            entity::hydrate(&state, collection, &grants, &mut records)?
        } else {
            entity::SummaryGrants::default()
        };
        state
            .plugins
            .ensure_platform_current(&request.plugin_id, &selection)?;
        if PlatformStore::revision(&store.0, &request.plugin_id, selection.revision)? != revision {
            return Err(fail("grant_revoked"));
        }
        let summaries = || records.iter().flat_map(|record| record.hydrated.values());
        let authorization = if skills
            .as_ref()
            .is_some_and(|s| s.sources.iter().all(|a| a.status == "disabled"))
            || summaries().any(|entity| matches!(entity.authorization, Authorization::Unauthorized))
        {
            Authorization::Unauthorized
        } else if summaries().any(|entity| matches!(entity.authorization, Authorization::Unknown)) {
            Authorization::Unknown
        } else {
            Authorization::Authorized
        };
        let coverage = if next_cursor.is_some()
            || skills.as_ref().is_some_and(|s| {
                s.undated > 0 || s.sources.iter().any(|a| !a.readable || a.status != "ready")
            })
            || deliverables_snapshot
                .as_ref()
                .is_some_and(|s| s.coverage == "partial")
        {
            Coverage::Partial
        } else {
            Coverage::Complete
        };
        let reply = PlatformSlotView {
            action_store_id: Some(PlatformStore::identity(&store.0)?),
            blocks: vec![view.clone()],
            records,
            next_cursor,
            coverage,
            freshness: Freshness::Current,
            authorization,
            epoch: selection.epoch.to_string(),
            grant_revision: revision,
            sink: sink_status,
            journal: journal_status,
            deliverables: deliverables_snapshot,
            skills,
        };
        Ok((
            selection,
            definition,
            reply,
            std::sync::Arc::new(summary_grants),
            data_signature,
            git_job,
        ))
    })
    .await?;
    let (summary_grants, data_signature) = (grants, signature);
    let resolved = if let Some(id) = delivery.filter(|_| {
        view.blocks
            .first()
            .is_some_and(|v| v.kind == ViewKind::MarkdownTree)
    }) {
        let item = view
            .journal
            .as_ref()
            .and_then(|s| s.selected_note.as_ref())
            .and_then(|n| {
                n.session_deliveries
                    .iter()
                    .find(|item| Some(item.id.as_str()) == id.as_str())
            })
            .ok_or(fail("not_found"))?;
        Some(
            serde_json::json!({"epoch":view.epoch,"grantRevision":view.grant_revision,"kind":item.kind,"target":item.target}),
        )
    } else {
        None
    };
    if resolved.is_none() {
        if let Some(job) = git_job {
            // Host details are never forwarded to a guest renderer.
            view.deliverables
                .as_mut()
                .ok_or(fail("invalid_input"))?
                .git_detail = Some(job.execute().await);
        } else if let Some(mode) = document.as_ref().and_then(|v| v.as_str())
            && view
                .blocks
                .first()
                .is_some_and(|v| v.kind == ViewKind::MarkdownTree)
        {
            guest::journal_document(
                &state,
                &plugin,
                selection.clone(),
                definition,
                &mut view,
                mode,
            )
            .await?;
        } else if definition.wasm.as_ref().is_some_and(|wasm| wasm.render) {
            guest::render(
                &state,
                &plugin,
                selection.clone(),
                definition,
                &selector,
                &mut view,
                summary_grants.clone(),
            )
            .await?;
        }
    }
    let revision = view.grant_revision.clone();
    let reply = match resolved {
        Some(reply) => reply,
        None => serde_json::to_value(view).checked("invalid_record")?,
    };
    run_sync(move || {
        let store = open_store(&state)?;
        let _commit = state
            .plugins
            .platform_commit
            .lock()
            .checked("unavailable")?;
        state.plugins.ensure_platform_current(&plugin, &selection)?;
        if PlatformStore::revision(&store.0, &plugin, selection.revision)? != revision {
            return Err(fail("grant_revoked"));
        }
        summary_grants.ensure(&state, &store.0)?;
        if let Some(signature) = data_signature
            && crate::domain::consumer::Scope::capture(&state)?.signature != signature
        {
            return Err(fail("grant_revoked"));
        }
        Ok(reply)
    })
    .await
}

async fn action(
    State(state): State<AppState>,
    Json(request): Json<PlatformActionRequest>,
) -> ApiResult {
    response(apply_action(state, request).await)
}

async fn apply_action(
    state: AppState,
    mut request: PlatformActionRequest,
) -> Result<serde_json::Value> {
    let receipt_only = request.receipt_only.take().unwrap_or(false);
    if receipt_only && request.operation_id.is_none() {
        return Err(fail("invalid_input"));
    }
    let intent = match (&request.operation_id, &request.store_id) {
        (None, None) => None,
        (Some(id), Some(_))
            if uuid::Uuid::parse_str(id)
                .is_ok_and(|parsed| parsed.get_version_num() == 4 && parsed.to_string() == *id) =>
        {
            Some(package::hash(
                &serde_json::to_vec(&request).checked("invalid_input")?,
            ))
        }
        _ => return Err(fail("invalid_input")),
    };
    let _operation = state.plugins.gate(&request.plugin_id)?.lock_owned().await;
    let original_intent = intent.clone();
    let verification = state.clone();
    let input = request.clone();
    let (selection, definition, receipt) = run_sync(move || {
        let (selection, definition) = verification
            .plugins
            .active_platform(&input.plugin_id, &input.digest)?;
        let store = open_store(&verification)?;
        let revision = PlatformStore::revision(&store.0, &input.plugin_id, selection.revision)?;
        authorize_action(&input, &selection, &definition, &revision)?;
        let receipt =
            PlatformStore::receipt(&store.0, &input, original_intent.as_deref(), &revision)?;
        Ok((selection, definition, receipt))
    })
    .await?;
    if let Some(result) = receipt {
        return Ok(result);
    }
    if receipt_only {
        return Ok(serde_json::json!({"pending":true}));
    }
    let writes = if definition.wasm.as_ref().is_some_and(|wasm| wasm.action) {
        guest::action(&state, selection.clone(), definition.clone(), &mut request).await?
    } else {
        vec![]
    };
    run_sync(move || {
        let plugin = &request.plugin_id;
        let mut store = open_store(&state)?;
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .checked("unavailable")?;
        let revision = PlatformStore::revision(&tx, plugin, selection.revision)?;
        authorize_action(&request, &selection, &definition, &revision)?;
        if let Some(result) = PlatformStore::receipt(&tx, &request, intent.as_deref(), &revision)? {
            return Ok(result);
        }
        let record_id = if request.action_id == PlatformAction::SetValue {
            PlatformStore::set_value(&tx, plugin, &request)?;
            request.record_id.clone()
        } else {
            let collection = request.collection.as_deref().ok_or(fail("invalid_input"))?;
            let schema = definition
                .collections
                .get(collection)
                .ok_or(fail("not_found"))?;
            PlatformStore::change_record(&tx, &request, collection, schema)?
        };
        for write in writes {
            write.apply(&tx, &request, &definition)?;
        }
        let (rows, bytes) = PlatformStore::usage(&tx, plugin)?;
        if rows > MAX_ROWS || bytes > MAX_BYTES {
            return Err(fail("resource_limit"));
        }
        let _commit = state
            .plugins
            .platform_commit
            .lock()
            .checked("unavailable")?;
        state.plugins.ensure_platform_current(plugin, &selection)?;
        if let (Some(id), Some(hash)) = (&request.operation_id, &intent) {
            let count: i64 = tx
                .query_row(
                    "SELECT count(*) FROM ext_action_receipts WHERE plugin_id=?1",
                    [plugin],
                    |r| r.get(0),
                )
                .checked("unavailable")?;
            if count >= 100_000 {
                return Err(fail("resource_limit"));
            }
            tx.execute(
                "INSERT INTO ext_action_receipts VALUES(?1,?2,?3,?4)",
                params![plugin, id, hash, record_id],
            )
            .checked("unavailable")?;
        }
        tx.commit().checked("unavailable")?;
        Ok(serde_json::json!({"recordId": record_id, "grantRevision": revision}))
    })
    .await
}

fn authorize_action(
    request: &PlatformActionRequest,
    selection: &Selection,
    definition: &PlatformDefinition,
    revision: &str,
) -> Result<()> {
    if request.expected_epoch != selection.epoch.to_string()
        || request.expected_grant_revision != revision
    {
        return Err(fail("grant_revoked"));
    }
    if !definition.views.values().any(|view| {
        view.collection == request.collection && view.actions.contains(&request.action_id)
    }) {
        return Err(fail("permission_denied"));
    }
    if let Some(expected) = &request.expected_values
        && (!matches!(
            request.action_id,
            PlatformAction::Update | PlatformAction::Move
        ) || expected.is_empty()
            || !expected.keys().eq(request.values.keys()))
    {
        return Err(fail("invalid_input"));
    }
    Ok(())
}

async fn manage(
    State(state): State<AppState>,
    Json(request): Json<PlatformManageRequest>,
) -> ApiResult {
    if matches!(request.operation, PlatformManagement::FlushSink) {
        return response(
            sink::flush(
                state,
                request.plugin_id,
                request.digest,
                Some(request.expected_grant_revision),
            )
            .await
            .and_then(|status| serde_json::to_value(status).checked("invalid_record")),
        );
    }
    if let PlatformManagement::RegenerateJournal { note_id } = request.operation {
        return response(
            journal::run_period(
                state,
                request.plugin_id,
                request.digest,
                Some(request.expected_grant_revision),
                journal::Period::FromNote(note_id),
            )
            .await
            .and_then(|status| serde_json::to_value(status).checked("invalid_record")),
        );
    }
    if let PlatformManagement::RunJournal {
        cadence,
        previous,
        window,
    } = request.operation
    {
        let period = match (window, previous, cadence) {
            (Some(window), false, None) => journal::Period::Custom(window),
            (Some(_), _, _) => return response(Err(fail("invalid_input"))),
            (None, true, _) => journal::Period::Previous(cadence),
            (None, false, _) => journal::Period::Manual(cadence),
        };
        return response(
            journal::run_period(
                state,
                request.plugin_id,
                request.digest,
                Some(request.expected_grant_revision),
                period,
            )
            .await
            .and_then(|status| serde_json::to_value(status).checked("invalid_record")),
        );
    }
    if let PlatformManagement::SetSkillTaskFeedback { change } = request.operation {
        return response(
            run_sync(move || {
                skills::edit(
                    &state,
                    request.plugin_id,
                    request.digest,
                    request.expected_grant_revision,
                    skills::Edit::Task(*change),
                )
            })
            .await,
        );
    }
    if let PlatformManagement::SkillQuality { change } = request.operation {
        return response(
            run_sync(move || {
                skills::edit(
                    &state,
                    request.plugin_id,
                    request.digest,
                    request.expected_grant_revision,
                    skills::Edit::Quality(*change),
                )
            })
            .await,
        );
    }
    if let PlatformManagement::SetSkillFeedback { change } = request.operation {
        return response(
            run_sync(move || {
                skills::save(
                    &state,
                    request.plugin_id,
                    request.digest,
                    request.expected_grant_revision,
                    *change,
                )
            })
            .await,
        );
    }
    if matches!(request.operation, PlatformManagement::RefreshDeliverables) {
        return response(
            run_sync(move || {
                let (selection, definition) = state
                    .plugins
                    .active_platform(&request.plugin_id, &request.digest)?;
                let def = definition
                    .deliverables
                    .as_ref()
                    .ok_or(fail("permission_denied"))?;
                let store = open_store(&state)?;
                if request.expected_grant_revision
                    != PlatformStore::revision(&store.0, &request.plugin_id, selection.revision)?
                {
                    return Err(fail("grant_revoked"));
                }
                let reader = deliverables::Reader::new(
                    &state,
                    &store.0,
                    &request.plugin_id,
                    &selection,
                    &request.expected_grant_revision,
                );
                let (snapshot, _, _) = reader.query(def, &Default::default(), true)?;
                let summary = deliverables::as_summary(&snapshot);
                serde_json::to_value(summary).checked("invalid_record")
            })
            .await,
        );
    }
    response(run_sync(move || {
        let plugin = &request.plugin_id;
        let (selection, definition) = state.plugins.active_platform(plugin, &request.digest)?;
        let mut store = open_store(&state)?;
        let tx = store.0.transaction_with_behavior(TransactionBehavior::Immediate).checked("unavailable")?;
        if request.expected_grant_revision != PlatformStore::revision(&tx, plugin, selection.revision)? {
            return Err(fail("grant_revoked"));
        }
        match request.operation {
            PlatformManagement::SetDeliverable { target_id, choice, filter, expected_epoch } => {
                let def=definition.deliverables.as_ref().ok_or(fail("permission_denied"))?;
                if selection.epoch.to_string() != expected_epoch || definition.wasm.is_some()
                    || !definition.views.values().any(|v| v.kind==ViewKind::DeliverablesExplorer) {
                    return Err(fail("permission_denied"));
                }
                let reader=deliverables::Reader::new(&state,&tx,plugin,&selection,&request.expected_grant_revision);
                reader.save_choice(def,&filter,&target_id,choice)?;
            }
            PlatformManagement::GrantEntity { target } => {
                if !definition.collections.values().flat_map(|c| c.fields.values()).any(|field| field.kind.reference() == Some(target)) {
                    return Err(fail("permission_denied"));
                }
                tx.execute(
                    "INSERT INTO ext_entity_grants VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%fZ','now'), ?4)
                    ON CONFLICT (plugin_id, target_kind) DO UPDATE SET digest = excluded.digest,
                    granted_at = excluded.granted_at, host_revision = excluded.host_revision",
                    params![plugin, request.digest, target.as_str(), selection.revision.to_string()],
                ).checked("unavailable")?;
            }
            PlatformManagement::RevokeEntity { target } => {
                tx.execute("DELETE FROM ext_entity_grants WHERE plugin_id = ?1 AND digest = ?2 AND target_kind = ?3",
                    params![plugin, request.digest, target.as_str()],
                ).checked("unavailable")?;
            }
            PlatformManagement::ClearData => {
                tx.execute("DELETE FROM ext_data_records WHERE plugin_id = ?1", [plugin]).checked("unavailable")?;
                tx.execute("DELETE FROM ext_data_kv WHERE plugin_id = ?1", [plugin]).checked("unavailable")?;
                tx.execute("DELETE FROM ext_journal_notes WHERE plugin_id = ?1", [plugin]).checked("unavailable")?;
            }
            PlatformManagement::RevokeDirectory { purpose } => directory::revoke(&tx, plugin, purpose)?,
            PlatformManagement::ConfigureSink { filter, rotate_policy } =>
                sink::configure(&tx, plugin, &selection, filter, rotate_policy)?,
            PlatformManagement::ConfigureJournal { cadence, schedules, target_kind, target_id } => {
                let def = definition.journal.as_ref().ok_or(fail("permission_denied"))?;
                journal::configure_schedules(&tx, plugin, &selection, def, (cadence,schedules), target_kind, target_id)?;
            }
            PlatformManagement::AuthorizeJournal{review_ref,excerpts,diagnostics}=>{
                let def=definition.journal.as_ref().ok_or(fail("permission_denied"))?;
                journal::authorize(&state,&tx,plugin,&selection,def,&review_ref,(excerpts,diagnostics))?;
            }
            PlatformManagement::RevokeJournal=>{
                tx.execute("DELETE FROM ext_journal_consents WHERE plugin_id=?1",[plugin]).checked("unavailable")?;
            }
            PlatformManagement::ResetJournalDirectory => {
                if definition.journal.is_none() {
                    return Err(fail("permission_denied"));
                }
                journal::reset_directory(&tx, plugin)?;
            }
            PlatformManagement::DeleteJournalNote { note_id } => {
                if definition.journal.is_none() {
                    return Err(fail("permission_denied"));
                }
                journal::delete_note(&tx, plugin, &note_id)?;
            }
            PlatformManagement::FlushSink
            | PlatformManagement::RunJournal { .. }
            | PlatformManagement::RegenerateJournal { .. }
            | PlatformManagement::SetSkillFeedback { .. }
            | PlatformManagement::SetSkillTaskFeedback { .. }
            | PlatformManagement::SkillQuality { .. }
            | PlatformManagement::RefreshDeliverables => {
                return Err(fail("invalid_input"));
            }
        }
        PlatformStore::bump_revision(&tx, plugin)?;
        let revision = PlatformStore::revision(&tx, plugin, selection.revision)?;
        let _commit = state.plugins.platform_commit.lock().checked("unavailable")?;
        state.plugins.ensure_platform_current(plugin, &selection)?;
        tx.commit().checked("unavailable")?;
        state.plugins.notify_lease_change();
        Ok(serde_json::json!({"grantRevision": revision}))
    }).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DirectorySelection {
    request: DirectoryGrantRequest,
    path: std::path::PathBuf,
    expected_grant_revision: String,
}

async fn grant_directory(
    State(state): State<AppState>,
    Json(selection): Json<DirectorySelection>,
) -> ApiResult {
    response(
        run_sync(move || {
            let request = selection.request.clone();
            let mut result = directory::grant(&state, selection)?;
            if matches!(request.purpose, DirectoryPurpose::SourceRead) {
                result["read"] =
                    match source_adapter::refresh(&state, &request.plugin_id, &request.digest) {
                        Ok(None) => serde_json::json!({"status":"complete"}),
                        Ok(Some(code)) => serde_json::json!({"status":"partial","code":code}),
                        Err(error) => {
                            serde_json::json!({"status":"pending_or_failed","code":error.code})
                        }
                    };
            }
            Ok(result)
        })
        .await,
    )
}

fn open_store(state: &AppState) -> Result<PlatformStore> {
    PlatformStore::open(&state.plugins.root, &main_store_id(state)?)
}

pub(super) fn open_store_read_only(state: &AppState) -> Result<Option<PlatformStore>> {
    PlatformStore::open_read_only(&state.plugins.root, &main_store_id(state)?)
}

pub(super) fn main_store_id(state: &AppState) -> Result<String> {
    state.store_readers.read(
        || fail("busy"),
        |store| store.database_id().checked("unavailable"),
    )
}

impl Manager {
    /// Only the journal grants belong to the user-selected recipient and
    /// directories. Other capabilities stay bound to the original package.
    pub(super) fn journal_upgrade_store(
        &self,
        selected: &Selection,
        next: &super::store::Installed,
    ) -> Result<Option<PlatformStore>> {
        use local_agent_core::plugin::external::Runtime;
        let manifest = &next.manifest;
        if !selected.enabled
            || selected.status != "active"
            || selected.digest == next.digest
            || next.signing_key.is_none()
            || !manifest
                .capabilities
                .iter()
                .any(|cap| cap == ACTIVITY_JOURNAL)
        {
            return Ok(None);
        }
        // A damaged old archive may be replaced, but cannot vouch for a grant.
        let Ok(old) = self.verified(&manifest.id, &selected.digest) else {
            return Ok(None);
        };
        // Only a single-purpose, callback-free document renderer may inherit
        // the same host-managed recipient and directory as a declarative journal.
        let eligible = |pkg: &super::store::Installed| -> Result<bool> {
            if pkg.manifest.runtime == Runtime::Declarative {
                return Ok(true);
            }
            Ok(self
                .platform_definition(&pkg.manifest.id, &pkg.digest)?
                .wasm
                .is_some_and(|w| w.journal_document))
        };
        let version = |v: &str| semver::Version::parse(v).checked("invalid_record");
        if old.signing_key != next.signing_key
            || old.manifest.publisher != manifest.publisher
            || !eligible(&old)?
            || !eligible(next)?
            || old.manifest.permissions != manifest.permissions
            || old.manifest.capabilities != manifest.capabilities
            || old.manifest.requires != manifest.requires
            || !version(&manifest.version)?
                .cmp_precedence(&version(&old.manifest.version)?)
                .is_gt()
        {
            return Ok(None);
        }
        let store_id: String = self
            .db
            .lock()?
            .query_row(
                "SELECT store_id FROM model_service_operation_scope WHERE id=1",
                [],
                |row| row.get(0),
            )
            .checked("unavailable")?;
        PlatformStore::open(&self.root, &store_id).map(Some)
    }

    fn platform_definition(&self, id: &str, digest: &str) -> Result<PlatformDefinition> {
        let (_, bundle) = self.verified_package(id, digest)?;
        platform_package::parse(&bundle.manifest, &bundle.files)?.ok_or(fail("not_found"))
    }

    fn active_platform(&self, id: &str, digest: &str) -> Result<(Selection, PlatformDefinition)> {
        self.ensure_running()?;
        let selected = self.selection(id)?;
        if selected.digest != digest || !selected.enabled || selected.status != "active" {
            return Err(fail("plugin_disabled"));
        }
        let definition = self.platform_definition(id, digest)?;
        self.ensure_platform_current(id, &selected)?;
        Ok((selected, definition))
    }

    fn ensure_platform_current(&self, id: &str, expected: &Selection) -> Result<()> {
        self.ensure_running()?;
        let selected = self.selection(id)?;
        if selected.digest != expected.digest
            || !selected.enabled
            || selected.status != "active"
            || selected.epoch != expected.epoch
            || selected.revision != expected.revision
        {
            return Err(fail("grant_revoked"));
        }
        Ok(())
    }
}
