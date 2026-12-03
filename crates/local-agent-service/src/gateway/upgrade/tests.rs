use super::{legacy_directory, reconcile, restore};
use crate::AppState;
use axum::{Router, routing::post};
use local_agent_core::{Provider, Store, StoreWriter, providers::files};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use zeroize::Zeroizing;

pub(in crate::gateway) async fn verify_dynamic_upgrade(
    state: &AppState,
    client: &reqwest::Client,
    data: &Path,
    home: &Path,
    reference: &Provider,
    seen: &Arc<Mutex<Vec<(String, Value)>>>,
) {
    use local_agent_core::plugin::builtin::{Composition, Profile};

    let directory = legacy_directory(data).unwrap();
    let old = Store::open(&directory).unwrap();
    let old_store_id = old.database_id().unwrap();
    let canonical = state.store.lock().unwrap().database_id().unwrap();
    assert_ne!(old_store_id, canonical);
    let (old_gateway, listener) = crate::gateway::Gateway::bind(&directory).await.unwrap();
    let config = home.join(".config/opencode/opencode.json");
    let overlay = config.with_extension("jsonc");
    let mut provider = reference.clone();
    provider.id = format!("custom-{}", uuid::Uuid::new_v4());
    provider.vendor = "custom".into();
    provider.protocol = "chat-completions".into();
    provider.model = "legacy-default-model".into();
    provider.models = vec!["legacy-selected-model".into()];
    provider.disabled_models.clear();
    provider.model_catalog = None;
    provider.revision = 0;
    old.save_provider(provider.clone()).unwrap();
    let default = uuid::Uuid::new_v4().to_string();
    let selected = uuid::Uuid::new_v4().to_string();
    let caps = json!({"contextWindow":200000,"maxOutputTokens":65536,"tools":true,"thinking":false,"inputModalities":["text"]});
    let service = old.save_model_service(serde_json::from_value(json!({
        "id":uuid::Uuid::new_v4().to_string(), "revision":0,"name":"Old OpenCode service","defaultModelId":default,
        "models":[{"id":default,"name":"Old default","providerId":provider.id,"model":provider.model,"capabilities":caps},
                  {"id":selected,"name":"Selected original","providerId":provider.id,"model":"legacy-selected-model","capabilities":caps}]
    })).unwrap()).unwrap();
    let model = format!("local-agent-model-{selected}");
    let token = "fixture-dynamic-upgrade-binding-key";
    let credential = state
        .providers
        .lock()
        .unwrap()
        .credential("Fixture", Zeroizing::new(token.into()))
        .unwrap();
    let scope = config.to_str().unwrap();
    let (binding, _) = old
        .create_model_service_binding("opencode", scope, &credential.credential_ref, &service)
        .unwrap();
    let unregistered = old
        .dynamic_create("opencode", scope, &credential.credential_ref, &provider)
        .unwrap();
    let current = state
        .store
        .lock()
        .unwrap()
        .dynamic_create("opencode", scope, &credential.credential_ref, reference)
        .unwrap();
    assert_ne!(binding.id, current.id);
    let group = format!(
        "local_agent_{}",
        &files::hash(format!("dynamic-{}", binding.id).as_bytes())[..16]
    );
    let selected_model = format!("{group}/{model}");
    let old_url = format!("http://{}/gateway/{}/v1", old_gateway.host, binding.id);
    let new_url = format!("http://{}/gateway/{}/v1", state.gateway.host, binding.id);
    let original = json!({"$schema":"https://opencode.ai/config.json", "model":selected_model, "provider":{(group.clone()):{
        "npm":"@ai-sdk/anthropic", "options":{"baseURL":old_url,"apiKey":token},
        "models":{(model.clone()):{"name":"Selected original","tool_call":true,"limit":{"context":200000,"output":4096}}}
    }}});
    let top = |url: &str| {
        format!(
            "// keep the user's route layer\n{}\n",
            json!({"provider":{(group.clone()):{"options":{"baseURL":url}}}})
        )
    };
    files::atomic_write(&config, &serde_json::to_vec(&original).unwrap(), 0o600).unwrap();
    files::atomic_write(&overlay, top(&old_url).as_bytes(), 0o600).unwrap();

    let old_state = AppState {
        store_readers: crate::blocking::StoreReaders::new(&old).unwrap(),
        store: StoreWriter::new(old),
        gateway: Arc::new(old_gateway),
        ..state.clone()
    };
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route(
                    "/gateway/{id}/{*path}",
                    post(crate::gateway::capture).get(crate::gateway::capture),
                )
                .with_state(old_state),
        )
        .with_graceful_shutdown(async {
            let _ = stopped.await;
        })
        .await
        .unwrap();
    });
    let user_message = json!({"role":"user","content":"upgrade-fixture-original-turn"});
    let send = |url: &str, messages| {
        client
            .post(format!("{url}/messages"))
            .header("x-opencode-session-id", "ses_upgrade_dynamic_fixture")
            .bearer_auth(token)
            .json(&json!({"model":model,"max_tokens":128,"messages":messages}))
    };
    let initial = send(&old_url, json!([user_message])).send().await.unwrap();
    let initial_status = initial.status();
    let initial_body = initial.text().await.unwrap();
    assert_eq!(initial_status, 200, "{initial_body}");
    assert!(initial_body.contains("response-private-sentinel"));
    let binary = std::env::var_os("LOCAL_AGENT_TEST_OPENCODE_BIN");
    let cli_session = if let Some(binary) = binary.as_deref() {
        Some(
            cli_turn(
                binary,
                home,
                &["--model", &selected_model],
                "upgrade-cli-original-turn",
            )
            .await,
        )
    } else {
        None
    };
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();

    let disabled = Composition {
        profile: Profile::Desktop,
        disabled_plugin_ids: vec![
            "builtin.agents".into(),
            "builtin.model-services".into(),
            "builtin.providers".into(),
        ],
        opted_in_plugin_ids: vec![],
        removed_plugin_ids: vec![],
    };
    let (readonly, _) =
        crate::plugin_host::ReadonlyRuntime::compose(Profile::Desktop, &disabled).unwrap();
    let disabled_state = AppState {
        readonly: Arc::new(readonly),
        ..state.clone()
    };
    let reconcile_with = |active: &AppState| {
        let manager = active.providers.lock().unwrap();
        reconcile(active, &manager, data, || Ok(()))
    };
    assert_eq!(
        reconcile_with(&disabled_state).unwrap_err().code,
        "plugin_disabled"
    );
    assert_eq!(std::fs::read_to_string(&overlay).unwrap(), top(&old_url));
    assert!(state.gateway.legacy_opencode.lock().unwrap().is_none());

    let result = reconcile_with(state).unwrap();
    assert_eq!((result.changed, result.unresolved), (1, 0));
    assert_eq!(std::fs::read_to_string(&overlay).unwrap(), top(&new_url));
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(config).unwrap()).unwrap(),
        original
    );
    // Reopen the saved mapping after releasing the in-memory mount.
    drop(state.gateway.legacy_opencode.lock().unwrap().take());
    restore(state, data).unwrap();
    let retry = reconcile_with(state).unwrap();
    assert_eq!((retry.changed, retry.unresolved), (0, 0));

    let continued = send(&new_url, json!([user_message, {"role":"assistant","content":"response-private-sentinel"}, {"role":"user","content":"upgrade-fixture-continuation"}])).send().await.unwrap();
    let continued_status = continued.status();
    let continued_body = continued.text().await.unwrap();
    assert_eq!(continued_status, 200, "{continued_body}");
    assert!(continued_body.contains("response-private-sentinel"));
    let incoming = seen
        .lock()
        .unwrap()
        .iter()
        .find(|(_, body)| {
            body["messages"]
                .to_string()
                .contains("upgrade-fixture-continuation")
        })
        .unwrap()
        .1
        .clone();
    assert_eq!(incoming["model"], "legacy-selected-model");
    assert!(
        incoming["messages"]
            .to_string()
            .contains("upgrade-fixture-original-turn")
    );
    if let (Some(binary), Some(session)) = (binary.as_deref(), cli_session) {
        let same = cli_turn(
            binary,
            home,
            &["--session", &session],
            "upgrade-cli-continuation",
        )
        .await;
        assert_eq!(same, session);
        let incoming = seen
            .lock()
            .unwrap()
            .iter()
            .find(|(_, body)| {
                body["messages"]
                    .to_string()
                    .contains("upgrade-cli-continuation")
            })
            .unwrap()
            .1
            .clone();
        assert_eq!(incoming["model"], "legacy-selected-model");
        assert!(
            incoming["messages"]
                .to_string()
                .contains("upgrade-cli-original-turn")
        );
        eprintln!(
            "OpenCode CLI resumed the same session and legacy model across two database identities"
        );
    }
    let url = format!(
        "http://{}/gateway/{}/v1",
        state.gateway.host, unregistered.id
    );
    let rejected = send(&url, json!([user_message])).send().await.unwrap();
    assert_eq!(rejected.status(), 401);
    let store = state.store.lock().unwrap();
    assert_eq!(store.database_id().unwrap(), canonical);
    assert!(store.dynamic_binding(&binding.id).unwrap().is_none());
    assert!(store.dynamic_binding(&current.id).unwrap().is_some());
}

