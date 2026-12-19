use super::{Forward, LocalCapacity, forward, ingress::IngressData, reject, route_conflict};
use crate::AppState;
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderValue, StatusCode},
    response::Response,
};
use local_agent_core::{observation::ModelObservation, providers::ConfigError};
use std::sync::Arc;

pub(super) type FallbackNotice = (
    String,
    local_agent_core::routing::Turn,
    local_agent_core::routing::Selection,
);

pub(super) enum DynamicRouteOutcome {
    Continue {
        routing: Box<Option<local_agent_core::observation::RouteEvidence>>,
        fallback_notice: Box<Option<FallbackNotice>>,
    },
    Respond(Response),
}

pub(super) async fn resolve_dynamic_route(
    state: &AppState,
    binding: &mut Forward,
    ingress: &mut IngressData,
) -> DynamicRouteOutcome {
    let Some(context) = ingress
        .parts
        .extensions
        .get::<crate::gateway::dynamic::Context>()
        .cloned()
    else {
        return DynamicRouteOutcome::Continue {
            routing: Box::new(None),
            fallback_notice: Box::new(None),
        };
    };
    let mut fallback_notice = None;
    let requested = ingress.parsed["model"].as_str().unwrap_or("");
    let alias = context.service.as_ref().map_or_else(
        || {
            local_agent_core::model_services::slot_alias_for_client_model(
                &context.binding.agent_id,
                requested,
            )
        },
        |service| service.alias_for_client_model(&context.binding.agent_id, requested),
    );
    let Some(alias) = alias else {
        return DynamicRouteOutcome::Respond(reject(
            StatusCode::BAD_REQUEST,
            "动态入口只接受已发布的动态模型标识",
        ));
    };
    if ingress
        .parsed
        .get("previous_response_id")
        .is_some_and(|v| !v.is_null())
    {
        return DynamicRouteOutcome::Respond(reject(
            StatusCode::BAD_REQUEST,
            "动态入口暂不接收服务端会话引用，请开启完整历史的新会话",
        ));
    }
    let evidence = if context.service.is_some() {
        crate::observation::dynamic_turn::service_evidence
    } else {
        crate::observation::dynamic_turn::evidence
    };
    let responses = binding.client_protocol == "responses";
    let chat_wire = ingress.chat || binding.client_protocol == "chat-completions";
    if context.binding.agent_id == "hermes"
        && let Some(obj) = ingress.parsed.as_object_mut()
    {
        // Hermes sends reasoning_effort / reasoning / store by default; model service and
        // dynamic gateway slots run in portable non-thinking mode without server-side storage.
        obj.remove("reasoning_effort");
        obj.remove("reasoning");
        obj.remove("store");
    }
    let mut chat_continuation = None;
    let mut projection = if chat_wire {
        match crate::observation::dynamic_turn::chat_projection(&mut ingress.parsed) {
            Ok((body, continuation)) => {
                chat_continuation = Some(continuation);
                Some(body)
            }
            Err(message) => {
                return DynamicRouteOutcome::Respond(reject(StatusCode::BAD_REQUEST, message));
            }
        }
    } else if responses {
        match crate::observation::dynamic_turn::responses_projection(&ingress.parsed) {
            Ok(body) => Some(body),
            Err(message) => {
                return DynamicRouteOutcome::Respond(reject(StatusCode::BAD_REQUEST, message));
            }
        }
    } else {
        None
    };
    let (mut turn, compatible) = match evidence(
        &state.observation.hub,
        projection.as_ref().unwrap_or(&ingress.parsed),
        ingress.session_id.clone(),
        &ingress.agent,
        ingress.agent_product_id.as_deref(),
    ) {
        Ok(turn) => turn,
        Err(message) => {
            return DynamicRouteOutcome::Respond(reject(StatusCode::BAD_REQUEST, message));
        }
    };
    if let Some(continuation) = chat_continuation {
        turn.continuation = continuation;
    }
    let dispatch_service = context.service.is_some()
        && ingress
            .parts
            .extensions
            .get::<crate::observation::policy::Attempt>()
            .is_none();
    let auxiliary_title = ingress.agent == "opencode"
        && turn.session.is_some()
        && crate::observation::dynamic_turn::opencode_auxiliary_title(&ingress.parsed);
    let initial_user_message = ingress.agent == "opencode"
        && crate::observation::dynamic_turn::opencode_initial_user_message(&ingress.parsed);
    let default_alias = alias == local_agent_core::routing::ALIAS;
    let selection = if let Some(overridden) = ingress
        .parts
        .extensions
        .get::<crate::observation::policy::Selected>()
    {
        Ok((overridden.0.clone(), None, turn, None))
    } else {
        let state = state.clone();
        let id = context.binding.id.clone();
        let local = ingress.client.is_none();
        let model = context.service.as_ref().map(|_| alias);
        let requested_output = if chat_wire {
            ingress
                .parsed
                .get("max_tokens")
                .map(|limit| limit.as_u64().unwrap_or_default())
        } else {
            (model.is_some() && !responses)
                .then(|| ingress.parsed["max_tokens"].as_u64().unwrap_or_default())
        };
        let groups = dispatch_service
            .then(|| {
                crate::observation::dynamic_turn::opencode_text_groups(
                    projection.as_ref().unwrap_or(&ingress.parsed),
                    &turn,
                )
            })
            .flatten();
        let history = if let Some(groups) = groups {
            let needs_proof = if groups.iter().any(|group| group.len() > 1) {
                true
            } else if groups.len() > 1
                && let Some(session) = turn.session.clone()
            {
                let binding = id.clone();
                let Ok(required) = state
                    .route_store()
                    .read(move |store| store.opencode_boundary_needs_proof(&binding, &session))
                    .await
                else {
                    return DynamicRouteOutcome::Respond(reject(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "动态路由选择未完成",
                    ));
                };
                required
            } else {
                false
            };
            if !needs_proof {
                None
            } else {
                let (state, turn, compatible) = (state.clone(), turn.clone(), compatible.clone());
                let Ok(result) = crate::blocking::run(move || {
                    crate::observation::dynamic_turn::opencode_history(
                        &state.observation.hub,
                        &state.sessions,
                        &groups,
                        &turn,
                        &compatible,
                    )
                })
                .await
                else {
                    return DynamicRouteOutcome::Respond(reject(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "动态路由选择未完成",
                    ));
                };
                result
            }
        } else {
            None
        };
        state
            .route_store()
            .write(move |store| {
                let history = history.filter(|proof| {
                    state.sessions.opencode_routing_authorized(proof.authority)
                        && store
                            .native_sources()
                            .is_ok_and(|sources| sources.iter().any(|source| source == "opencode"))
                });
                let selected = store.gateway_admit_request(
                    &id,
                    &turn,
                    local_agent_core::routing::GatewayAdmission {
                        compatible: &compatible,
                        opencode_proof: history.as_ref().map(|h| &h.route),
                        model: model.as_deref(),
                        requested_output,
                        initial_user_message,
                        auxiliary_title,
                    },
                );
                if local
                    && selected.as_ref().map_or_else(
                        |error| {
                            matches!(
                                error.code.as_str(),
                                "route_turn_superseded" | "stale_or_evicted_continuation"
                            )
                        },
                        |_| true,
                    )
                    && let Some(error) = store.loop_rejection(&id, turn.session.as_deref())?
                {
                    return Err(error);
                }
                let (mut selected, effective) = selected?;
                // Leases created before adaptive routing stored the catalog minimum.
                // Restore only the exact pinned member from its immutable publication.
                if !selected.fresh
                    && let Some(service) = selected.service.as_mut()
                    && service.mode == "default"
                    && service.nested_route.is_empty()
                    && service.requested_alias == local_agent_core::routing::ALIAS
                    && let published = store.model_service_version(&service.service_version_id)?
                    && published.routing_policy.enabled
                    && let Some(member) = published.models.iter().find(|m| m.id == service.model_id)
                    && member.child.is_none()
                    && member.provider.id == selected.version.provider.id
                    && member.provider.model == selected.version.provider.model
                {
                    service.capabilities.context_window = member.capabilities.context_window;
                }
                // Reserve the turn before releasing the store lock. A duplicate
                // cannot overtake admission while the first request checks its input.
                let guard =
                    dispatch_service.then(|| state.observation.policy.reserve_turn(&id, effective));
                Ok::<_, ConfigError>((
                    selected,
                    guard,
                    effective.clone(),
                    history.map(|h| h.intent),
                ))
            })
            .await
    };
    let (mut selected, guard, policy_turn, native_intent) = match selection {
        Ok(s) => s,
        Err(error)
            if matches!(
                error.code.as_str(),
                "local_agent_loop_circuit_breaker" | "local_agent_loop_dedup_capacity"
            ) =>
        {
            return DynamicRouteOutcome::Respond(crate::observation::budget::error(&error));
        }
        Err(error)
            if matches!(
                error.code.as_str(),
                "route_turn_superseded"
                    | "session_lease_archived"
                    | "stale_or_evicted_continuation"
            ) =>
        {
            return DynamicRouteOutcome::Respond(route_conflict(&error));
        }
        Err(error)
            if matches!(
                error.code.as_str(),
                "route_writer_busy" | "routing_unavailable" | "busy" | "unavailable"
            ) =>
        {
            let mut response = reject(StatusCode::SERVICE_UNAVAILABLE, &error.message);
            if error.code == "route_writer_busy" {
                response
                    .headers_mut()
                    .insert("retry-after", HeaderValue::from_static("1"));
            }
            return DynamicRouteOutcome::Respond(response);
        }
        Err(error) if error.code == "catalog_sync_required" => {
            let mut response = reject(StatusCode::BAD_REQUEST, &error.message);
            response
                .headers_mut()
                .insert("x-should-retry", HeaderValue::from_static("false"));
            return DynamicRouteOutcome::Respond(response);
        }
        Err(error) => {
            let status = if error.code == "invalid_output_limit" {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::CONFLICT
            };
            return DynamicRouteOutcome::Respond(reject(status, &error.message));
        }
    };
    if ingress
        .parts
        .extensions
        .get::<crate::observation::budget::Scope>()
        .is_none()
    {
        ingress
            .parts
            .extensions
            .insert(crate::observation::budget::Scope::new(
                context.binding.id.clone(),
                &policy_turn,
            ));
    }
    // Check publication before policy evaluation can invoke an intent classifier.
    if let Some(internal) = ingress
        .parts
        .extensions
        .get::<crate::task_memory::Organization>()
        && !internal.permits(selected.service.as_ref())
    {
        return DynamicRouteOutcome::Respond(reject(
            StatusCode::FORBIDDEN,
            "记忆整理服务版本已变化",
        ));
    }
    let monitor = ingress.client.is_none()
        && policy_turn.session.is_some()
        && ingress
            .parts
            .extensions
            .get::<crate::observation::policy::Selected>()
            .is_none();
    let batch = (monitor && policy_turn.continuation)
        .then(|| {
            crate::observation::loop_batch::extract(
                &binding.client_protocol,
                &ingress.parsed,
                &policy_turn.digest,
            )
        })
        .flatten();
    let recording = ingress
        .parts
        .extensions
        .get::<crate::observation::request_diagnostics::Recording>()
        .cloned();
    let journal_for = |selected: &local_agent_core::routing::Selection| {
        let mut service = selected.service.clone();
        if let Some(service) = &mut service {
            service.upstream_account = None;
            service.upstream_account_label = None;
        }
        crate::observation::policy::trace::Journal::new(
            state.observation.clone(),
            ModelObservation {
                agent_id: ingress.agent.clone(),
                agent_product_id: ingress.agent_product_id.clone(),
                session_id: ingress.session_id.clone(),
                client: ingress.client.clone(),
                model: service.as_ref().map(|s| s.model_name.clone()),
                provider: service.as_ref().map_or_else(
                    || "模型服务".into(),
                    |s| crate::observation::label(&s.service_name),
                ),
                provider_id: service
                    .as_ref()
                    .map(|s| format!("model-service-{}", s.service_id)),
                started_at: ingress.started_at.clone(),
                routing: Some(local_agent_core::observation::RouteEvidence {
                    binding_id: context.binding.id.clone(),
                    route_version_id: selected.version.id.clone(),
                    provider_revision: selected.version.provider.revision,
                    boundary: selected.reason.clone(),
                    service,
                    trace: None,
                }),
                ..ModelObservation::default()
            },
            recording.as_ref(),
        )
    };
    if !responses
        && context.service.is_some()
        && let Some(session) = &policy_turn.session
    {
        let binding_id = context.binding.id.clone();
        let session = session.clone();
        let issued = state
            .route_store()
            .read(move |store| {
                Ok(store
                    .model_service_notice_hashes(&binding_id, &session)
                    .ok())
            })
            .await;
        match issued {
            Ok(Some(issued)) => {
                crate::observation::route_notices::strip_history(&mut ingress.parsed, &issued)
            }
            Ok(None) => {}
            Err(_) => {
                return DynamicRouteOutcome::Respond(reject(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "路由通知读取繁忙",
                ));
            }
        }
    }
    let mut caps = selected
        .service
        .as_ref()
        .map(|s| s.capabilities.clone())
        .unwrap_or_else(|| {
            local_agent_core::model_services::Capabilities::for_direct_route(
                &context.binding.agent_id,
                &selected.version.provider,
            )
        });
    let request_stream = ingress.parsed["stream"] == true;
    let analysis = projection.as_mut().unwrap_or(&mut ingress.parsed);
    if (responses || chat_wire) && analysis.get("max_tokens").is_none() {
        analysis["max_tokens"] = serde_json::json!(caps.max_output_tokens);
    }
    if let Err(message) = crate::observation::dynamic_turn::prepare(analysis, &caps) {
        return DynamicRouteOutcome::Respond(reject(StatusCode::BAD_REQUEST, message));
    }
    if monitor {
        let binding_id = context.binding.id.clone();
        let monitored_turn = policy_turn.clone();
        match state
            .route_store()
            .write(move |store| {
                if auxiliary_title {
                    store.loop_admit_auxiliary(&binding_id, monitored_turn.session.as_deref())
                } else {
                    store.loop_admit(&binding_id, &monitored_turn, batch.as_ref())
                }
            })
            .await
        {
            Ok(monitor) => {
                if let Some(scope) = ingress
                    .parts
                    .extensions
                    .get_mut::<crate::observation::budget::Scope>()
                {
                    scope.monitor = monitor;
                }
            }
            Err(error) => {
                return DynamicRouteOutcome::Respond(crate::observation::budget::error(&error));
            }
        }
    }
    // The durable guard evaluates complete batches even when another request
    // already holds the same turn's upstream dispatch slot.
    let mut turn_guard = match guard {
        Some(Ok(guard)) => Some(guard),
        Some(Err(message)) => {
            let (mut journal, _) = journal_for(&selected);
            journal.duplicate(&selected);
            return DynamicRouteOutcome::Respond(crate::observation::policy::rejection(
                StatusCode::CONFLICT,
                message,
            ));
        }
        None if dispatch_service => {
            return DynamicRouteOutcome::Respond(reject(
                StatusCode::SERVICE_UNAVAILABLE,
                "本轮路由保护不可用",
            ));
        }
        None => None,
    };
    let request_tools = analysis["tools"].as_array().is_some_and(|t| !t.is_empty());
    let input = analysis.clone();
    if selected.fresh
        && ingress.client.is_none()
        && selected
            .service
            .as_ref()
            .is_some_and(|s| s.mode == "default")
        && let Some(text) = native_intent
            .unwrap_or_else(|| local_agent_core::sessions::activity_input::intent_excerpt(&input))
    {
        ingress
            .parts
            .extensions
            .insert(crate::observation::policy::intent::IntentInput(text));
    }
    let max_output_tokens = input["max_tokens"].clone();
    let provider = selected.version.provider.clone();
    let counter_caps = caps.clone();
    let previous = ingress
        .parts
        .extensions
        .get::<crate::observation::context_budget::Evaluation>()
        .cloned();
    let mut evaluation = match crate::observation::context_budget::evaluate(
        input.clone(),
        counter_caps,
        provider.clone(),
        previous,
    )
    .await
    {
        Ok(b) => b,
        Err(e) => {
            return DynamicRouteOutcome::Respond(reject(StatusCode::SERVICE_UNAVAILABLE, e));
        }
    };
    if ingress
        .parts
        .extensions
        .get::<crate::observation::policy::Selected>()
        .is_none()
        && let Some(scope) = ingress
            .parts
            .extensions
            .get::<crate::observation::budget::Scope>()
            .cloned()
    {
        use local_agent_core::routing::budget::{Quote, Tier};
        let check_scope = scope.clone();
        let now = chrono::Utc::now();
        let primary_estimate = scope.quote_override.unwrap_or_else(|| {
            crate::observation::budget::estimate(&provider, &evaluation.budget, now)
        });
        let choice = state
            .route_store()
            .write(move |store| {
                let quote = check_scope.quote(store, &provider, primary_estimate, now)?;
                let candidate = match &quote {
                    Quote::TryFallback(service) => Some(store.budget_fallback_candidate(
                        &check_scope.binding,
                        check_scope.session.as_deref().unwrap_or("unknown"),
                        service,
                    )?),
                    _ => None,
                };
                Ok((quote, candidate))
            })
            .await;
        match choice {
            Ok((Quote::Primary, _)) => (),
            Ok((quote, fallback)) => {
                let mut scoped = scope;
                scoped.tier = Tier::Fallback;
                if let Some(fallback) = fallback {
                    caps = fallback.service.as_ref().unwrap().capabilities.clone();
                    if crate::observation::dynamic_turn::validate(&input, &caps).is_err() {
                        return DynamicRouteOutcome::Respond(crate::observation::budget::error(
                            &ConfigError::new(
                                "budget_fallback_exhausted",
                                "备用服务不能承载原请求能力和输出上限",
                            ),
                        ));
                    }
                    evaluation = match crate::observation::context_budget::evaluate(
                        input.clone(),
                        caps.clone(),
                        fallback.version.provider.clone(),
                        None,
                    )
                    .await
                    {
                        Ok(evaluation)
                            if fallback.fresh
                                || !crate::observation::context_budget::over_limit(
                                    &evaluation.budget,
                                ) =>
                        {
                            evaluation
                        }
                        _ => {
                            return DynamicRouteOutcome::Respond(
                                crate::observation::budget::error(&ConfigError::new(
                                    "budget_fallback_exhausted",
                                    "备用服务上下文不足",
                                )),
                            );
                        }
                    };
                    scoped.fallback = Some((fallback.clone(), primary_estimate));
                    let mut notice_selection = fallback.clone();
                    notice_selection.fresh = true;
                    fallback_notice = Some((
                        scoped.binding.clone(),
                        policy_turn.clone(),
                        notice_selection,
                    ));
                    if fallback.fresh {
                        // Route the backup through its own published policy. Classification
                        // is optional until the first candidate acquires the backup pool.
                        ingress
                            .parts
                            .extensions
                            .remove::<crate::observation::policy::intent::IntentInput>();
                    } else {
                        ingress
                            .parts
                            .extensions
                            .insert(turn_guard.take().map(Arc::new));
                    }
                    selected = fallback;
                } else if !matches!(quote, Quote::Fallback) {
                    return DynamicRouteOutcome::Respond(crate::observation::budget::error(
                        &ConfigError::new("budget_fallback_exhausted", "备用服务不可用"),
                    ));
                }
                ingress.parts.extensions.insert(scoped);
            }
            Err(error) if error.code == "route_turn_superseded" => {
                return DynamicRouteOutcome::Respond(route_conflict(&error));
            }
            Err(error) => {
                return DynamicRouteOutcome::Respond(crate::observation::budget::error(&error));
            }
        }
    }
    let budget = evaluation.budget.clone();
    ingress.parts.extensions.insert(evaluation);
    // Rebuilt sends must fit their exact target. Only an authenticated
    // default alias with a complete, portable history can defer the check.
    let continuation = monitor
        && default_alias
        && policy_turn.continuation
        && policy_turn.portable
        && turn_guard.is_some()
        && selected
            .service
            .as_ref()
            .is_some_and(|s| s.mode == "default");
    let history = continuation
        .then(|| crate::observation::policy::ToolHistory::parse(&input))
        .flatten();
    let can_resume = history.is_some();
    if let Some(history) = history {
        ingress.parts.extensions.insert(history);
    }
    let plan_window = turn_guard.is_some()
        && selected
            .service
            .as_ref()
            .is_some_and(|s| s.mode == "default")
        && (!policy_turn.continuation || can_resume)
        && policy_turn.portable
        && policy_turn.session.is_some();
    if !plan_window && crate::observation::context_budget::over_limit(&budget) {
        if matches!(ingress.agent.as_str(), "claude" | "claude-desktop")
            && crate::observation::dynamic_turn::claude_initial_prompt(&ingress.parsed)
        {
            return DynamicRouteOutcome::Respond(
                crate::observation::context_budget::initial_prompt_conflict(
                    &budget,
                    context.service.as_ref().zip(selected.service.as_ref()),
                ),
            );
        }
        return DynamicRouteOutcome::Respond(crate::observation::context_budget::rejection(
            &budget,
        ));
    }
    let input_tokens = budget.input_tokens;
    if let Some(service) = &mut selected.service {
        service.budget = Some(budget);
    }
    if ingress
        .parts
        .extensions
        .get::<crate::observation::policy::Selected>()
        .is_some()
        && let Some(scope) = ingress
            .parts
            .extensions
            .get_mut::<crate::observation::budget::Scope>()
        && let Some((fallback, _)) = &mut scope.fallback
    {
        if let Some(service) = &mut selected.service {
            service.fallback_reason = Some("budget_downgraded".into());
        }
        *fallback = selected.clone();
    }
    if let Some(turn_guard) = turn_guard {
        let permit = std::mem::take(&mut ingress.permit);
        drop(permit);
        let (mut journal, attempt) = journal_for(&selected);
        ingress.parts.extensions.insert(attempt);
        let mut retry = None;
        if let Some(scope) = ingress
            .parts
            .extensions
            .get::<crate::observation::budget::Scope>()
            && scope.quote_override.is_none()
            && !scope.continuation
            && scope.session.is_some()
        {
            let mut request = Request::new(Body::from(ingress.body.clone()));
            *request.method_mut() = ingress.parts.method.clone();
            *request.uri_mut() = ingress.parts.uri.clone();
            *request.version_mut() = ingress.parts.version;
            *request.headers_mut() = ingress.parts.headers.clone();
            *request.extensions_mut() = ingress.parts.extensions.clone();
            retry = Some(request);
        }
        let response = Box::pin(crate::observation::policy::dispatch(
            state.clone(),
            binding.clone(),
            ingress.parts.clone(),
            ingress.body.clone(),
            selected,
            crate::observation::policy::DispatchInputs {
                analysis: input,
                turn: policy_turn,
                turn_guard,
                facts: local_agent_core::model_services::policy::RuleFacts {
                    agent: context.binding.agent_id,
                    agent_product_id: ingress.agent_product_id.clone(),
                    stream: request_stream,
                    tools: request_tools,
                    input_tokens,
                    ..Default::default()
                },
                journal: &mut journal,
            },
        ))
        .await;
        let response = if response
            .extensions()
            .get::<crate::observation::context_budget::ConfirmedOverflow>()
            .is_some()
            && ingress.agent == "claude"
            && crate::observation::dynamic_turn::claude_initial_prompt(&ingress.parsed)
        {
            crate::observation::context_budget::initial_upstream_conflict()
        } else {
            response
        };
        journal.finish(response.status());
        if let Some(mut request) = retry
            && let Some(estimate) = response
                .extensions()
                .get::<crate::observation::budget::RetryWithFallback>()
        {
            request
                .extensions_mut()
                .get_mut::<crate::observation::budget::Scope>()
                .unwrap()
                .quote_override = Some(estimate.0);
            request
                .extensions_mut()
                .remove::<crate::observation::policy::Attempt>();
            drop(response);
            return DynamicRouteOutcome::Respond(
                Box::pin(forward(state.clone(), binding.clone(), request)).await,
            );
        }
        return DynamicRouteOutcome::Respond(response);
    }
    if selected
        .service
        .as_ref()
        .is_some_and(|service| service.pending_child.is_some())
    {
        return DynamicRouteOutcome::Respond(reject(
            StatusCode::CONFLICT,
            "子服务路由尚未选定可发送的模型",
        ));
    }
    if responses {
        ingress.parsed["max_output_tokens"] = max_output_tokens;
        ingress.parsed["store"] = serde_json::json!(false);
        if !caps.tools
            && let Some(body) = ingress.parsed.as_object_mut()
        {
            for field in ["tools", "tool_choice", "parallel_tool_calls"] {
                body.remove(field);
            }
        }
    } else if chat_wire {
        ingress.parsed["max_tokens"] = max_output_tokens;
        if !caps.tools
            && let Some(body) = ingress.parsed.as_object_mut()
        {
            for field in ["tools", "tool_choice", "parallel_tool_calls"] {
                body.remove(field);
            }
        }
    }
    let account = selected
        .service
        .as_ref()
        .and_then(|s| s.upstream_account.clone());
    binding.provider = if let Some(account) = account {
        let provider = selected.version.provider;
        match state
            .route_store()
            .read(move |store| {
                store
                    .upstream_account_target(&provider, &account)
                    .map(|(target, _)| target)
            })
            .await
        {
            Ok(provider) => provider,
            Err(error) => {
                let mut response = reject(StatusCode::SERVICE_UNAVAILABLE, &error.message);
                response.extensions_mut().insert(LocalCapacity);
                if error.code == "account_unavailable" {
                    response.extensions_mut().insert(
                        local_agent_core::model_services::policy::RouteDecisionReason::AccountUnavailable,
                    );
                }
                return DynamicRouteOutcome::Respond(response);
            }
        }
    } else {
        selected.version.provider
    };
    if !caps.thinking {
        if chat_wire && binding.provider.protocol == "chat-completions" {
            crate::gateway::protocol::disable_same_protocol_chat_thinking(
                &binding.provider,
                &mut ingress.parsed,
            );
        } else if !responses || binding.provider.protocol != "responses" {
            ingress.parsed["thinking"] = serde_json::json!({"type":"disabled"});
        }
    }
    binding.revision = u64::from_str_radix(
        &local_agent_core::providers::files::hash(selected.version.id.as_bytes())[..13],
        16,
    )
    .unwrap_or(1);
    let trace = selected
        .service
        .as_ref()
        .filter(|service| service.fallback_reason.as_deref() == Some("budget_downgraded"))
        .map(|service| {
            use local_agent_core::model_services::policy::{
                RouteDecision, RouteDecisionReason, RouteTrace,
            };
            RouteTrace {
                decisions: vec![RouteDecision::new(
                    service,
                    None,
                    RouteDecisionReason::BudgetDowngraded,
                )],
                sent_upstream: true,
                ..RouteTrace::default()
            }
        });
    let routing = Some(local_agent_core::observation::RouteEvidence {
        trace,
        binding_id: context.binding.id.clone(),
        route_version_id: selected.version.id,
        provider_revision: binding.provider.revision,
        boundary: selected.reason,
        service: selected.service,
    });
    binding.credential = match binding.provider.credential_ref.as_ref() {
        Some(reference) => {
            match crate::blocking::secret(state.credentials.clone(), reference.clone()).await {
                Ok(secret) => Some(secret),
                Err(error) => {
                    return DynamicRouteOutcome::Respond(reject(
                        StatusCode::SERVICE_UNAVAILABLE,
                        &error.message,
                    ));
                }
            }
        }
        None => None,
    };
    DynamicRouteOutcome::Continue {
        routing: Box::new(routing),
        fallback_notice: Box::new(fallback_notice),
    }
}
