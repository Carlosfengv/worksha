use super::*;
use crate::domain::Fixture;
use local_agent_core::plugin::external::{InstallRequest, StateAction, StateRequest, Status};

async fn change(state: &AppState, plugin: &Status, action: StateAction) -> Status {
    state
        .plugins
        .change(StateRequest {
            plugin_id: plugin.manifest.id.clone(),
            digest: plugin.digest.clone(),
            action,
        })
        .await
        .unwrap()
}

pub(super) async fn install(state: &AppState, rules: &str) -> Status {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("plugin.yaml"), rules).unwrap();
    let archive = dir.path().join("fixture.laplug");
    let bytes = super::super::sdk::pack(
        dir.path(),
        Some(&ed25519_dalek::SigningKey::from_bytes(&[17; 32])),
    )
    .unwrap();
    std::fs::write(&archive, bytes).unwrap();
    let review = state.plugins.inspect(&archive).unwrap();
    let plugin = state
        .plugins
        .install(&InstallRequest {
            package_ref: review.package_ref,
            digest: review.digest,
            approve_publisher: true,
        })
        .unwrap();
    change(state, &plugin, StateAction::Enable).await
}

fn listed(state: &AppState) -> PlatformContribution {
    list_contributions(
        state,
        &state.plugins.list().unwrap(),
        open_store(state).map(Some),
    )
    .0
    .pop()
    .unwrap()
}

#[tokio::test]
async fn journal_upgrades_keep_current_grants_and_one_catalog_entry_only() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let rules = JOURNAL.replace("test-journal", "journal-upgrades");
    let mut plugin = install(state, &rules).await;
    let id = plugin.manifest.id.clone();
    let target = register_receiver(state, "http://127.0.0.1:1".to_owned());
    let dir = tempfile::tempdir().unwrap();
    directory::grant(
        state,
        DirectorySelection {
            request: DirectoryGrantRequest {
                save_snapshots: false,
                plugin_id: id.clone(),
                digest: plugin.digest.clone(),
                purpose: DirectoryPurpose::JournalOutput,
            },
            path: dir.path().canonicalize().unwrap(),
            expected_grant_revision: listed(state).grant_revision,
        },
    )
    .unwrap();
    let store = open_store(state).unwrap();
    let (initial, def) = state.plugins.active_platform(&id, &plugin.digest).unwrap();
    let def = def.journal.unwrap();
    let status = |selection: &Selection| {
        journal::slot_status(state, &store.0, &id, selection, &def, None).unwrap()
    };
    journal::configure(
        &store.0,
        &id,
        &initial,
        &def,
        JournalCadence::Hourly2,
        Some(JournalTargetKind::Provider),
        Some(target),
    )
    .unwrap();
    let review = status(&initial).send_review.unwrap();
    journal::authorize(state, &store.0, &id, &initial, &def, &review, (true, false)).unwrap();
    for minor in 1..=5 {
        let previous = plugin.digest;
        plugin = install(
            state,
            &rules.replace("version: 1.0.0", &format!("version: 1.{minor}.0")),
        )
        .await;
        assert_eq!(plugin.previous_digest.as_ref(), Some(&previous));
        let list = state.plugins.list().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].digest, plugin.digest);
        let current = status(&state.plugins.selection(&id).unwrap());
        assert!(current.send_authorized && current.excerpts && !current.diagnostics);
        assert_eq!(current.send_review.as_ref(), Some(&review));
        assert_eq!(current.cadence, JournalCadence::Hourly2);
        assert!(matches!(
            current.storage_mode,
            JournalStorageMode::CustomDirectory
        ));
        assert!(!status(&initial).send_authorized);
    }
    // Replacing a recipient invalidates the grant, including across a later upgrade.
    let other = register_receiver(state, "http://127.0.0.1:2".to_owned());
    let selected = state.plugins.selection(&id).unwrap();
    journal::configure(
        &store.0,
        &id,
        &selected,
        &def,
        JournalCadence::Daily,
        Some(JournalTargetKind::Provider),
        Some(other),
    )
    .unwrap();
    assert!(!status(&selected).send_authorized);
    let newer = install(state, &rules.replace("version: 1.0.0", "version: 1.6.0")).await;
    let selected = state.plugins.selection(&id).unwrap();
    assert!(!status(&selected).send_authorized);
    let next_review = status(&selected).send_review.unwrap();
    journal::authorize(
        state,
        &store.0,
        &id,
        &selected,
        &def,
        &next_review,
        (false, true),
    )
    .unwrap();
    let restored = change(state, &newer, StateAction::Rollback).await;
    assert_eq!(restored.digest, plugin.digest);
    assert!(!status(&state.plugins.selection(&id).unwrap()).send_authorized);
    assert_eq!(state.plugins.list().unwrap().len(), 1);
    change(state, &restored, StateAction::Remove).await;
    assert!(state.plugins.list().unwrap().is_empty());
}