async fn cli_turn(
    binary: &std::ffi::OsStr,
    home: &Path,
    selection: &[&str],
    prompt: &str,
) -> String {
    assert!(Path::new(binary).is_absolute());
    let project = home.join("upgrade-cli-project");
    std::fs::create_dir_all(&project).unwrap();
    let mut command = tokio::process::Command::new(binary);
    command
        .kill_on_drop(true)
        .current_dir(&project)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("OPENCODE_DISABLE_AUTOUPDATE", "1")
        .env("OPENCODE_DISABLE_MODELS_FETCH", "1")
        .env("OPENCODE_DISABLE_DEFAULT_PLUGINS", "1")
        .env("OPENCODE_DISABLE_LSP_DOWNLOAD", "1")
        .env("NO_PROXY", "127.0.0.1,localhost")
        .args(["run", "--pure", "--agent", "plan", "--format", "json"])
        .args(selection)
        .arg(prompt);
    let output = tokio::time::timeout(Duration::from_secs(30), command.output())
        .await
        .unwrap()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let events: Vec<Value> = stdout
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    assert!(
        !events.iter().any(|event| event["type"] == "error"),
        "{stdout}"
    );
    events
        .iter()
        .find(|event| {
            event["type"] == "text"
                && event["part"]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("response-private-sentinel"))
        })
        .and_then(|event| event["sessionID"].as_str())
        .unwrap_or_else(|| panic!("{stdout}"))
        .to_owned()
}
