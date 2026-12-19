use super::Route;
use crate::{AppState, providers, runtime::Runtime};
use local_agent_core::{
    Provider,
    providers::{ConfigError, OpenCodeUpgrade, OpenCodeUpgradeEndpoint, ProviderManager, files},
};
use std::{path::Path, time::Duration};
use zeroize::Zeroizing;

mod legacy;
pub(super) use legacy::LegacyOpencode;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::verify_dynamic_upgrade;

fn legacy_directory(data: &Path) -> Option<std::path::PathBuf> {
    let directory = data
        .parent()?
        .join(local_agent_core::runtime::LEGACY_DESKTOP_ID);
    (directory != data).then_some(directory)
}

pub(crate) fn restore(state: &AppState, data: &Path) -> Result<(), ConfigError> {
    if let Some(directory) = legacy_directory(data) {
        legacy::restore(&state.gateway, &directory)?;
    }
    Ok(())
}

fn format_warning(result: &OpenCodeUpgrade) -> Option<String> {
    if result.unresolved == 0 {
        return None;
    }
    let files = result.referenced_override_files.join("、");
    if result.cleanable_legacy > 0 && !files.is_empty() {
        Some(format!(
            "发现 {} 个 OpenCode 旧网关分组，可核查其中 {} 个并预览归档。保留被 {} 引用的分组。",
            result.unresolved, result.cleanable_legacy, files
        ))
    } else if result.cleanable_legacy > 0 {
        Some(format!(
            "发现 {} 个 OpenCode 旧网关分组，可预览归档已停用的入口。",
            result.unresolved
        ))
    } else if !files.is_empty() {
        Some(format!(
            "发现 {} 个 OpenCode 旧网关分组，保留被 {} 引用的分组。",
            result.unresolved, files
        ))
    } else {
        Some(format!(
            "{} 个 OpenCode 旧网关连接尚未确认归属或等价路由。",
            result.unresolved
        ))
    }
}

// Only an unmounted, unknown loopback route on a free port may be
// archived. A failed credential check on a known route is never ownership.
pub(crate) fn detached(
    state: &AppState,
    store: &local_agent_core::Store,
    manager: &ProviderManager,
    port: u16,
    id: &str,
) -> Result<bool, ConfigError> {
    if port == 0
        || state
            .gateway
            .host
            .parse::<std::net::SocketAddr>()
            .map_err(|_| unavailable())?
            .port()
            == port
        || state
            .gateway
            .routes
            .lock()
            .map_err(|_| unavailable())?
            .contains_key(id)
        || store.dynamic_binding(id)?.is_some()
        || state
            .gateway
            .legacy_opencode
            .lock()
            .map_err(|_| unavailable())?
            .as_ref()
            .is_some_and(|m| m.binding_store(id).is_some())
    {
        return Ok(false);
    }
    let data = manager.data_directory().ok_or_else(unavailable)?;
    if let Some(dir) = legacy_directory(data)
        && (legacy_port(&dir)? == Some(port)
            || legacy_route(&dir, id)?.is_some()
            || local_agent_core::runtime::legacy_opencode_binding(&dir, id)?.is_some())
    {
        return Ok(false);
    }
    Ok(std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_ok())
}

pub(crate) fn refresh_warning(state: &AppState, manager: &mut ProviderManager) {
    let Some(data) = manager.data_directory().map(Path::to_path_buf) else {
        return;
    };
    let warning = match reconcile(state, manager, &data, || {
        providers::check_idle(state, "opencode")
    }) {
        Ok(result) => format_warning(&result),
        Err(e) => Some(e.message),
    };
    manager.set_opencode_upgrade_warning(warning);
}

pub(crate) async fn run(state: AppState, runtime: Runtime, data: std::path::PathBuf) {
    loop {
        let state = state.clone();
        let data = data.clone();
        let retry = crate::blocking::run(move || {
            let Ok(mut manager) = state.providers.lock() else {
                return true;
            };
            let (warning, retry) = match reconcile(&state, &manager, &data, || {
                providers::check_idle(&state, "opencode")
            }) {
                Ok(result) => {
                    let warning = format_warning(&result);
                    (warning, result.unresolved > 0)
                }
                Err(e) => (Some(e.message), true),
            };
            manager.set_opencode_upgrade_warning(warning);
            retry
        })
        .await
        .unwrap_or(true);
        if !retry {
            break;
        }
        tokio::select! {
            _ = runtime.stopped() => break,
            _ = tokio::time::sleep(Duration::from_secs(15)) => (),
        }
    }
}

