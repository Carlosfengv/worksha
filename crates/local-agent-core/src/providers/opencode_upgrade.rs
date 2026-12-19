use super::{ConfigError, ProviderManager, files, local_gateway_endpoint, opencode_config};
use opencode_config::{DIALECTS, FILES, managed_group, managed_package};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

mod archive;
mod default_agent;
pub(super) use default_agent::DefaultAgentEdit;

struct Layer {
    path: PathBuf,
    snapshot: files::FileSnapshot,
    document: Value,
}

fn read_layers(home: &Path) -> Result<Vec<Layer>, ConfigError> {
    let directory = home.join(".config/opencode");
    FILES
        .into_iter()
        .map(|name| {
            let path = directory.join(name);
            let snapshot = files::read(&path)?;
            let document = opencode_config::parse(snapshot.bytes.as_deref()).map_err(|error| {
                ConfigError::new(&error.code, &format!("{name} · {}", error.message))
            })?;
            Ok(Layer {
                path,
                snapshot,
                document,
            })
        })
        .collect()
}

// A partial object inherits missing fields. A non-object at a higher layer
// replaces the old object, including any fields inside it.
fn effective<'a>(layers: &'a [Layer], path: &[&str]) -> Option<(usize, &'a Value)> {
    'layers: for (index, layer) in layers.iter().enumerate().rev() {
        let mut node = &layer.document;
        for field in path {
            let Some(value) = node.as_object()?.get(*field) else {
                continue 'layers;
            };
            node = value;
        }
        return Some((index, node));
    }
    None
}

struct ManagedRoute<'a> {
    providers: &'static str,
    settings: &'static str,
    group: &'a str,
    port: u16,
    id: String,
    url_layer: usize,
    key: Option<(usize, &'a str)>,
}

fn managed_routes(layers: &[Layer]) -> Vec<ManagedRoute<'_>> {
    DIALECTS
        .into_iter()
        .flat_map(|(providers, sdk, settings)| {
            let groups: BTreeSet<_> = layers
                .iter()
                .filter_map(|layer| layer.document[providers].as_object())
                .flat_map(|entries| entries.keys().map(String::as_str))
                .filter(|group| managed_group(group))
                .collect();
            groups.into_iter().filter_map(move |group| {
                if !managed_package(effective(layers, &[providers, group, sdk])?.1, sdk) {
                    return None;
                }
                let (url_layer, url) = effective(layers, &[providers, group, settings, "baseURL"])?;
                let (port, id) = local_gateway_endpoint(url.as_str()?)?;
                let key = effective(layers, &[providers, group, settings, "apiKey"])
                    .and_then(|(layer, value)| Some((layer, value.as_str()?)));
                Some(ManagedRoute {
                    providers,
                    settings,
                    group,
                    port,
                    id,
                    url_layer,
                    key,
                })
            })
        })
        .collect()
}

pub struct OpenCodeUpgradeEndpoint {
    pub route_id: String,
    pub key: Option<Zeroizing<String>>,
}

#[derive(Debug, Default)]
pub struct OpenCodeUpgrade {
    pub changed: usize,
    pub unresolved: usize,
    pub cleanable_legacy: usize,
    pub referenced_override_files: Vec<String>,
}

