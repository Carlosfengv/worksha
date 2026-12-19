use super::{ConfigError, fail, files, local_gateway_endpoint};
use jsonc_parser::{
    JsonValue, ParseOptions,
    cst::{CstInputValue, CstObject, CstRootNode},
};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::Path,
};
use zeroize::Zeroize;

const JSONC: ParseOptions = ParseOptions {
    allow_comments: true,
    allow_trailing_commas: true,
    allow_loose_object_property_names: false,
    allow_missing_commas: false,
    allow_single_quoted_strings: false,
    allow_hexadecimal_numbers: false,
    allow_unary_plus_numbers: false,
    allow_bare_decimal_point_numbers: false,
    allow_non_finite_numbers: false,
    allow_extended_string_escapes: false,
};
const ENABLED: &str = "enabled_providers";
const DISABLED: &str = "disabled_providers";
const MODEL_OVERRIDES: [&str; 6] = ["agent", "agents", "mode", "modes", "command", "commands"];
const MAX_OVERRIDE_ENTRIES: usize = 512;
pub(super) const DIALECTS: [(&str, &str, &str); 2] = [
    ("provider", "npm", "options"),
    ("providers", "package", "settings"),
];
pub(super) const FILES: [&str; 3] = ["config.json", "opencode.json", "opencode.jsonc"];

pub(super) fn managed_group(name: &str) -> bool {
    name.strip_prefix("local_agent_")
        .is_some_and(|tail| tail.len() == 16 && tail.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(super) fn managed_package(value: &Value, field: &str) -> bool {
    value == "@ai-sdk/anthropic" || (field == "package" && value == "aisdk:@ai-sdk/anthropic")
}

pub(super) fn is_legacy_managed_service_group(value: &Value, sdk: &str, settings: &str) -> bool {
    let config = &value[settings];
    let has_gateway = config["baseURL"]
        .as_str()
        .and_then(local_gateway_endpoint)
        .is_some();
    let has_key = config["apiKey"].as_str().is_some_and(|k| !k.is_empty());
    // Previously installed groups keep their original label until the next confirmed write.
    let has_managed_name = value["name"].as_str().is_some_and(|name| {
        name.starts_with("Worksha · ")
            || name.ends_with(" · Worksha")
            || name.starts_with("Local Agent · ")
            || name.ends_with(" · Local Agent")
    });
    let has_managed_models = value["models"].as_object().is_some_and(|models| {
        !models.is_empty()
            && models.keys().all(|key| {
                key == crate::routing::ALIAS || crate::model_services::is_managed_model_alias(key)
            })
    });
    managed_package(&value[sdk], sdk)
        && has_gateway
        && has_key
        && has_managed_name
        && has_managed_models
}

fn invalid() -> ConfigError {
    ConfigError::new(
        "invalid_config",
        "OpenCode 配置不是有效的 JSON 或 JSONC 对象，保留原文件",
    )
}

fn json_value(value: JsonValue<'_>) -> Result<Value, ConfigError> {
    Ok(match value {
        JsonValue::String(value) => Value::String(value.into_owned()),
        JsonValue::Number(value) => Value::Number(value.parse().map_err(|_| invalid())?),
        JsonValue::Boolean(value) => Value::Bool(value),
        JsonValue::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| Ok((key.into_owned(), json_value(value)?)))
                .collect::<Result<_, ConfigError>>()?,
        ),
        JsonValue::Array(values) => Value::Array(
            values
                .into_iter()
                .map(json_value)
                .collect::<Result<_, _>>()?,
        ),
        JsonValue::Null => Value::Null,
    })
}

fn parse_jsonc(source: &str) -> Result<Value, ConfigError> {
    let value = jsonc_parser::parse_to_value(source, &JSONC)
        .map_err(|_| invalid())?
        .map(json_value)
        .transpose()?
        .ok_or_else(invalid)?;
    object(value)
}

fn object(value: Value) -> Result<Value, ConfigError> {
    if value.is_object() {
        Ok(value)
    } else {
        Err(invalid())
    }
}

fn source(bytes: &[u8]) -> Result<&str, ConfigError> {
    std::str::from_utf8(bytes).map_err(|_| invalid())
}

pub(super) fn parse(bytes: Option<&[u8]>) -> Result<Value, ConfigError> {
    let Some(bytes) = bytes else {
        return Ok(Value::Object(Map::new()));
    };
    match serde_json::from_slice(bytes) {
        Ok(value) => object(value),
        Err(_) => parse_jsonc(source(bytes)?.trim_start_matches('\u{feff}')),
    }
}