fn reconcile(
    state: &AppState,
    manager: &ProviderManager,
    data: &Path,
    idle: impl FnMut() -> Result<(), ConfigError>,
) -> Result<OpenCodeUpgrade, ConfigError> {
    let port = state
        .gateway
        .host
        .parse::<std::net::SocketAddr>()
        .map_err(|_| ConfigError::new("gateway_unavailable", "无法核对已安装网关的本机地址"))?
        .port();
    let routes = state
        .gateway
        .routes
        .lock()
        .map_err(|_| ConfigError::new("busy", "暂时无法核对新版网关路由"))?
        .clone();
    // Serialize the capability check and writes with composition changes.
    let store = state
        .store
        .lock()
        .map_err(|_| ConfigError::new("busy", "暂时无法核对新版网关路由"))?;
    use crate::agent_adapters::connection::{Channel, admit, check_native};
    admit(state, Channel::Dynamic)?;
    check_native("opencode")?;
    if !crate::plugin_host::features::active(state, "builtin.agents") {
        return Err(ConfigError::new(
            "plugin_disabled",
            "Agent 网关已停用，恢复后将继续迁移 OpenCode 连接",
        ));
    }
    restore(state, data)?;
    let legacy = legacy_directory(data);
    manager.upgrade_opencode_routes(
        port,
        |group, old_port, id, key| {
            let original = |reference: &str| {
                Ok(key_matches(manager, reference, key).then(|| unchanged_binding(id)))
            };
            if let Some(route) = routes.get(id) {
                return if route.agent == "opencode" && !route.iam_client {
                    original(&route.local_credential_ref)
                } else {
                    Ok(None)
                };
            }
            if let Some(binding) = store.dynamic_binding(id)? {
                return if binding.agent_id == "opencode" {
                    original(&binding.credential_ref)
                } else {
                    Ok(None)
                };
            }
            if let Some((_, _, reference)) = state
                .gateway
                .legacy_opencode
                .lock()
                .map_err(|_| unavailable())?
                .as_ref()
                .and_then(|mounted| mounted.binding_store(id))
            {
                return original(&reference);
            }
            let Some(directory) = legacy.as_deref() else {
                return Ok(None);
            };
            if legacy_port(directory)? != Some(old_port) {
                return Ok(None);
            }
            if group_matches(group, &format!("dynamic-{id}"))
                && let Some(binding) =
                    local_agent_core::runtime::legacy_opencode_binding(directory, id)?
                && manager.is_opencode_user_config(&binding.scope)
                && key_matches(manager, &binding.credential_ref, key)
            {
                legacy::register(&state.gateway, directory, &binding)?;
                return Ok(Some(unchanged_binding(id)));
            }
            let Some(old) = legacy_route(directory, id)? else {
                return Ok(None);
            };
            if old.agent != "opencode"
                || old.iam_client
                || !group_matches(group, &old.provider.id)
                || !key_matches(manager, &old.local_credential_ref, key)
            {
                return Ok(None);
            }
            let mut matching: Vec<_> = routes
                .iter()
                .filter(|(_, route)| {
                    compatible(&old, route) && same_account(manager, &old.provider, &route.provider)
                })
                .collect();
            if matching
                .iter()
                .any(|(_, route)| legacy_kimi_messages(&old.provider, &route.provider))
            {
                matching.retain(|(_, route)| legacy_kimi_messages(&old.provider, &route.provider));
            }
            let [(new_id, new)] = matching.as_slice() else {
                return Ok(None);
            };
            let Ok(secret) = manager.secret(&new.local_credential_ref) else {
                return Ok(None);
            };
            let Ok(value) = std::str::from_utf8(&secret) else {
                return Ok(None);
            };
            Ok(Some(OpenCodeUpgradeEndpoint {
                route_id: new_id.to_string(),
                key: Some(Zeroizing::new(value.into())),
            }))
        },
        idle,
    )
}

#[cfg(test)]
pub(super) async fn verify_fixture(
    state: &AppState,
    client: &reqwest::Client,
    data: &Path,
    home: &Path,
    reference: &Provider,
) {
    use serde_json::{Value, json};

    let legacy = data
        .parent()
        .unwrap()
        .join(local_agent_core::runtime::LEGACY_DESKTOP_ID);
    let (old_gateway, old_listener) = super::Gateway::bind(&legacy).await.unwrap();
    let mut new = reference.clone();
    new.id = "custom-opencode-upgrade-new".into();
    new.protocol = "messages".into();
    new.endpoint = format!("{}/upgrade-fixture", new.endpoint.trim_end_matches('/'));
    let mut old = new.clone();
    old.id = "custom-opencode-upgrade-old".into();
    let (old_local, new_local, new_route, old_key) = {
        let manager = state.providers.lock().unwrap();
        let (old_local, _) = old_gateway.prepare(&manager, "opencode", &old).unwrap();
        let (new_local, new_route) = state.gateway.prepare(&manager, "opencode", &new).unwrap();
        let key = manager
            .secret(old_local.credential_ref.as_deref().unwrap())
            .unwrap();
        (old_local, new_local, new_route, key)
    };
    drop(old_listener);
    drop(old_gateway);

    let group = format!("local_agent_{}", &files::hash(old.id.as_bytes())[..16]);
    let path = home.join(".config/opencode/opencode.jsonc");
    let models = json!({ (old.model.clone()): { "name": old.model } });
    let before = json!({
        "model": format!("{group}/{}", old.model),
        "provider": { (group.clone()): {
            "npm": "@ai-sdk/anthropic", "models": models,
            "options": {"baseURL": format!("{}/v1", old_local.endpoint), "apiKey": std::str::from_utf8(&old_key).unwrap()}
        }}
    });
    files::atomic_write(&path, &serde_json::to_vec(&before).unwrap(), 0o600).unwrap();
    let result = {
        let manager = state.providers.lock().unwrap();
        reconcile(state, &manager, data, || Ok(())).unwrap()
    };
    assert_eq!((result.changed, result.unresolved), (1, 0));
    let after: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(before["model"], after["model"]);
    assert_eq!(
        before["provider"][&group]["models"],
        after["provider"][&group]["models"]
    );
    let options = &after["provider"][&group]["options"];
    assert_eq!(options["baseURL"], format!("{}/v1", new_local.endpoint));
    assert!(options["baseURL"].as_str().unwrap().contains(&new_route.id));
    let mut moved = after.clone();
    moved["provider"][&group]["options"]["baseURL"] = json!(format!(
        "http://127.0.0.1:{}/gateway/{}/v1",
        old_local
            .endpoint
            .parse::<url::Url>()
            .unwrap()
            .port()
            .unwrap(),
        new_route.id
    ));
    files::atomic_write(&path, &serde_json::to_vec(&moved).unwrap(), 0o600).unwrap();
    let result = {
        let manager = state.providers.lock().unwrap();
        reconcile(state, &manager, data, || Ok(())).unwrap()
    };
    assert_eq!((result.changed, result.unresolved), (1, 0));
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap(),
        after
    );

    let response = client
        .post(format!("{}/messages", options["baseURL"].as_str().unwrap()))
        .bearer_auth(options["apiKey"].as_str().unwrap())
        .json(&json!({"model":old.model,"messages":[{"role":"user","content":"request-private-sentinel"}],"max_tokens":16}))
        .send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap()["model"], old.model);
}

