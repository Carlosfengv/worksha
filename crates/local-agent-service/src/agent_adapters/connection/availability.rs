//! Match connection admission to the published gateway policy. An outage
//! changes the eligible route, never the installed alias or the user's choice.
use super::{
    Capabilities, ConfigError, ModelService, ProviderManager, Serialize, Store,
    VerifyMemberRequest, needs_verification,
};
use local_agent_core::{
    Provider,
    model_services::policy::{RoutingPolicy, access_scopes, scopes},
    providers::{Verification, fingerprint},
};
use std::collections::{BTreeMap, HashSet};

#[derive(Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum State {
    Healthy,
    Degraded,
    Unavailable,
    Unknown,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Availability {
    state: State,
    effective_model_id: Option<String>,
}

impl Availability {
    pub(super) fn usable(&self) -> bool {
        self.effective_model_id.is_some()
    }
}

fn failure(code: &str) -> Option<&'static str> {
    match code {
        "probe_model_unloaded" => Some("model_not_loaded"),
        "probe_network" | "probe_upstream" => Some("verification_failure"),
        "probe_rate_limit" => Some("verification_rate_limit"),
        _ => None,
    }
}

fn permits(policy: &RoutingPolicy, reason: &str) -> bool {
    policy.enabled
        && match reason {
            "verification_rate_limit" | "upstream_rate_limit" => policy.fallback_on_rate_limit,
            "model_not_loaded"
            | "verification_failure"
            | "upstream_failure"
            | "stream_interrupted_after_commit" => policy.fallback_on_failure,
            _ => false,
        }
}

/// The same endpoint may serve multiple models. A failed member check must
/// never cool the entire account or relax a pre-existing runtime restriction.
pub(crate) fn record_probe(
    store: &Store,
    target: &Provider,
    v: &Verification,
) -> Result<(), ConfigError> {
    let key = scopes(target).1;
    if v.state == "verified" {
        return store.service_clear_verification(&key);
    }
    let Some(reason) = v.failure_code.as_deref().and_then(failure) else {
        return Ok(());
    };
    if store.service_cooldown_reason(&key)?.is_some_and(|r| {
        !matches!(
            r.as_str(),
            "model_not_loaded" | "verification_failure" | "verification_rate_limit"
        )
    }) {
        return Ok(());
    }
    let mut seconds = 0;
    for service in store.model_services()? {
        let policy = &service.routing_policy;
        if !permits(policy, reason) {
            continue;
        }
        for model in &service.models {
            if model.child.is_some()
                || model.provider.model != target.model
                || policy.disabled_models.contains(&model.id)
            {
                continue;
            }
            let pool = policy.accounts(&model.id);
            let matches = if pool.is_empty() {
                v.account_revision.is_none()
                    && model.provider.id == v.provider_id
                    && fingerprint(&model.provider) == v.fingerprint
            } else {
                pool.iter().any(|a| {
                    a.id == v.provider_id
                        && Some(a.revision) == v.account_revision
                        && store
                            .upstream_account_target(&model.provider, a)
                            .is_ok_and(|(p, _)| fingerprint(&p) == v.fingerprint)
                })
            };
            if matches {
                seconds = seconds.max(policy.cooldown_seconds);
            }
        }
    }
    if seconds > 0 {
        store.service_set_cooldown(
            &key,
            chrono::Utc::now().timestamp_millis() + (seconds * 1000) as i64,
            reason,
        )?;
    }
    Ok(())
}

/// Only a completed, guarded inference can replace a matching temporary
/// failure. Expiry, a catalog hit or a newer failed check cannot do this.
#[derive(Clone)]
pub(crate) struct Recovery {
    fingerprint: String,
    id: String,
    revision: Option<u32>,
    start: i64,
}

impl Recovery {
    pub(crate) fn new(
        target: &Provider,
        account: Option<&local_agent_core::providers::upstream_accounts::AccountRef>,
        start: i64,
    ) -> Self {
        Self {
            fingerprint: fingerprint(target),
            id: account.map_or_else(|| target.id.clone(), |a| a.id.clone()),
            revision: account.map(|a| a.revision),
            start,
        }
    }

