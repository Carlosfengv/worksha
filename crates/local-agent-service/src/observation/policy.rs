//! Bounded attempts before downstream commitment. A complete tool exchange
//! can continue within the frozen service plan without replaying prior steps.
use crate::{AppState, agent_adapters::connection::Recovery};
#[cfg(test)]
use axum::{
    body::Body,
    extract::Request,
    http::{Extensions, HeaderValue},
};
use axum::{
    body::Bytes,
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
#[cfg(test)]
use futures_util::StreamExt;
use local_agent_core::{
    Provider, Store,
    model_services::policy::{
        AccountPlanningHint, Dispatch, HttpProbeClaim, IntentTurn, ModelLimit, QuotaProbeClaim,
        RouteDecisionReason as Reason, RuleFacts, access_scopes, scopes,
    },
    providers::{ConfigError, upstream_accounts::AccountRef},
    routing::{Selection, Turn},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

mod admission;
pub(super) mod balance_rejection;
mod execute;
mod health;
pub(super) mod intent;
mod local;
mod nested;
pub(super) mod openrouter_budget;
mod pinned;
mod quota_probe;
mod recovery;
#[cfg(test)]
mod tests;
mod tools;
pub(super) mod trace;
mod windows;
pub(super) use admission::{
    AccessRejection, ConfirmedQuota, mark_upstream_rejection, preflight, quota_blocked, rejection,
    reply_rejection, retry_after_seconds, single_retry_after,
};
use admission::{
    AccountQuotaBlocked, Failure, QuotaFailure, StreamHealth, admission_reason, failure, held,
    http_cooling, http_recovery_timeout, http_recovery_wait, monitor, rebuild, retry_seconds,
};
pub(super) use execute::SendAuthority;
use execute::{Execution, PolicyChoice, RouteFrame, account_target, execute, group_slot};
pub(crate) use health::{Cooldown, CooldownSnapshot, unknown_health};
pub(super) use quota_probe::CheckAccountQuota;
pub(crate) use quota_probe::{QuotaAdmission, status as quota_admission};
pub(super) use tools::ToolHistory;

#[derive(Clone)]
pub(super) struct Selected(pub Selection);
#[derive(Clone)]
pub(super) struct Attempt {
    pub logical_id: String,
}
#[derive(Clone)]
pub(super) struct OpenRouterReply;

#[derive(Default)]
pub(super) struct Runtime {
    turns: Mutex<HashSet<String>>,
    resources: Mutex<HashMap<String, Resource>>,
}

const RECOVERY_PROBE_PREFIX: &str = "probe:";

struct Resource {
    active: u32,
    reserved: usize,
    started: VecDeque<Instant>,
}
impl Resource {
    fn at_limit(&self, limit: &ModelLimit, recent: usize) -> bool {
        (limit.max_concurrent > 0 && self.active >= limit.max_concurrent)
            || (limit.requests_per_minute > 0
                && recent + self.reserved >= limit.requests_per_minute as usize)
    }
}
pub(super) struct TurnGuard {
    runtime: Arc<Runtime>,
    key: String,
}
impl Drop for TurnGuard {
    fn drop(&mut self) {
        if let Ok(mut turns) = self.runtime.turns.lock() {
            turns.remove(&self.key);
        }
    }
}

pub(super) struct CooldownProbe {
    guard: Option<TurnGuard>,
    unloaded: bool,
    recovery: Option<Recovery>,
    store: local_agent_core::StoreWriter,
    checkpointed: AtomicBool,
    owner: String,
    scopes: [String; 4],
    checked_at: i64,
    cooldown_ms: i64,
}

impl Drop for CooldownProbe {
    fn drop(&mut self) {
        if !self.checkpointed.load(Ordering::Acquire) {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let store = self.store.clone();
        let owner = self.owner.clone();
        let guard = self.guard.take();
        let now = chrono::Utc::now().timestamp_millis();
        // One worker per unsettled send. Keep the account reservation until
        // SQLite has converted the checkpoint to a cooldown.
        runtime.spawn_blocking(move || {
            let _guard = guard;
            if let Ok(store) = store.lock() {
                let _ = store.interrupt_service_cooldown_probe(&owner, now);
            }
        });
    }
}

enum ProbeAdmission {
    Ready(Option<Arc<CooldownProbe>>),
    Busy,
}

impl CooldownProbe {
    /// Called on the store worker so reading expiry and reserving a probe are
    /// ordered with recovery and all cooldown writes.
    fn admit(
        store: &Store,
        state: &AppState,
        scopes: [String; 4],
        cooldown: u64,
    ) -> Result<ProbeAdmission, ConfigError> {
        let checked_at = chrono::Utc::now().timestamp_millis();
        if !store.service_recovery_pending(scopes.each_ref().map(String::as_str), checked_at)? {
            return Ok(ProbeAdmission::Ready(None));
        }
        let Ok(guard) = state.observation.policy.probe(&scopes[0]) else {
            return Ok(ProbeAdmission::Busy);
        };
        Ok(ProbeAdmission::Ready(Some(Arc::new(Self {
            guard: Some(guard),
            unloaded: store.service_cooldown_reason(&scopes[1])?.as_deref()
                == Some("model_not_loaded"),
            recovery: None,
            store: state.store.clone(),
            checkpointed: AtomicBool::new(false),
            owner: uuid::Uuid::new_v4().to_string(),
            scopes,
            checked_at,
            cooldown_ms: (cooldown * 1000) as i64,
        }))))
    }

    /// Called before sharing this reservation with the HTTP layer. A
    /// loopback catalog can veto a send, never count as a successful probe.
    async fn prepare(
        probe: &mut Arc<Self>,
        state: &AppState,
        target: &Provider,
        selected: &Selection,
    ) -> Result<Option<(i64, String)>, ConfigError> {
        let this =
            Arc::get_mut(probe).ok_or_else(|| ConfigError::new("conflict", "恢复探测已开始"))?;
        if this.unloaded && crate::provider_models::local_model_missing(state, target).await {
            let until = chrono::Utc::now().timestamp_millis() + this.cooldown_ms;
            let key = this.scopes[1].clone();
            return state
                .route_store()
                .write(move |store| {
                    if store.service_cooldown_reason(&key)?.as_deref() == Some("model_not_loaded") {
                        store.service_set_cooldown(&key, until, "model_not_loaded")?;
                        return Ok(Some((until, "model_not_loaded".into())));
                    }
                    store.service_cooldown(&key)
                })
                .await;
        }
        let account = selected
            .service
            .as_ref()
            .and_then(|s| s.upstream_account.as_ref());
        this.recovery = Some(Recovery::new(target, account, this.checked_at));
        Ok(None)
    }

    pub(super) fn begin_send(
        store: &Store,
        probe: Option<&Self>,
        attempt: Option<(&Dispatch, i64)>,
        quota: Option<QuotaProbeClaim<'_>>,
        boundary: local_agent_core::model_services::policy::SendBoundary<'_>,
    ) -> Result<(), ConfigError> {
        store.service_begin_scoped_send(
            attempt,
            probe.map(|probe| HttpProbeClaim {
                owner: &probe.owner,
                scopes: probe.scopes.each_ref().map(String::as_str),
                checked_at: probe.checked_at,
                cooldown_ms: probe.cooldown_ms,
            }),
            quota,
            boundary,
        )?;
        if let Some(probe) = probe {
            probe.checkpointed.store(true, Ordering::Release);
        }
        Ok(())
    }

    pub(super) fn check_http(
        store: &Store,
        target: &Provider,
        probe: Option<&Self>,
        check_access: bool,
    ) -> Result<Option<Response>, ConfigError> {
        let (account, model) = scopes(target);
        let (access_account, access_model) = if check_access {
            let (account, model) = access_scopes(target);
            if let Some(access) = AccessRejection::active(store, &account, &model)? {
                return Ok(Some(access.response()));
            }
            (account, model)
        } else {
            (String::new(), String::new())
        };
        if let Some((until, cause)) = store
            .service_cooldown(&account)?
            .or(store.service_cooldown(&model)?)
        {
            return Ok(Some(http_cooling(until, &cause)));
        }
        let scopes = [
            account.as_str(),
            model.as_str(),
            access_account.as_str(),
            access_model.as_str(),
        ];
        if !Self::ready_at_send(store, scopes, probe)? {
            return Ok(Some(http_recovery_wait()));
        }
        Ok(None)
    }

    fn ready_at_send(
        store: &Store,
        scopes: [&str; 4],
        probe: Option<&Self>,
    ) -> Result<bool, ConfigError> {
        if !store.service_recovery_pending(scopes, chrono::Utc::now().timestamp_millis())? {
            return Ok(true);
        }
        match probe {
            Some(probe) => store.service_recovery_pending(scopes, probe.checked_at),
            None => Ok(false),
        }
    }

    fn clear(&self, store: &Store) -> Result<(), ConfigError> {
        store.service_clear_cooldown_probe(&self.owner)?;
        self.checkpointed.store(false, Ordering::Release);
        Ok(())
    }

    async fn finished(self: Arc<Self>, state: &AppState) -> Result<(), ConfigError> {
        state
            .route_store()
            .write(move |store| self.clear(store))
            .await
    }

    async fn recovered(self: Arc<Self>, state: &AppState) {
        let receipt = self.recovery.clone();
        let result = state
            .route_store()
            .write(move |store| {
                store.service_recover_cooldowns(
                    &self.scopes.each_ref().map(String::as_str),
                    self.checked_at,
                )?;
                self.clear(store)
            })
            .await;
        if result.is_ok()
            && let Some(receipt) = receipt
        {
            // Keep the store worker free while taking the provider lock.
            let manager = state.providers.clone();
            let _ = crate::blocking::run(move || {
                if let Ok(manager) = manager.lock() {
                    let _ = receipt.record(&manager);
                }
            })
            .await;
        }
    }
}

async fn settle_http_rejection(
    state: &AppState,
    probe: Option<Arc<CooldownProbe>>,
    [account, model]: [String; 2],
    failure: Failure,
    retry: u64,
) -> Result<(), ConfigError> {
    let (scope, reason) = match failure {
        Failure::Rate => (account, "upstream_rate_limit"),
        Failure::Transient => (model, "upstream_failure"),
        Failure::Uncertain => return Ok(()),
        _ => {
            return match probe {
                Some(probe) => probe.finished(state).await,
                None => Ok(()),
            };
        }
    };
    let until = chrono::Utc::now().timestamp_millis() + (retry * 1000) as i64;
    state
        .route_store()
        .write(move |store| {
            store.service_set_cooldown(&scope, until, reason)?;
            if let Some(probe) = probe {
                probe.clear(store)?;
            }
            Ok(())
        })
        .await
}
struct Slot {
    runtime: Arc<Runtime>,
    key: String,
    // The resources lock serializes this flag with the shared counters.
    reserved: AtomicBool,
}
impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut map) = self.runtime.resources.lock()
            && let Some(r) = map.get_mut(&self.key)
        {
            r.active = r.active.saturating_sub(1);
            if self.reserved.load(Ordering::Relaxed) {
                r.reserved -= 1;
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct SendSlots(Vec<Arc<Slot>>);

impl SendSlots {
    pub(super) fn mark_sent(&self) -> Result<(), &'static str> {
        let Some(first) = self.0.first() else {
            return Ok(());
        };
        let mut resources = first
            .runtime
            .resources
            .lock()
            .map_err(|_| "路由状态不可用")?;
        let now = Instant::now();
        for slot in &self.0 {
            if slot.reserved.swap(false, Ordering::Relaxed) {
                let resource = resources.get_mut(&slot.key).expect("active route slot");
                resource.reserved -= 1;
                resource.started.push_back(now);
            }
        }
        Ok(())
    }
}

impl Runtime {
    fn account_has_capacity(&self, key: &str, limit: &ModelLimit) -> bool {
        if limit.max_concurrent == 0 && limit.requests_per_minute == 0 {
            return true;
        }
        self.resources.lock().is_ok_and(|resources| {
            resources.get(key).is_none_or(|resource| {
                let now = Instant::now();
                let expired = resource
                    .started
                    .partition_point(|time| now.duration_since(*time) >= Duration::from_secs(60));
                !resource.at_limit(limit, resource.started.len() - expired)
            })
        })
    }

    pub(super) fn reserve_turn(
        self: &Arc<Self>,
        binding: &str,
        turn: &Turn,
    ) -> Result<TurnGuard, &'static str> {
        self.turn(format!(
            "{}|{}|{}",
            binding,
            turn.session.as_deref().unwrap_or("unknown"),
            turn.digest
        ))
    }

    fn probe(self: &Arc<Self>, account_scope: &str) -> Result<TurnGuard, &'static str> {
        self.turn(format!("{RECOVERY_PROBE_PREFIX}{account_scope}"))
    }

    fn probe_active(&self, account_scope: &str) -> Option<bool> {
        let key = format!("{RECOVERY_PROBE_PREFIX}{account_scope}");
        Some(self.turns.lock().ok()?.contains(&key))
    }

    fn turn(self: &Arc<Self>, key: String) -> Result<TurnGuard, &'static str> {
        let mut turns = self.turns.lock().map_err(|_| "路由状态不可用")?;
        if turns.len() >= 4096 || !turns.insert(key.clone()) {
            return Err("同轮请求仍在执行，请等待完成；未重复发送");
        }
        Ok(TurnGuard {
            runtime: self.clone(),
            key,
        })
    }
    fn slot(self: &Arc<Self>, key: String, limit: &ModelLimit) -> Result<Arc<Slot>, &'static str> {
        let mut map = self.resources.lock().map_err(|_| "路由状态不可用")?;
        let now = Instant::now();
        map.retain(|_, r| {
            r.active > 0
                || r.started
                    .back()
                    .is_some_and(|t| now.duration_since(*t) < Duration::from_secs(60))
        });
        if map.len() >= 4096 && !map.contains_key(&key) {
            return Err("本机来源计数容量已满");
        }
        let r = map.entry(key.clone()).or_insert_with(|| Resource {
            active: 0,
            reserved: 0,
            started: VecDeque::new(),
        });
        while r
            .started
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            r.started.pop_front();
        }
        let used = r.started.len() + r.reserved;
        if r.at_limit(limit, r.started.len()) {
            return Err("来源已达到配置的并发或每分钟请求限制");
        }
        if used >= 1_000_000 {
            return Err("来源请求频率计数已满");
        }
        r.active += 1;
        r.reserved += 1;
        Ok(Arc::new(Slot {
            runtime: self.clone(),
            key,
            reserved: AtomicBool::new(true),
        }))
    }
}