pub(super) fn edit(
    before: Option<&[u8]>,
    update: impl FnOnce(&mut Value) -> Result<(), ConfigError>,
) -> Result<Vec<u8>, ConfigError> {
    let mut next = match before.map(serde_json::from_slice::<Value>).transpose() {
        Ok(value) => object(value.unwrap_or_else(|| Value::Object(Map::new())))?,
        Err(_) => {
            let source = source(before.unwrap())?;
            let text = source.trim_start_matches('\u{feff}');
            let bom = &source[..source.len() - text.len()];
            let old = parse_jsonc(text)?;
            let mut next = old.clone();
            update(&mut next)?;
            let root = CstRootNode::parse(text, &JSONC).map_err(|_| invalid())?;
            let object = root.object_value().ok_or_else(invalid)?;
            patch(&object, old.as_object().unwrap(), next.as_object().unwrap());
            let rendered = root.to_string();
            if parse_jsonc(&rendered)? != next {
                return fail("invalid_config", "无法安全更新 OpenCode 配置，保留原文件");
            }
            return Ok(format!("{bom}{rendered}").into_bytes());
        }
    };
    update(&mut next)?;
    let mut bytes = serde_json::to_vec_pretty(&next).map_err(|_| invalid())?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(super) fn update(
    bytes: &mut Vec<u8>,
    update: impl FnOnce(&mut Value) -> Result<(), ConfigError>,
) -> Result<(), ConfigError> {
    let next = edit(Some(bytes), update)?;
    bytes.zeroize();
    *bytes = next;
    Ok(())
}

fn provider_list(document: &Value, field: &str) -> Result<Option<Vec<String>>, ConfigError> {
    document
        .get(field)
        .map(|value| {
            serde_json::from_value(value.clone()).map_err(|_| {
                ConfigError::new(
                    "invalid_config",
                    &format!("OpenCode {field} 必须是字符串列表"),
                )
            })
        })
        .transpose()
}

fn lower_configs(path: &Path) -> impl DoubleEndedIterator<Item = &'static str> {
    let end = FILES
        .iter()
        .position(|name| path.file_name().is_some_and(|file| file == *name))
        .unwrap_or_default();
    FILES[..end].iter().copied()
}

pub(super) fn provider_ids(document: &Value) -> BTreeSet<&str> {
    DIALECTS
        .iter()
        .filter_map(|(field, _, _)| document[*field].as_object())
        .flat_map(|providers| providers.keys().map(String::as_str))
        .collect()
}

pub(super) fn group_settings<'a>(document: &'a Value, group: &str) -> (&'a Value, &'a Value) {
    if let Some(provider) = document["providers"].get(group).filter(|p| p.is_object()) {
        (provider, &provider["settings"])
    } else {
        let provider = &document["provider"][group];
        (provider, &provider["options"])
    }
}

pub(super) fn model_group(value: &Value) -> Option<&str> {
    value.as_str()?.split_once('/').map(|(group, _)| group)
}

pub(super) fn explicitly_uses(document: &Value, group: &str) -> bool {
    MODEL_OVERRIDES
        .iter()
        .filter_map(|field| document[*field].as_object())
        .flat_map(|entries| entries.values())
        .any(|entry| model_group(&entry["model"]) == Some(group))
}

pub(super) fn referenced_override_files(
    root: &Path,
    groups: &BTreeSet<&str>,
) -> Result<BTreeMap<String, Vec<String>>, ConfigError> {
    let unreadable = || ConfigError::new("conflict", "无法核对 OpenCode 的模型覆盖文件");
    let mut pending: Vec<_> = MODEL_OVERRIDES
        .iter()
        .map(|directory| root.join(directory))
        .collect();
    let mut referenced: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut seen = 0;
    while let Some(directory) = pending.pop() {
        files::checked_path(&directory).map_err(|_| unreadable())?;
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Err(unreadable()),
        };
        for entry in entries {
            let entry = entry.map_err(|_| unreadable())?;
            let kind = entry.file_type().map_err(|_| unreadable())?;
            seen += 1;
            if seen > MAX_OVERRIDE_ENTRIES || kind.is_symlink() {
                return Err(unreadable());
            }
            if kind.is_dir() {
                pending.push(entry.path());
                continue;
            }
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "md") {
                continue;
            }
            let file = files::read(&path).map_err(|_| unreadable())?;
            let Some(bytes) = file.bytes else { continue };
            let text = source(&bytes).map_err(|_| unreadable())?;
            let mut lines = text.trim_start_matches('\u{feff}').lines();
            if lines.next().is_none_or(|line| line.trim() != "---") {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            // A delimiter inside a YAML block scalar does not end the metadata.
            for line in lines.map(str::trim_end).take_while(|line| *line != "---") {
                // Encoded characters and line continuations can hide provider IDs.
                if line.ends_with('\\')
                    || ["\\x", "\\u", "\\U"]
                        .into_iter()
                        .any(|escape| line.contains(escape))
                {
                    return Err(unreadable());
                }
                // A quoted value can escape the model separator.
                for &group in groups {
                    if line.contains(group) {
                        referenced
                            .entry(group.to_owned())
                            .or_default()
                            .insert(relative.clone());
                    }
                }
            }
        }
    }
    Ok(referenced
        .into_iter()
        .map(|(group, files)| (group, files.into_iter().collect()))
        .collect())
}

