//! Resolve the selected gateway entry from the desktop's own service catalog.
//! Nothing supplied by the webview is a URL, model alias or credential.
use super::{Agent, Error, Workbench, claude_config, config, conflict, files, gateway};
use crate::{AppState, blocking};
use local_agent_core::{Provider, Store, observation::RouteEvidence, providers, routing};
use serde_json::{Value, json};

const CHANGED: &str = "网关入口、模型或接收方已变化，请重新核对并授权";
pub(super) const CLAUDE_ONLY: &str =
    "Claude Code 仅支持通过网关使用 Claude 模型。使用 DeepSeek 等其他模型时，请选择 OpenCode。";

#[derive(Clone, PartialEq)]
pub(super) struct Pin {
    pub(super) alias: String,
    pub(super) model: String,
    pub(super) origin: String,
    pub(super) key: String,
    binding: String,
    model_id: String,
    service_version: String,
    provider: String,
    revision: u64,
}

pub(super) fn origin(endpoint: &str) -> Option<String> {
    let u = reqwest::Url::parse(endpoint).ok()?;
    let host = u.host_str()?;
    let local = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    if !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || !(u.scheme() == "https" || local && u.scheme() == "http")
    {
        return None;
    }
    Some(u.origin().ascii_serialization())
}

fn supported(
    agent: Agent,
    model: &str,
    endpoint: &str,
    protocol: &str,
    authenticated: bool,
) -> bool {
    if model.is_empty()
        || model.len() > 160
        || !model
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_./:[]+".contains(&c))
    {
        return false;
    }
    if agent == Agent::Claude {
        return authenticated
            && model.starts_with("claude-")
            && model.len() > 7
            && protocol == "messages"
            && matches!(
                endpoint.trim_end_matches('/'),
                "https://api.anthropic.com" | "https://api.anthropic.com/v1"
            );
    }
    origin(endpoint).is_some()
}

impl Pin {
    pub(super) fn matches(&self, route: Option<&RouteEvidence>, provider: &Provider) -> bool {
        route.is_some_and(|r| {
            r.binding_id == self.binding
                && r.service.as_ref().is_some_and(|s| {
                    s.service_version_id == self.service_version
                        && s.model_id == self.model_id
                        && s.mode == "specified"
                        && s.requested_alias == self.alias
                        && s.upstream_account.is_none()
                        && s.nested_route.is_empty()
                })
        }) && self.provider == provider.id
            && self.revision == provider.revision
            && provider.model == self.model
            && origin(&provider.endpoint).as_ref() == Some(&self.origin)
    }
}

pub(super) struct Catalog {
    pub(super) group: Option<String>,
    pub(super) reference: Option<String>,
    endpoint: String,
    default: String,
    pins: Vec<Pin>,
}

impl Catalog {
    fn choices(&self) -> Value {
        Value::Array(self.pins.iter().map(|p|json!({"key":p.key,"model":p.model,"destination":p.origin,"selected":self.default==p.alias})).collect())
    }

    /// Select the exact client-side model before looking at a newly opened
    /// OpenCode location. The provider URL is verified separately at runtime.
    pub(super) fn opencode_model(&self, choice: Option<&str>) -> Result<String, Error> {
        let group = self.group.as_deref().ok_or_else(|| conflict(CHANGED))?;
        let entry = self.entry(choice, &self.default)?;
        Ok(format!("{group}/{}", entry.alias))
    }

    pub(super) fn resolve(
        &self,
        choice: Option<&str>,
        alias: &str,
        endpoint: &str,
    ) -> Result<Pin, Error> {
        if endpoint.trim_end_matches('/') != self.endpoint.trim_end_matches('/') {
            return Err(conflict(CHANGED));
        }
        self.entry(choice, alias).cloned()
    }

    fn entry(&self, choice: Option<&str>, alias: &str) -> Result<&Pin, Error> {
        self.pins
            .iter()
            .find(|p| match choice {
                Some(key) => p.key == key,
                None => p.alias == alias,
            })
            .ok_or_else(|| {
                conflict(if alias == routing::ALIAS && choice.is_none() {
                    "当前会话使用动态模型，无法固定接收方。请新建对话并明确选择一个网关模型。"
                } else {
                    CHANGED
                })
            })
    }
}

