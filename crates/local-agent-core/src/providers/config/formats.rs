use super::super::{ConfigError, fail, files, opencode_config};
use crate::{Provider, sessions::sanitize_label};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, Item, Table, value};

pub(in crate::providers) fn preserve_service_selection(
    agent: &str,
    before: Option<&[u8]>,
    after: &mut Vec<u8>,
    catalog: &crate::model_services::ServiceAttachment,
    previous_codex_group: Option<&str>,
) -> Result<(), ConfigError> {
    if agent == "codex" {
        return preserve_codex_service(before, after, catalog, previous_codex_group);
    }
    let Some(endpoint) = &catalog.previous_endpoint else {
        return Ok(());
    };
    let Some(before) = before else { return Ok(()) };
    if agent == "claude-desktop" {
        return Ok(());
    }
    if agent == "opencode" {
        return preserve_opencode_service(before, after, catalog, endpoint);
    }
    if agent == "hermes" {
        return super::super::hermes_config::preserve_service(before, after, catalog, endpoint);
    }
    let old: Value = serde_json::from_slice(before)
        .map_err(|_| ConfigError::new("invalid_config", "原模型服务配置无法读取"))?;
    let mut next: Value = serde_json::from_slice(after)
        .map_err(|_| ConfigError::new("invalid_config", "模型服务配置无法生成"))?;
    if agent == "claude"
        && let Some(alias) = old["model"].as_str().filter(|a| catalog.accepts(a))
    {
        next["model"] = json!(alias);
    }
    use zeroize::Zeroize;
    after.zeroize();
    *after = serde_json::to_vec_pretty(&next)
        .map_err(|_| ConfigError::new("invalid_config", "模型服务选择无法生成"))?;
    after.push(b'\n');
    Ok(())
}

fn preserve_opencode_service(
    before: &[u8],
    after: &mut Vec<u8>,
    catalog: &crate::model_services::ServiceAttachment,
    endpoint: &str,
) -> Result<(), ConfigError> {
    let old = opencode_config::parse(Some(before))?;
    let Some((old_group, old_alias)) = old["model"].as_str().and_then(|m| m.split_once('/')) else {
        return Ok(());
    };
    let (_, settings) = opencode_config::group_settings(&old, old_group);
    if settings["baseURL"].as_str() != Some(endpoint) {
        return fail("conflict", "原分组入口已改变，未覆盖模型选择");
    }
    opencode_config::update(after, |next| {
        let Some((new_group, _)) = next["model"].as_str().and_then(|m| m.split_once('/')) else {
            return fail("invalid_config", "新服务分组缺失");
        };
        let new_group = new_group.to_owned();
        let provider = next["provider"]
            .as_object_mut()
            .and_then(|p| p.remove(&new_group))
            .ok_or_else(|| ConfigError::new("invalid_config", "新服务目录缺失"))?;
        next["provider"][old_group] = provider;
        let alias = if catalog.accepts(old_alias) {
            old_alias
        } else {
            crate::routing::ALIAS
        };
        next["model"] = json!(format!("{old_group}/{alias}"));
        // Retain an independent small_model override while remapping catalog aliases.
        let small = match old["small_model"].as_str() {
            Some(value) if !value.starts_with(&format!("{old_group}/")) => value.to_owned(),
            Some(value)
                if value
                    .split_once('/')
                    .is_some_and(|(_, a)| catalog.accepts(a)) =>
            {
                value.to_owned()
            }
            _ => format!("{old_group}/{}", crate::routing::ALIAS),
        };
        next["small_model"] = json!(small);
        Ok(())
    })
}