fn referenced_file_groups<'a>(
    path: &Path,
    groups: &BTreeSet<&'a str>,
) -> Result<BTreeSet<&'a str>, ConfigError> {
    let unreadable = || ConfigError::new("conflict", "无法核对 OpenCode 的模型覆盖文件");
    let root = path.parent().ok_or_else(unreadable)?;
    let map = referenced_override_files(root, groups)?;
    Ok(groups
        .iter()
        .copied()
        .filter(|group| map.contains_key(*group))
        .collect())
}

fn removed_groups<'a>(before: &'a Value, after: &Value) -> BTreeSet<&'a str> {
    let remaining = provider_ids(after);
    provider_ids(before)
        .into_iter()
        .filter(|group| !remaining.contains(group))
        .collect()
}

pub(super) fn prune_routes(
    path: &Path,
    before: Option<&[u8]>,
    after: &mut Vec<u8>,
    mut owns: impl FnMut(&str, &str, &str) -> bool,
) -> Result<usize, ConfigError> {
    let old = parse(before)?;
    let next = parse(Some(after))?;
    let active = model_group(&next["model"]).ok_or_else(invalid)?;
    let small = model_group(&next["small_model"]);
    let mut is_owned = |value: &Value, group, sdk, settings: &str| {
        let settings = &value[settings];
        matches!(
            (settings["baseURL"].as_str().and_then(local_gateway_endpoint), settings["apiKey"].as_str()),
            (Some((_, id)), Some(key)) if managed_package(&value[sdk], sdk)
                && owns(group, &id, key)
        )
    };
    // A native v2 definition takes precedence over the route written in v1 format.
    let replace_native = if let Some(value) = old["providers"].get(active) {
        if !is_owned(value, active, "package", "settings") {
            return fail("conflict", "OpenCode 已有同名供应商，无法确认归属");
        }
        true
    } else {
        false
    };
    let mut retired = BTreeSet::new();
    for group in provider_ids(&old) {
        if !managed_group(group)
            || group == active
            || small == Some(group)
            || explicitly_uses(&next, group)
        {
            continue;
        }
        let definitions = DIALECTS.into_iter().filter_map(|(field, sdk, settings)| {
            old[field].get(group).map(|value| (value, sdk, settings))
        });
        // A generated-looking label does not prove ownership. Unmatched
        // groups use a separate reversible archive preview, never normal sync.
        if definitions
            .into_iter()
            .all(|(value, sdk, settings)| is_owned(value, group, sdk, settings))
        {
            retired.insert(group);
        }
    }
    if retired.is_empty() && !replace_native {
        return Ok(0);
    }
    if !retired.is_empty() {
        for file in lower_configs(path) {
            let layer = parse(files::read(&path.with_file_name(file))?.bytes.as_deref())?;
            let defined = provider_ids(&layer);
            retired.retain(|group| !defined.contains(group) && !explicitly_uses(&layer, group));
        }
    }
    if !retired.is_empty() {
        match referenced_file_groups(path, &retired) {
            Ok(referenced) => retired.retain(|group| !referenced.contains(group)),
            Err(_) => retired.clear(),
        }
    }
    if !retired.is_empty() || replace_native {
        update(after, |document| {
            for (field, _, _) in DIALECTS {
                if let Some(providers) = document.get_mut(field).and_then(Value::as_object_mut) {
                    providers.retain(|group, _| !retired.contains(group.as_str()));
                }
            }
            if replace_native {
                document["providers"]
                    .as_object_mut()
                    .unwrap()
                    .remove(active);
            }
            Ok(())
        })?;
    }
    Ok(retired.len())
}