fn load(
    store: &Store,
    home: &std::path::Path,
    host: &str,
    agent: Agent,
) -> Result<Option<Catalog>, Error> {
    let changed = || conflict(CHANGED);
    let (group, endpoint, default, reference, models) = match agent {
        Agent::Claude => {
            let doc = claude_config::source(home).map_err(super::route_error)?;
            let model = claude_config::model(&doc).map_err(super::route_error)?;
            let Some(url) = doc["env"]["ANTHROPIC_BASE_URL"].as_str() else {
                return Ok(None);
            };
            if gateway::classify(Some(url), false, host) == gateway::Scope::External {
                return Ok(None);
            }
            let cfg = claude_config::load(&doc, home, model).map_err(super::route_error)?;
            if cfg.env.contains_key("ANTHROPIC_CUSTOM_HEADERS") {
                return Err(changed());
            }
            (
                None,
                url.to_string(),
                model.to_owned(),
                Some(cfg.credential.ok_or_else(changed)?),
                None,
            )
        }
        Agent::Opencode => {
            let doc = config::config(home).map_err(super::route_error)?;
            let Some((group, id)) = doc["model"].as_str().and_then(|m| m.split_once('/')) else {
                return Ok(None);
            };
            let p = &doc["provider"][group];
            let url = p["options"]["baseURL"]
                .as_str()
                .or_else(|| doc["providers"][group]["settings"]["baseURL"].as_str());
            if gateway::classify(url, group.starts_with("local_agent_"), host)
                == gateway::Scope::External
            {
                return Ok(None);
            }
            let models = p["models"]
                .as_object()
                .or_else(|| doc["providers"][group]["models"].as_object())
                .cloned();
            (
                Some(group.to_string()),
                url.ok_or_else(changed)?.to_string(),
                id.to_string(),
                None,
                models,
            )
        }
    };
    if gateway::classify(Some(&endpoint), true, host) != gateway::Scope::Current {
        return Err(conflict(
            "只允许当前 Worksha 网关，请先在 Agents 中核对连接",
        ));
    }
    let binding = endpoint
        .strip_prefix(&format!("http://{host}/gateway/"))
        .ok_or_else(changed)?
        .trim_end_matches('/');
    let binding = binding.strip_suffix("/v1").unwrap_or(binding);
    let b = store
        .dynamic_binding(binding)
        .map_err(|_| changed())?
        .ok_or_else(changed)?;
    let path = providers::config::path(home, agent.binary()).map_err(|_| changed())?;
    if b.agent_id != agent.binary()
        || path.to_str() != Some(&b.scope)
        || reference.as_ref().is_some_and(|r| r != &b.credential_ref)
    {
        return Err(changed());
    }
    let a = store
        .model_service_attachment(binding)
        .map_err(|_| changed())?
        .ok_or_else(|| conflict("请将 Agent 连接到支持指定模型的 Worksha 模型服务"))?;
    let service = store.model_service(&a.service_id).map_err(|_| changed())?;
    if a.is_single_alias() || a.installed.id != service.id {
        return Err(conflict("请先同步 Worksha 多模型目录，再选择指定模型"));
    }
    let mut pins = Vec::new();
    for m in &service.models {
        let alias = m.alias();
        let p = &m.provider;
        if m.child.is_some()
            || !a.accepts(&alias)
            || !a.installed.models.iter().any(|old| {
                old.id == m.id
                    && old.child.is_none()
                    && old.provider.id == p.id
                    && old.provider.model == p.model
                    && old.provider.endpoint == p.endpoint
            })
            || models.as_ref().is_some_and(|set| !set.contains_key(&alias))
            || service
                .routing_policy
                .candidate_exclusion(&m.id, &service.default_model_id)
                .is_some()
            || !supported(
                agent,
                &p.model,
                &p.endpoint,
                &p.protocol,
                p.credential_ref.is_some(),
            )
            || p.disabled_models.contains(&p.model)
        {
            continue;
        }
        let Some(origin) = origin(&p.endpoint) else {
            continue;
        };
        let key = files::hash(
            json!([
                b.id,
                b.generation,
                b.credential_ref,
                service.version_id,
                a.installed.version_id,
                alias,
                p.id,
                p.model,
                p.endpoint,
                p.revision
            ])
            .to_string()
            .as_bytes(),
        );
        pins.push(Pin {
            key,
            alias,
            origin,
            model: p.model.clone(),
            binding: b.id.clone(),
            model_id: m.id.clone(),
            service_version: service.version_id.clone(),
            provider: p.id.clone(),
            revision: p.revision,
        });
    }
    if pins.is_empty() {
        return Err(conflict(if agent == Agent::Claude {
            CLAUDE_ONLY
        } else {
            "没有可固定接收方的网关模型，请核对服务并同步目录"
        }));
    }
    Ok(Some(Catalog {
        group,
        reference,
        endpoint,
        default,
        pins,
    }))
}