fn group_matches(group: &str, provider: &str) -> bool {
    group == format!("local_agent_{}", &files::hash(provider.as_bytes())[..16])
}

fn unchanged_binding(id: &str) -> OpenCodeUpgradeEndpoint {
    OpenCodeUpgradeEndpoint {
        route_id: id.into(),
        key: None,
    }
}

fn unavailable() -> ConfigError {
    ConfigError::new("busy", "暂时无法核对已迁移的 OpenCode 绑定")
}

fn legacy_port(directory: &Path) -> Result<Option<u16>, ConfigError> {
    let file = files::read(&directory.join("gateway/listener.json"))?;
    Ok(file
        .bytes
        .as_deref()
        .filter(|_| file.stamp.mode == 0o600)
        .and_then(|bytes| serde_json::from_slice(bytes).ok()))
}

fn legacy_route(directory: &Path, id: &str) -> Result<Option<Route>, ConfigError> {
    let route = files::read_protected(&directory.join(format!("gateway/route-{id}.json")))?;
    Ok(route
        .bytes
        .as_deref()
        .filter(|_| route.stamp.mode == 0o600)
        .and_then(|bytes| serde_json::from_slice(bytes).ok()))
}

fn key_matches(manager: &ProviderManager, reference: &str, presented: &str) -> bool {
    manager
        .secret(reference)
        .is_ok_and(|secret| secret_eq(&secret, presented.as_bytes()))
}

fn secret_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

fn same_account(manager: &ProviderManager, a: &Provider, b: &Provider) -> bool {
    match (&a.credential_ref, &b.credential_ref) {
        (Some(a), Some(b)) if a != b => manager
            .secret(a)
            .ok()
            .zip(manager.secret(b).ok())
            .is_some_and(|(a, b)| secret_eq(&a, &b)),
        (a, b) => a == b,
    }
}

fn compatible(old: &Route, new: &Route) -> bool {
    if new.agent != "opencode" || new.iam_client || old.provider.vendor != new.provider.vendor {
        return false;
    }
    let old_models = if old.models.is_empty() {
        std::slice::from_ref(&old.provider.model)
    } else {
        &old.models
    };
    let new_models = if new.models.is_empty() {
        std::slice::from_ref(&new.provider.model)
    } else {
        &new.models
    };
    old_models.iter().all(|model| new_models.contains(model))
        && ((old.provider.protocol == new.provider.protocol
            && old.provider.endpoint.trim_end_matches('/')
                == new.provider.endpoint.trim_end_matches('/'))
            || legacy_kimi_messages(&old.provider, &new.provider))
}

fn legacy_kimi_messages(old: &Provider, new: &Provider) -> bool {
    use local_agent_core::providers::{catalog::is_kimi_open_platform, validate_endpoint};
    if old.vendor != "kimi" || old.protocol != "chat-completions" || new.protocol != "messages" {
        return false;
    }
    let (Ok(old), Ok(new)) = (
        validate_endpoint(&old.endpoint),
        validate_endpoint(&new.endpoint),
    ) else {
        return false;
    };
    is_kimi_open_platform(&old)
        && is_kimi_open_platform(&new)
        && old.origin() == new.origin()
        && matches!(
            old.path().trim_end_matches('/'),
            "/v1" | "/v1/chat/completions"
        )
        && matches!(
            new.path().trim_end_matches('/'),
            "/anthropic" | "/anthropic/v1" | "/anthropic/v1/messages"
        )
}