    pub(crate) fn record(self, manager: &ProviderManager) -> Result<(), ConfigError> {
        let Some(mut v) = manager.verifications()?.into_iter().rev().find(|v| {
            v.provider_id == self.id
                && v.account_revision == self.revision
                && v.fingerprint == self.fingerprint
        }) else {
            return Ok(());
        };
        if v.state == "failed"
            && v.failure_code.as_deref().and_then(failure).is_some()
            && chrono::DateTime::parse_from_rfc3339(&v.checked_at)
                .is_ok_and(|date| date.timestamp_millis() < self.start)
        {
            v.state = "verified".into();
            v.failure_code = None;
            v.checked_at = chrono::Utc::now().to_rfc3339();
            v.message = "网关恢复请求已完成".into();
            manager.save_verification(v)?;
        }
        Ok(())
    }
}

struct Evidence<'a> {
    store: &'a Store,
    records: Vec<Verification>,
    cooldowns: BTreeMap<String, (i64, String)>,
    now: chrono::DateTime<chrono::Utc>,
}

#[derive(Default)]
struct Checks {
    store_id: Option<String>,
    checked: HashSet<String>,
    missing: Vec<VerifyMemberRequest>,
    retry: Vec<VerifyMemberRequest>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Health {
    Ready,
    Temporary,
    Blocked,
    Unknown,
}

impl<'a> Evidence<'a> {
    fn read(store: &'a Store, manager: &ProviderManager) -> Result<Self, ConfigError> {
        Ok(Self {
            store,
            records: manager.verifications()?,
            cooldowns: store.service_cooldowns()?,
            now: chrono::Utc::now(),
        })
    }

    fn health(
        &self,
        policy: &RoutingPolicy,
        provider: &Provider,
        evidence: Option<&Verification>,
        nested: bool,
    ) -> Health {
        let record = evidence.filter(|v| {
            chrono::DateTime::parse_from_rfc3339(&v.checked_at).is_ok_and(|date| {
                let age = self.now.signed_duration_since(date);
                age >= chrono::Duration::zero()
                    && (age < chrono::Duration::minutes(15) || (nested && v.state == "verified"))
            })
        });
        let Some(record) = record else {
            return Health::Unknown;
        };
        if record.state != "verified"
            && !record
                .failure_code
                .as_deref()
                .and_then(failure)
                .is_some_and(|reason| permits(policy, reason))
        {
            return Health::Blocked;
        }
        let (account, model) = scopes(provider);
        let (access_account, access_model) = access_scopes(provider);
        if self.cooldowns.contains_key(&access_account)
            || self.cooldowns.contains_key(&access_model)
        {
            return Health::Blocked;
        }
        let mut cooling = false;
        for key in [account, model] {
            if let Some((_, reason)) = self.cooldowns.get(&key) {
                // Expiry permits a single guarded recovery attempt. It is
                // not by itself a successful verification.
                if !permits(policy, reason) {
                    return Health::Blocked;
                }
                cooling = true;
            }
        }
        if cooling {
            Health::Temporary
        } else if record.state == "verified" {
            Health::Ready
        } else {
            Health::Blocked
        }
    }