#[tokio::test]
async fn listing_never_collects_or_republishes_disabled_deliverables() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let plugin = install(
        state,
        include_str!("../../../../../../sdk/plugins/examples/deliverables-hub/plugin.yaml"),
    )
    .await;
    let request = PlatformSlotQuery {
        plugin_id: plugin.manifest.id.clone(),
        digest: plugin.digest.clone(),
        slot_or_view_id: "deliverables_main".into(),
        context: None,
        cursor: None,
        filter: Fields::new(),
    };
    let count = || state.plugins.cache.lock().unwrap().deliverable_collections;
    assert!(listed(state).deliverables.is_none());
    assert_eq!(count(), 0);
    query_slot(state.clone(), request.clone()).await.unwrap();
    assert!(listed(state).deliverables.is_some());
    assert_eq!(count(), 1);
    query_slot(state.clone(), request.clone()).await.unwrap();
    deliverables::expire(state, &plugin.manifest.id);
    assert!(listed(state).deliverables.is_none());
    let (selection, def) = state
        .plugins
        .active_platform(&plugin.manifest.id, &plugin.digest)
        .unwrap();
    let revision = listed(state).grant_revision;
    let db = open_store(state).unwrap();
    let reader =
        deliverables::Reader::new(state, &db.0, &plugin.manifest.id, &selection, &revision);
    change(state, &plugin, StateAction::Disable).await;
    assert!(
        reader
            .query(&def.deliverables.unwrap(), &Default::default(), true)
            .is_err()
    );
    for _ in 0..2 {
        let item = listed(state);
        assert!(!item.enabled);
        assert!(item.deliverables.is_none());
        state.plugins.cache.lock().unwrap().deliverables.clear();
    }
    assert!(query_slot(state.clone(), request).await.is_err());
    assert_eq!(count(), 1);
}

