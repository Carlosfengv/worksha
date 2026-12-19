use super::{
    AccessRejection, CheckAccountQuota, ConfirmedQuota, CooldownProbe, Failure, ProbeAdmission,
    QuotaFailure, Runtime, SendSlots, Slot, StreamHealth, TurnGuard, admission_reason, failure,
    held, monitor, nested, preflight, quota_blocked, rebuild, recovery, rejection, retry_seconds,
    trace,
};
use crate::AppState;
use axum::{
    body::{Body, Bytes},
    http::{StatusCode, request::Parts},
    response::Response,
};
use local_agent_core::{
    Provider,
    model_services::policy::{
        Dispatch, FailedAttemptAdmission, RouteDecision, RouteDecisionReason as Reason,
        RoutingPolicy, access_scopes, scopes,
    },
    providers::ConfigError,
    routing::{Selection, Turn},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

pub(super) async fn account_target(
    state: &AppState,
    selected: &Selection,
) -> Result<(Provider, Option<String>, bool), local_agent_core::providers::ConfigError> {
    let provider = selected.version.provider.clone();
    let account = selected
        .service
        .as_ref()
        .and_then(|s| s.upstream_account.clone());
    if account.is_none() && !crate::billing::route_budget_supported(&provider) {
        return Ok((provider, None, false));
    }
    let state = state.clone();
    state
        .route_store()
        .read(move |store| {
            let (target, label) = if let Some(account) = &account {
                let (target, saved) = store.upstream_account_target(&provider, account)?;
                (target, Some(saved.label))
            } else {
                (provider, None)
            };
            let exhausted = state.billing.lock().is_ok_and(|billing| {
                billing
                    .route_budget(store, &target, chrono::Utc::now())
                    .exhausted
            });
            Ok((target, label, exhausted))
        })
        .await
}

pub(super) type PolicyChoice = crate::plugin_host::external::policy::Choice;

pub(super) struct Execution<'a> {
    pub(super) window_reason: Option<&'static str>,
    pub(super) scope: Option<nested::Scope>,
    pub(super) choice: Option<PolicyChoice>,
    pub(super) candidates: Vec<Selection>,
    pub(super) started: tokio::time::Instant,
    pub(super) inputs: nested::PlanningFacts,
    pub(super) journal: &'a mut trace::Journal,
}

pub(super) struct RouteFrame {
    pub(super) scope: Option<nested::Scope>,
    pub(super) policy: RoutingPolicy,
    pub(super) candidates: std::vec::IntoIter<Selection>,
    pub(super) deprioritized: Vec<RouteDecision>,
    pub(super) deadline: tokio::time::Instant,
    pub(super) attempts: u8,
    pub(super) failure: Option<Failure>,
    pub(super) ended: bool,
    pub(super) choice: Option<PolicyChoice>,
    pub(super) group_slot: Option<Arc<Slot>>,
    pub(super) group: Option<recovery::CandidateKey>,
}

impl RouteFrame {
    pub(super) fn expired(&self) -> bool {
        self.limit_reason().is_some()
    }

    pub(super) fn limit_reason(&self) -> Option<Reason> {
        if self.attempts >= self.policy.max_attempts {
            Some(Reason::AttemptLimit)
        } else if tokio::time::Instant::now() >= self.deadline {
            Some(Reason::Deadline)
        } else {
            None
        }
    }

    pub(super) fn record_remaining(&self, journal: &mut trace::Journal, reason: Reason) {
        if reason != Reason::EarlierCandidateAccepted || self.deprioritized.is_empty() {
            journal.remaining(self.candidates.as_slice(), &self.policy, reason);
            return;
        }
        journal.extend(self.candidates.as_slice().iter().filter_map(|target| {
            let service = target.service.as_ref()?;
            let mut decision = RouteDecision::candidate(service, &self.policy, reason);
            if let Some(planning) = self.deprioritized.iter().find(|candidate| {
                candidate.account_position == decision.account_position
                    && candidate.path == decision.path
            }) {
                decision.reason = planning.reason;
            }
            Some(decision)
        }));
    }

    fn fail(&mut self, kind: Failure) {
        self.failure = Some(kind);
        self.ended = !self.policy.enabled
            || !match kind {
                Failure::Rate | Failure::Quota(_) => self.policy.fallback_on_rate_limit,
                Failure::Access(_) => self.policy.fallback_on_access_denied,
                Failure::Transient | Failure::Context => self.policy.fallback_on_failure,
                Failure::Stop | Failure::Uncertain => false,
            };
    }

