use super::{
    AccessRejection, CheckAccountQuota, ConfirmedQuota, CooldownProbe, Failure, ProbeAdmission,
    Runtime, SendSlots, StreamHealth, TurnGuard, account_target, admission_reason, failure,
    group_slot, held, http_cooling, http_recovery_timeout, http_recovery_wait, monitor, nested,
    openrouter_budget, preflight, quota_blocked, rebuild, rejection, retry_seconds,
    settle_http_rejection, trace,
};
use crate::AppState;
use axum::{
    body::Bytes,
    http::{StatusCode, request::Parts},
    response::Response,
};
use local_agent_core::{
    model_services::policy::{ModelLimit, RouteDecisionReason as Reason, access_scopes, scopes},
    routing::{Selection, Turn},
};
use std::{sync::Arc, time::Duration};

#[allow(clippy::too_many_arguments)]
pub(super) async fn dispatch_pinned(
    state: AppState,
    binding: crate::observation::proxy::Forward,
    parts: Parts,
    body: Bytes,
    selected: Selection,
    binding_id: String,
    turn: Turn,
    streamed: bool,
    guard: Arc<TurnGuard>,
    runtime: Arc<Runtime>,
    journal: &mut trace::Journal,
) -> Response {
    if selected
        .service
        .as_ref()
        .is_some_and(|service| service.pending_child.is_some())
    {
        journal.note(&selected, Reason::ConfirmedTurnRequired);
        return rejection(StatusCode::CONFLICT, "请在可识别的新轮次开始使用子服务");
    }
    let path = if let Some(service) = &selected.service {
        let service = service.clone();
        match state
            .route_store()
            .read(move |store| nested::pinned_scopes(store, &service))
            .await
        {
            Ok(scopes) => scopes,
            Err(_) => {
                journal.note(&selected, Reason::AdmissionFailed);
                return rejection(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "本轮路由策略未能读取，未发送请求",
                );
            }
        }
    } else {
        Vec::new()
    };
    let mut slots = Vec::new();
    let mut quota = None;
    let mut probe_deadline = None;
    let mut pinned_access = None;
    let mut pinned_health = None;
    let mut pinned_probe = None;
    if let Some(((_, id, policy), parents)) = path.split_last() {
        for (scope, id, policy) in parents {
            match group_slot(&runtime, scope, id, policy) {
                Ok(slot) => slots.extend(slot),
                Err(e) => {
                    journal.candidate(&selected, policy, Reason::ConfiguredRateLimit);
                    return rejection(StatusCode::TOO_MANY_REQUESTS, e);
                }
            }
        }
        let has_account = selected
            .service
            .as_ref()
            .is_some_and(|s| s.upstream_account.is_some());
        if (policy.enabled && has_account)
            || crate::billing::route_budget_supported(&selected.version.provider)
        {
            let deadline =
                tokio::time::Instant::now() + Duration::from_secs(policy.deadline_seconds);
            quota = Some(
                CheckAccountQuota::new(policy.cooldown_seconds, state.store.clone(), streamed)
                    .with_deadline(deadline),
            );
            probe_deadline = Some(deadline);
        }
        if policy.enabled && !policy.accounts(id).is_empty() && !has_account {
            journal.candidate(&selected, policy, Reason::StrictAffinity);
            return rejection(
                StatusCode::CONFLICT,
                "无法确定本轮的账号，请开启可识别的新会话",
            );
        }
        let (target, _, exhausted) = match account_target(&state, &selected).await {
            Ok(target) => target,
            Err(_) => {
                journal.candidate(&selected, policy, Reason::AccountUnavailable);
                return rejection(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "本轮原账号不可用，请开启新轮次",
                );
            }
        };
        let (account, model) = scopes(&target);
        let (access_account, access_model) = if policy.enabled {
            let (access_account, access_model) = access_scopes(&target);
            pinned_access = Some((
                access_account.clone(),
                access_model.clone(),
                policy.cooldown_seconds,
            ));
            (access_account, access_model)
        } else {
            (String::new(), String::new())
        };
        let blocked = {
            let (account, model) = (account.clone(), model.clone());
            let state = state.clone();
            let cooldown = policy.cooldown_seconds;
            let check_access = policy.enabled;
            state
                .route_store()
                .write(move |store| {
                    let access = if check_access {
                        AccessRejection::active(store, &access_account, &access_model)?
                    } else {
                        None
                    };
                    let cooling = store
                        .service_cooldown(&account)?
                        .or(store.service_cooldown(&model)?);
                    let probe = if access.is_none() && cooling.is_none() && !exhausted {
                        CooldownProbe::admit(
                            store,
                            &state,
                            [account, model, access_account, access_model],
                            cooldown,
                        )?
                    } else {
                        ProbeAdmission::Ready(None)
                    };
                    Ok((access, cooling, probe))
                })
                .await
        };
        match blocked {
            Ok((Some(access), _, _)) => {
                journal.candidate(&selected, policy, access.trace_reason());
                return access.response();
            }
            Ok((None, _, _)) if exhausted => {
                journal.candidate(&selected, policy, Reason::AccountQuotaExhausted);
                return quota_blocked();
            }
            Ok((None, Some((until, cause)), _)) => {
                let response = http_cooling(until, &cause);
                journal.candidate(&selected, policy, admission_reason(&response));
                return response;
            }
            Ok((None, None, ProbeAdmission::Ready(mut probe))) => {
                let deadline = probe_deadline.unwrap_or_else(|| {
                    tokio::time::Instant::now() + Duration::from_secs(policy.deadline_seconds)
                });
                if let Some(failure) = super::local::Checks::default()
                    .check(&state, &target, probe.as_deref(), deadline)
                    .await
                {
                    journal.candidate(&selected, policy, failure.decision());
                    return failure.response();
                }
                if let Some(guard) = &mut probe {
                    match CooldownProbe::prepare(guard, &state, &target, &selected).await {
                        Ok(None) => {}
                        Ok(Some((until, cause))) => {
                            let response = http_cooling(until, &cause);
                            journal.candidate(&selected, policy, admission_reason(&response));
                            return response;
                        }
                        Err(_) => {
                            journal.candidate(&selected, policy, Reason::AdmissionFailed);
                            return http_recovery_wait();
                        }
                    }
                }
                if probe.is_some() {
                    probe_deadline = Some(deadline);
                }
                pinned_probe = probe;
            }
            Ok((None, None, ProbeAdmission::Busy)) => {
                journal.candidate(&selected, policy, Reason::RecoveryInProgress);
                return http_recovery_wait();
            }
            Err(_) => {
                journal.candidate(&selected, policy, Reason::AdmissionFailed);
                return rejection(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "上游冷却状态无法核查，本轮未发送",
                );
            }
        }
        pinned_health = Some((account, model.clone(), policy.cooldown_seconds));
        let limit = if policy.enabled {
            policy.limit(id)
        } else {
            ModelLimit::default()
        };
        match runtime.slot(model, &limit) {
            Ok(slot) => slots.push(slot),
            Err(e) => {
                journal.candidate(&selected, policy, Reason::ConfiguredRateLimit);
                return rejection(StatusCode::TOO_MANY_REQUESTS, e);
            }
        };
    }
    let mut req = rebuild(&parts, &body, &selected);
    let sent = journal.send_evidence(None, pinned_access.is_some());
    req.extensions_mut().insert(sent.clone());
    req.extensions_mut().insert(SendSlots(slots.clone()));
    if let Some(probe) = &pinned_probe {
        req.extensions_mut().insert(probe.clone());
    }
    if let Some(check) = &quota {
        req.extensions_mut().insert(check.clone());
    }
    let protocol = binding.client_protocol.clone();
    let mut forward = Box::pin(crate::observation::proxy::forward(
        state.clone(),
        binding,
        req,
    ));
    let timeout = || http_recovery_timeout(sent.was_sent());
    let mut response = match (probe_deadline, pinned_probe.is_some(), quota.as_ref()) {
        (Some(deadline), true, _) => tokio::time::timeout_at(deadline, forward)
            .await
            .unwrap_or_else(|_| timeout()),
        (Some(deadline), false, Some(check)) => tokio::select! {
            biased;
            () = check.wait_for_probe() => {
                if tokio::time::Instant::now() >= deadline {
                    drop(forward);
                    timeout()
                } else {
                    tokio::time::timeout_at(deadline, forward)
                        .await
                        .unwrap_or_else(|_| timeout())
                }
            }
            response = &mut forward => response,
        },
        _ => forward.await,
    };
    if let Some(confirmed) = response.extensions().get::<ConfirmedQuota>().cloned()
        && state
            .route_store()
            .write(move |store| confirmed.record(store))
            .await
            .is_err()
    {
        return rejection(StatusCode::SERVICE_UNAVAILABLE, "上游预算状态未能保存");
    }
    if !sent.was_sent() && !response.status().is_success() {
        let reason = admission_reason(&response);
        if let Some((_, _, policy)) = path.last() {
            journal.candidate(&selected, policy, reason);
        } else {
            journal.note(&selected, reason);
        }
    }
    if sent.was_sent()
        && let Some((account, model, cooldown)) = pinned_access
        && let Some(access) = response.extensions().get::<AccessRejection>().copied()
    {
        let _ = access
            .record(&state, access.scope(account, model), cooldown)
            .await;
    }
    let quota_probe = quota.as_ref().filter(|check| check.is_probing());
    let mut streaming_quota = None;
    if let Some(deadline) = probe_deadline
        && (quota_probe.is_some() || pinned_probe.is_some())
    {
        let outcome = tokio::time::timeout_at(deadline, preflight(response, &protocol, streamed))
            .await
            .unwrap_or_else(|_| Err(timeout()));
        let committed = outcome.is_ok();
        response = outcome.unwrap_or_else(|rejection| rejection);
        if let Some(check) = quota_probe {
            if committed && streamed {
                streaming_quota = Some(check.clone());
            } else {
                let retry = if sent.was_sent() {
                    check.retry_delay(&response)
                } else {
                    0
                };
                check.settle(committed, retry).await;
            }
        }
    }
    if let Some((account, model, cooldown)) = pinned_health {
        if response.status().is_success() {
            if streamed
                && (pinned_probe.is_some()
                    || streaming_quota.is_some()
                    || path.last().is_some_and(|(_, _, policy)| policy.enabled))
            {
                response = monitor(
                    response,
                    state.clone(),
                    &protocol,
                    model,
                    cooldown,
                    StreamHealth {
                        probe: pinned_probe.take(),
                        quota: streaming_quota,
                        attempt: None,
                    },
                );
            } else if let Some(probe) = pinned_probe.take() {
                probe.recovered(&state).await;
            }
        } else {
            let kind = failure(response.status(), &response);
            let retry = retry_seconds(&response, cooldown);
            let probe = pinned_probe.take();
            let observed = response
                .extensions()
                .get::<crate::observation::proxy::ObservedHttpFailure>()
                .is_some()
                || response
                    .extensions()
                    .get::<openrouter_budget::InFlightBudget>()
                    .is_some();
            let result = if sent.was_sent()
                && (probe.is_some()
                    || (observed && matches!(kind, Failure::Rate | Failure::Transient)))
            {
                settle_http_rejection(&state, probe, [account, model], kind, retry).await
            } else if let Some(probe) = probe {
                probe.finished(&state).await
            } else {
                Ok(())
            };
            if result.is_err() {
                return rejection(StatusCode::SERVICE_UNAVAILABLE, "上游冷却状态未能保存");
            }
        }
    }
    let response = crate::observation::route_notices::apply(
        response, state, binding_id, turn, selected, &body,
    );
    held(response, (guard, slots, pinned_probe))
}