#[tokio::test]
async fn deliverables_refresh_reads_new_native_receipts_and_reports_real_coverage() {
    use std::io::Write;
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let plugin = install(
        state,
        include_str!("../../../../../../sdk/plugins/examples/deliverables-hub/plugin.yaml"),
    )
    .await;
    let request = PlatformSlotQuery {
        plugin_id: plugin.manifest.id.clone(),
        digest: plugin.digest.clone(),
        slot_or_view_id: "deliverables_main".into(),
        context: None,
        cursor: None,
        filter: Fields::new(),
    };
    let initial = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(initial["deliverables"]["coverage"], "partial");
    let home = state.sessions.home();
    let project = home.join("project");
    std::fs::create_dir(&project).unwrap();
    directory::grant(
        state,
        DirectorySelection {
            request: DirectoryGrantRequest {
                save_snapshots: false,
                plugin_id: plugin.manifest.id.clone(),
                digest: plugin.digest.clone(),
                purpose: DirectoryPurpose::DeliverableProject,
            },
            path: project.clone(),
            expected_grant_revision: listed(state).grant_revision,
        },
    )
    .unwrap();
    let before = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(before["deliverables"]["coverage"], "complete", "{before}");
    assert_eq!(before["deliverables"]["writeCount"], 0);
    let path = project.join("report.md");
    std::fs::write(&path, "report").unwrap();
    let at = chrono::Utc::now().to_rfc3339();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(home.join(".claude/projects/fixture/fixture.jsonl"))
        .unwrap();
    for row in [
        serde_json::json!({"type":"assistant","sessionId":"activity-fixture","uuid":"a2","timestamp":at,"message":{"id":"r2","content":[{"type":"tool_use","name":"Write","id":"new","input":{"file_path":path}}]}}),
        serde_json::json!({"type":"user","sessionId":"activity-fixture","uuid":"u2","timestamp":at,"message":{"content":[{"type":"tool_result","tool_use_id":"new","is_error":false,"content":[{"type":"text","text":"File created successfully at: report.md"}]}]}}),
    ] {
        writeln!(file, "{row}").unwrap();
    }
    let refresh = |revision| {
        manage(
            State(state.clone()),
            Json(PlatformManageRequest {
                plugin_id: plugin.manifest.id.clone(),
                digest: plugin.digest.clone(),
                expected_grant_revision: revision,
                operation: PlatformManagement::RefreshDeliverables,
            }),
        )
    };
    assert!(refresh("stale".into()).await.is_err());
    assert!(state.sessions.project_catalog().unwrap().writes.is_empty());
    let Json(summary) = refresh(listed(state).grant_revision).await.unwrap();
    assert_eq!(summary["coverage"], "complete");
    let after = query_slot(state.clone(), request).await.unwrap();
    assert_eq!(after["deliverables"]["writeCount"], 1, "{after}");
    assert_eq!(after["deliverables"]["files"][0]["fileName"], "report.md");
}

pub(super) const JOURNAL: &str = r#"
manifest:
  manifestVersion: 1
  id: dev.local.test-journal
  publisher: dev.local
  version: 1.0.0
  displayName: Journal
  hostApi: "^1.0.0"
  runtime: {kind: declarative}
  capabilities: [ui.platform@1, activity.journal@1]
  requires: [host.activity-journal@1]
  permissions: [{kind: gateway.logs.read-all}]
platform:
  schemaVersion: 1
  journal: {defaultCadence: manual}
  views:
    notes: {title: Journal, kind: markdown-tree}
  slots:
    - {id: nav_notes, point: nav.home-sidebar, viewId: notes}
"#;

#[tokio::test]
async fn journal_preferences_and_two_runs_never_restore_a_revoked_directory() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    state.sessions.set_enabled("claude", false).unwrap();
    let plugin = install(state, JOURNAL).await;
    let plugin_id = &plugin.manifest.id;
    let dir = tempfile::tempdir().unwrap();
    for configure in [false, true] {
        directory::grant(
            state,
            DirectorySelection {
                request: DirectoryGrantRequest {
                    save_snapshots: false,
                    plugin_id: plugin_id.clone(),
                    digest: plugin.digest.clone(),
                    purpose: DirectoryPurpose::JournalOutput,
                },
                path: dir.path().canonicalize().unwrap(),
                expected_grant_revision: listed(state).grant_revision,
            },
        )
        .unwrap();
        assert_eq!(listed(state).directory_grants.len(), 1);
        change(state, &plugin, StateAction::Disable).await;
        change(state, &plugin, StateAction::Enable).await;
        assert!(listed(state).directory_grants.is_empty());
        if configure {
            let (selection, def) = state
                .plugins
                .active_platform(plugin_id, &plugin.digest)
                .unwrap();
            journal::configure(
                &open_store(state).unwrap().0,
                plugin_id,
                &selection,
                &def.journal.unwrap(),
                JournalCadence::Hourly2,
                None,
                None,
            )
            .unwrap();
            assert!(listed(state).directory_grants.is_empty());
        }
        let mut paths = BTreeSet::new();
        for _ in 0..2 {
            let result = journal::run_now(
                state.clone(),
                plugin_id.clone(),
                plugin.digest.clone(),
                Some(listed(state).grant_revision),
                None,
                false,
            )
            .await
            .unwrap();
            assert!(matches!(
                result.storage_mode,
                JournalStorageMode::AppDefault
            ));
            let path = journal::default_dir(state, plugin_id).join(&result.notes[0].relative_path);
            assert!(path.exists());
            paths.insert(path);
        }
        assert_eq!(paths.len(), 2);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}