fn preserve_codex_service(
    before: Option<&[u8]>,
    after: &mut Vec<u8>,
    catalog: &crate::model_services::ServiceAttachment,
    previous_group: Option<&str>,
) -> Result<(), ConfigError> {
    let Some(before) = before else { return Ok(()) };
    if catalog.previous_codex_endpoints.is_empty() && catalog.previous_endpoint.is_none() {
        return Ok(());
    }
    let old = parse_toml(Some(before))?;
    let providers = old.get("model_providers").and_then(Item::as_table);
    let active = old.get("model_provider").and_then(Item::as_str);
    let retained = catalog
        .previous_endpoint
        .iter()
        .chain(&catalog.previous_codex_endpoints)
        .find_map(|endpoint| {
            let providers = providers?;
            let matches = |id: &str, provider: &Item| {
                codex_managed_group(id)
                    && provider.get("base_url").and_then(Item::as_str) == Some(endpoint.as_str())
            };
            active
                .filter(|id| {
                    providers
                        .get(id)
                        .is_some_and(|provider| matches(id, provider))
                })
                .or_else(|| {
                    providers
                        .iter()
                        .find_map(|(id, provider)| matches(id, provider).then_some(id))
                })
        })
        .or_else(|| {
            previous_group.filter(|group| providers.is_none_or(|p| !p.contains_key(group)))
        });
    let Some(retained) = retained else {
        return Ok(());
    };
    let mut next = parse_toml(Some(after))?;
    let generated = next["model_provider"]
        .as_str()
        .ok_or_else(|| ConfigError::new("invalid_config", "新模型服务的 Codex 供应商缺失"))?
        .to_owned();
    if retained != generated {
        let providers = next["model_providers"]
            .as_table_mut()
            .ok_or_else(|| ConfigError::new("invalid_config", "新模型服务的 Codex 供应商缺失"))?;
        let entry = providers
            .remove(&generated)
            .ok_or_else(|| ConfigError::new("invalid_config", "新模型服务的 Codex 供应商缺失"))?;
        providers.insert(retained, entry);
        next["model_provider"] = value(retained);
    }
    if active == Some(retained)
        && let Some(alias) = old
            .get("model")
            .and_then(Item::as_str)
            .filter(|alias| catalog.accepts(alias))
    {
        next["model"] = value(alias);
    }
    *after = next.to_string().into_bytes();
    Ok(())
}