fn route_allowlist(
    path: &Path,
    target: &Value,
    next: &Value,
) -> Result<Option<Value>, ConfigError> {
    let group = model_group(&next["model"]).ok_or_else(invalid)?;
    let removed = removed_groups(target, next);
    let replaces_native =
        target["providers"].get(group).is_some() && next["providers"].get(group).is_none();
    let mut enabled = provider_list(target, ENABLED)?;
    let mut disabled = provider_list(target, DISABLED)?;
    // OpenCode merges user configs in ascending priority. These lists replace
    // lower-priority values, so look up each field independently.
    for file in lower_configs(path).rev() {
        if !replaces_native && removed.is_empty() && enabled.is_some() && disabled.is_some() {
            break;
        }
        let snapshot = files::read(&path.with_file_name(file))?;
        let lower = parse(snapshot.bytes.as_deref())?;
        if replaces_native || !removed.is_empty() {
            let defined = provider_ids(&lower);
            if replaces_native && defined.contains(group) {
                return fail("conflict", "OpenCode 的低优先级配置也定义了当前供应商");
            }
            if removed
                .iter()
                .any(|group| defined.contains(group) || explicitly_uses(&lower, group))
            {
                return fail("conflict", "OpenCode 中旧分组的引用已改变，请重新预览");
            }
        }
        if enabled.is_none() {
            enabled = provider_list(&lower, ENABLED)?;
        }
        if disabled.is_none() {
            disabled = provider_list(&lower, DISABLED)?;
        }
    }
    if disabled.is_some_and(|list| list.iter().any(|id| id == group)) {
        return fail(
            "conflict",
            "OpenCode 的禁用列表包含本机模型分组，未写入配置",
        );
    }
    Ok(enabled.map(|mut list| {
        list.retain(|id| !removed.contains(id.as_str()));
        if !list.iter().any(|id| id == group) {
            list.push(group.to_owned());
        }
        serde_json::json!(list)
    }))
}

pub(super) fn preserve_route_allowlist(
    path: &Path,
    before: Option<&[u8]>,
    after: &mut Vec<u8>,
) -> Result<(), ConfigError> {
    let before = parse(before)?;
    let next = parse(Some(after))?;
    let allowlist = route_allowlist(path, &before, &next)?;
    if let Some(list) = allowlist.filter(|list| next.get(ENABLED) != Some(list)) {
        update(after, |doc| {
            doc[ENABLED] = list;
            Ok(())
        })?;
    }
    Ok(())
}

pub(super) fn check_route_allowlist(
    path: &Path,
    before: Option<&[u8]>,
    after: &[u8],
) -> Result<(), ConfigError> {
    check_archive_allowlist(path, before, after, None)
}

pub(super) fn check_archive_allowlist(
    path: &Path,
    before: Option<&[u8]>,
    after: &[u8],
    approved: Option<(&str, &str)>,
) -> Result<(), ConfigError> {
    let before = parse(before)?;
    let next = parse(Some(after))?;
    let removed = removed_groups(&before, &next);
    if !removed.is_empty()
        && referenced_override_files(path.parent().ok_or_else(invalid)?, &removed)?
            .iter()
            .any(|(group, files)| {
                files
                    .iter()
                    .any(|file| approved != Some((group.as_str(), file.as_str())))
            })
    {
        return fail(
            "conflict",
            "OpenCode 的模型覆盖文件引用了待清理分组，请重新预览",
        );
    }
    if next.get(ENABLED) != route_allowlist(path, &before, &next)?.as_ref() {
        return fail(
            "conflict",
            "OpenCode 的生效白名单已改变，未写入配置；请重新预览",
        );
    }
    Ok(())
}

fn patch(object: &CstObject, old: &Map<String, Value>, next: &Map<String, Value>) {
    let mut properties = HashMap::new();
    for prop in object.properties() {
        let Some(name) = prop.name().and_then(|name| name.decoded_value().ok()) else {
            continue;
        };
        if next.contains_key(&name) {
            // OpenCode uses the last value when a key is repeated.
            properties.insert(name, prop);
        } else {
            prop.remove();
        }
    }
    for (key, value) in next {
        let previous = old.get(key);
        if previous == Some(value) {
            continue;
        }
        let Some(prop) = properties.remove(key) else {
            object.append(key, input(value));
            continue;
        };
        if let (Some(child), Some(old), Some(next)) = (
            prop.object_value(),
            previous.and_then(Value::as_object),
            value.as_object(),
        ) {
            patch(&child, old, next);
        } else if let (Some(child), Some(old), Some(next)) = (
            prop.array_value(),
            previous.and_then(Value::as_array),
            value.as_array(),
        ) && (key == ENABLED || next.starts_with(old))
        {
            let mut retained = 0;
            for (node, previous) in child.elements().into_iter().zip(old) {
                if next.get(retained) == Some(previous) {
                    retained += 1;
                } else {
                    node.remove();
                }
            }
            for value in &next[retained..] {
                child.append(input(value));
            }
        } else {
            prop.set_value(input(value));
        }
    }
}

fn input(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(value) => CstInputValue::Bool(*value),
        Value::Number(value) => CstInputValue::Number(value.to_string()),
        Value::String(value) => CstInputValue::String(value.clone()),
        Value::Array(values) => CstInputValue::Array(values.iter().map(input).collect()),
        Value::Object(values) => CstInputValue::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), input(value)))
                .collect(),
        ),
    }
}
