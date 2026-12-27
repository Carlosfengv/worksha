use super::{Forward, LocalCapacity, ingress::IngressData, reject};
use crate::AppState;
use axum::{http::StatusCode, response::Response};
use local_agent_core::model_services::policy::QuotaProbeClaim;
use std::sync::Arc;

pub(super) struct SendGateOutcome {
    pub id: String,
    pub accounting: Option<crate::observation::budget::Accounting>,
    pub pinned_attempt: bool,
}

pub(super) async fn admit_send(
    state: &AppState,
    binding: &Forward,
    ingress: &mut IngressData,
    routing: Option<&local_agent_core::observation::RouteEvidence>,
    classifier_size: Option<local_agent_core::model_services::ContextBudget>,
) -> Result<SendGateOutcome, Response> {
    if ingress
        .parts
        .extensions
        .get::<crate::workbench::Delivery>()
        .is_some_and(|d| {
            !d.allows(
                routing,
                &binding.provider,
                binding.credential.as_ref().map(|v| v.as_slice()),
            )
        })
    {
        return Err(reject(
            StatusCode::CONFLICT,
            "对话已停止或网关模型与授权不符，未发送请求",
        ));
    }
    // Keychain and protocol workers can wait. Recheck the account and routing
    // authority after that work and before admitting the HTTP send.
    let account = routing
        .and_then(|r| r.service.as_ref())
        .and_then(|s| s.upstream_account.clone());
    let authority = ingress
        .parts
        .extensions
        .remove::<crate::observation::policy::SendAuthority>();
    let send_evidence = ingress
        .parts
        .extensions
        .get::<crate::observation::policy::trace::SendEvidence>();
    let check_http_cooldown = send_evidence.is_some();
    let check_access = send_evidence.is_some_and(|evidence| evidence.check_access);
    let pinned_attempt = send_evidence.is_some_and(|evidence| evidence.pending.is_none());
    let pending = send_evidence.and_then(|evidence| evidence.pending.clone());
    let recovery_probe = ingress
        .parts
        .extensions
        .get::<Arc<crate::observation::policy::CooldownProbe>>()
        .cloned();
    let check_quota = ingress
        .parts
        .extensions
        .get::<crate::observation::policy::CheckAccountQuota>()
        .cloned();
    let key = ingress
        .parts
        .extensions
        .get::<local_agent_core::routing::chat::SendFence>()
        .cloned();
    let member = ingress
        .parts
        .extensions
        .get::<crate::iam::member_gateway::SendFence>()
        .cloned();
    let budget_scope = ingress
        .parts
        .extensions
        .get::<crate::observation::budget::Scope>()
        .cloned();
    let accounting = budget_scope
        .as_ref()
        .map(|_| crate::observation::budget::Accounting::new(state));
    let budget_size = ingress
        .parts
        .extensions
        .get::<crate::observation::context_budget::Evaluation>()
        .map(|eval| eval.budget.clone())
        .or(classifier_size);
    let id = uuid::Uuid::new_v4().to_string();
    let classifier = ingress.classifier.clone();
    if member.is_some() && (budget_scope.is_none() || budget_size.is_none()) {
        return Err(reject(StatusCode::SERVICE_UNAVAILABLE, "成员额度无法核验"));
    }
    if account.is_some()
        || pending.is_some()
        || authority.is_some()
        || recovery_probe.is_some()
        || check_quota.is_some()
        || check_http_cooldown
        || key.is_some()
        || member.is_some()
        || budget_scope.is_some()
        || classifier.is_some()
    {
        let provider = binding.provider.clone();
        let state_copy = state.clone();
        let accounting = accounting.clone();
        let observation_id = id.clone();
        match state.route_store().write(move |store| {
            if let Some(member) = &member
                && let Err(error) = member.check(&state_copy, store)
            {
                use axum::response::IntoResponse;
                let mut response = error.into_response();
                response.extensions_mut().insert(LocalCapacity);
                return Ok(Err(Box::new(response)));
            }
            if authority.is_some_and(|authority| !authority.valid(&state_copy.plugins)) {
                let mut response = crate::observation::policy::rejection(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "原路由策略授权已变更，本次候选未发送",
                );
                response.extensions_mut().insert(LocalCapacity);
                response.extensions_mut().insert(
                    local_agent_core::model_services::policy::RouteDecisionReason::PolicyUnavailable,
                );
                return Ok(Err(Box::new(response)));
            }
            let target = match &account {
                Some(account) => store.upstream_account_target(&provider, account)?.0,
                None => provider,
            };
            if check_http_cooldown
                && let Some(response) = crate::observation::policy::CooldownProbe::check_http(
                    store,
                    &target,
                    recovery_probe.as_deref(),
                    check_access,
                )?
            {
                return Ok(Err(Box::new(response)));
            }
            let begin_send = |quota: Option<QuotaProbeClaim<'_>>| {
                if let Some(key) = &key {
                    store
                        .chat_key_current(&key.binding_id, key.key_version)
                        .map_err(|error| Box::new(crate::observation::budget::error(&error)))?;
                }
                if let Some(scope) = budget_scope
                    .as_ref()
                    .filter(|scope| scope.monitor.is_some())
                    && let Some(error) =
                        store
                            .loop_rejection(&scope.binding, scope.session.as_deref())
                            .map_err(|error| Box::new(crate::observation::budget::error(&error)))?
                {
                    return Err(Box::new(crate::observation::budget::error(&error)));
                }
                if let Some(classifier) = &classifier {
                    let admitted = classifier
                        .admit(&state_copy, store, &target)
                        .map_err(|error| Box::new(crate::observation::budget::error(&error)))?;
                    if !admitted {
                        return Err(Box::new(reject(
                            StatusCode::SERVICE_UNAVAILABLE,
                            "意图分类连接已变更",
                        )));
                    }
                }
                let prepared = if let (Some(accounting), Some(scope), Some(size)) =
                    (&accounting, &budget_scope, &budget_size)
                {
                    accounting
                        .prepare(store, scope, &target, size, &observation_id)
                        .map_err(|error| {
                            let mut response = crate::observation::budget::error(&error);
                            if error.code == "local_agent_budget_exceeded"
                                && scope.quote_override.is_none()
                            {
                                let now = chrono::Utc::now();
                                let estimate =
                                    crate::observation::budget::estimate(&target, size, now);
                                if matches!(
                                    scope.quote(store, &target, estimate, now),
                                    Ok(local_agent_core::routing::budget::Quote::TryFallback(_))
                                ) {
                                    response.extensions_mut().insert(
                                        crate::observation::budget::RetryWithFallback(estimate),
                                    );
                                }
                            }
                            Box::new(response)
                        })?
                } else {
                    None
                };
                crate::observation::policy::CooldownProbe::begin_send(
                    store,
                    recovery_probe.as_deref(),
                    pending.as_ref().map(|(plan, id)| (plan.as_ref(), *id)),
                    quota,
                    local_agent_core::model_services::policy::SendBoundary {
                        key: key.as_ref(),
                        budget_attempt: prepared
                            .as_ref()
                            .map(|attempt| attempt.attempt_key.as_str()),
                        observation_id: Some(&observation_id),
                    },
                )
                .map_err(|error| {
                    if let Some(prepared) = prepared {
                        let _ = store.budget_complete(
                            &prepared.attempt_key,
                            Default::default(),
                            None,
                        );
                    }
                    if error.code == "chat_key_changed" {
                        return Box::new(reject(StatusCode::UNAUTHORIZED, &error.message));
                    }
                    if matches!(
                        error.code.as_str(),
                        "local_agent_loop_circuit_breaker"
                            | "local_agent_loop_dedup_capacity"
                            | "route_turn_superseded"
                    ) {
                        return Box::new(crate::observation::budget::error(&error));
                    }
                    let mut response = reject(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "发送状态未能保存，本次候选未发送",
                    );
                    response.extensions_mut().insert(LocalCapacity);
                    Box::new(response)
                })
            };
            let admitted = if let Some(check) = check_quota {
                let budget = state_copy
                    .billing
                    .lock()
                    .ok()
                    .map_or_else(crate::billing::UpstreamBudget::unavailable, |billing| {
                        billing.route_budget(store, &target, chrono::Utc::now())
                    });
                check.admit(
                    store,
                    local_agent_core::model_services::policy::scopes(&target).0,
                    budget,
                    begin_send,
                )
            } else {
                begin_send(None)
            };
            Ok(admitted)
        })
        .await
        {
            Ok(Err(response)) => return Err(*response),
            Ok(Ok(())) => (),
            Err(_) => {
                let mut response =
                    reject(StatusCode::SERVICE_UNAVAILABLE, "上游账号在发送前已变更");
                response.extensions_mut().insert(LocalCapacity);
                response.extensions_mut().insert(
                    local_agent_core::model_services::policy::RouteDecisionReason::AccountUnavailable,
                );
                return Err(response);
            }
        }
    }
    Ok(SendGateOutcome {
        id,
        accounting,
        pinned_attempt,
    })
}
