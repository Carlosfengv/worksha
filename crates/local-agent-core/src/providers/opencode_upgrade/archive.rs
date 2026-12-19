//! Orphaned groups have no matching transport to upgrade. Only an explicit
//! archive preview can detach them. Never rewrite sessions or the global model.
use super::*;
use crate::providers::{Journal, Plan, Transaction, fail};

struct ArchiveChanges {
    after: Vec<u8>,
    count: usize,
    edit: Option<DefaultAgentEdit>,
}

fn current_managed_default(layers: &[Layer], target: &Layer, journal: &Journal) -> bool {
    let current = &target.document;
    let Some((group, alias)) = current["model"].as_str().and_then(|s| s.split_once('/')) else {
        return false;
    };
    if layers
        .iter()
        .any(|l| l.path != target.path && l.snapshot.bytes.is_some())
    {
        return false;
    }
    managed_routes(layers).iter().any(|r| {
        r.group == group
            && r.key.is_some()
            && current[r.providers][group]["models"].get(alias).is_some()
            && journal.transactions.iter().any(|t| {
                t.agent_id == "opencode"
                    && t.before.path == target.path.to_string_lossy()
                    && t.state == "applied"
                    && t.routing.as_ref().is_some_and(|v| {
                        v.id == r.id
                            && v.local_endpoint.trim_end_matches("/v1")
                                == format!("http://127.0.0.1:{}/gateway/{}", r.port, r.id)
                    })
            })
    })
}

fn conflict() -> ConfigError {
    ConfigError::new("conflict", "旧网关、配置或引用已变化，请重新核对 OpenCode")
}

impl Transaction {
    pub fn is_opencode_archive(&self) -> bool {
        self.agent_id == "opencode"
            && self.provider.is_none()
            && self.routing.is_none()
            && self.restore_of.is_none()
            && self.removed_provider_groups.is_some()
    }
}

fn archive(
    layers: &[Layer],
    target: &Layer,
    journal: &Journal,
    mut detached: impl FnMut(u16, &str) -> Result<bool, ConfigError>,
) -> Result<ArchiveChanges, ConfigError> {
    let current = &target.document;
    let active = opencode_config::model_group(&current["model"]).ok_or_else(conflict)?;
    let mut remove = BTreeSet::new();
    for r in managed_routes(layers) {
        if r.group == active
            || layers[r.url_layer].path != target.path
            || layers.iter().any(|l| {
                opencode_config::model_group(&l.document["model"]) == Some(r.group)
                    || opencode_config::model_group(&l.document["small_model"]) == Some(r.group)
                    || opencode_config::explicitly_uses(&l.document, r.group)
                    || ["disabled_providers", "enabled_providers"]
                        .iter()
                        .any(|key| {
                            l.document.get(*key).is_some_and(|v| {
                                v.as_array().is_none_or(|a| a.iter().any(|p| p == r.group))
                            })
                        })
            })
        {
            continue;
        }
        let definitions = layers
            .iter()
            .flat_map(|l| {
                DIALECTS.iter().filter_map(|(field, sdk, settings)| {
                    l.document[*field]
                        .get(r.group)
                        .map(|v| (v, *sdk, *settings))
                })
            })
            .collect::<Vec<_>>();
        let [(group, sdk, settings)] = definitions.as_slice() else {
            continue;
        };
        if opencode_config::is_legacy_managed_service_group(group, sdk, settings)
            && detached(r.port, &r.id)?
        {
            remove.insert(r.group);
        }
    }
    let referenced = opencode_config::referenced_override_files(
        target.path.parent().ok_or_else(conflict)?,
        &remove,
    )?;
    let mut edit = None;
    for (group, refs) in &referenced {
        if edit.is_none()
            && current_managed_default(layers, target, journal)
            && let Some(change) = DefaultAgentEdit::plan(target, group, refs)?
        {
            edit = Some(change);
        } else {
            remove.remove(group.as_str());
        }
    }
    if remove.is_empty() {
        return fail(
            "conflict",
            "没有可确认已停用且未被当前配置引用的 OpenCode 旧入口，原配置已保留",
        );
    }
    let after = opencode_config::edit(target.snapshot.bytes.as_deref(), |doc| {
        for (field, _, _) in DIALECTS {
            if let Some(map) = doc.get_mut(field).and_then(Value::as_object_mut) {
                map.retain(|group, _| !remove.contains(group.as_str()));
            }
        }
        Ok(())
    })?;
    opencode_config::check_archive_allowlist(
        &target.path,
        target.snapshot.bytes.as_deref(),
        &after,
        edit.as_ref().map(|e| e.reference()),
    )?;
    Ok(ArchiveChanges {
        after,
        count: remove.len(),
        edit,
    })
}