fn account_planning_hint(
    store: &Store,
    billing: &Mutex<crate::billing::Billing>,
    runtime: &Runtime,
    target: &Provider,
    reference: &AccountRef,
    limit: &ModelLimit,
    now: chrono::DateTime<chrono::Utc>,
) -> AccountPlanningHint {
    let blocked = |reason| AccountPlanningHint {
        quota: None,
        blocked: Some(reason),
    };
    let Ok(billing) = billing.lock() else {
        return blocked(Reason::AdmissionFailed);
    };
    let budget = billing.route_budget(store, target, now);
    match quota_admission(store, target, &budget) {
        None => return blocked(Reason::AdmissionFailed),
        Some(QuotaAdmission::Exhausted) => return blocked(Reason::AccountQuotaExhausted),
        Some(QuotaAdmission::Cooling) => return blocked(Reason::RateLimitCooldown),
        Some(QuotaAdmission::Probing) => return blocked(Reason::RecoveryInProgress),
        _ => (),
    }
    let (account_scope, model_scope) = scopes(target);
    match runtime.probe_active(&account_scope) {
        None => return blocked(Reason::AdmissionFailed),
        Some(true) => {
            let (access_account, access_model) = access_scopes(target);
            let keys = [
                account_scope.as_str(),
                model_scope.as_str(),
                access_account.as_str(),
                access_model.as_str(),
            ];
            match store.service_recovery_pending(keys, chrono::Utc::now().timestamp_millis()) {
                Ok(true) => return blocked(Reason::RecoveryInProgress),
                Ok(false) => (),
                Err(_) => return blocked(Reason::AdmissionFailed),
            }
        }
        Some(false) => (),
    }
    if !runtime.account_has_capacity(&model_scope, limit) {
        return blocked(Reason::ConfiguredRateLimit);
    }
    AccountPlanningHint {
        quota: billing.upstream_quota(target, Some(reference), now),
        blocked: None,
    }
}