    fn next(&mut self) -> Option<Selection> {
        if self.ended || self.expired() {
            return None;
        }
        self.candidates.next()
    }
}

#[derive(Clone, Default)]
pub(in crate::observation) struct SendAuthority {
    external: Vec<PolicyChoice>,
    native_scopes: Vec<String>,
}

impl SendAuthority {
    fn from_frames(frames: &[RouteFrame]) -> Self {
        let mut authority = Self::default();
        for frame in frames {
            if let Some(choice) = &frame.choice {
                authority.external.push(choice.clone());
            } else if let Some(scope) = &frame.scope {
                authority
                    .native_scopes
                    .push(scope.reference.service_id.clone());
            }
        }
        authority
    }

    pub(in crate::observation) fn valid(
        &self,
        plugins: &crate::plugin_host::external::Manager,
    ) -> bool {
        self.external
            .iter()
            .all(|choice| plugins.policy_choice_check(choice).is_ok())
            && self
                .native_scopes
                .iter()
                .all(|id| !plugins.policy_needed(id))
    }
}

async fn frames_authorized(state: &AppState, frames: &[RouteFrame]) -> bool {
    for frame in frames {
        if let Some(choice) = &frame.choice {
            if state.plugins.policy_choice_alive(choice).await.is_err() {
                return false;
            }
        } else if frame
            .scope
            .as_ref()
            .is_some_and(|scope| state.plugins.policy_needed(&scope.reference.service_id))
        {
            return false;
        }
    }
    true
}

pub(super) fn group_slot(
    runtime: &Arc<Runtime>,
    scope: &nested::Scope,
    model_id: &str,
    policy: &RoutingPolicy,
) -> Result<Option<Arc<Slot>>, &'static str> {
    let limit = policy.limit(model_id);
    if !policy.enabled || (limit.max_concurrent == 0 && limit.requests_per_minute == 0) {
        return Ok(None);
    }
    runtime
        .slot(
            format!("group:{}:{model_id}", scope.reference.service_id),
            &limit,
        )
        .map(Some)
}

