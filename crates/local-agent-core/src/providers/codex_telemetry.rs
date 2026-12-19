use super::{ConfigError, Journal, Plan, ProviderManager, Transaction, fail, files};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};
use toml_edit::{DocumentMut, InlineTable, Item, Table, Value as TomlValue};

const SECTION: &str = "otel";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Change {
    digest: Option<String>,
    created_file: bool,
}

#[derive(Debug, Clone)]
pub struct CodexOtelSpec {
    pub port: u16,
    pub ca_path: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexTelemetryConfig {
    pub config_path: String,
    pub revision: String,
    pub state: &'static str,
    pub has_existing_otel: bool,
}

fn parse_toml(bytes: Option<&[u8]>) -> Result<DocumentMut, ConfigError> {
    let Some(bytes) = bytes.filter(|b| !b.is_empty()) else {
        return Ok(DocumentMut::new());
    };
    let text = std::str::from_utf8(bytes).map_err(|_| {
        ConfigError::new("invalid_config", "Codex config.toml 编码无效，保留原文件")
    })?;
    text.parse::<DocumentMut>()
        .map_err(|_| ConfigError::new("invalid_config", "Codex config.toml 无法解析，保留原文件"))
}

fn toml_value_to_json(value: &TomlValue) -> Option<serde_json::Value> {
    match value {
        TomlValue::String(s) => Some(serde_json::Value::String(s.value().clone())),
        TomlValue::Integer(n) => Some(serde_json::Value::Number((*n.value()).into())),
        TomlValue::Float(f) => {
            serde_json::Number::from_f64(*f.value()).map(serde_json::Value::Number)
        }
        TomlValue::Boolean(b) => Some(serde_json::Value::Bool(*b.value())),
        TomlValue::Datetime(dt) => Some(serde_json::Value::String(dt.value().to_string())),
        TomlValue::Array(array) => {
            let mut items = Vec::with_capacity(array.len());
            for entry in array.iter() {
                items.push(toml_value_to_json(entry)?);
            }
            Some(serde_json::Value::Array(items))
        }
        TomlValue::InlineTable(table) => {
            let mut sorted = BTreeMap::new();
            for (key, entry) in table.iter() {
                sorted.insert(key.to_owned(), toml_value_to_json(entry)?);
            }
            let mut map = serde_json::Map::new();
            for (key, entry) in sorted {
                map.insert(key, entry);
            }
            Some(serde_json::Value::Object(map))
        }
    }
}

fn toml_table_to_json(table: &Table) -> Option<serde_json::Value> {
    let mut sorted = BTreeMap::new();
    for (key, item) in table.iter() {
        sorted.insert(key.to_owned(), toml_item_to_json(item)?);
    }
    let mut map = serde_json::Map::new();
    for (key, entry) in sorted {
        map.insert(key, entry);
    }
    Some(serde_json::Value::Object(map))
}

fn toml_item_to_json(item: &Item) -> Option<serde_json::Value> {
    match item {
        Item::None => None,
        Item::Value(value) => toml_value_to_json(value),
        Item::Table(table) => toml_table_to_json(table),
        Item::ArrayOfTables(tables) => {
            let mut items = Vec::with_capacity(tables.len());
            for table in tables.iter() {
                items.push(toml_table_to_json(table)?);
            }
            Some(serde_json::Value::Array(items))
        }
    }
}

fn otel_digest(doc: &DocumentMut) -> Option<String> {
    let value = toml_item_to_json(doc.get(SECTION)?)?;
    let bytes = serde_json::to_vec(&value).ok()?;
    Some(files::hash(&bytes))
}

fn build_otel_table(spec: &CodexOtelSpec) -> Result<Item, ConfigError> {
    if spec.port == 0
        || spec.ca_path.is_empty()
        || spec.ca_path.contains('\0')
        || spec.token.is_empty()
        || spec.token.contains('\0')
    {
        return fail("invalid_config", "Codex 遥测受管配置参数无效");
    }
    let mut headers = InlineTable::new();
    headers.insert("x-worksha-telemetry-token", spec.token.as_str().into());
    let mut tls = InlineTable::new();
    tls.insert("ca-certificate", spec.ca_path.as_str().into());
    let mut otlp_http = InlineTable::new();
    otlp_http.insert(
        "endpoint",
        format!("https://127.0.0.1:{}/v1/logs", spec.port).into(),
    );
    otlp_http.insert("protocol", "binary".into());
    otlp_http.insert("headers", TomlValue::InlineTable(headers));
    otlp_http.insert("tls", TomlValue::InlineTable(tls));
    let mut exporter = InlineTable::new();
    exporter.insert("otlp-http", TomlValue::InlineTable(otlp_http));
    let mut tool_result = InlineTable::new();
    tool_result.insert("max_bytes", 0i64.into());
    let mut table = Table::new();
    table.insert("log_user_prompt", toml_edit::value(false));
    table.insert("log_agent_responses", toml_edit::value(false));
    table.insert("log_guardian_assessments", toml_edit::value(false));
    table.insert(
        "tool_result",
        Item::Value(TomlValue::InlineTable(tool_result)),
    );
    table.insert("exporter", Item::Value(TomlValue::InlineTable(exporter)));
    Ok(Item::Table(table))
}

fn render(doc: &DocumentMut) -> Result<Vec<u8>, ConfigError> {
    let mut text = doc.to_string();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.parse::<DocumentMut>()
        .map_err(|_| ConfigError::new("invalid_config", "无法生成有效的 Codex config.toml"))?;
    let bytes = text.into_bytes();
    if bytes.len() as u64 > files::LIMIT {
        return fail("invalid_config", "生成的配置超过 1 MiB，原文件未修改");
    }
    Ok(bytes)
}

fn latest<'a>(journal: &'a Journal, path: &Path) -> Option<&'a Change> {
    journal.transactions.iter().rev().find_map(|transaction| {
        (transaction.state == "applied" && Path::new(&transaction.before.path) == path)
            .then_some(transaction.codex_telemetry.as_ref())
            .flatten()
    })
}

