use super::{Profile, Result, Route, Selection, Status, fail};
#[cfg(test)]
mod tests;
use local_agent_core::providers::files;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, TableLike, value};

// A route gets its own catalog keys. The wire model remains the gateway alias.
fn catalog_key(route: &str, model: &str) -> String {
    format!("{route}:{model}")
}
fn table_mut<'a>(doc: &'a mut DocumentMut, name: &str) -> Result<&'a mut dyn TableLike> {
    doc.as_table_mut()
        .entry(name)
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or(fail("invalid_record"))
}

struct Config {
    path: PathBuf,
    doc: DocumentMut,
    stamp: files::Stamp,
}

impl Config {
    fn open(root: &Path) -> Result<Self> {
        let path = root.join("config.toml");
        let snapshot = files::read(&path).map_err(|_| fail("permission_denied"))?;
        let doc = std::str::from_utf8(snapshot.bytes.as_deref().unwrap_or_default())
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or(fail("invalid_record"))?;
        Ok(Self {
            path,
            doc,
            stamp: snapshot.stamp,
        })
    }
    fn status(&self, route: Option<&str>) -> Result<Status> {
        for section in ["models", "model"] {
            if self.doc.get(section).is_some_and(|i| !i.is_table_like()) {
                return Err(fail("invalid_record"));
            }
        }
        let default = self.doc.get("models").and_then(|m| m.get("default"));
        let selected = match default {
            Some(item) => {
                let name = item.as_str().ok_or(fail("invalid_record"))?;
                let (provider, model) = name
                    .split_once(':')
                    .filter(|(route, _)| {
                        route
                            .strip_prefix("local-agent-")
                            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
                    })
                    .unwrap_or(("grok-config", name));
                Selection {
                    provider: provider.into(),
                    model: model.into(),
                    reasoning_effort: None,
                }
            }
            None => Selection {
                provider: "grok-default".into(),
                model: "default".into(),
                reasoning_effort: None,
            },
        };
        let group = route.unwrap_or(&selected.provider);
        let prefix = format!("{group}:");
        let mut entries = self
            .doc
            .get("model")
            .and_then(Item::as_table_like)
            .into_iter()
            .flat_map(TableLike::iter)
            .filter_map(|(key, item)| key.strip_prefix(&prefix).map(|model| (model, item)));
        let route = if let Some((model, first)) = entries.next() {
            let endpoint = first
                .get("base_url")
                .and_then(Item::as_str)
                .and_then(|u| u.strip_suffix("/v1"))
                .ok_or(fail("invalid_record"))?;
            let mut models = vec![model.to_owned()];
            for (model, entry) in entries {
                if entry.get("base_url").and_then(Item::as_str)
                    != first.get("base_url").and_then(Item::as_str)
                {
                    return Err(fail("invalid_record"));
                }
                models.push(model.to_owned());
            }
            Some(Route {
                endpoint: endpoint.to_owned(),
                models,
            })
        } else {
            None
        };
        let revision = self
            .stamp
            .digest
            .as_ref()
            .and_then(|s| u64::from_str_radix(&s[..15], 16).ok())
            .unwrap_or(0);
        Ok(Status {
            revision,
            instance: files::hash(self.path.as_os_str().as_encoded_bytes()),
            selected: Some(selected),
            route,
            account: None,
        })
    }
    fn save(self) -> Result<()> {
        files::replace(
            &self.path,
            &self.stamp,
            Some(self.doc.to_string().as_bytes()),
            0o600,
        )
        .map_err(|e| {
            fail(if e.code == "conflict" {
                "stale_snapshot"
            } else {
                "unavailable"
            })
        })
    }
}

pub(super) fn read(root: &Path, route: Option<&str>) -> Result<Status> {
    Config::open(root)?.status(route)
}
pub(super) fn apply(
    root: &Path,
    before: &Status,
    profile: &Profile,
    token: &str,
) -> Result<Status> {
    let _lock =
        files::exclusive_lock(&root.join(".local-agent-model.lock")).map_err(|_| fail("busy"))?;
    let mut config = Config::open(root)?;
    let now = config.status(Some(&profile.route))?;
    if now.revision != before.revision
        || now.instance != before.instance
        || now.selected != before.selected
        || now.route.is_some()
    {
        return Err(fail("stale_snapshot"));
    }
    let models = table_mut(&mut config.doc, "model")?;
    for model in &profile.models {
        let mut entry = Table::new();
        entry.insert("model", value(&model.id));
        entry.insert("name", value(&model.name));
        entry.insert("base_url", value(format!("{}/v1", profile.endpoint)));
        entry.insert("api_key", value(token));
        entry.insert("api_backend", value("chat_completions"));
        entry.insert("context_window", value(i64::from(model.context_window)));
        entry.insert(
            "max_completion_tokens",
            value(i64::from(model.max_output_tokens)),
        );
        models.insert(&catalog_key(&profile.route, &model.id), Item::Table(entry));
    }
    table_mut(&mut config.doc, "models")?.insert(
        "default",
        value(catalog_key(&profile.route, &profile.default_model)),
    );
    config.save()?;
    read(root, Some(&profile.route))
}
pub(super) fn restore(root: &Path, profile: &Profile, previous: &Selection) -> Result<Status> {
    let _lock =
        files::exclusive_lock(&root.join(".local-agent-model.lock")).map_err(|_| fail("busy"))?;
    let mut config = Config::open(root)?;
    let current = config.status(Some(&profile.route))?;
    if !current.matches(profile) || current.selected.as_ref() != Some(&profile.selection()) {
        return Err(fail("stale_snapshot"));
    }
    let models = table_mut(&mut config.doc, "model")?;
    for model in &profile.models {
        models.remove(&catalog_key(&profile.route, &model.id));
    }
    if models.is_empty() {
        config.doc.remove("model");
    }
    let settings = table_mut(&mut config.doc, "models")?;
    match previous.provider.as_str() {
        "grok-default" => {
            settings.remove("default");
        }
        "grok-config" => {
            settings.insert("default", value(&previous.model));
        }
        group => {
            settings.insert("default", value(catalog_key(group, &previous.model)));
        }
    }
    if settings.is_empty() {
        config.doc.remove("models");
    }
    config.save()?;
    read(root, Some(&profile.route))
}