fn guard_publication(
    store: &local_agent_core::Store,
    plugins: &crate::plugin_host::external::Manager,
    service_id: &str,
    enabled: bool,
) -> Result<(), local_agent_core::providers::ConfigError> {
    if !plugins.policy_needed(service_id) {
        return Ok(());
    }
    let id = store.model_service_operation_store_id()?;
    plugins
        .policy_service_enabled(&id, service_id, enabled)
        .map_err(|e| {
            local_agent_core::providers::ConfigError::new(
                e.code,
                "外部策略绑定仍需核查，未开始新的发送",
            )
        })?;
    plugins
        .policy_publication_guard(&id, service_id, None)
        .map_err(|e| {
            local_agent_core::providers::ConfigError::new(
                e.code,
                "策略发布结果尚未确认，未开始新的发送",
            )
        })
}

fn rule_project(
    store: &local_agent_core::Store,
    sessions: &local_agent_core::sessions::NativeSessions,
    session: Option<&str>,
    agent: &str,
) -> Option<String> {
    session
        .and_then(|id| id.split_once(':'))
        .filter(|(family, _)| *family == agent)
        .and_then(|(family, id)| sessions.cached_route_project(family, id))
        .filter(|id| {
            store
                .native_sources()
                .is_ok_and(|sources| sources.iter().any(|source| source == agent))
                && store.hidden_projects().is_ok_and(|hidden| {
                    local_agent_core::projects::visibility::ensure_visible(id, &hidden).is_ok()
                })
        })
}