impl ProviderManager {
    pub fn data_directory(&self) -> Option<&Path> {
        self.directory.parent()
    }
    pub fn is_opencode_user_config(&self, scope: &str) -> bool {
        let directory = self.home.join(".config/opencode");
        Path::new(scope).parent() == Some(directory.as_path())
            && Path::new(scope)
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| FILES.contains(&name))
    }

    pub fn opencode_upgrade_warning(&self) -> Option<&str> {
        self.opencode_upgrade_warning.as_deref()
    }

    pub fn set_opencode_upgrade_warning(&mut self, warning: Option<String>) {
        self.opencode_upgrade_warning = warning;
    }

    /// Keep the provider, public model IDs and variants that OpenCode stores in
    /// its sessions. The callback must prove ownership and compatibility of the
    /// replacement before this code changes only transport settings.
    pub fn upgrade_opencode_routes(
        &self,
        port: u16,
        mut reconcile: impl FnMut(
            &str,
            u16,
            &str,
            &str,
        ) -> Result<Option<OpenCodeUpgradeEndpoint>, ConfigError>,
        mut idle: impl FnMut() -> Result<(), ConfigError>,
    ) -> Result<OpenCodeUpgrade, ConfigError> {
        let _guard = self.lock()?;
        let mut result = OpenCodeUpgrade::default();
        let layers = read_layers(&self.home)?;
        let mut edits: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut unresolved_groups = BTreeSet::new();
        for route in managed_routes(&layers) {
            let Some((key_layer, key)) = route.key else {
                result.unresolved += 1;
                unresolved_groups.insert(route.group);
                continue;
            };
            let Some(next) = reconcile(route.group, route.port, &route.id, key)? else {
                result.unresolved += 1;
                unresolved_groups.insert(route.group);
                continue;
            };
            if !uuid::Uuid::parse_str(&next.route_id)
                .is_ok_and(|id| id.to_string() == next.route_id)
            {
                return super::fail("invalid_route", "新版网关路由标识无法核对");
            }
            if route.port == port && route.id == next.route_id && next.key.is_none() {
                continue;
            }
            // If the key changes, write the URL and key together above both
            // contributing layers so no client sees half an endpoint change.
            let layer = if next.key.is_some() {
                route.url_layer.max(key_layer)
            } else {
                route.url_layer
            };
            edits.entry(layer).or_default().push((route, next));
            result.changed += 1;
        }
        if !unresolved_groups.is_empty() {
            let root = self.home.join(".config/opencode");
            let overrides = opencode_config::referenced_override_files(&root, &unresolved_groups);
            let overrides_verified = overrides.is_ok();
            let referenced = overrides.unwrap_or_default();
            let mut override_files = BTreeSet::new();
            for files in referenced.values() {
                for file in files {
                    override_files.insert(file.clone());
                }
            }
            result.referenced_override_files = override_files.into_iter().collect();
            let active =
                effective(&layers, &["model"]).and_then(|(_, v)| opencode_config::model_group(v));
            let small = effective(&layers, &["small_model"])
                .and_then(|(_, v)| opencode_config::model_group(v));
            for &group in &unresolved_groups {
                if active == Some(group)
                    || small == Some(group)
                    || referenced.contains_key(group)
                    || layers
                        .iter()
                        .any(|layer| opencode_config::explicitly_uses(&layer.document, group))
                {
                    continue;
                }
                let mut found = false;
                let mut all_legacy = true;
                for layer in &layers {
                    for (field, sdk, settings) in DIALECTS {
                        if let Some(value) = layer.document[field].get(group) {
                            found = true;
                            if !opencode_config::is_legacy_managed_service_group(
                                value, sdk, settings,
                            ) {
                                all_legacy = false;
                            }
                        }
                    }
                }
                if overrides_verified && found && all_legacy {
                    result.cleanable_legacy += 1;
                }
            }
        }
        if edits.is_empty() {
            return Ok(result);
        }
        let mut plans = Vec::new();
        for (layer, edits) in edits {
            let layer = &layers[layer];
            let after = opencode_config::edit(layer.snapshot.bytes.as_deref(), |doc| {
                for (route, next) in edits {
                    let options = &mut doc[route.providers][route.group][route.settings];
                    options["baseURL"] = json!(format!(
                        "http://127.0.0.1:{port}/gateway/{}/v1",
                        next.route_id
                    ));
                    if let Some(key) = next.key {
                        options["apiKey"] = json!(key.as_str());
                    }
                }
                Ok(())
            })?;
            plans.push((layer, Zeroizing::new(after)));
        }
        idle()?;
        for layer in &layers {
            if files::read(&layer.path)?.stamp != layer.snapshot.stamp {
                return super::fail("conflict", "OpenCode 配置层已变化，请重新核对");
            }
        }
        let backups = self.directory.join("opencode-upgrade-backups");
        files::private_dir(&backups)?;
        for (layer, _) in &plans {
            let context = format!(
                "{}-{}",
                layer.path.file_name().unwrap().to_string_lossy(),
                uuid::Uuid::new_v4()
            );
            let encrypted = self.seal_backup(layer.snapshot.bytes.as_deref().unwrap(), &context)?;
            files::atomic_write(&backups.join(format!("{context}.lac")), &encrypted, 0o600)?;
        }
        for (layer, next) in plans {
            idle()?;
            files::replace(&layer.path, &layer.snapshot.stamp, Some(&next), 0o600)?;
        }
        Ok(result)
    }
}