fn codex_managed_group(id: &str) -> bool {
    id.strip_prefix("local_agent_")
        .is_some_and(|digest| digest.len() == 24 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(in crate::providers) fn prune_codex_providers(
    path: &Path,
    after: &mut Vec<u8>,
    mut owns: impl FnMut(&str, &str, &Item) -> bool,
) -> Result<usize, ConfigError> {
    let mut document = parse_toml(Some(after))?;
    let active = document.get("model_provider").and_then(Item::as_str);
    let pinned: BTreeSet<_> = document
        .get("profiles")
        .and_then(Item::as_table_like)
        .into_iter()
        .flat_map(|profiles| profiles.iter())
        .filter_map(|(_, profile)| profile.get("model_provider").and_then(Item::as_str))
        .collect();
    let Some(providers) = document.get("model_providers").and_then(Item::as_table) else {
        return Ok(0);
    };
    let mut retired: Vec<_> = providers
        .iter()
        .filter(|(id, _)| codex_managed_group(id) && Some(*id) != active && !pinned.contains(id))
        .filter_map(|(id, provider)| {
            let (_, route) = provider
                .get("base_url")
                .and_then(Item::as_str)
                .and_then(super::super::local_gateway_endpoint)?;
            owns(id, &route, provider).then(|| id.to_owned())
        })
        .collect();
    if !retired.is_empty() {
        let Ok(profiles) = codex_profile_providers(path) else {
            return Ok(0);
        };
        retired.retain(|id| !profiles.contains(id));
    }
    if !retired.is_empty() {
        let providers = document["model_providers"].as_table_mut().unwrap();
        for id in &retired {
            providers.remove(id);
        }
        *after = document.to_string().into_bytes();
    }
    Ok(retired.len())
}

fn codex_profile_providers(path: &Path) -> Result<BTreeSet<String>, ConfigError> {
    let unreadable = || ConfigError::new("conflict", "无法核对 Codex 的配置 Profile");
    let dir = path.parent().ok_or_else(unreadable)?;
    let mut selected = BTreeSet::new();
    for entry in std::fs::read_dir(dir).map_err(|_| unreadable())? {
        let entry = entry.map_err(|_| unreadable())?;
        let filename = entry.file_name();
        let Some(name) = filename
            .to_str()
            .and_then(|name| name.strip_suffix(".config.toml"))
        else {
            continue;
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            continue;
        }
        let profile = parse_toml(files::read(&entry.path())?.bytes.as_deref())?;
        if let Some(id) = profile.get("model_provider").and_then(Item::as_str) {
            selected.insert(id.to_owned());
        }
        if let Some(providers) = profile.get("model_providers").and_then(Item::as_table_like) {
            selected.extend(providers.iter().map(|(id, _)| id.to_owned()));
        }
    }
    Ok(selected)
}

pub(in crate::providers) fn check_codex_provider_profiles(
    path: &Path,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
) -> Result<(), ConfigError> {
    let old = parse_toml(before)?;
    let next = parse_toml(after)?;
    let Some(previous) = old.get("model_providers").and_then(Item::as_table) else {
        return Ok(());
    };
    let current = next.get("model_providers").and_then(Item::as_table);
    let mut removed = previous
        .iter()
        .map(|(id, _)| id)
        .filter(|id| {
            codex_managed_group(id) && current.is_none_or(|providers| !providers.contains_key(id))
        })
        .peekable();
    if removed.peek().is_none() {
        return Ok(());
    }
    let referenced = codex_profile_providers(path)?;
    if removed.any(|id| referenced.contains(id)) {
        return fail(
            "conflict",
            "Codex 的 Profile 引用了待清理的供应商，请重新预览",
        );
    }
    Ok(())
}

fn claude_limits(settings: &mut Value, caps: &crate::model_services::Capabilities) {
    settings["env"]["CLAUDE_CODE_MAX_CONTEXT_TOKENS"] = json!(caps.context_window.to_string());
    settings["env"]["CLAUDE_CODE_MAX_OUTPUT_TOKENS"] = json!(caps.max_output_tokens.to_string());
}

pub(in crate::providers) fn claude_direct_limits(
    bytes: &mut Vec<u8>,
    source: &Provider,
) -> Result<(), ConfigError> {
    use crate::model_services::Capabilities;
    use zeroize::Zeroize;
    // The native renderer only sees the loopback URL and local alias.
    let caps = Capabilities::for_direct_route("claude", source);
    if caps == Capabilities::default() {
        return Ok(());
    }
    let mut settings: Value = serde_json::from_slice(bytes)
        .map_err(|_| ConfigError::new("invalid_config", "Claude Code 配置无法解析"))?;
    claude_limits(&mut settings, &caps);
    bytes.zeroize();
    *bytes = serde_json::to_vec_pretty(&settings)
        .map_err(|_| ConfigError::new("invalid_config", "无法生成 Claude Code 配置"))?;
    bytes.push(b'\n');
    Ok(())
}

pub(super) fn service_models(
    agent: &str,
    bytes: &mut Vec<u8>,
    provider: &Provider,
    catalog: &crate::model_services::ServiceAttachment,
) -> Result<(), ConfigError> {
    if agent == "codex" {
        return codex_models(bytes, provider);
    }
    if agent == "hermes" {
        return super::super::hermes_config::service_models(bytes, provider, catalog);
    }
    let entries = catalog.catalog();
    if agent == "opencode" {
        let group = super::super::desktop_clients::opencode_group(&provider.id);
        return opencode_config::update(bytes, |d| {
            d["provider"][&group]["name"] = json!(format!("Worksha · {}", catalog.installed.name));
            d["provider"][&group]["models"] = Value::Object(
                entries
                    .iter()
                    .map(|(id, name, caps)| (id.clone(), opencode_model(name, caps)))
                    .collect(),
            );
            Ok(())
        });
    }
    let mut d: Value = serde_json::from_slice(bytes)
        .map_err(|_| ConfigError::new("invalid_config", "模型服务目录配置无法解析"))?;
    if agent == "claude" {
        if let Some(allow) = d.get("availableModels") {
            let allow = allow
                .as_array()
                .ok_or_else(|| ConfigError::new("invalid_config", "availableModels 格式无效"))?;
            if entries
                .iter()
                .any(|(id, _, _)| !allow.iter().any(|a| a.as_str() == Some(id)))
            {
                return fail(
                    "unsupported",
                    "已有模型白名单未允许此服务目录，请先在 Claude Code 核对；不会扩大白名单",
                );
            }
        }
        let limits = catalog.installed.default_capabilities();
        claude_limits(&mut d, &limits);
        // Claude has one process limit. The gateway enforces each named model's window.
        d["modelPicker"] = json!({"replaceBuiltInOptions":true,"options":entries.iter().map(|(id,name,c)|json!({"model":id,"label":name,"description":format!("{} Token 上下文 · {} Token 输出 · 文本{} · 不启用思考 · 默认入口最多 {} Token",c.context_window,c.max_output_tokens,if c.tools {" / 标准工具"}else{""},limits.context_window)})).collect::<Vec<_>>()});
        d["env"]["ANTHROPIC_DEFAULT_MODEL"] = json!(crate::routing::ALIAS);
        for family in ["HAIKU", "SONNET", "OPUS", "FABLE"] {
            d["env"][format!("ANTHROPIC_DEFAULT_{family}_MODEL_NAME")] =
                json!(format!("{} · 默认", catalog.installed.name));
        }
    } else if agent == "claude-desktop" {
        d["inferenceModels"] = json!(
            entries
                .iter()
                .map(|(alias, label, _)| json!({
                    "name": crate::model_services::client_model_id(agent, alias),
                    "labelOverride": label
                }))
                .collect::<Vec<_>>()
        );
    } else {
        return fail("unsupported", "此 Agent 尚未支持模型服务目录");
    }
    use zeroize::Zeroize;
    bytes.zeroize();
    *bytes = serde_json::to_vec_pretty(&d)
        .map_err(|_| ConfigError::new("invalid_config", "模型服务目录无法生成"))?;
    bytes.push(b'\n');
    Ok(())
}

fn opencode_model(name: &str, caps: &crate::model_services::Capabilities) -> Value {
    json!({
        "name": name,
        "limit": {"context": caps.context_window, "output": caps.max_output_tokens},
        "tool_call": caps.tools,
        "reasoning": false,
        "attachment": false,
        "modalities": {"input": ["text"], "output": ["text"]},
        "options": {"thinking": {"type": "disabled"}}
    })
}

pub(in crate::providers) fn iam_client_model(
    agent: &str,
    bytes: &mut Vec<u8>,
    provider: &Provider,
    capabilities: &crate::model_services::Capabilities,
) -> Result<(), ConfigError> {
    capabilities.validate()?;
    if agent == "opencode" {
        let group = super::super::desktop_clients::opencode_group(&provider.id);
        return opencode_config::update(bytes, |config| {
            config["provider"][&group]["models"][&provider.model] =
                opencode_model(&provider.name, capabilities);
            Ok(())
        });
    }
    let mut settings: Value = serde_json::from_slice(bytes)
        .map_err(|_| ConfigError::new("invalid_config", "Claude Code 配置无法解析"))?;
    if settings.get("availableModels").is_some_and(|allow| {
        !allow.as_array().is_some_and(|values| {
            values
                .iter()
                .any(|value| value.as_str() == Some(provider.model.as_str()))
        })
    }) {
        return fail("unsupported", "已有模型白名单未允许此远端服务");
    }
    claude_limits(&mut settings, capabilities);
    settings["env"]["ANTHROPIC_DEFAULT_MODEL"] = json!(provider.model);
    settings["alwaysThinkingEnabled"] = json!(false);
    settings["modelPicker"] = json!({
        "replaceBuiltInOptions": true,
        "options": [{"model": provider.model, "label": provider.name}]
    });
    let updated = serde_json::to_vec_pretty(&settings)
        .map_err(|_| ConfigError::new("invalid_config", "成员服务配置无法生成"))?;
    use zeroize::Zeroize;
    bytes.zeroize();
    *bytes = updated;
    bytes.push(b'\n');
    Ok(())
}

pub fn codex_models(rendered: &mut Vec<u8>, provider: &Provider) -> Result<(), ConfigError> {
    let mut doc = parse_toml(Some(rendered))?;
    if doc.get("model_catalog_json").is_some() {
        return fail(
            "unsupported",
            "Codex 已配置本地模型目录，会覆盖供应商目录；请先在 Codex 核查该配置层，原文件未修改",
        );
    }
    let id = doc["model_provider"]
        .as_str()
        .ok_or_else(|| ConfigError::new("invalid_config", "Codex 供应商缺失"))?
        .to_owned();
    doc["model_providers"][&id]["model_catalog_url"] = value(format!(
        "{}/codex/models.json",
        provider.endpoint.trim_end_matches('/')
    ));
    // Cross-protocol routes expose standard functions, not OpenAI-hosted web tools.
    doc["web_search"] = value("disabled");
    doc["model_reasoning_effort"] = value("none");
    *rendered = doc.to_string().into_bytes();
    Ok(())
}

const CLAUDE_ENV: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "ANTHROPIC_CUSTOM_HEADERS",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_GATEWAY",
];
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeConfig {
    pub agent_id: String,
    pub path: String,
    pub state: String,
    pub revision: Option<String>,
    pub mode: String,
    pub endpoint: Option<String>,
    #[serde(skip)]
    pub catalog_endpoints: Vec<String>,
    pub model: Option<String>,
    pub provider_name: String,
    pub credential: String,
    pub error: Option<String>,
    pub warnings: Vec<String>,
}
pub fn path(home: &Path, agent: &str) -> Result<PathBuf, ConfigError> {
    match agent {
        "opencode" | "claude-desktop" => super::super::desktop_clients::path(home, agent),
        "hermes" => super::super::hermes_config::path(home),
        "claude" => Ok(home.join(".claude/settings.json")),
        "codex" => Ok(home.join(".codex/config.toml")),
        _ => fail("unsupported", "不支持此 Agent 的配置适配"),
    }
}
pub(crate) fn parse_json(bytes: Option<&[u8]>) -> Result<Value, ConfigError> {
    let value = match bytes {
        Some(b) => serde_json::from_slice(b).map_err(|_| {
            ConfigError::new(
                "invalid_config",
                "Claude settings.json 无法解析，保留原文件",
            )
        })?,
        None => json!({}),
    };
    if !value.is_object() || value.get("env").is_some_and(|e| !e.is_object()) {
        return fail(
            "invalid_config",
            "Claude 配置或 env 必须是对象，原文件未覆盖",
        );
    }
    if ["model", "apiKeyHelper"]
        .iter()
        .any(|k| value.get(k).is_some_and(|v| !v.is_string()))
    {
        return fail("invalid_config", "Claude 路由字段类型无效，原文件未覆盖");
    }
    Ok(value)
}
pub(crate) fn parse_toml(bytes: Option<&[u8]>) -> Result<DocumentMut, ConfigError> {
    let doc = std::str::from_utf8(bytes.unwrap_or_default())
        .ok()
        .and_then(|s| s.parse::<DocumentMut>().ok())
        .ok_or_else(|| {
            ConfigError::new("invalid_config", "Codex config.toml 无法解析，保留原文件")
        })?;
    if ["model", "model_provider", "profile", "openai_base_url"]
        .iter()
        .any(|k| doc.get(k).is_some_and(|v| !v.is_str()))
    {
        return fail("invalid_config", "Codex 路由字段类型无效，原文件未覆盖");
    }
    Ok(doc)
}
pub fn endpoint(raw: &str) -> Option<String> {
    let mut url = url::Url::parse(raw).ok()?;
    if !["http", "https"].contains(&url.scheme()) {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string().trim_end_matches('/').to_owned())
}
pub(crate) fn routing_endpoint(raw: &str) -> Result<String, ConfigError> {
    let url = url::Url::parse(raw).map_err(|_| {
        ConfigError::new("invalid_config", "连接 Endpoint 无法识别，实际路由待确认")
    })?;
    if !["http", "https"].contains(&url.scheme())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return fail(
            "invalid_config",
            "连接 Endpoint 包含不支持的协议、凭据或参数，实际路由待确认",
        );
    }
    endpoint(raw).ok_or_else(|| ConfigError::new("invalid_config", "连接 Endpoint 无法识别"))
}
pub fn inspect(home: &Path, agent: &str) -> NativeConfig {
    if ["opencode", "claude-desktop"].contains(&agent) {
        return super::super::desktop_clients::inspect(home, agent);
    }
    if agent == "hermes" {
        return super::super::hermes_config::inspect(home);
    }
    let location = path(home, agent).unwrap();
    let mut result=NativeConfig { agent_id:agent.into(),path:location.to_string_lossy().into(),state:"ready".into(),revision:None,
        mode:"native".into(),endpoint:None,catalog_endpoints:vec![],model:None,provider_name:"官方原生登录 · 登录状态由 Agent 管理".into(),credential:"未读取原生登录凭据".into(),error:None,
        warnings:vec!["仅展示当前用户级文件。项目、命令行、启动环境与组织策略可能覆盖；不代表运行中实例的实际路由。".into()] };
    let read = files::read(&location).and_then(|s| {
        if agent == "codex" { result.warnings.push("此配置由 Codex CLI 与 Codex 桌面端共用；切换与恢复影响两端，应用前必须退出两端。历史调用来源不会随配置修改。".into()); }
        result.revision = Some(s.stamp.digest.clone().unwrap_or_else(|| "absent".into()));
        if s.bytes.is_none() {
            result.state = "absent".into();
        }
        if agent == "claude" {
            let d = parse_json(s.bytes.as_deref())?;
            let env = &d["env"];
            result.endpoint = env["ANTHROPIC_BASE_URL"]
                .as_str()
                .map(routing_endpoint)
                .transpose()?;
            result.model = env["ANTHROPIC_MODEL"]
                .as_str()
                .or(d["model"].as_str())
                .map(|s| sanitize_label(s, 200));
            let has_key = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]
                .iter()
                .any(|k| env[k].as_str().is_some_and(|s| !s.is_empty()));
            let helper = d["apiKeyHelper"].as_str().is_some_and(|s| !s.is_empty());
            if has_key
                || helper
                || d["forceLoginMethod"].as_str() == Some("console")
                || result
                    .endpoint
                    .as_deref()
                    .is_some_and(|s| s != "https://api.anthropic.com")
            {
                result.mode = "api".into();
                result.provider_name = "文件中的 API / 网关配置".into();
                result.credential = if has_key {
                    "原配置中存在凭据 · 不展示"
                } else if helper {
                    "原配置中存在凭据助手 · 未执行"
                } else {
                    "需要在 Agent 中确认鉴权"
                }
                .into();
            }
            if [
                "CLAUDE_CODE_USE_BEDROCK",
                "CLAUDE_CODE_USE_VERTEX",
                "CLAUDE_CODE_USE_FOUNDRY",
                "CLAUDE_CODE_USE_GATEWAY",
            ]
            .iter()
            .any(|k| {
                env[k]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s != "0" && s != "false")
            }) {
                result.mode = "external".into();
                result.provider_name = "其他云平台 / 网关".into();
            }
        } else {
            let d = parse_toml(s.bytes.as_deref())?;
            let name = d
                .get("model_provider")
                .and_then(Item::as_str)
                .unwrap_or("openai");
            let provider = d.get("model_providers").and_then(|p| p.get(name));
            result.provider_name = sanitize_label(name, 100);
            result.endpoint = provider
                .and_then(|p| p.get("base_url"))
                .and_then(Item::as_str)
                .or(d.get("openai_base_url").and_then(Item::as_str))
                .map(routing_endpoint)
                .transpose()?;
            result.model = d
                .get("model")
                .and_then(Item::as_str)
                .map(|s| sanitize_label(s, 200));
            if name != "openai"
                || result
                    .endpoint
                    .as_deref()
                    .is_some_and(|s| s != "https://api.openai.com/v1")
            {
                result.mode = "api".into();
            }
            if d.get("profile").is_some() {
                result.warnings.push(
                    "存在默认 profile，切换预览将阻止覆盖；请先在 Codex 中确认实际配置层。".into(),
                );
            }
            if provider.is_some_and(|p| {
                ["auth", "env_key", "experimental_bearer_token"]
                    .iter()
                    .any(|k| p.get(k).is_some())
            }) {
                result.credential = "原配置包含凭据引用 / 助手 · 未执行".into();
                result.mode = "api".into();
            }
            if d.get("forced_login_method").and_then(Item::as_str) == Some("api") {
                result.mode = "api".into();
            }
            if d.get("profile").is_some() {
                result.mode = "profile".into();
            }
        }
        Ok(())
    });
    if let Err(e) = read {
        result.state = "unavailable".into();
        result.error = Some(e.message);
    }
    result
}