pub(super) struct DispatchInputs<'a> {
    pub analysis: serde_json::Value,
    pub turn: Turn,
    pub turn_guard: TurnGuard,
    pub facts: RuleFacts,
    pub journal: &'a mut trace::Journal,
}

pub(super) async fn dispatch(
    state: AppState,
    binding: super::proxy::Forward,
    mut parts: Parts,
    body: Bytes,
    selected: Selection,
    inputs: DispatchInputs<'_>,
) -> Response {
    let DispatchInputs {
        analysis,
        turn,
        turn_guard: guard,
        mut facts,
        journal,
    } = inputs;
    let streamed = facts.stream;
    let guard = Arc::new(guard);
    let routing_started = tokio::time::Instant::now();
    let context = parts
        .extensions
        .get::<crate::gateway::dynamic::Context>()
        .expect("authenticated dynamic context");
    let binding_id = context.binding.id.clone();
    let runtime = state.observation.policy.clone();
    let mut inputs = nested::PlanningFacts {
        windows: windows::Windows::new(analysis, &facts.agent, &selected),
        facts: facts.clone(),
        excerpt: parts
            .extensions
            .remove::<intent::IntentInput>()
            .map(|input| input.0),
        send_context: intent::SendContext {
            scope: parts.extensions.get::<super::budget::Scope>().cloned(),
            key: parts
                .extensions
                .get::<local_agent_core::routing::chat::SendFence>()
                .cloned(),
        },
    };
    if selected.fresh
        && let Some(service) = selected.service.as_ref().filter(|s| s.mode == "default")
        && let Some(session) = turn.session.as_ref()
        && inputs.excerpt.is_some()
    {
        let prepared = {
            let state = state.clone();
            let service = service.clone();
            let turn = turn.clone();
            let mut metadata = RuleFacts {
                agent: facts.agent.clone(),
                agent_product_id: facts.agent_product_id.clone(),
                tools: facts.tools,
                stream: facts.stream,
                input_tokens: facts.input_tokens,
                ..Default::default()
            };
            state
                .route_store()
                .read(move |store| {
                    let published = store.model_service_version(&service.service_version_id)?;
                    if published.routing_policy.intent_classifier.is_none() {
                        return Ok(None);
                    }
                    if published
                        .routing_policy
                        .rules
                        .iter()
                        .any(|rule| rule.project_id.is_some())
                    {
                        metadata.project_id = rule_project(
                            store,
                            &state.sessions,
                            turn.session.as_deref(),
                            &metadata.agent,
                        );
                    }
                    Ok(intent::prepare(&published, &service, &metadata))
                })
                .await
        };
        if let Ok(Some((classifier, labels))) = prepared
            && let Some(input) = inputs.excerpt.take()
        {
            let key = IntentTurn {
                binding: binding_id.clone(),
                session: session.clone(),
                digest: turn.digest.clone(),
            };
            if let Some(memory) = parts.extensions.get::<crate::task_memory::Organization>() {
                memory.mark_started();
            }
            facts.intent = intent::classify(
                &state,
                &runtime,
                classifier,
                labels,
                Some(input),
                key,
                inputs.send_context.clone(),
            )
            .await;
        }
    }
    let started = {
        let binding = binding_id.clone();
        let turn = turn.clone();
        let selected = selected.clone();
        let plugins = state.plugins.clone();
        let billing = state.billing.clone();
        let runtime = state.observation.policy.clone();
        let sessions = state.sessions.clone();
        let batches = parts
            .extensions
            .get::<ToolHistory>()
            .map(|history| history.batches.clone());
        let guard = guard.clone();
        state
            .route_store()
            .write(move |store| {
                // This task can outlive the caller while it waits for the store.
                let _guard = guard;
                if (selected.fresh || batches.is_some())
                    && let Some(service) = &selected.service
                    && plugins.policy_needed(&service.service_id)
                {
                    let published = store.model_service_version(&service.service_version_id)?;
                    guard_publication(
                        store,
                        &plugins,
                        &service.service_id,
                        published.routing_policy.enabled,
                    )?;
                }
                if let Some(batches) = batches
                    && let Some(plan) =
                        store.service_tool_dispatch(&binding, &turn, &selected, &batches)?
                {
                    return Ok(Some(plan));
                }
                let now = chrono::Utc::now();
                store.service_dispatch(
                    &binding,
                    &turn,
                    &selected,
                    |needs_project| {
                        if needs_project {
                            facts.project_id = rule_project(
                                store,
                                &sessions,
                                turn.session.as_deref(),
                                &facts.agent,
                            );
                        }
                        facts
                    },
                    |target, reference, limit| {
                        account_planning_hint(
                            store, &billing, &runtime, target, reference, limit, now,
                        )
                    },
                )
            })
            .await
    };
    let plan = match started {
        Ok(p) => p,
        Err(error) if error.code == "route_turn_superseded" => {
            journal.note(&selected, Reason::AdmissionFailed);
            return super::proxy::route_conflict(&error);
        }
        Err(error) if error.code == "account_affinity_unavailable" => {
            journal.note(&selected, Reason::StrictAffinity);
            return rejection(StatusCode::CONFLICT, &error.message);
        }
        Err(error) if error.code == "dispatch_not_committed" => {
            journal.note(&selected, Reason::ConfirmedTurnRequired);
            return rejection(StatusCode::CONFLICT, &error.message);
        }
        Err(error) if error.code == "tool_step_replayed" => {
            journal.duplicate(&selected);
            return tools::conflict(&error.message);
        }
        Err(error) if error.code == "dispatch_already_committed" => {
            journal.note(&selected, Reason::EarlierCandidateAccepted);
            return rejection(StatusCode::CONFLICT, &error.message);
        }
        Err(error) => {
            if error.code == "dispatch_uncertain" {
                journal.note(&selected, Reason::OutcomeUnknown);
                journal.uncertain();
            } else {
                journal.note(&selected, Reason::AdmissionFailed);
            }
            return rejection(
                if [
                    "busy",
                    "unavailable",
                    "service_unavailable",
                    "routing_unavailable",
                    "result_pending",
                    "invalid_record",
                    "grant_revoked",
                ]
                .contains(&error.code.as_str())
                {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    StatusCode::CONFLICT
                },
                "原请求尚未确认或候选正在冷却；未重复发送，请稍后重试或开始新轮次",
            );
        }
    };
    let Some(plan) = plan else {
        if let Some(budget) = selected.service.as_ref().and_then(|s| s.budget.as_ref())
            && super::context_budget::over_limit(budget)
        {
            journal.note(&selected, Reason::ContextWindowExceeded);
            return inputs.windows.rejection(budget);
        }
        return pinned::dispatch_pinned(
            state, binding, parts, body, selected, binding_id, turn, streamed, guard, runtime,
            journal,
        )
        .await;
    };
    let mut candidates = plan.candidates.clone();
    journal.extend(plan.skipped.iter().cloned());
    let scope = plan
        .candidates
        .first()
        .and_then(|candidate| candidate.service.as_ref())
        .or(selected.service.as_ref())
        .map(nested::Scope::root);
    let mut window_reason = None;
    let choice = if plan.fallback.is_none()
        && let Some(scope) = &scope
    {
        let filtered = inputs
            .windows
            .filter(&mut candidates, &plan.policy, journal)
            .await;
        match filtered {
            Ok(true) if candidates.is_empty() => {
                let _ = state
                    .route_store()
                    .write(move |store| store.service_dispatch_unsent(&plan))
                    .await;
                return inputs
                    .windows
                    .overflow_response()
                    .expect("only rejected candidates were filtered");
            }
            Err(error) => {
                let _ = state
                    .route_store()
                    .write(move |store| store.service_dispatch_unsent(&plan))
                    .await;
                return rejection(StatusCode::SERVICE_UNAVAILABLE, &error.message);
            }
            Ok(true) => window_reason = Some("context_window"),
            Ok(false) => {}
        }
        match nested::rank(
            &state,
            scope,
            &mut candidates,
            &plan.policy,
            routing_started + Duration::from_secs(plan.policy.deadline_seconds),
            journal,
        )
        .await
        {
            Ok(choice) => choice,
            Err(error) => {
                journal.remaining(&candidates, &plan.policy, Reason::PolicyUnavailable);
                let _ = state
                    .route_store()
                    .write(move |store| store.service_dispatch_finish(&plan, false))
                    .await;
                let message = match error.code {
                    "deadline_exceeded" => "外部策略处理超时，未发送答复模型请求。",
                    "resource_limit" => "外部策略达到执行资源限制，未发送答复模型请求。",
                    _ => {
                        "外部策略无法核查，未发送答复模型请求；请检查授权、版本绑定或已选的失败处理方式"
                    }
                };
                return (StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"type":"error","error":{"type":"api_error","code":error.code,"message":message}}))).into_response();
            }
        }
    } else {
        None
    };
    if plan.is_tool_step() {
        // A recovered preferred member must not preempt a healthy continuation.
        // An external policy can remove a candidate, never add one back here.
        if let Some(index) = candidates.iter().position(|s| {
            s.version.id == selected.version.id
                && s.service.as_ref().and_then(|s| s.upstream_account.as_ref())
                    == selected
                        .service
                        .as_ref()
                        .and_then(|s| s.upstream_account.as_ref())
        }) {
            candidates[..=index].rotate_right(1);
        }
    }
    let new_turn = selected.fresh
        && matches!(selected.reason.as_str(), "new_session" | "new_user_turn")
        && !turn.continuation
        && turn.session.is_some();
    if (new_turn || plan.is_tool_step()) && choice.is_none() && plan.fallback.is_none() {
        if new_turn {
            super::model_latency::prioritize(&state, &mut candidates).await;
        }
        if inputs.facts.tools && windows::prefer_tool_room(&mut candidates, &inputs.windows) {
            journal.note(&selected, Reason::ToolHeadroom);
            window_reason.get_or_insert("tool_headroom");
        }
    }
    execute(
        state,
        binding,
        parts,
        body,
        guard,
        plan,
        Execution {
            window_reason,
            scope,
            choice,
            candidates,
            started: routing_started,
            inputs,
            journal,
        },
    )
    .await
}