pub(crate) fn configured_route_ids(home: &Path, port: u16) -> Result<Vec<String>, ConfigError> {
    Ok(managed_routes(&read_layers(home)?)
        .into_iter()
        .filter(|route| route.port == port && route.key.is_some())
        .map(|route| route.id)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::vault;
    use std::sync::Arc;

    #[test]
    fn upgrade_edits_the_effective_layer_and_keeps_url_and_key_together() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let manager = ProviderManager::new(
            root.clone(),
            &root.join("data"),
            std::env::current_exe().unwrap(),
            Arc::new(vault::MemoryVault::default()),
        )
        .unwrap();
        let old_route = uuid::Uuid::new_v4().to_string();
        let new_route = uuid::Uuid::new_v4().to_string();
        let group = "local_agent_abc0123456789abc";
        let masked = "local_agent_abc0123456789abd";
        let directory = root.join(".config/opencode");
        let lower = directory.join("config.json");
        let url = directory.join("opencode.json");
        let key = directory.join("opencode.jsonc");
        let lower_bytes = serde_json::to_vec(&json!({"provider": {
            (group): {"npm":"@ai-sdk/anthropic", "models":{"old-choice":{"name":"Keep"}}},
            (masked): {"npm":"@ai-sdk/anthropic", "options":{"baseURL":format!("http://127.0.0.1:50001/gateway/{old_route}/v1"), "apiKey":"skip"}},
        }})).unwrap();
        let url_bytes = serde_json::to_vec(&json!({"provider": {
            (group): {"options":{"baseURL":format!("http://127.0.0.1:50001/gateway/{old_route}/v1"), "timeout":5000}},
        }})).unwrap();
        let key_doc = json!({"provider": {(group): {"options":{"apiKey":"old-fixture-key"}}, (masked): {"options":null}}});
        let key_bytes = format!(
            "// keep the top layer\n{}\n",
            serde_json::to_string_pretty(&key_doc).unwrap()
        );
        for (path, bytes) in [
            (&lower, lower_bytes.as_slice()),
            (&url, url_bytes.as_slice()),
            (&key, key_bytes.as_bytes()),
        ] {
            files::atomic_write(path, bytes, 0o600).unwrap();
        }
        assert_eq!(
            configured_route_ids(&root, 50001).unwrap(),
            vec![old_route.clone()]
        );
        let upgrade = manager
            .upgrade_opencode_routes(
                50002,
                |id, port, route, key| {
                    assert_eq!(
                        (id, port, route, key),
                        (group, 50001, old_route.as_str(), "old-fixture-key")
                    );
                    Ok(Some(OpenCodeUpgradeEndpoint {
                        route_id: new_route.clone(),
                        key: Some(Zeroizing::new("new-fixture-key".into())),
                    }))
                },
                || Ok(()),
            )
            .unwrap();
        assert_eq!((upgrade.changed, upgrade.unresolved), (1, 0));
        assert_eq!(
            configured_route_ids(&root, 50002).unwrap(),
            vec![new_route.clone()]
        );
        assert!(configured_route_ids(&root, 50001).unwrap().is_empty());
        assert_eq!(std::fs::read(&lower).unwrap(), lower_bytes);
        assert_eq!(std::fs::read(&url).unwrap(), url_bytes);
        let content = std::fs::read(key).unwrap();
        assert!(content.starts_with(b"// keep the top layer"));
        let mut expected = key_doc;
        expected["provider"][group]["options"] = json!({
            "baseURL":format!("http://127.0.0.1:50002/gateway/{new_route}/v1"), "apiKey":"new-fixture-key"
        });
        assert_eq!(opencode_config::parse(Some(&content)).unwrap(), expected);
    }

    #[test]
    fn upgrade_keeps_open_code_v1_and_v2_model_identity_and_encrypted_rollback() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let manager = ProviderManager::new(
            root.clone(),
            &root.join("data"),
            std::env::current_exe().unwrap(),
            Arc::new(vault::MemoryVault::default()),
        )
        .unwrap();
        let old_route = uuid::Uuid::new_v4().to_string();
        let new_route = uuid::Uuid::new_v4().to_string();
        let source = format!("http://127.0.0.1:50001/gateway/{old_route}/v1");
        let target = format!("http://127.0.0.1:50002/gateway/{new_route}/v1");
        let group = "local_agent_0123456789abcdef";
        let custom = "local_agent_0123456789abcdee";
        let selection =
            json!({"providerID":group,"model":"local-agent-model-original","variant":"high"});
        let models = json!({"local-agent-model-original":{"name":"Kimi","variants":{"high":{"reasoningEffort":"high"}}}});
        let path = root.join(".config/opencode/opencode.jsonc");
        let doc = json!({
            "model": selection,
            "enabled_providers": [group, custom],
            "provider": {
                (group): {"npm":"@ai-sdk/anthropic","options":{"baseURL":source,"apiKey":"old-fixture-key","timeout":8000},"models":models},
                (custom): {"npm":"@ai-sdk/anthropic","options":{"baseURL":source,"apiKey":"unknown-fixture-key"},"models":models}
            },
            "providers": { (group): {"package":"@ai-sdk/anthropic","settings":{"baseURL":source,"apiKey":"old-fixture-key"},"models":models} }
        });
        let original = format!(
            "// keep this user comment\n{}\n",
            serde_json::to_string_pretty(&doc).unwrap()
        );
        files::atomic_write(&path, original.as_bytes(), 0o600).unwrap();
        let resolve = |group_id: &str, port: u16, id: &str, key: &str| {
            if port == 50002 {
                assert_eq!(id, new_route);
                assert_eq!(key, "new-fixture-key");
                return Ok(Some(OpenCodeUpgradeEndpoint {
                    route_id: new_route.clone(),
                    key: None,
                }));
            }
            assert_eq!(port, 50001);
            assert_eq!(id, old_route);
            Ok(
                (group_id == group && key == "old-fixture-key").then(|| OpenCodeUpgradeEndpoint {
                    route_id: new_route.clone(),
                    key: Some(Zeroizing::new("new-fixture-key".to_owned())),
                }),
            )
        };
        assert_eq!(
            manager
                .upgrade_opencode_routes(50002, resolve, || {
                    super::super::fail("agent_busy", "OpenCode is in use")
                })
                .unwrap_err()
                .code,
            "agent_busy"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

        let result = manager
            .upgrade_opencode_routes(50002, resolve, || Ok(()))
            .unwrap();
        assert_eq!((result.changed, result.unresolved), (2, 1));
        let changed = std::fs::read(&path).unwrap();
        assert!(changed.starts_with(b"// keep this user comment"));
        let mut expected = doc;
        for (providers, settings) in [("provider", "options"), ("providers", "settings")] {
            expected[providers][group][settings]["baseURL"] = json!(target);
            expected[providers][group][settings]["apiKey"] = json!("new-fixture-key");
        }
        assert_eq!(opencode_config::parse(Some(&changed)).unwrap(), expected);
        let backup = std::fs::read_dir(manager.directory.join("opencode-upgrade-backups"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let protected = files::read(&backup).unwrap();
        let context = backup.file_stem().unwrap().to_str().unwrap();
        assert_eq!(protected.stamp.mode, 0o600);
        assert_eq!(
            manager
                .open_backup(&protected.bytes.unwrap(), context)
                .unwrap()
                .as_slice(),
            original.as_bytes()
        );
        let again = manager
            .upgrade_opencode_routes(50002, resolve, || panic!("nothing to write"))
            .unwrap();
        assert_eq!((again.changed, again.unresolved), (0, 1));
    }

    #[test]
    fn upgrade_reports_cleanable_legacy_and_referenced_override_files() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let manager = ProviderManager::new(
            root.clone(),
            &root.join("data"),
            std::env::current_exe().unwrap(),
            Arc::new(vault::MemoryVault::default()),
        )
        .unwrap();
        let directory = root.join(".config/opencode");
        let agents_dir = directory.join("agents");
        std::fs::create_dir_all(&agents_dir).unwrap();
        let active = "local_agent_25e1ab2655421658";
        let cleanable = "local_agent_6548d3e7dc08e0d6";
        let pinned = "local_agent_7bc2ccbab11fb57c";
        let active_route = uuid::Uuid::new_v4().to_string();
        std::fs::write(
            directory.join("opencode.json"),
            serde_json::to_vec(&json!({
                "model": format!("{active}/local-agent-default"),
                "provider": {
                    (active): {
                        "name": "Local Agent · Active",
                        "npm": "@ai-sdk/anthropic",
                        "options": {
                            "apiKey": "active-key",
                            "baseURL": format!("http://127.0.0.1:57413/gateway/{active_route}/v1")
                        },
                        "models": {"local-agent-default": {"name": "Active · 默认"}}
                    },
                    (cleanable): {
                        "name": "Local Agent · Old Unused",
                        "npm": "@ai-sdk/anthropic",
                        "options": {
                            "apiKey": "old-key-1",
                            "baseURL": format!("http://127.0.0.1:62464/gateway/{}/v1", uuid::Uuid::new_v4())
                        },
                        "models": {"local-agent-default": {"name": "Old · 默认"}}
                    },
                    (pinned): {
                        "name": "Local Agent · Old Chat",
                        "npm": "@ai-sdk/anthropic",
                        "options": {
                            "apiKey": "old-key-2",
                            "baseURL": format!("http://127.0.0.1:62464/gateway/{}/v1", uuid::Uuid::new_v4())
                        },
                        "models": {"local-agent-default": {"name": "Chat · 默认"}}
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            agents_dir.join("chat.md"),
            format!("---\nmodel: {pinned}/local-agent-default\n---\nhello\n"),
        )
        .unwrap();

        let result = manager
            .upgrade_opencode_routes(
                57413,
                |group, _, id, _| {
                    Ok(
                        (group == active && id == active_route).then(|| OpenCodeUpgradeEndpoint {
                            route_id: active_route.clone(),
                            key: None,
                        }),
                    )
                },
                || Ok(()),
            )
            .unwrap();
        assert_eq!(result.changed, 0);
        assert_eq!(result.unresolved, 2);
        assert_eq!(result.cleanable_legacy, 1);
        assert_eq!(result.referenced_override_files, vec!["agents/chat.md"]);
    }
}
