use super::*;
use crate::plugin_host::ReadonlyRuntime;
use local_agent_core::{
    providers::{ProviderManager, vault::MemoryVault},
    sessions::NativeSessions,
};
use std::sync::Mutex;

struct Fixture {
    state: AppState,
    root: tempfile::TempDir,
}

#[tokio::test]
async fn request_view_leases_survive_unrelated_changes_and_release_when_requests_stop() {
    let f = Fixture::new().await;
    let id = uuid::Uuid::new_v4().to_string();
    f.state
        .observation
        .sql_query(|history| {
            let now = chrono::Utc::now();
            let page = history.request_page(
                &local_agent_core::requests::Query::default(),
                now,
                serde_json::Value::Null,
                None,
            )?;
            history
                .begin_csv_export(&id, page["snapshot"].as_str().unwrap(), now)
                .map_err(|_| "fixture export failed")?;
            Ok(())
        })
        .unwrap();
    let mut composition = Composition {
        profile: Profile::Desktop,
        disabled_plugin_ids: vec!["builtin.projects".into()],
        opted_in_plugin_ids: vec![],
        removed_plugin_ids: vec![],
    };
    apply(&f.state, f.change(composition.clone())).unwrap();
    assert!(
        f.state
            .observation
            .cached_sql_query(|history| Ok(history
                .csv_export_report(&id, chrono::Utc::now())
                .is_ok()))
            .unwrap()
    );
    composition.disabled_plugin_ids = vec![
        "builtin.overview".into(),
        "builtin.projects".into(),
        "builtin.requests".into(),
    ];
    apply(&f.state, f.change(composition)).unwrap();
    assert!(
        f.state
            .observation
            .cached_sql_query(|history| Ok(history
                .csv_export_report(&id, chrono::Utc::now())
                .is_err()))
            .unwrap()
    );
}

#[tokio::test]
async fn business_removal_persists_and_owned_support_stops_without_revoking_unrelated_sources() {
    let f = Fixture::new().await;
    let disabled = vec![
        "builtin.agents".into(),
        "builtin.model-services".into(),
        "builtin.providers".into(),
        "builtin.workbench".into(),
    ];
    let mut change = f.change(Composition {
        profile: Profile::Desktop,
        disabled_plugin_ids: disabled,
        opted_in_plugin_ids: vec![],
        removed_plugin_ids: vec!["builtin.providers".into()],
    });
    change.expected_impact = Some(read(&f.state).unwrap().impact);
    let reply = apply(&f.state, change.clone()).unwrap();
    for id in [
        "builtin.providers",
        "builtin.agents",
        "builtin.model-services",
        "builtin.workbench",
    ] {
        assert!(!super::super::features::active(&f.state, id));
    }
    assert!(super::super::features::active(&f.state, "builtin.sessions"));
    assert!(f.state.sessions.source_active("codex"));
    assert!(
        reply
            .catalog
            .host
            .plugins
            .iter()
            .filter(|p| p
                .capabilities
                .iter()
                .any(|c| c.address.name == "account.source"))
            .all(|p| !p.runtime_active && p.resources.is_empty())
    );
    assert_eq!(apply(&f.state, change).unwrap().receipt, reply.receipt);
    let saved = f
        .state
        .store
        .lock()
        .unwrap()
        .builtin_composition(Profile::Desktop)
        .unwrap();
    assert_eq!(
        saved.composition.removed_plugin_ids,
        vec!["builtin.providers"]
    );
    let (restarted, _) = ReadonlyRuntime::compose(Profile::Desktop, &saved.composition).unwrap();
    assert!(
        !restarted
            .host
            .snapshot()
            .unwrap()
            .plugins
            .iter()
            .find(|p| p.id == "builtin.providers")
            .unwrap()
            .runtime_active
    );
    let restored = apply(&f.state, f.change(Composition::default())).unwrap();
    assert!(restored.catalog.composition.removed_plugin_ids.is_empty());
    assert!(super::super::features::active(
        &f.state,
        "builtin.providers"
    ));
}