pub(super) async fn catalog(
    state: &AppState,
    bench: &Workbench,
    agent: Agent,
) -> Result<Option<Catalog>, Error> {
    let home = bench.source_home.clone();
    let host = state.gateway.host.clone();
    let readers = state.store_readers.clone();
    let busy = || conflict("读取网关目录失败，请稍后重新核对");
    blocking::run(move || readers.read(busy, |s| load(s, &home, &host, agent)))
        .await
        .map_err(|_| busy())?
}

pub(super) async fn choices(
    state: &AppState,
    bench: &Workbench,
    agent: Agent,
) -> Result<Value, Error> {
    Ok(catalog(state, bench, agent)
        .await?
        .map_or_else(|| json!([]), |c| c.choices()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn official_claude_destination_is_exact_and_requires_credentials() {
        assert!(supported(
            Agent::Claude,
            "claude-sonnet-4-6",
            "https://api.anthropic.com",
            "messages",
            true
        ));
        for endpoint in [
            "https://api.anthropic.com.evil.invalid",
            "https://api.anthropic.com@bad.invalid",
            "https://api.deepseek.com/anthropic",
            "http://127.0.0.1:11434",
            "https://api.anthropic.com/?key=private",
        ] {
            assert!(!supported(
                Agent::Claude,
                "claude-test",
                endpoint,
                "messages",
                true
            ));
        }
        assert!(!supported(
            Agent::Claude,
            "deepseek-flash",
            "https://api.anthropic.com",
            "messages",
            true
        ));
        assert!(!supported(
            Agent::Claude,
            "claude-test",
            "https://api.anthropic.com",
            "messages",
            false
        ));
        assert!(supported(
            Agent::Opencode,
            "deepseek-flash",
            "https://api.deepseek.com/v1",
            "chat-completions",
            true
        ));
    }
    fn sample_pin() -> Pin {
        Pin {
            alias: "local-agent-model-cloud".into(),
            model: "deepseek-flash".into(),
            origin: "https://api.deepseek.com".into(),
            key: "current".into(),
            binding: "binding".into(),
            model_id: "cloud".into(),
            service_version: "v1".into(),
            provider: "provider".into(),
            revision: 4,
        }
    }

    #[test]
    fn choices_bind_the_endpoint_and_never_guess_a_dynamic_default() {
        let c = Catalog {
            group: Some("group".into()),
            reference: Some("private-ref".into()),
            endpoint: "http://127.0.0.1:9000/gateway/binding/v1".into(),
            default: routing::ALIAS.into(),
            pins: vec![sample_pin()],
        };
        assert_eq!(
            c.choices(),
            json!([{"key":"current","model":"deepseek-flash","destination":"https://api.deepseek.com","selected":false}])
        );
        assert_eq!(
            c.opencode_model(Some("current")).unwrap(),
            "group/local-agent-model-cloud"
        );
        assert!(c.opencode_model(Some("previous")).is_err());
        assert!(c.opencode_model(None).is_err());
        assert!(c.resolve(None, &c.default, &c.endpoint).is_err());
        assert!(
            c.resolve(Some("previous"), &c.default, &c.endpoint)
                .is_err()
        );
        assert!(
            c.resolve(Some("current"), &c.default, "https://example.org")
                .is_err()
        );
        assert!(c.resolve(Some("current"), &c.default, &c.endpoint).is_ok());
        assert!(c.resolve(None, &c.pins[0].alias, &c.endpoint).is_ok());
    }

    #[test]
    fn final_admission_rejects_changed_routes_and_providers() {
        let pin = sample_pin();
        let mut provider: Provider = serde_json::from_value(json!({
            "id":"provider", "name":"test", "model":pin.model, "protocol":"messages",
            "revision":4, "configured":true, "endpoint":"https://api.deepseek.com/v1"
        }))
        .unwrap();
        let mut evidence: RouteEvidence = serde_json::from_value(json!({
            "bindingId": "binding", "routeVersionId": "route", "providerRevision":4,
            "boundary":"test", "service":{
              "serviceId":"service", "serviceVersionId":"v1", "serviceName":"test",
              "modelId":"cloud", "modelName":"test", "requestedAlias":pin.alias,
              "mode":"specified", "capabilities":local_agent_core::model_services::Capabilities::default()
            }
        })).unwrap();
        assert!(pin.matches(Some(&evidence), &provider));
        assert!(!pin.matches(None, &provider));
        provider.revision += 1;
        assert!(!pin.matches(Some(&evidence), &provider));
        provider.revision -= 1;
        provider.endpoint = "https://api.deepseek.com.example.org".into();
        assert!(!pin.matches(Some(&evidence), &provider));
        provider.endpoint.clone_from(&pin.origin);
        evidence.service.as_mut().unwrap().mode = "automatic".into();
        assert!(!pin.matches(Some(&evidence), &provider));
        evidence.service.as_mut().unwrap().mode = "specified".into();
        evidence.service.as_mut().unwrap().service_version_id = "v2".into();
        assert!(!pin.matches(Some(&evidence), &provider));
    }

    #[test]
    fn claude_catalog_requires_current_host_scope_and_binding_credential() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let store = Store::open(&home).unwrap();
        let id = || uuid::Uuid::new_v4().to_string();
        let mut provider = store.providers().unwrap().remove(0);
        provider.endpoint = "https://api.anthropic.com".into();
        provider.protocol = "messages".into();
        provider.model = "claude-sonnet-4-6".into();
        provider.models = vec![provider.model.clone()];
        provider.disabled_models.clear();
        provider.credential_ref = Some(id());
        provider.configured = true;
        provider.model_catalog = None;
        store.save_provider(provider.clone()).unwrap();
        let model = id();
        let draft = json!({
            "id":id(), "revision":0, "name":"Fixture service", "defaultModelId":model,
            "models":[{"id":model,"name":"Fixture","providerId":provider.id,
                "model":provider.model, "capabilities":{"contextWindow":96000,
                "maxOutputTokens":4096, "tools":false,"thinking":false,"inputModalities":["text"]}}],
            "routingPolicy":{"enabled":true}
        });
        let service = store
            .save_model_service(serde_json::from_value(draft).unwrap())
            .unwrap();
        let path = providers::config::path(&home, "claude").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let reference = id();
        let (binding, _) = store
            .create_model_service_binding("claude", path.to_str().unwrap(), &reference, &service)
            .unwrap();
        let host = "127.0.0.1:9171";
        let helper = dirs::data_dir()
            .unwrap()
            .join("app.localagent.fixture/provider-configs/bin/credential-helper-test");
        let write = |reference: &str| {
            let doc = json!({
                "model":routing::ALIAS,
                "env":{"ANTHROPIC_BASE_URL":format!("http://{host}/gateway/{}",binding.id)},
                "apiKeyHelper":format!("'{}' --credential '{reference}'",helper.display())
            });
            fs::write(&path, doc.to_string()).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        };
        write(&reference);
        let catalog = load(&store, &home, host, Agent::Claude).unwrap().unwrap();
        assert_eq!(catalog.pins.len(), 1);
        assert_eq!(catalog.pins[0].model, provider.model);
        assert_eq!(catalog.pins[0].origin, provider.endpoint);
        assert!(load(&store, &home, "127.0.0.1:9172", Agent::Claude).is_err());
        write(&id());
        assert!(load(&store, &home, host, Agent::Claude).is_err());
    }

    #[test]
    fn display_only_valid_origins() {
        assert_eq!(
            origin("https://api.deepseek.com/v1/messages").as_deref(),
            Some("https://api.deepseek.com")
        );
        for url in [
            "http://external.invalid",
            "https://secret@www.test.com",
            "https://test.com?token=secret",
            "https://test.com/#secret",
        ] {
            assert_eq!(origin(url), None)
        }
    }
}