impl ProviderManager {
    pub fn codex_telemetry_config(&self) -> Result<CodexTelemetryConfig, ConfigError> {
        let _lock = self.lock()?;
        let mut journal = self.journal()?;
        self.recover(&mut journal)?;
        let path = self.adapters.resolve("codex")?.path(&self.home)?;
        let snapshot = files::read(&path)?;
        let revision = snapshot.stamp.digest.unwrap_or_else(|| "absent".into());
        let Ok(doc) = parse_toml(snapshot.bytes.as_deref()) else {
            return Ok(CodexTelemetryConfig {
                config_path: path.to_string_lossy().into_owned(),
                revision,
                state: "invalid",
                has_existing_otel: false,
            });
        };
        let current = otel_digest(&doc);
        let saved = latest(&journal, &path);
        let state = match current.as_ref() {
            Some(field) if saved.and_then(|change| change.digest.as_ref()) == Some(field) => {
                "installed"
            }
            _ if saved.is_some_and(|change| change.digest.is_some()) => "replaced",
            Some(_) => "custom",
            None => "disabled",
        };
        Ok(CodexTelemetryConfig {
            config_path: path.to_string_lossy().into_owned(),
            revision,
            state,
            has_existing_otel: current.is_some(),
        })
    }

    pub fn prepare_codex_telemetry(
        &self,
        expected_revision: Option<&str>,
        desired: Option<&CodexOtelSpec>,
    ) -> Result<Option<Transaction>, ConfigError> {
        let _lock = self.lock()?;
        let mut journal = self.journal()?;
        self.recover(&mut journal)?;
        if journal
            .transactions
            .iter()
            .any(|transaction| transaction.agent_id == "codex" && transaction.state == "pending")
        {
            return fail("conflict", "Codex 有待应用的配置事务，请先应用或撤销");
        }
        let path = self.adapters.resolve("codex")?.path(&self.home)?;
        let before = files::read(&path)?;
        let actual_revision = before.stamp.digest.as_deref().unwrap_or("absent");
        if let Some(expected) = expected_revision
            && actual_revision != expected
        {
            return fail("conflict", "Codex config.toml 已变化，请重新确认后再试");
        }
        let mut next = parse_toml(before.bytes.as_deref())?;
        let current = otel_digest(&next);
        let previous = latest(&journal, &path);
        let owned = current.is_some() && previous.is_some_and(|saved| saved.digest == current);
        let enable = desired.is_some();
        let (after, next_digest) = if let Some(spec) = desired {
            if current.is_some() && !owned {
                return fail(
                    "conflict",
                    "检测到 ~/.codex/config.toml 中已有自定义 [otel] 配置，为避免覆盖原配置未自动写入；可使用下方的手动导出选项",
                );
            }
            next.insert(SECTION, build_otel_table(spec)?);
            let digest = otel_digest(&next);
            (Some(render(&next)?), digest)
        } else if owned {
            next.remove(SECTION);
            let after = if next.as_table().is_empty()
                && (previous.is_some_and(|saved| saved.created_file)
                    || self.codex_telemetry_only_restore(&journal, &path, &before)?)
            {
                None
            } else {
                Some(render(&next)?)
            };
            (after, None)
        } else {
            return Ok(None);
        };
        let change = Change {
            digest: next_digest,
            created_file: enable
                && (before.bytes.is_none()
                    || (owned && previous.is_some_and(|saved| saved.created_file))),
        };
        let after_mode = if before.bytes.is_none() {
            0o600
        } else {
            before.stamp.mode
        };
        let tx = self.add(
            &mut journal,
            Transaction {
                local_token_operation: None,
                claude_statusline: None,
                codex_telemetry: Some(change),
                id: uuid::Uuid::new_v4().to_string(),
                agent_id: "codex".into(),
                state: "pending".into(),
                created_at: Utc::now().to_rfc3339(),
                applied_at: None,
                before: self.inspect_target("codex", &path),
                target_name: if enable {
                    "开启 Codex 原生遥测"
                } else {
                    "关闭 Codex 原生遥测"
                }
                .into(),
                provider: None,
                model: None,
                backup_path: String::new(),
                restore_of: None,
                error: None,
                routing: None,
                removed_provider_groups: None,
                activation: None,
            },
            Plan {
                default_agent: None,
                before: before.bytes,
                after,
                before_stamp: before.stamp,
                after_mode,
            },
        )?;
        Ok(Some(tx))
    }