#[tokio::test]
async fn business_dependencies_and_changed_impact_fail_before_any_mutation() {
    let f = Fixture::new().await;
    let before = read(&f.state).unwrap();
    let change = f.change(Composition {
        profile: Profile::Desktop,
        disabled_plugin_ids: vec!["builtin.providers".into()],
        opted_in_plugin_ids: vec![],
        removed_plugin_ids: vec![],
    });
    assert_eq!(
        apply(&f.state, change).unwrap_err().code,
        "dependency_missing"
    );
    let mut change = f.change(Composition::default());
    change.expected_impact = Some(ImpactContext {
        active_tasks: false,
        model_services: vec!["a service not present in the reviewed store".into()],
    });
    assert_eq!(apply(&f.state, change).unwrap_err().code, "stale_snapshot");
    assert_eq!(read(&f.state).unwrap(), before);
}

#[tokio::test]
async fn disabled_business_routes_are_rejected_but_receipts_and_cancellation_remain_available() {
    let f = Fixture::new().await;
    async fn listen(app: axum::Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, server)
    }
    let (base, management) = listen(crate::routes::management(f.state.clone())).await;
    let (gateway, gateway_server) = listen(crate::routes::gateway(f.state.clone())).await;
    let (lan, lan_server) = listen(crate::routes::lan(f.state.clone())).await;
    let client = reqwest::Client::new();
    let management_request = |method, path: &str| {
        client
            .request(method, format!("{base}{path}"))
            .header("host", f.state.host.as_str())
            .bearer_auth(f.state.token.as_str())
    };
    let unknown = "/api/providers/fixture-unknown";
    assert_eq!(
        management_request(reqwest::Method::GET, unknown)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    apply(
        &f.state,
        f.change(Composition {
            profile: Profile::Desktop,
            disabled_plugin_ids: vec![
                "builtin.agents".into(),
                "builtin.model-services".into(),
                "builtin.projects".into(),
                "builtin.providers".into(),
                "builtin.workbench".into(),
            ],
            opted_in_plugin_ids: vec![],
            removed_plugin_ids: vec!["builtin.projects".into()],
        }),
    )
    .unwrap();
    for path in [
        "/api/projects",
        "/api/projects/example",
        "/api/providers",
        "/api/provider-models",
        "/api/model-services/preview",
        "/api/workbench",
        unknown,
    ] {
        let response = management_request(reqwest::Method::GET, path)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 409, "{path}");
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap()["code"],
            "plugin_disabled"
        );
    }
    for url in [
        format!("{base}/capture/claude/fixture/v1/messages"),
        format!("{gateway}/gateway/fixture/v1/messages"),
        format!("{lan}/v1/messages"),
        format!("{lan}/v1/fixture-unknown"),
    ] {
        let response = client.get(url).send().await.unwrap();
        assert_eq!(response.status(), 409);
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap()["code"],
            "plugin_disabled"
        );
    }
    assert_eq!(
        client
            .get(format!("{base}{unknown}"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    for path in ["/api/builtin-plugins", "/api/sessions", "/api/iam/status"] {
        assert_eq!(
            management_request(reqwest::Method::GET, path)
                .send()
                .await
                .unwrap()
                .status(),
            200,
            "{path}"
        );
    }

    apply(
        &f.state,
        f.change(Composition {
            profile: Profile::Recovery,
            ..Composition::default()
        }),
    )
    .unwrap();
    let id = uuid::Uuid::new_v4();
    let export = format!("/api/request-exports/{id}");
    assert_eq!(
        management_request(reqwest::Method::GET, &export)
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    let cancellation = management_request(reqwest::Method::DELETE, &export)
        .send()
        .await
        .unwrap();
    assert_ne!(cancellation.status(), 409);
    assert_eq!(
        management_request(
            reqwest::Method::POST,
            "/api/provider-operations/preview/cancel"
        )
        .send()
        .await
        .unwrap()
        .status(),
        409
    );
    management.abort();
    gateway_server.abort();
    lan_server.abort();
}
impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let home = root.path().join("home");
        let data = root.path().join("data");
        std::fs::create_dir_all(&home).unwrap();
        let store = Store::open(&data).unwrap();
        let vault = Arc::new(MemoryVault::default());
        let helper = root.path().join("helper");
        std::fs::write(&helper, b"offline helper").unwrap();
        let providers = ProviderManager::new(home.clone(), &data, helper, vault.clone()).unwrap();
        let (readonly, plugins) =
            ReadonlyRuntime::compose(Profile::Desktop, &Composition::default()).unwrap();
        let sources = readonly.accounts.clone();
        let (gateway, _listener) = crate::gateway::Gateway::bind(&data).await.unwrap();
        let state = AppState {
            iam: Default::default(),
            workbench: None,
            provider_adapters: crate::provider_models::adapters::builtin(),
            provider_client: crate::state::provider_client().unwrap(),
            credentials: vault.clone(),
            plugins: Arc::new(crate::plugin_host::external::Manager::open(&data, vault).unwrap()),
            readonly: Arc::new(readonly),
            store_readers: crate::blocking::StoreReaders::new(&store).unwrap(),
            store: local_agent_core::StoreWriter::new(store),
            token: Arc::new("offline-composition".into()),
            host: Arc::new("127.0.0.1:9".into()),
            sessions: Arc::new(NativeSessions::with_source_plugins(
                home.clone(),
                &[],
                plugins,
            )),
            session_work: Arc::new(crate::sessions::work::SessionWork::default()),
            observation: Arc::new(
                crate::observation::Observation::new(&data, "127.0.0.1:9").unwrap(),
            ),
            listeners: Arc::new(Mutex::new(Default::default())),
            providers: Arc::new(Mutex::new(providers)),
            verification_capacity: Arc::new(tokio::sync::Semaphore::new(2)),
            query_capacity: crate::blocking::query_capacity(),
            billing: Arc::new(Mutex::new(crate::billing::Billing::with_sources(
                home, &data, sources,
            ))),
            gateway: Arc::new(gateway),
        };
        state.readonly.bind_resources(&state).unwrap();
        Self { state, root }
    }
    fn change(&self, composition: Composition) -> CompositionChange {
        let catalog = read(&self.state).unwrap();
        CompositionChange {
            expected_impact: None,
            operation_id: uuid::Uuid::new_v4().to_string(),
            store_id: catalog.store_id,
            expected_revision: catalog.revision,
            expected_generation: catalog.host.generation,
            composition,
        }
    }
}
#[test]
fn profiles_select_one_shared_graph_and_registration_never_grants_source_access() {
    for profile in [Profile::Desktop, Profile::Background, Profile::Recovery] {
        let (runtime, sources) = ReadonlyRuntime::compose(
            profile,
            &Composition {
                profile,
                disabled_plugin_ids: vec![],
                opted_in_plugin_ids: vec![],
                removed_plugin_ids: vec![],
            },
        )
        .unwrap();
        let root = tempfile::tempdir().unwrap();
        let sessions = NativeSessions::with_source_plugins(root.path().into(), &[], sources);
        assert!(Arc::ptr_eq(&runtime.host, &sessions.builtin_host()));
        let catalog = runtime.host.snapshot().unwrap();
        let conversations = catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == super::super::features::WORKBENCH)
            .expect("conversation plugin registered");
        assert!(conversations.opt_in && !conversations.runtime_active);
        assert!(
            conversations
                .requires
                .iter()
                .any(|dep| dep.instance == "builtin.sessions")
        );
        assert_eq!(
            sessions.source_active("codex"),
            profile != Profile::Recovery
        );
        assert_eq!(
            super::super::features::mounted(&runtime.host, "builtin.providers"),
            profile != Profile::Recovery
        );
        let iam = catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == local_agent_core::iam::PLUGIN_ID)
            .expect("IAM is registered in every profile");
        assert!(iam.opt_in && !iam.runtime_active);
        let memory = catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == crate::task_memory::PLUGIN)
            .expect("task memory is registered in every profile");
        assert!(memory.opt_in && !memory.runtime_active);
        assert!(memory.requires.iter().any(|dependency| {
            dependency.name == "business.feature" && dependency.instance == "builtin.sessions"
        }));
        let hermes = catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == "io.localagent.builtin.source.hermes")
            .expect("Hermes is registered in every profile");
        assert!(!hermes.opt_in);
        match profile {
            Profile::Desktop => {
                let projects = crate::projects::PLUGIN_ID;
                for plugin in &catalog.plugins {
                    let project_scope = plugin.id == projects
                        || plugin
                            .requires
                            .iter()
                            .any(|requirement| requirement.instance == projects);
                    assert_eq!(
                        plugin.runtime_active,
                        !project_scope
                            && plugin.id != iam.id
                            && plugin.id != memory.id
                            && plugin.id != conversations.id,
                        "{}",
                        plugin.id
                    );
                }
            }
            Profile::Background => {
                let collectors: Vec<_> = catalog
                    .plugins
                    .iter()
                    .filter(|plugin| {
                        plugin
                            .capabilities
                            .iter()
                            .any(|capability| capability.address.name == "collector")
                    })
                    .collect();
                assert!(!collectors.is_empty());
                assert!(collectors.iter().all(|plugin| !plugin.runtime_active));
            }
            Profile::Recovery => {
                assert!(catalog.plugins.iter().all(|plugin| !plugin.runtime_active))
            }
        }
        assert!(
            catalog
                .plugins
                .iter()
                .all(|plugin| plugin.resources.is_empty())
        );
        assert!(
            sessions
                .sources()
                .unwrap()
                .iter()
                .all(|source| !source.enabled)
        );
        assert_eq!(
            runtime.intake.acquire().is_some(),
            profile != Profile::Recovery
        );
    }
}