pub(super) async fn execute(
    state: AppState,
    binding: crate::observation::proxy::Forward,
    parts: Parts,
    body: Bytes,
    guard: Arc<TurnGuard>,
    plan: Dispatch,
    routing: Execution<'_>,
) -> Response {
    let plan = Arc::new(plan);
    let Execution {
        window_reason,
        scope,
        choice,
        candidates,
        started,
        mut inputs,
        journal,
    } = routing;
    let runtime = state.observation.policy.clone();
    let first = candidates.first().and_then(|s| s.service.as_ref());
    let budget_downgrade = parts
        .extensions
        .get::<crate::observation::budget::Scope>()
        .is_some_and(|scope| scope.fallback.is_some());
    let initial_reason = if let Some(reason) = window_reason {
        Some(reason.to_owned())
    } else if first.is_some_and(|s| {
        s.routing_rule
            .as_ref()
            .is_some_and(|rule| rule.model_id == s.model_id)
    }) {
        None
    } else if choice.as_ref().is_some_and(|c| c.order.is_some()) {
        Some("policy_order".into())
    } else {
        first
            .filter(|s| {
                s.preferred_model_id
                    .as_deref()
                    .is_some_and(|id| id != s.model_id)
            })
            .map(|_| "preferred_unavailable".into())
    };
    let recovery::Running {
        mut frames,
        mut tried,
        mut reason,
        mut last,
        mut skipped_targets,
        mut rejected_access,
    } = if let Some(checkpoint) = &plan.fallback {
        match recovery::restore(&state, &plan, checkpoint, scope).await {
            Ok(running) => running,
            Err(error) => {
                let (status, reason) = match error.code.as_str() {
                    "route_capacity" => {
                        (StatusCode::TOO_MANY_REQUESTS, Reason::ConfiguredRateLimit)
                    }
                    "grant_revoked" => (StatusCode::SERVICE_UNAVAILABLE, Reason::PolicyUnavailable),
                    _ => (StatusCode::SERVICE_UNAVAILABLE, Reason::AdmissionFailed),
                };
                journal.remaining(&candidates, &plan.policy, reason);
                return rejection(status, &error.message);
            }
        }
    } else {
        recovery::Running {
            frames: vec![RouteFrame {
                scope,
                policy: plan.policy.clone(),
                candidates: candidates.into_iter(),
                deprioritized: plan.deprioritized.clone(),
                deadline: started + Duration::from_secs(plan.policy.deadline_seconds),
                attempts: 0,
                failure: None,
                ended: false,
                choice,
                group_slot: None,
                group: None,
            }],
            tried: 0,
            reason: initial_reason,
            last: None,
            skipped_targets: HashMap::new(),
            rejected_access: HashSet::new(),
        }
    };
    let mut stop_reason = None;
    let mut local = super::local::Checks::default();
    let mut offline = None;
    while !frames.is_empty() {
        if let Some(index) = frames.iter().position(RouteFrame::expired)
            && index + 1 < frames.len()
        {
            let limit = frames[index].limit_reason().unwrap_or(Reason::Deadline);
            for frame in frames[index + 1..].iter().rev() {
                frame.record_remaining(journal, limit);
            }
            let failure = frames[index + 1..]
                .iter()
                .rev()
                .find_map(|frame| frame.failure);
            frames.truncate(index + 1);
            if failure.is_some() {
                frames[index].failure = failure;
            }
        }
        let frame = frames.last_mut().expect("active route scope");
        let Some(mut selected) = frame.next() else {
            let finished = frames.pop().expect("active route scope");
            finished.record_remaining(
                journal,
                finished.limit_reason().unwrap_or(Reason::FallbackStopped),
            );
            if let Some(parent) = frames.last_mut() {
                parent.fail(finished.failure.unwrap_or(Failure::Transient));
            }
            continue;
        };
        // A restored checkpoint can only lose candidates, never acquire
        // a new one. Its request body or output allowance may have changed.
        if plan.fallback.is_some() {
            match inputs.windows.fits(&mut selected).await {
                Ok(true) => {}
                Ok(false) => {
                    journal.candidate(&selected, &frame.policy, Reason::ContextWindowExceeded);
                    continue;
                }
                Err(error) => return rejection(StatusCode::SERVICE_UNAVAILABLE, &error.message),
            }
        }
        let deadline = frame.deadline;
        let model_id = if let Some(scope) = &frame.scope {
            let Some(id) = scope.model_id(&selected) else {
                journal.note(&selected, Reason::AdmissionFailed);
                break;
            };
            id
        } else {
            ""
        };
        if selected
            .service
            .as_ref()
            .is_some_and(|s| s.pending_child.is_some())
        {
            let Some(scope) = &frame.scope else { break };
            let slot = match group_slot(&runtime, scope, model_id, &frame.policy) {
                Ok(slot) => slot,
                Err(_) => {
                    journal.candidate(&selected, &frame.policy, Reason::ConfiguredRateLimit);
                    reason = Some("configured_rate_limit".into());
                    frame.fail(Failure::Rate);
                    continue;
                }
            };
            if !frames_authorized(&state, &frames).await {
                journal.note(&selected, Reason::PolicyUnavailable);
                return last.unwrap_or_else(|| {
                    rejection(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "原路由策略授权已变更，未发送备用请求",
                    )
                });
            }
            match tokio::time::timeout_at(
                deadline,
                nested::open(
                    &state,
                    plan.clone(),
                    selected.clone(),
                    &mut inputs,
                    deadline,
                    SendAuthority::from_frames(&frames),
                    journal,
                ),
            )
            .await
            {
                Ok(Ok((scope, child, deadline, choice))) => frames.push(RouteFrame {
                    scope: Some(scope),
                    policy: child.policy,
                    candidates: child.candidates.into_iter(),
                    deprioritized: child.deprioritized,
                    deadline,
                    attempts: 0,
                    failure: None,
                    ended: false,
                    choice,
                    group_slot: slot,
                    group: Some(recovery::CandidateKey::of(&selected)),
                }),
                Ok(Err(error)) if error.code == "context_window" => {
                    journal.note(&selected, Reason::ContextWindowExceeded);
                    reason = Some("context_window".into());
                }
                Ok(Err(error)) if error.code == "account_affinity_unavailable" => {
                    journal.note(&selected, Reason::StrictAffinity);
                    stop_reason = Some(Reason::StrictAffinity);
                    last = Some(rejection(StatusCode::CONFLICT, &error.message));
                    break;
                }
                outcome => {
                    journal.note(
                        &selected,
                        if outcome.is_err() {
                            Reason::Deadline
                        } else {
                            Reason::ChildUnavailable
                        },
                    );
                    last = Some(rejection(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "子服务没有可用的路由",
                    ));
                    reason = Some("child_service_unavailable".into());
                    frames
                        .last_mut()
                        .expect("active parent scope")
                        .fail(Failure::Transient);
                }
            }
            continue;
        }
        let strict = selected
            .service
            .as_ref()
            .is_some_and(local_agent_core::model_services::ServiceSelection::has_strict_account);
        if strict {
            stop_reason = Some(Reason::StrictAffinity);
        }
        let limit = frame.policy.limit(model_id);
        let cooldown = frame.policy.cooldown_seconds;
        let (target, label, exhausted) = match account_target(&state, &selected).await {
            Ok(target) => target,
            Err(e) if e.code == "account_unavailable" => {
                journal.candidate(&selected, &frame.policy, Reason::AccountUnavailable);
                if strict {
                    last = Some(rejection(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "此会话固定的上游账号不可用，请恢复账号或开启新会话",
                    ));
                    break;
                }
                frame.failure = Some(Failure::Transient);
                reason = Some("account_unavailable".into());
                continue;
            }
            Err(_) => {
                journal.candidate(&selected, &frame.policy, Reason::AdmissionFailed);
                break;
            }
        };
        let (account, model) = scopes(&target);
        let (access_account, access_model) = access_scopes(&target);
        let known_access = if rejected_access.contains(&access_account) {
            Some(AccessRejection::Credential)
        } else if rejected_access.contains(&access_model) {
            Some(AccessRejection::Model)
        } else {
            None
        };
        let prior = skipped_targets.get(&model).copied();
        let availability = {
            let access_account = access_account.clone();
            let access_model = access_model.clone();
            let account = account.clone();
            let model = model.clone();
            let state = state.clone();
            state
                .route_store()
                .write(move |store| {
                    let access = match known_access {
                        Some(access) => Some(access),
                        None => AccessRejection::active(store, &access_account, &access_model)?,
                    };
                    if access.is_some() || exhausted || prior.is_some() {
                        return Ok((access, None, ProbeAdmission::Ready(None)));
                    }
                    let cooling = store
                        .service_cooldown(&account)?
                        .or(store.service_cooldown(&model)?);
                    let probe = if cooling.is_none() {
                        CooldownProbe::admit(
                            store,
                            &state,
                            [account, model, access_account, access_model],
                            cooldown,
                        )?
                    } else {
                        ProbeAdmission::Ready(None)
                    };
                    Ok((None, cooling, probe))
                })
                .await
        };
        let Ok((blocked, mut cooling, mut probe)) = availability else {
            journal.candidate(&selected, &frame.policy, Reason::AdmissionFailed);
            break;
        };
        if let Some(access) = blocked {
            journal.candidate(&selected, &frame.policy, access.trace_reason());
            last = Some(access.response());
            if strict {
                break;
            }
            reason = Some(access.reason().into());
            frame.fail(Failure::Access(access));
            continue;
        }
        // Reuse the first failure category when another branch names this target.
        if let Some(kind) = prior {
            journal.candidate(&selected, &frame.policy, Reason::DuplicateTarget);
            if strict {
                break;
            }
            frame.fail(kind);
            continue;
        }
        if exhausted {
            journal.candidate(&selected, &frame.policy, Reason::AccountQuotaExhausted);
            last = Some(quota_blocked());
            if strict {
                break;
            }
            let kind = Failure::Quota(QuotaFailure::Exhausted);
            skipped_targets.insert(model, kind);
            frame.fail(kind);
            reason = Some("account_quota_exhausted".into());
            continue;
        }
        // Access, quotas, cooldown and single-flight recovery take precedence.
        // A failed handshake never reserves an inference slot or spends a send.
        if cooling.is_none()
            && let ProbeAdmission::Ready(guard) = &probe
            && let Some(failure) = local
                .check(&state, &target, guard.as_deref(), deadline)
                .await
        {
            journal.candidate(&selected, &frame.policy, failure.decision());
            offline = Some(failure);
            if strict {
                break;
            }
            reason = Some(failure.fallback().into());
            skipped_targets.insert(model, Failure::Transient);
            frame.fail(Failure::Transient);
            continue;
        }
        if let ProbeAdmission::Ready(Some(guard)) = &mut probe {
            match CooldownProbe::prepare(guard, &state, &target, &selected).await {
                Ok(result) => cooling = result,
                Err(_) => {
                    journal.candidate(&selected, &frame.policy, Reason::AdmissionFailed);
                    break;
                }
            }
        }
        if let Some((_, cause)) = cooling {
            let rate = matches!(
                cause.as_str(),
                "upstream_rate_limit" | "verification_rate_limit"
            );
            journal.candidate(
                &selected,
                &frame.policy,
                if rate {
                    Reason::RateLimitCooldown
                } else {
                    Reason::FailureCooldown
                },
            );
            if strict {
                last = Some(rejection(
                    StatusCode::TOO_MANY_REQUESTS,
                    "此会话固定的上游账号正在冷却，请稍后重试",
                ));
                break;
            }
            reason = Some(
                if rate {
                    "rate_limit_cooldown"
                } else {
                    "failure_cooldown"
                }
                .into(),
            );
            let kind = if rate {
                Failure::Rate
            } else {
                Failure::Transient
            };
            skipped_targets.insert(model, kind);
            frame.fail(kind);
            continue;
        }
        let mut probe = match probe {
            ProbeAdmission::Ready(probe) => probe,
            ProbeAdmission::Busy => {
                journal.candidate(&selected, &frame.policy, Reason::RecoveryInProgress);
                if strict {
                    last = Some(rejection(
                        StatusCode::TOO_MANY_REQUESTS,
                        "此会话固定的上游账号正在探测恢复，请稍后重试",
                    ));
                    break;
                }
                skipped_targets.insert(model, Failure::Transient);
                frame.failure = Some(Failure::Transient);
                reason = Some("recovery_probe_in_progress".into());
                continue;
            }
        };
        let slot = match runtime.slot(model.clone(), &limit) {
            Ok(s) => s,
            Err(_) => {
                journal.candidate(&selected, &frame.policy, Reason::ConfiguredRateLimit);
                if strict {
                    last = Some(rejection(
                        StatusCode::TOO_MANY_REQUESTS,
                        "此会话固定的上游账号已达到本机限额，请稍后重试",
                    ));
                    break;
                }
                skipped_targets.insert(model, Failure::Rate);
                reason = Some("configured_rate_limit".into());
                frame.fail(Failure::Rate);
                continue;
            }
        };
        // Keep the original checkpoint when a grant is revoked between candidates.
        if !frames_authorized(&state, &frames).await {
            journal.note(&selected, Reason::PolicyUnavailable);
            return last.unwrap_or_else(|| {
                rejection(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "原路由策略授权已变更，未发送备用请求",
                )
            });
        }
        if tokio::time::Instant::now() >= deadline {
            journal.note(&selected, Reason::Deadline);
            if strict {
                last = Some(rejection(
                    StatusCode::GATEWAY_TIMEOUT,
                    "此会话固定的上游账号已超过等待时间，请稍后重试",
                ));
                break;
            }
            continue;
        }
        tried += 1;
        for frame in &mut frames {
            frame.attempts += 1;
        }
        if let Some(service) = &mut selected.service {
            service.attempt = tried;
            if budget_downgrade {
                service.fallback_reason = Some("budget_downgraded".into());
            } else if let Some(reason) = &reason {
                service.fallback_reason = Some(reason.clone());
            }
            service.upstream_account_label = label;
        }
        let attempt = {
            let plan = plan.clone();
            let selected = selected.clone();
            state
                .route_store()
                .write(move |store| store.service_attempt(&plan, &selected))
                .await
        };
        let Ok(attempt) = attempt else {
            journal.note(&selected, Reason::AdmissionFailed);
            break;
        };
        let mut req = rebuild(&parts, &body, &selected);
        let sent = journal.send_evidence(Some((plan.clone(), attempt)), true);
        req.extensions_mut().insert(sent.clone());
        if let Some(probe) = &probe {
            req.extensions_mut().insert(probe.clone());
        }
        req.extensions_mut()
            .insert(SendAuthority::from_frames(&frames));
        req.extensions_mut().insert(SendSlots(
            frames
                .iter()
                .filter_map(|frame| frame.group_slot.clone())
                .chain(std::iter::once(slot.clone()))
                .collect(),
        ));
        let quota = selected
            .service
            .as_ref()
            .filter(|service| {
                service.upstream_account.is_some()
                    || crate::billing::route_budget_supported(&target)
            })
            .map(|_| CheckAccountQuota::new(cooldown, state.store.clone(), inputs.facts.stream));
        if let Some(check) = &quota {
            req.extensions_mut().insert(check.clone());
        }
        let result = tokio::time::timeout_at(deadline, async {
            let response = Box::pin(crate::observation::proxy::forward(
                state.clone(),
                binding.clone(),
                req,
            ))
            .await;
            let response =
                preflight(response, &binding.client_protocol, inputs.facts.stream).await?;
            if plan.is_tool_step()
                && plan.candidates.first().is_some_and(|original| {
                    original.version.id != selected.version.id
                        || original
                            .service
                            .as_ref()
                            .and_then(|s| s.upstream_account.as_ref())
                            != selected
                                .service
                                .as_ref()
                                .and_then(|s| s.upstream_account.as_ref())
                })
                && let Some(history) = parts.extensions.get::<super::ToolHistory>()
            {
                return history
                    .protect(response, &binding.client_protocol, inputs.facts.stream)
                    .await;
            }
            Ok(response)
        })
        .await;
        let response = match result {
            Ok(Ok(response)) => {
                let status = response.status().as_u16();
                let streaming = inputs.facts.stream && response.status().is_success();
                if !streaming && let Some(check) = &quota {
                    check.settle(true, 0).await;
                }
                let saved = {
                    let plan = plan.clone();
                    let winner = selected.clone();
                    state
                        .route_store()
                        .write(move |store| {
                            store.service_commit_attempt(&plan, &winner, attempt, status, streaming)
                        })
                        .await
                };
                if saved.is_err() {
                    for frame in frames.iter().rev() {
                        frame.record_remaining(journal, Reason::FallbackStopped);
                    }
                    return rejection(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "最终路由未能持久保存，未提交模型输出",
                    );
                }
                if !response.status().is_success() {
                    if let Some(probe) = probe.take() {
                        let _ = probe.finished(&state).await;
                    }
                    journal.note(&selected, Reason::FallbackStopped);
                    return response;
                }
                if !inputs.facts.stream
                    && let Some(probe) = probe.take()
                {
                    probe.recovered(&state).await;
                }
                let response = monitor(
                    response,
                    state.clone(),
                    &binding.client_protocol,
                    model,
                    cooldown,
                    StreamHealth {
                        probe,
                        quota: quota.filter(|check| inputs.facts.stream && check.is_probing()),
                        attempt: inputs.facts.stream.then_some(attempt),
                    },
                );
                for frame in frames.iter().rev() {
                    frame.record_remaining(journal, Reason::EarlierCandidateAccepted);
                }
                if budget_downgrade {
                    journal.note(&selected, Reason::BudgetDowngraded);
                }
                // Candidates suppress recursive admission; this committed dispatch is
                // nevertheless the first response of a confirmed new user turn.
                selected.fresh = !plan.is_tool_step();
                let response = crate::observation::route_notices::apply(
                    response,
                    state.clone(),
                    plan.binding.clone(),
                    Turn {
                        session: Some(plan.session.clone()),
                        digest: plan.turn.clone(),
                        chain: vec![],
                        continuation: plan.is_tool_step(),
                        portable: true,
                    },
                    selected,
                    &body,
                );
                let groups: Vec<_> = frames
                    .into_iter()
                    .filter_map(|frame| frame.group_slot)
                    .collect();
                return held(response, (guard, slot, groups));
            }
            Ok(Err(response)) => response,
            Err(_) => {
                if let Some(check) = &quota {
                    check.settle(false, cooldown).await;
                }
                let was_sent = sent.was_sent();
                let reason = if was_sent {
                    Reason::UpstreamOutcomeUnconfirmed
                } else {
                    Reason::Deadline
                };
                let frame = frames.last().expect("active leaf scope");
                journal.candidate(&selected, &frame.policy, reason);
                for frame in frames.iter().rev() {
                    frame.record_remaining(
                        journal,
                        if was_sent {
                            Reason::OutcomeUnknown
                        } else {
                            Reason::Deadline
                        },
                    );
                }
                let saved = state
                    .route_store()
                    .write(move |store| {
                        if was_sent {
                            store.service_attempt_result(attempt, 504, "outcome_unknown")
                        } else {
                            store.service_deadline_before_send(&plan, attempt)
                        }
                    })
                    .await;
                if was_sent {
                    // A charged generation may still exist upstream. Keep pending across restart.
                    journal.uncertain();
                    return rejection(
                        StatusCode::GATEWAY_TIMEOUT,
                        "请求等待超时，上游结果未确认；未自动重复发送",
                    );
                }
                return if saved.is_ok() {
                    rejection(
                        StatusCode::GATEWAY_TIMEOUT,
                        "准备上游请求超时，本次候选未发送，请稍后重试",
                    )
                } else {
                    rejection(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "本次候选未发送，路由恢复状态未能保存，请开启新轮次",
                    )
                };
            }
        };
        let status = response.status();
        let was_sent = sent.was_sent();
        let mut kind = failure(status, &response);
        if was_sent
            && matches!(kind, Failure::Stop)
            && response
                .extensions()
                .get::<crate::observation::context_budget::ConfirmedOverflow>()
                .is_some()
            && let Some(service) = selected.service.as_ref().filter(|s| s.mode == "default")
        {
            // A provider rejected the estimate before generating anything.
            // Persist only strictly larger remaining targets in the checkpoint.
            kind = Failure::Context;
            for frame in &mut frames {
                let mut remaining = std::mem::take(&mut frame.candidates).collect::<Vec<_>>();
                remaining.retain(|candidate| {
                    if candidate.service.as_ref().is_some_and(|s| {
                        s.capabilities.context_window > service.capabilities.context_window
                    }) {
                        true
                    } else {
                        journal.candidate(candidate, &frame.policy, Reason::ContextWindowExceeded);
                        false
                    }
                });
                frame.candidates = remaining.into_iter();
            }
        }
        if !was_sent {
            let frame = frames.last().expect("active leaf scope");
            journal.candidate(&selected, &frame.policy, admission_reason(&response));
        }
        let retry = retry_seconds(&response, cooldown);
        if let Some(check) = &quota {
            check.settle(false, retry).await;
        }
        let resumable = was_sent
            && matches!(
                kind,
                Failure::Rate
                    | Failure::Transient
                    | Failure::Context
                    | Failure::Access(_)
                    | Failure::Quota(QuotaFailure::UpstreamExhausted)
            );
        let outcome = if !was_sent {
            "not_sent"
        } else {
            match kind {
                Failure::Rate => "rate_limited",
                Failure::Quota(QuotaFailure::Exhausted) => "local_quota_exhausted",
                Failure::Quota(QuotaFailure::UpstreamExhausted) => "upstream_quota_exhausted",
                Failure::Quota(reason) => reason.reason(),
                Failure::Access(access) => access.reason(),
                Failure::Transient => "temporary_failure",
                Failure::Context => "context_window",
                Failure::Uncertain => "outcome_unknown",
                Failure::Stop => "rejected",
            }
        };
        if !resumable
            && state
                .route_store()
                .write(move |store| store.service_attempt_result(attempt, status.as_u16(), outcome))
                .await
                .is_err()
        {
            for frame in frames.iter().rev() {
                frame.record_remaining(journal, Reason::FallbackStopped);
            }
            return rejection(
                StatusCode::SERVICE_UNAVAILABLE,
                "本次尝试结果未能保存，未自动重复发送",
            );
        }
        if !was_sent && response.extensions().get::<Reason>() == Some(&Reason::PolicyUnavailable) {
            // The candidate was never sent. Keep any original failure checkpoint
            // so a new policy grant cannot take over this fallback.
            for frame in frames.iter().rev() {
                frame.record_remaining(journal, Reason::PolicyUnavailable);
            }
            return last.unwrap_or(response);
        }
        if matches!(kind, Failure::Uncertain) {
            journal.uncertain();
            let frame = frames.last().expect("active leaf scope");
            journal.candidate(&selected, &frame.policy, Reason::UpstreamOutcomeUnconfirmed);
            for frame in frames.iter().rev() {
                frame.record_remaining(journal, Reason::OutcomeUnknown);
            }
            let groups: Vec<_> = frames
                .into_iter()
                .filter_map(|frame| frame.group_slot)
                .collect();
            return held(response, (guard, slot, probe, groups));
        }
        if !was_sent {
            tried -= 1;
            for frame in &mut frames {
                frame.attempts -= 1;
            }
        }
        if matches!(kind, Failure::Rate | Failure::Transient | Failure::Quota(_)) {
            skipped_targets.insert(model.clone(), kind);
        }
        let cooling = match kind {
            Failure::Access(access) => {
                let scope = access.scope(access_account, access_model);
                rejected_access.insert(scope.clone());
                Some((scope, cooldown, access.reason()))
            }
            Failure::Rate => Some((account, retry, "upstream_rate_limit")),
            Failure::Transient => Some((model, retry, "upstream_failure")),
            _ => None,
        };
        reason = Some(
            match response.extensions().get::<Reason>() {
                Some(Reason::RateLimitCooldown) => "rate_limit_cooldown",
                Some(Reason::FailureCooldown) => "failure_cooldown",
                Some(Reason::RecoveryInProgress) => "recovery_probe_in_progress",
                _ => match kind {
                    Failure::Rate => "upstream_rate_limit",
                    Failure::Context => "context_window",
                    Failure::Quota(reason) => reason.reason(),
                    Failure::Access(access) => access.reason(),
                    _ => "upstream_failure",
                },
            }
            .into(),
        );
        let root = frames.len() == 1;
        let frame = frames.last_mut().expect("active leaf scope");
        frame.fail(kind);
        let stopped = strict || matches!(kind, Failure::Stop) || (root && frame.ended);
        if resumable {
            let budget = response.extensions().get::<ConfirmedQuota>().cloned();
            let plan = plan.clone();
            let checkpoint = if stopped || plan.is_tool_step() {
                None
            } else {
                let Ok(progress) = recovery::capture(
                    &frames,
                    tried,
                    reason.as_deref(),
                    status,
                    retry,
                    &skipped_targets,
                    &rejected_access,
                ) else {
                    return rejection(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "路由恢复进度未能保存，未发送备用请求",
                    );
                };
                Some(
                    local_agent_core::model_services::policy::FallbackCheckpoint {
                        through: attempt,
                        progress,
                    },
                )
            };
            let saved = state
                .route_store()
                .write(move |store| {
                    let admission = if matches!(kind, Failure::Context) {
                        FailedAttemptAdmission::ContextWindow
                    } else if let Some(budget) = &budget {
                        budget.admission()
                    } else if let Some((scope, delay, cause)) = &cooling {
                        let until = chrono::Utc::now().timestamp_millis() + (delay * 1000) as i64;
                        FailedAttemptAdmission::Cooldown(scope, until, cause)
                    } else {
                        return Err(ConfigError::new(
                            "admission_missing",
                            "路由失败缺少约束证据",
                        ));
                    };
                    store.service_record_failed_attempt(
                        &plan,
                        attempt,
                        status.as_u16(),
                        outcome,
                        checkpoint.as_ref(),
                        admission,
                    )
                })
                .await;
            if saved.is_err() {
                for frame in frames.iter().rev() {
                    frame.record_remaining(journal, Reason::FallbackStopped);
                }
                return rejection(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "本次尝试结果未能保存，未自动重复发送",
                );
            }
        }
        if let Some(probe) = probe.take()
            && probe.finished(&state).await.is_err()
        {
            return rejection(StatusCode::SERVICE_UNAVAILABLE, "上游恢复探测结果未能保存");
        }
        if stopped {
            for frame in frames.iter().rev() {
                frame.record_remaining(journal, stop_reason.unwrap_or(Reason::FallbackStopped));
            }
            let plan = plan.clone();
            let _ = state
                .route_store()
                .write(move |store| store.service_dispatch_finish(&plan, false))
                .await;
            let groups: Vec<_> = frames
                .into_iter()
                .filter_map(|frame| frame.group_slot)
                .collect();
            return held(response, (guard, slot, probe, groups));
        }
        // Drain bounded error bodies so attempt accounting is finalized before another send.
        let (response_parts, response_body) = response.into_parts();
        let bytes =
            tokio::time::timeout_at(deadline, axum::body::to_bytes(response_body, 64 * 1024)).await;
        last = Some(Response::from_parts(
            response_parts,
            Body::from(bytes.ok().and_then(Result::ok).unwrap_or_default()),
        ));
        drop(slot);
    }
    for frame in frames.iter().rev() {
        frame.record_remaining(
            journal,
            stop_reason
                .or_else(|| frame.limit_reason())
                .unwrap_or(Reason::FallbackStopped),
        );
    }
    if tried == 0
        && last.is_none()
        && let Some(response) = offline
            .map(|failure| failure.response())
            .or_else(|| inputs.windows.overflow_response())
    {
        let _ = state
            .route_store()
            .write(move |store| store.service_dispatch_unsent(&plan))
            .await;
        return response;
    }
    let _ = state
        .route_store()
        .write(move |store| store.service_dispatch_finish(&plan, false))
        .await;
    last.unwrap_or_else(|| {
        rejection(
            StatusCode::TOO_MANY_REQUESTS,
            "没有满足能力与限流条件的可用候选，请稍后重试",
        )
    })
}