impl ProviderManager {
    pub fn prepare_opencode_archive(
        &self,
        revision: &str,
        detached: impl FnMut(u16, &str) -> Result<bool, ConfigError>,
    ) -> Result<Transaction, ConfigError> {
        let _guard = self.lock()?;
        let mut journal = self.journal()?;
        self.recover(&mut journal)?;
        let path = self.adapters.resolve("opencode")?.path(&self.home)?;
        let before = self.inspect_target("opencode", &path);
        if before.error.is_some() || before.revision.as_deref() != Some(revision) {
            return Err(conflict());
        }
        if let Some(t) = journal
            .transactions
            .iter()
            .find(|t| t.agent_id == "opencode" && t.state == "pending")
        {
            return if t.is_opencode_archive() && t.before.revision == before.revision {
                Ok(t.clone())
            } else {
                Err(conflict())
            };
        }
        let layers = read_layers(&self.home)?;
        let target = layers
            .iter()
            .find(|l| l.path == path)
            .ok_or_else(conflict)?;
        let ArchiveChanges {
            after,
            count: n,
            edit,
        } = archive(&layers, target, &journal, detached)?;
        if self.inspect_target("opencode", &path).revision != before.revision
            || files::read(&path)?.stamp != target.snapshot.stamp
        {
            return Err(conflict());
        }
        let t = Transaction {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: "opencode".into(),
            before,
            target_name: match &edit {
                Some(edit) => format!(
                    "归档 {n} 个失效的 OpenCode 旧网关分组。{}",
                    edit.description()
                ),
                None => format!("归档 {n} 个失效的 OpenCode 旧网关分组"),
            },
            state: "pending".into(),
            created_at: chrono::Utc::now().to_rfc3339(),
            local_token_operation: None,
            claude_statusline: None,
            codex_telemetry: None,
            applied_at: None,
            provider: None,
            model: None,
            backup_path: String::new(),
            restore_of: None,
            error: None,
            routing: None,
            removed_provider_groups: Some(n),
            activation: None,
        };
        self.add(
            &mut journal,
            t,
            Plan {
                default_agent: edit,
                before: target.snapshot.bytes.clone(),
                before_stamp: target.snapshot.stamp.clone(),
                after: Some(after),
                after_mode: 0o600,
            },
        )
    }

    pub fn check_opencode_archive(
        &self,
        t: &Transaction,
        detached: impl FnMut(u16, &str) -> Result<bool, ConfigError>,
    ) -> Result<(), ConfigError> {
        let path = self.transaction_path(t)?;
        let layers = read_layers(&self.home)?;
        let target = layers
            .iter()
            .find(|l| l.path == path)
            .ok_or_else(conflict)?;
        let plan = self.plan(&t.id)?;
        let ArchiveChanges {
            after,
            count: n,
            edit,
        } = archive(&layers, target, &self.journal()?, detached)?;
        if edit != plan.default_agent
            || target.snapshot.stamp != plan.before_stamp
            || plan.after.as_ref() != Some(&after)
            || t.removed_provider_groups != Some(n)
        {
            return Err(conflict());
        }
        Ok(())
    }
}