#[tokio::test]
async fn project_opt_in_does_not_drain_the_gateway_or_revoke_unrelated_leases() {
    let f = Fixture::new().await;
    let key = |name, instance| local_agent_core::plugin::CapabilityKey {
        name,
        version: 1,
        instance,
    };
    let provider_key = key("business.feature", "builtin.providers");
    let project_key = key("project.assets", "native");
    let provider = f.state.readonly.host.acquire(&provider_key).unwrap();
    assert!(f.state.readonly.host.acquire(&project_key).is_err());
    let gateway = f
        .state
        .readonly
        .intake
        .acquire_for(Some("gateway"))
        .unwrap();
    let enabled = Composition {
        opted_in_plugin_ids: vec![crate::projects::PLUGIN_ID.into()],
        ..Composition::default()
    };
    apply(&f.state, f.change(enabled)).unwrap();
    let old_project = f.state.readonly.host.acquire(&project_key).unwrap();
    apply(&f.state, f.change(Composition::default())).unwrap();
    assert!(
        old_project
            .publish(|| panic!("retired project published"))
            .is_err()
    );
    provider.publish(|| ()).unwrap();
    assert_eq!(
        f.state.readonly.host.acquire(&provider_key).unwrap().epoch,
        provider.epoch
    );
    drop(gateway);
}
#[tokio::test]
async fn source_disable_revokes_saved_and_memory_consent_and_replay_cannot_restore_it() {
    let f = Fixture::new().await;
    f.state
        .store
        .lock()
        .unwrap()
        .save_native_source("codex", true)
        .unwrap();
    f.state.sessions.set_enabled("codex", true).unwrap();
    let id = f
        .state
        .sessions
        .source_plugin_id("codex")
        .unwrap()
        .to_owned();
    let request = f.change(Composition {
        profile: Profile::Desktop,
        disabled_plugin_ids: vec![id],
        opted_in_plugin_ids: vec![],
        removed_plugin_ids: vec![],
    });
    let first = apply(&f.state, request.clone()).unwrap();
    assert!(!f.state.sessions.source_active("codex"));
    assert!(
        !f.state
            .sessions
            .sources()
            .unwrap()
            .iter()
            .find(|source| source.agent_id == "codex")
            .unwrap()
            .enabled
    );
    assert_eq!(
        f.state.store.lock().unwrap().native_sources().unwrap(),
        ["claude", "hermes", "opencode"]
    );
    let on = apply(&f.state, f.change(Composition::default())).unwrap();
    assert!(f.state.sessions.source_active("codex"));
    assert_eq!(
        f.state.store.lock().unwrap().native_sources().unwrap(),
        ["claude", "hermes", "opencode"]
    );
    assert_eq!(apply(&f.state, request).unwrap().receipt, first.receipt);
    assert_eq!(read(&f.state).unwrap().host, on.catalog.host);
    let store = Store::open(&f.root.path().join("data")).unwrap();
    assert_eq!(
        store
            .builtin_composition(Profile::Background)
            .unwrap()
            .composition,
        Composition::default()
    );
    assert_eq!(
        store.native_sources().unwrap(),
        ["claude", "hermes", "opencode"]
    );
}
#[tokio::test]
async fn rejected_dependency_and_stale_or_foreign_operations_preserve_generation_and_consent() {
    let f = Fixture::new().await;
    let before = read(&f.state).unwrap();
    let invalid = f.change(Composition {
        profile: Profile::Desktop,
        disabled_plugin_ids: vec!["builtin.sessions".into()],
        opted_in_plugin_ids: vec![],
        removed_plugin_ids: vec![],
    });
    assert_eq!(
        apply(&f.state, invalid).unwrap_err().code,
        "dependency_missing"
    );
    let mut request = f.change(Composition::default());
    request.expected_generation = uuid::Uuid::new_v4().to_string();
    assert_eq!(apply(&f.state, request).unwrap_err().code, "stale_snapshot");
    let mut request = f.change(Composition::default());
    request.store_id = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        apply(&f.state, request).unwrap_err().code,
        "operation_store_changed"
    );
    assert_eq!(read(&f.state).unwrap(), before);
    assert!(f.state.readonly.intake.acquire().is_some());
}
#[tokio::test]
async fn recovery_is_reversible_without_automatic_source_authorization_or_reference_cycles() {
    let f = Fixture::new().await;
    let sessions = Arc::downgrade(&f.state.sessions);
    let runtime = Arc::downgrade(&f.state.readonly);
    let desktop = read(&f.state).unwrap();
    apply(
        &f.state,
        f.change(Composition {
            profile: Profile::Recovery,
            disabled_plugin_ids: vec![],
            opted_in_plugin_ids: vec![],
            removed_plugin_ids: vec![],
        }),
    )
    .unwrap();
    assert!(f.state.readonly.intake.acquire().is_none());
    assert!(f.state.sessions.set_enabled("codex", true).is_err());
    let restored = apply(&f.state, f.change(Composition::default())).unwrap();
    let active_ids = |catalog: &CompositionCatalog| {
        catalog
            .host
            .plugins
            .iter()
            .filter(|plugin| plugin.runtime_active)
            .map(|plugin| plugin.id.clone())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(active_ids(&restored.catalog), active_ids(&desktop));
    assert!(f.state.sessions.source_active("codex"));
    assert!(
        f.state
            .sessions
            .sources()
            .unwrap()
            .iter()
            .all(|source| !source.enabled)
    );
    assert!(f.state.readonly.intake.acquire().is_some());
    drop(f);
    assert!(sessions.upgrade().is_none());
    assert!(runtime.upgrade().is_none());
}

#[test]
fn persisted_legacy_hermes_opt_in_composes_desktop_instead_of_recovery() {
    let hermes = "io.localagent.builtin.source.hermes";
    let (runtime, _) = ReadonlyRuntime::compose(
        Profile::Desktop,
        &Composition {
            profile: Profile::Desktop,
            disabled_plugin_ids: vec![],
            opted_in_plugin_ids: vec![hermes.into()],
            removed_plugin_ids: vec![],
        },
    )
    .expect("legacy persisted hermes opt-in must not force recovery mode");
    let catalog = runtime.host.snapshot().unwrap();
    assert!(
        catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == hermes)
            .unwrap()
            .runtime_active
    );
    assert!(super::super::features::mounted(
        &runtime.host,
        "builtin.providers"
    ));
    let (disabled_runtime, _) = ReadonlyRuntime::compose(
        Profile::Desktop,
        &Composition {
            profile: Profile::Desktop,
            disabled_plugin_ids: vec![hermes.into()],
            opted_in_plugin_ids: vec![hermes.into()],
            removed_plugin_ids: vec![],
        },
    )
    .expect("disabled still overrides legacy opt-in");
    assert!(
        !disabled_runtime
            .host
            .snapshot()
            .unwrap()
            .plugins
            .iter()
            .find(|plugin| plugin.id == hermes)
            .unwrap()
            .runtime_active
    );
    let err = ReadonlyRuntime::compose(
        Profile::Desktop,
        &Composition {
            profile: Profile::Desktop,
            disabled_plugin_ids: vec![],
            opted_in_plugin_ids: vec!["builtin.providers".into()],
            removed_plugin_ids: vec![],
        },
    )
    .err()
    .expect("non-opt-in plugins remain rejected");
    assert_eq!(err.code, "invalid_input");
}