    pub fn apply_codex_telemetry(&self, id: &str) -> Result<Transaction, ConfigError> {
        self.apply_checked_kind(id, || Ok(None), || Ok(()), true)
    }

    fn codex_telemetry_only_restore(
        &self,
        journal: &Journal,
        path: &Path,
        current: &files::FileSnapshot,
    ) -> Result<bool, ConfigError> {
        let Some(restore) = journal.transactions.iter().rev().find(|transaction| {
            transaction.state == "applied"
                && Path::new(&transaction.before.path) == path
                && transaction.restore_of.is_some()
        }) else {
            return Ok(false);
        };
        let restored = self.plan(&restore.id)?;
        if restored.after.as_deref() != current.bytes.as_deref() {
            return Ok(false);
        }
        Ok(self
            .plan(restore.restore_of.as_deref().expect("filtered restore"))?
            .before
            .is_none())
    }
}

pub(super) fn restore_route(
    journal: &Journal,
    path: &Path,
    current: &files::FileSnapshot,
    route: Plan,
) -> Result<(Option<Vec<u8>>, u32), ConfigError> {
    let conflict = || ConfigError::new("conflict", "Codex 配置在路由切换后有外部修改，保留原文件");
    let saved = latest(journal, path).ok_or_else(conflict)?;
    let mut applied = parse_toml(route.after.as_deref()).map_err(|_| conflict())?;
    let mut live = parse_toml(current.bytes.as_deref()).map_err(|_| conflict())?;
    let old_digest = otel_digest(&applied);
    let live_digest = otel_digest(&live);
    let live_field = live.remove(SECTION);
    applied.remove(SECTION);
    let known_old = old_digest.is_none()
        || journal.transactions.iter().any(|transaction| {
            transaction.state == "applied"
                && Path::new(&transaction.before.path) == path
                && transaction
                    .codex_telemetry
                    .as_ref()
                    .is_some_and(|change| change.digest == old_digest)
        });
    if !known_old
        || toml_table_to_json(live.as_table()) != toml_table_to_json(applied.as_table())
        || live_digest != saved.digest
        || live_digest == old_digest
        || current.stamp.mode != route.after_mode
    {
        return Err(conflict());
    }
    let mut restored = parse_toml(route.before.as_deref()).map_err(|_| conflict())?;
    if let Some(field) = live_field {
        restored.insert(SECTION, field);
    } else {
        restored.remove(SECTION);
    }
    if route.before.is_none() && restored.as_table().is_empty() {
        Ok((None, route.before_stamp.mode))
    } else {
        let mode = if route.before.is_none() {
            current.stamp.mode
        } else {
            route.before_stamp.mode
        };
        Ok((Some(render(&restored)?), mode))
    }
}
