use super::{DEFAULT_TENANT, Result, Role, audit, enabled, missing, read_account, unavailable};
use crate::{
    Store,
    model_services::{self, Capabilities, ModelService, ServiceAttachment},
    plugin::PluginError,
    providers::ConfigError,
    routing::{
        self, Binding,
        budget::{self, Tier, WindowKind},
    },
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

pub const AGENT: &str = "iam-member";
pub(crate) const SCOPE: &str = "iam-member-gateway";
pub const MODEL_PREFIX: &str = "local-agent-service-";

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS iam_member_routes(
            tenant_id TEXT NOT NULL, account_id TEXT NOT NULL,
            service_id TEXT NOT NULL REFERENCES model_services(id),
            binding_id TEXT NOT NULL UNIQUE REFERENCES gateway_bindings(id),
            PRIMARY KEY(tenant_id,account_id,service_id),
            FOREIGN KEY(tenant_id,account_id) REFERENCES iam_memberships(tenant_id,account_id));",
    )
    .map_err(unavailable)
}

pub(crate) fn follow_publication(db: &Connection, service: &ModelService) -> Result<()> {
    db.execute(
        "UPDATE model_service_bindings SET version=?2 WHERE service=?1 AND binding IN
          (SELECT binding_id FROM iam_member_routes WHERE service_id=?1)",
        params![service.id, service.version_id],
    )
    .map_err(unavailable)?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetQuota {
    pub store_id: String,
    pub account_id: String,
    pub service_id: String,
    pub expected_revision: u32,
    pub daily_tokens: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub service_id: String,
    pub revision: u32,
    pub daily: Option<Daily>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Daily {
    pub limit: u64,
    pub used: u64,
    pub reserved: u64,
    pub uncertain: u64,
    pub remaining: u64,
    pub resets_at: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedService {
    pub id: String,
    pub name: String,
    pub model: String,
    pub capabilities: Capabilities,
    pub daily_quota: Daily,
}

fn budget_error(error: ConfigError) -> PluginError {
    match error.code.as_str() {
        "invalid_input" => PluginError::new("invalid_input", error.message),
        "conflict" => PluginError::new("stale_snapshot", error.message),
        "capacity" => PluginError::new("capacity", error.message),
        _ => unavailable(error.message),
    }
}

fn grant_exists(db: &Connection, account: &str, service: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM iam_model_grants g JOIN model_services s ON s.id=g.service_id AND s.deleted=0
          WHERE g.tenant_id=?1 AND g.account_id=?2 AND g.service_id=?3)",
        params![DEFAULT_TENANT, account, service], |row| row.get(0),
    ).map_err(unavailable)
}

fn route_id(db: &Connection, account: &str, service: &str) -> Result<Option<String>> {
    db.query_row(
        "SELECT binding_id FROM iam_member_routes WHERE tenant_id=?1 AND account_id=?2 AND service_id=?3",
        params![DEFAULT_TENANT, account, service], |row| row.get(0),
    ).optional().map_err(unavailable)
}

fn member(db: &Connection, account: &str, require_active: bool) -> Result<()> {
    let account = read_account(db, account)?;
    if account.role != Role::Member || require_active && !account.enabled {
        return Err(missing());
    }
    Ok(())
}

impl Store {
    fn member_daily_policy(&self, binding: &str) -> Result<(u32, u64)> {
        let policy = self
            .budget_policy(binding)
            .map_err(budget_error)?
            .ok_or_else(|| unavailable("missing member policy"))?;
        let [window] = policy.windows.as_slice() else {
            return Err(unavailable("invalid member windows"));
        };
        let Some(limit) = window.primary.tokens.filter(|&n| n > 0) else {
            return Err(unavailable("missing member limit"));
        };
        if policy.timezone != "UTC"
            || policy.fallback_service_id.is_some()
            || window.kind != WindowKind::Daily
            || window.primary.usd_micros.is_some()
            || !window.fallback.empty()
        {
            return Err(unavailable("invalid member policy"));
        }
        Ok((policy.revision, limit))
    }

    fn member_quota(
        &self,
        service: String,
        binding: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Quota> {
        let Some(binding) = binding else {
            return Ok(Quota {
                service_id: service,
                revision: 0,
                daily: None,
            });
        };
        let (revision, limit) = self.member_daily_policy(binding)?;
        let status = self
            .budget_window_status(binding, now)
            .map_err(budget_error)?;
        let [status] = status.as_slice() else {
            return Err(unavailable("missing member ledger"));
        };
        if status.tier != Tier::Primary {
            return Err(unavailable("invalid member ledger"));
        }
        let tokens = status.ledger.tokens;
        let resets_at = now
            .date_naive()
            .succ_opt()
            .and_then(|day| day.and_hms_opt(0, 0, 0))
            .map(|next| next.and_utc())
            .ok_or_else(|| unavailable("member window"))?;
        Ok(Quota {
            service_id: service,
            revision,
            daily: Some(Daily {
                limit,
                used: tokens.committed,
                reserved: tokens.reserved,
                uncertain: tokens.uncertain,
                remaining: limit.saturating_sub(
                    tokens
                        .committed
                        .saturating_add(tokens.reserved)
                        .saturating_add(tokens.uncertain),
                ),
                resets_at: resets_at.to_rfc3339(),
            }),
        })
    }

    pub fn iam_member_quotas(&self, account: &str, now: DateTime<Utc>) -> Result<Vec<Quota>> {
        member(&self.connection, account, false)?;
        self.iam_grants(account)?
            .into_iter()
            .map(|service| {
                let binding = route_id(&self.connection, account, &service)?;
                self.member_quota(service, binding.as_deref(), now)
            })
            .collect()
    }

    pub fn iam_set_member_quota(
        &self,
        actor: &str,
        input: SetQuota,
        now: DateTime<Utc>,
    ) -> Result<Quota> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let owner = read_account(&tx, actor)?;
        if !enabled(&tx)? || owner.role != Role::Owner || !owner.enabled {
            return Err(missing());
        }
        if self.database_id().map_err(budget_error)? != input.store_id {
            return Err(PluginError::new("stale_snapshot", "本机数据目录已变化"));
        }
        member(&tx, &input.account_id, false)?;
        if !grant_exists(&tx, &input.account_id, &input.service_id)? {
            return Err(missing());
        }
        let binding_id = if let Some(id) = route_id(&tx, &input.account_id, &input.service_id)? {
            id
        } else {
            let service = model_services::current(&tx, &input.service_id).map_err(budget_error)?;
            let default = service
                .models
                .iter()
                .find(|m| m.id == service.default_model_id)
                .ok_or_else(|| unavailable("missing service default"))?;
            let id = uuid::Uuid::new_v4().to_string();
            routing::create_binding(&tx, &id, AGENT, SCOPE, &id, &default.provider)
                .map_err(budget_error)?;
            model_services::attach_binding(&tx, &id, &service).map_err(budget_error)?;
            tx.execute(
                "INSERT INTO iam_member_routes VALUES(?1,?2,?3,?4)",
                params![DEFAULT_TENANT, input.account_id, input.service_id, id],
            )
            .map_err(unavailable)?;
            id
        };
        budget::save_member_daily(
            &tx,
            &binding_id,
            input.expected_revision,
            input.daily_tokens,
        )
        .map_err(budget_error)?;
        audit(
            &tx,
            Some(actor),
            "resource.member-quota",
            &format!("{}/{}", input.account_id, input.service_id),
        )?;
        let quota = self.member_quota(input.service_id, Some(&binding_id), now)?;
        tx.commit().map_err(unavailable)?;
        Ok(quota)
    }

    pub fn iam_member_route(
        &self,
        account: &str,
        service: &str,
    ) -> Result<(Binding, ServiceAttachment)> {
        member(&self.connection, account, true)?;
        if !enabled(&self.connection)? || !grant_exists(&self.connection, account, service)? {
            return Err(missing());
        }
        let id = route_id(&self.connection, account, service)?.ok_or_else(missing)?;
        self.member_daily_policy(&id)?;
        let binding = self
            .dynamic_binding(&id)
            .map_err(budget_error)?
            .filter(|binding| binding.agent_id == AGENT && binding.scope == SCOPE)
            .ok_or_else(|| unavailable("invalid member binding"))?;
        let attached = model_services::attachment(&self.connection, &id)
            .map_err(budget_error)?
            .filter(|attachment| attachment.service_id == service)
            .ok_or_else(|| unavailable("invalid member attachment"))?;
        Ok((binding, attached))
    }

    pub fn iam_member_catalog(
        &self,
        account: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<PublishedService>> {
        let mut catalog = Vec::new();
        for quota in self.iam_member_quotas(account, now)? {
            if let Some(daily_quota) = quota.daily {
                let (_, attached) = self.iam_member_route(account, &quota.service_id)?;
                let model = format!("{MODEL_PREFIX}{}", quota.service_id);
                catalog.push(PublishedService {
                    id: quota.service_id,
                    model,
                    name: attached.installed.name,
                    capabilities: Capabilities::common(&attached.installed.models),
                    daily_quota,
                });
            }
        }
        Ok(catalog)
    }
}