// Only routing fields are changed. Permissions, MCP, skills, hooks and unknown fields survive.
pub fn render(
    agent: &str,
    before: Option<&[u8]>,
    provider: Option<&Provider>,
    helper: &Path,
) -> Result<Vec<u8>, ConfigError> {
    if ["opencode", "claude-desktop"].contains(&agent) {
        return super::super::desktop_clients::render(agent, before, provider, helper);
    }
    if agent == "hermes" {
        return super::super::hermes_config::render(before, provider);
    }
    if agent == "claude" {
        let mut d = parse_json(before)?;
        if provider.is_none()
            && d.get("forceLoginMethod").and_then(Value::as_str) == Some("console")
        {
            return fail(
                "unsupported",
                "原配置限制为 Console/API 登录，本次不会移除登录限制",
            );
        }
        if provider.is_some()
            && ["forceLoginMethod", "forceLoginOrgUUID"]
                .iter()
                .any(|k| d.get(k).is_some())
        {
            return fail(
                "unsupported",
                "原配置要求原生登录，本次不会移除登录限制；请先在 Agent 中核查",
            );
        }
        if d.get("env").is_none() {
            d["env"] = json!({});
        }
        let default_model = d["env"]["ANTHROPIC_DEFAULT_MODEL"].as_str();
        let iam_model = default_model.filter(|model| {
            model
                .strip_prefix(crate::iam::member_gateway::MODEL_PREFIX)
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        });
        let own_service_picker = (default_model == Some(crate::routing::ALIAS)
            || iam_model.is_some())
            && d["env"]["ANTHROPIC_BASE_URL"]
                .as_str()
                .and_then(|url| url::Url::parse(url).ok())
                .is_some_and(|url| {
                    super::super::is_loopback_url(&url) && url.path().starts_with("/gateway/")
                })
            && d["modelPicker"]["replaceBuiltInOptions"] == true
            && d["modelPicker"]["options"]
                .as_array()
                .is_some_and(|entries| {
                    !entries.is_empty()
                        && entries.iter().all(|entry| {
                            entry["model"].as_str().is_some_and(|id| match iam_model {
                                Some(model) => id == model,
                                None => {
                                    id == crate::routing::ALIAS
                                        || id
                                            .strip_prefix("local-agent-model-")
                                            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
                                }
                            })
                        })
                });
        if own_service_picker {
            d.as_object_mut().unwrap().remove("modelPicker");
            if d["alwaysThinkingEnabled"] == false {
                d.as_object_mut().unwrap().remove("alwaysThinkingEnabled");
            }
        }
        let env = d["env"].as_object_mut().unwrap();
        if own_service_picker {
            for key in [
                "CLAUDE_CODE_MAX_CONTEXT_TOKENS",
                "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL_NAME",
                "ANTHROPIC_DEFAULT_SONNET_MODEL_NAME",
                "ANTHROPIC_DEFAULT_OPUS_MODEL_NAME",
                "ANTHROPIC_DEFAULT_FABLE_MODEL_NAME",
            ] {
                env.remove(key);
            }
        }
        for key in CLAUDE_ENV {
            env.remove(*key);
        }
        d.as_object_mut().unwrap().remove("apiKeyHelper");
        d.as_object_mut().unwrap().remove("model");
        if let Some(p) = provider {
            d["env"]["ANTHROPIC_BASE_URL"] = json!(p.endpoint);
            d["model"] = json!(p.model);
            if p.id.starts_with("dynamic-") && p.model == crate::routing::ALIAS {
                claude_limits(&mut d, &crate::model_services::Capabilities::default());
                d["alwaysThinkingEnabled"] = json!(false);
            }
            for key in [
                "ANTHROPIC_DEFAULT_HAIKU_MODEL",
                "ANTHROPIC_DEFAULT_SONNET_MODEL",
                "ANTHROPIC_DEFAULT_OPUS_MODEL",
                "ANTHROPIC_DEFAULT_FABLE_MODEL",
                "CLAUDE_CODE_SUBAGENT_MODEL",
            ] {
                d["env"][key] = json!(p.model);
            }
            // Empty overrides avoid leaking an inherited API credential to a new destination.
            for key in [
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_AUTH_TOKEN",
                "CLAUDE_CODE_OAUTH_TOKEN",
                "ANTHROPIC_CUSTOM_HEADERS",
            ] {
                d["env"][key] = json!("");
            }
            if let Some(reference) = &p.credential_ref {
                let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
                d["apiKeyHelper"] = json!(format!(
                    "{} --credential {}",
                    quote(&helper.to_string_lossy()),
                    quote(reference)
                ));
            }
        }
        let mut bytes = serde_json::to_vec_pretty(&d)
            .map_err(|_| ConfigError::new("invalid_config", "无法生成 Claude 配置"))?;
        bytes.push(b'\n');
        Ok(bytes)
    } else if agent == "codex" {
        let mut d = parse_toml(before)?;
        if d.get("profile").is_some() {
            return fail(
                "unsupported",
                "Codex 默认 profile 会覆盖用户级路由，请先在 Codex 中处理该配置层；原文件未修改",
            );
        }
        if d.get("model_providers").is_some_and(|p| !p.is_table()) {
            return fail(
                "unsupported",
                "暂不改写内联 model_providers，请先使用普通 TOML 表；原文件未修改",
            );
        }
        if provider.is_some()
            && d.get("forced_login_method").and_then(Item::as_str) == Some("chatgpt")
        {
            return fail("unsupported", "原配置限制为 ChatGPT 登录，不会移除该限制");
        }
        for key in ["openai_base_url", "review_model"] {
            d.remove(key);
        }
        if provider.is_none() {
            if d.get("forced_login_method").and_then(Item::as_str) == Some("api")
                || d.get("chatgpt_base_url").is_some()
            {
                return fail(
                    "unsupported",
                    "原配置限制了登录方式或原生登录端点，请先在 Codex 中核查；不会移除该限制",
                );
            }
            d.remove("model");
            if let Some(providers) = d.get_mut("model_providers").and_then(Item::as_table_mut) {
                providers.remove("openai");
            }
        }
        if let Some(p) = provider {
            let id = format!("local_agent_{}", &super::super::fingerprint(p)[..24]);
            if d.get("model_providers").is_none() {
                d["model_providers"] = Item::Table(Table::new());
            }
            let mut t = Table::new();
            t["name"] = value(&p.name);
            t["base_url"] = value(&p.endpoint);
            t["wire_api"] = value("responses");
            t["supports_websockets"] = value(false);
            if let Some(reference) = &p.credential_ref {
                let mut auth = Table::new();
                auth["command"] = value(helper.to_string_lossy().as_ref());
                let mut args = toml_edit::Array::new();
                args.push("--credential");
                args.push(reference.as_str());
                auth["args"] = value(args);
                auth["timeout_ms"] = value(5000);
                t["auth"] = Item::Table(auth);
            }
            d["model_providers"][&id] = Item::Table(t);
            d["model_provider"] = value(id);
            d["model"] = value(&p.model);
        } else {
            d["model_provider"] = value("openai");
        }
        Ok(d.to_string().into_bytes())
    } else {
        fail("unsupported", "不支持此 Agent")
    }
}