pub(super) fn register_receiver(state: &AppState, endpoint: String) -> String {
    let id = format!("custom-{}", uuid::Uuid::new_v4());
    state
        .store
        .lock()
        .unwrap()
        .save_provider(local_agent_core::Provider {
            id: id.clone(),
            name: "Fixture".into(),
            vendor: "custom".into(),
            endpoint,
            protocol: "chat-completions".into(),
            model: "fixture".into(),
            configured: true,
            credential_ref: None,
            credential_label: None,
            models: vec!["fixture".into()],
            disabled_models: vec![],
            model_catalog: None,
            revision: 0,
            category: "cloud".into(),
        })
        .unwrap();
    id
}

#[tokio::test]
async fn revocation_while_a_local_receiver_is_waiting_records_delivery_without_publishing() {
    use axum::{Json, Router, routing::post};
    use std::{sync::Arc, time::Duration};
    use tokio::sync::{Notify, mpsc};
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut receiver) = mpsc::channel(2);
    let release = Arc::new(Notify::new());
    let pause = release.clone();
    let server = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<serde_json::Value>| async move {
            tx.send(body.to_string()).await.unwrap();
            pause.notified().await;
            Json(serde_json::json!({"choices":[{"message":{"content":"fixture output"}}]}))
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let id = register_receiver(state, endpoint);
    let plugin = install(state, &JOURNAL.replace("test-journal", "test-revocation")).await;
    let pid = &plugin.manifest.id;
    let (selection, def) = state.plugins.active_platform(pid, &plugin.digest).unwrap();
    let def = def.journal.unwrap();
    let db = open_store(state).unwrap();
    journal::configure(
        &db.0,
        pid,
        &selection,
        &def,
        JournalCadence::Manual,
        Some(JournalTargetKind::Provider),
        Some(id),
    )
    .unwrap();
    let run = || {
        journal::run_now(
            state.clone(),
            pid.clone(),
            plugin.digest.clone(),
            Some(listed(state).grant_revision),
            None,
            false,
        )
    };
    assert_eq!(run().await.unwrap_err().code, "permission_denied");
    assert!(receiver.try_recv().is_err());
    let review = journal::slot_status(state, &db.0, pid, &selection, &def, None)
        .unwrap()
        .send_review
        .unwrap();
    assert_eq!(
        journal::authorize(state, &db.0, pid, &selection, &def, "stale", (true, true))
            .unwrap_err()
            .code,
        "stale_snapshot"
    );
    journal::authorize(state, &db.0, pid, &selection, &def, &review, (false, false)).unwrap();
    let mut in_flight = tokio::spawn(run());
    let message = tokio::select! {
        result=&mut in_flight=>panic!("unexpected early completion: {result:?}"),
        received=tokio::time::timeout(Duration::from_secs(5),receiver.recv())=>received.unwrap().unwrap()
    };
    assert!(!message.contains("owned reply"));
    change(state, &plugin, StateAction::Disable).await;
    release.notify_one();
    assert!(in_flight.await.unwrap().is_err());
    assert_eq!(
        db.0.query_row("SELECT stage FROM ext_journal_runs", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "returned"
    );
    assert_eq!(
        db.0.query_row("SELECT COUNT(*) FROM ext_journal_notes", [], |r| r
            .get::<_, u32>(0))
            .unwrap(),
        0
    );
    assert!(!journal::default_dir(state, pid).exists());
    change(state, &plugin, StateAction::Enable).await;
    assert!(run().await.is_err());
    assert!(receiver.try_recv().is_err());
    task.abort();
}