    fn inspect(
        &self,
        service: &ModelService,
        floor: &Capabilities,
        nested: bool,
        checks: &mut Checks,
    ) -> Result<(Availability, Health), ConfigError> {
        let policy = &service.routing_policy;
        let default = &service.default_model_id;
        let mut health = BTreeMap::new();
        for m in &service.models {
            if policy.enabled && policy.disabled_models.contains(&m.id) {
                continue;
            }
            if let Some(leaf) = m.child.as_ref() {
                let child = self.store.model_service_child(leaf)?;
                let (_, state) =
                    self.inspect(&child, &Capabilities::common(&child.models), true, checks)?;
                health.insert(&m.id, state);
                continue;
            }
            let pool = policy.accounts(&m.id);
            let mut states = vec![];
            for account in pool.iter().map(Some).chain(pool.is_empty().then_some(None)) {
                let (target, id, revision) = if let Some(a) = account {
                    (
                        self.store.upstream_account_target(&m.provider, a)?.0,
                        &a.id,
                        Some(a.revision),
                    )
                } else {
                    (m.provider.clone(), &m.provider.id, None)
                };
                let fp = fingerprint(&target);
                let evidence = self.records.iter().rev().find(|v| {
                    v.provider_id == *id && v.account_revision == revision && v.fingerprint == fp
                });
                let state = self.health(policy, &target, evidence, nested);
                states.push(state);
                if !nested
                    && let Some(store_id) = &checks.store_id
                    && state != Health::Ready
                    && checks.checked.insert(format!("{id}:{revision:?}:{fp}"))
                {
                    let request = VerifyMemberRequest {
                        catalog_only: false,
                        store_id: store_id.clone(),
                        provider_id: m.provider.id.clone(),
                        expected_revision: m.provider.revision,
                        model: m.provider.model.clone(),
                        upstream_account: account.cloned(),
                    };
                    if state == Health::Temporary {
                        checks.retry.push(request)
                    } else {
                        checks.missing.push(request)
                    }
                }
            }
            // A pool with an unverified or unauthorized account cannot
            // silently turn that error into cross-model fallback.
            let state = [
                Health::Blocked,
                Health::Unknown,
                Health::Ready,
                Health::Temporary,
            ]
            .into_iter()
            .find(|s| states.contains(s))
            .unwrap_or(Health::Unknown);
            health.insert(&m.id, state);
        }
        let mut state = *health.get(default).unwrap_or(&Health::Blocked);
        let mut effective = None;
        for id in std::iter::once(default)
            .chain(policy.order.iter())
            .chain(service.models.iter().map(|m| &m.id))
        {
            if policy.candidate_exclusion(id, default).is_some()
                || !policy.in_fallback_scope(default, id)
                || !service
                    .models
                    .iter()
                    .any(|m| &m.id == id && m.capabilities.covers(floor))
            {
                continue;
            }
            state = *health.get(id).unwrap_or(&Health::Blocked);
            match state {
                Health::Ready => {
                    effective = Some(id.clone());
                    break;
                }
                Health::Temporary => continue,
                _ => break,
            }
        }
        let status = match &effective {
            Some(id) if id == default => State::Healthy,
            Some(_) => State::Degraded,
            None if state == Health::Unknown => State::Unknown,
            None => State::Unavailable,
        };
        Ok((
            Availability {
                state: status,
                effective_model_id: effective,
            },
            state,
        ))
    }
}

pub(super) fn review(
    store: &Store,
    manager: &ProviderManager,
    service: &ModelService,
    floor: &Capabilities,
) -> Result<(Availability, Vec<VerifyMemberRequest>), ConfigError> {
    let mut checks = Checks {
        store_id: Some(store.database_id()?),
        ..Default::default()
    };
    let (result, _) =
        Evidence::read(store, manager)?.inspect(service, floor, false, &mut checks)?;
    if !result.usable() && checks.missing.is_empty() {
        checks.missing = checks.retry;
    }
    Ok((result, checks.missing))
}

pub(crate) fn check_evidence(
    store: &Store,
    manager: &ProviderManager,
    service: &ModelService,
    floor: &Capabilities,
) -> Result<(), ConfigError> {
    let (availability, _) =
        Evidence::read(store, manager)?.inspect(service, floor, false, &mut Checks::default())?;
    if availability.usable() {
        Ok(())
    } else {
        Err(needs_verification())
    }
}

pub(crate) fn catalog_availability(
    store: &Store,
    manager: &ProviderManager,
    services: &[ModelService],
) -> BTreeMap<String, Availability> {
    let Ok(evidence) = Evidence::read(store, manager) else {
        return BTreeMap::new();
    };
    let Ok(sources) = store.providers() else {
        return BTreeMap::new();
    };
    services
        .iter()
        .filter_map(|s| {
            crate::model_services::verify_sources(store, s, &sources).ok()?;
            let (availability, _) = evidence
                .inspect(
                    s,
                    &Capabilities::common(&s.models),
                    false,
                    &mut Checks::default(),
                )
                .ok()?;
            Some((s.id.clone(), availability))
        })
        .collect()
}
