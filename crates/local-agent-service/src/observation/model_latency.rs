use crate::{ApiResult, AppState, json_value, providers, runtime::Runtime};
use axum::{Json, extract::State};
use local_agent_core::{
    Provider, Store,
    model_latency::{Action, Profile, Scope},
    observation::{
        ObservationStore,
        latency::{Metrics, Outcome, Target},
    },
    providers::{ConfigError, fingerprint, select_model, upstream_accounts::AccountRef},
};
use serde::Serialize;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

const PROVIDERS: &str = "builtin.providers";
const SERVICES: &str = "builtin.model-services";
const RECENT_TRAFFIC_MS: i64 = 120_000;
const ACCESS_EVIDENCE_MS: i64 = 1_800_000;
const TIMEOUT: Duration = Duration::from_secs(8);
const RESPONSE_LIMIT: usize = 1024 * 1024;

#[derive(Clone)]
struct Candidate {
    provider: Provider,
    account: Option<AccountRef>,
    account_label: Option<String>,
}

impl Candidate {
    fn target(&self) -> Target<'_> {
        Target {
            provider: &self.provider,
            account: self.account.as_ref(),
        }
    }
}

struct ScopeTargets {
    revision: u64,
    routing_enabled: bool,
    candidates: Vec<Candidate>,
}

fn missing() -> ConfigError {
    ConfigError::new("not_found", "未找到相应的 Provider 模型或已发布服务")
}

fn changed() -> ConfigError {
    ConfigError::new("conflict", "测速目标版本已变化，请重新读取")
}

fn unavailable(reason: &str) -> ConfigError {
    ConfigError::new("unavailable", reason)
}

fn targets(store: &Store, scope: &Scope) -> Result<ScopeTargets, ConfigError> {
    let providers = store
        .providers()
        .map_err(|_| unavailable("Provider 目录暂不可读取"))?;
    let target = |id: &str, model: &str| {
        let provider = providers
            .iter()
            .find(|p| p.id == id && p.configured)
            .ok_or_else(missing)?;
        let provider = select_model(provider, Some(model))?;
        local_agent_core::providers::validate_source(&provider)?;
        Ok::<_, ConfigError>(provider)
    };

    match scope {
        Scope::Provider { id, model } => {
            let provider = target(id, model)?;
            Ok(ScopeTargets {
                revision: provider.revision,
                routing_enabled: false,
                candidates: vec![Candidate {
                    provider,
                    account: None,
                    account_label: None,
                }],
            })
        }
        Scope::Service { id } => {
            let service = store.model_service(id)?;
            let policy = &service.routing_policy;
            let mut candidates = vec![];
            let mut included = HashSet::new();
            for model in service.models {
                if model.child.is_some()
                    || policy
                        .candidate_exclusion(&model.id, &service.default_model_id)
                        .is_some()
                {
                    continue;
                }
                let Ok(current) = target(&model.provider.id, &model.provider.model) else {
                    continue;
                };
                if fingerprint(&current) != fingerprint(&model.provider) {
                    continue;
                }
                let accounts = policy.accounts(&model.id);
                if accounts.is_empty()
                    && included.insert((current.id.clone(), current.model.clone(), None))
                {
                    candidates.push(Candidate {
                        provider: model.provider,
                        account: None,
                        account_label: None,
                    });
                    continue;
                }
                for account in accounts {
                    let Ok((provider, account_state)) =
                        store.upstream_account_target(&model.provider, account)
                    else {
                        continue;
                    };
                    if included.insert((
                        provider.id.clone(),
                        provider.model.clone(),
                        Some(account.id.clone()),
                    )) {
                        candidates.push(Candidate {
                            provider,
                            account: Some(account.clone()),
                            account_label: Some(super::label(&account_state.label)),
                        });
                    }
                }
            }
            Ok(ScopeTargets {
                revision: service.revision,
                routing_enabled: policy.enabled,
                candidates,
            })
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CandidateView {
    provider_id: String,
    name: String,
    model: String,
    account_id: Option<String>,
    account_label: Option<String>,
    metrics: Metrics,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct View {
    target_revision: u64,
    routing_enabled: bool,
    profile: Option<Profile>,
    candidates: Vec<CandidateView>,
}

pub(crate) async fn provider(
    State(state): State<AppState>,
    Json(action): Json<Action>,
) -> ApiResult {
    if matches!(action, Action::Usage) {
        let totals = crate::blocking::run(move || {
            state
                .observation
                .cached_sql_query(|history| history.latency_probe_totals())
        })
        .await
        .map_err(|e| providers::error(crate::blocking::config_error(e)))?
        .map_err(|e| providers::error(unavailable(&e)))?;
        return json_value(totals);
    }
    if !matches!(action.scope(), Some(Scope::Provider { .. })) {
        return Err(providers::error(missing()));
    }
    control(state, action).await
}

pub(crate) async fn service(
    State(state): State<AppState>,
    Json(action): Json<Action>,
) -> ApiResult {
    if !matches!(action.scope(), Some(Scope::Service { .. })) {
        return Err(providers::error(missing()));
    }
    if !crate::plugin_host::features::active(&state, PROVIDERS) {
        return Err(providers::error(unavailable("Provider 插件当前不可用")));
    }
    control(state, action).await
}

async fn control(state: AppState, action: Action) -> ApiResult {
    let scope = action
        .scope()
        .cloned()
        .ok_or_else(|| providers::error(missing()))?;
    let view_requested = matches!(action, Action::View { .. });
    let (targets, profile) = crate::blocking::store(state.store.clone(), move |store| {
        let current = targets(store, &scope)?;
        let now = chrono::Utc::now().timestamp_millis();
        let profile = match action {
            Action::Usage => return Err(missing()),
            Action::View { .. } => store.latency_profile(&scope)?,
            Action::Configure { settings, .. } => {
                if settings.target_revision != current.revision {
                    return Err(changed());
                }
                if settings.preference.is_some() && !current.routing_enabled {
                    return Err(ConfigError::new(
                        "invalid_latency",
                        "请先发布启用了路由策略的模型服务",
                    ));
                }
                if settings.interval_minutes.is_some() && current.candidates.is_empty() {
                    return Err(ConfigError::new("invalid_latency", "当前没有可测速的模型"));
                }
                Some(store.configure_latency(scope, settings, now)?)
            }
            Action::Measure {
                target_revision, ..
            } => {
                if target_revision != current.revision {
                    return Err(changed());
                }
                if current.candidates.is_empty() {
                    return Err(ConfigError::new("invalid_latency", "当前没有可测速的模型"));
                }
                Some(store.queue_latency_probe(scope, target_revision, now)?)
            }
        };
        Ok((current, profile))
    })
    .await
    .map_err(providers::error)?;
    if !view_requested {
        return json_value(profile);
    }
    let view = crate::blocking::run(move || {
        state.observation.cached_sql_query(|history| {
            Ok(View {
                target_revision: targets.revision,
                routing_enabled: targets.routing_enabled,
                profile,
                candidates: targets
                    .candidates
                    .into_iter()
                    .map(|candidate| {
                        let metrics = history.latency_probe_metrics(&candidate.target())?;
                        Ok(CandidateView {
                            name: super::label(&candidate.provider.name),
                            provider_id: candidate.provider.id,
                            model: candidate.provider.model,
                            account_id: candidate.account.map(|a| a.id),
                            account_label: candidate.account_label,
                            metrics,
                        })
                    })
                    .collect::<Result<_, String>>()?,
            })
        })
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))?
    .map_err(|e| providers::error(unavailable(&e)))?;
    json_value(view)
}

pub(crate) async fn run(state: AppState, runtime: Runtime) {
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = runtime.stopped() => return,
            _ = tick.tick() => (),
        }
        if !crate::plugin_host::features::active(&state, PROVIDERS) {
            continue;
        }
        let Ok(_slot) = state.verification_capacity.clone().try_acquire_owned() else {
            continue;
        };
        let now = chrono::Utc::now().timestamp_millis();
        let Ok(Some(profile)) = crate::blocking::store(state.store.clone(), move |store| {
            store.claim_latency_probe(now)
        })
        .await
        else {
            continue;
        };
        tokio::select! {
            _ = runtime.stopped() => return,
            _ = run_profile(&state, profile) => (),
        }
    }
}

async fn run_profile(state: &AppState, profile: Profile) {
    let scope = profile.scope.clone();
    let Ok(current) =
        crate::blocking::store(state.store.clone(), move |store| targets(store, &scope)).await
    else {
        return;
    };
    if current.revision != profile.target_revision {
        return;
    }
    for candidate in current.candidates {
        let Some(_provider_permit) = state.readonly.intake.acquire_for(Some(PROVIDERS)) else {
            return;
        };
        let _service_permit = if matches!(profile.scope, Scope::Service { .. }) {
            let Some(permit) = state.readonly.intake.acquire_for(Some(SERVICES)) else {
                return;
            };
            Some(permit)
        } else {
            None
        };
        if run_candidate(state, &profile, candidate.clone())
            .await
            .is_err()
        {
            let _ = change_metrics(state, candidate, |db, target, now| {
                db.skip_latency_probe(target, "unavailable", now)
            })
            .await;
        }
    }
}

fn changes(candidate: &Candidate, next: &Candidate) -> bool {
    candidate.provider.id != next.provider.id
        || candidate.provider.revision != next.provider.revision
        || candidate.provider.model != next.provider.model
        || fingerprint(&candidate.provider) != fingerprint(&next.provider)
        || candidate.account != next.account
}

async fn run_candidate(
    state: &AppState,
    profile: &Profile,
    candidate: Candidate,
) -> Result<(), ConfigError> {
    let observation = state.observation.clone();
    let check = candidate.clone();
    let skip = crate::blocking::run(move || {
        let now = chrono::Utc::now().timestamp_millis();
        observation.cached_sql_query(|db| {
            let traffic = db.latency_traffic(&check.target(), now - ACCESS_EVIDENCE_MS, now)?;
            let metrics = db.latency_probe_metrics(&check.target())?;
            Ok(
                if traffic.rejected || metrics.blocked_until_ms == Some(i64::MAX) {
                    Some("authRejected")
                } else if metrics.blocked_until_ms.is_some_and(|until| now < until) {
                    Some("cooling")
                } else if traffic
                    .last_sample_ms
                    .is_some_and(|at| now - at < RECENT_TRAFFIC_MS)
                {
                    Some("recentTraffic")
                } else {
                    None
                },
            )
        })
    })
    .await
    .map_err(crate::blocking::config_error)?
    .map_err(|e| unavailable(&e))?;
    if let Some(reason) = skip {
        return change_metrics(state, candidate, move |db, target, now| {
            db.skip_latency_probe(target, reason, now)
        })
        .await;
    }
    let secret = match &candidate.provider.credential_ref {
        Some(reference) => {
            Some(crate::blocking::secret(state.credentials.clone(), reference.clone()).await?)
        }
        None => None,
    };
    local_agent_core::providers::subscription::validate_key(
        &candidate.provider,
        secret.as_deref().map(Vec::as_slice),
    )?;
    let adapter = state
        .provider_adapters
        .resolve(&candidate.provider.protocol)?;
    let wire = crate::gateway::capabilities::builtin()
        .resolve(&candidate.provider.protocol)
        .map_err(|e| ConfigError::new("incompatible", e))?;
    if adapter.verification_protocol() != wire.id() {
        return Err(ConfigError::new(
            "incompatible",
            "测速规则与 Provider 协议不匹配",
        ));
    }
    adapter.ensure_active()?;
    let attempt = uuid::Uuid::new_v4().to_string();
    let reservation = attempt.clone();
    let auth = state.clone();
    let check = candidate.clone();
    let profile = profile.clone();
    if !crate::blocking::store(state.store.clone(), move |store| {
        // Fence the send against profile, source and account changes that can
        // happen while the vault and observation stores are being read.
        if store
            .latency_profile(&profile.scope)?
            .is_none_or(|current| current.revision != profile.revision)
        {
            return Ok(false);
        }
        let current = targets(store, &profile.scope)?;
        if current.revision != profile.target_revision
            || !current.candidates.iter().any(|next| !changes(&check, next))
        {
            return Ok(false);
        }
        let now = chrono::Utc::now();
        let cooling = super::policy::CooldownSnapshot::read(&auth, store)
            .ok_or_else(|| unavailable("无法确认上游冷却状态"))?;
        let exhausted = auth
            .billing
            .lock()
            .map_err(|_| unavailable("无法确认上游额度状态"))?
            .route_budget(store, &check.provider, now)
            .exhausted;
        let db =
            ObservationStore::open(&auth.observation.directory).map_err(|e| unavailable(&e))?;
        let skip = if cooling.target(&check.provider).is_some() {
            Some("cooling")
        } else if exhausted {
            Some("quota")
        } else {
            None
        };
        let now = now.timestamp_millis();
        if let Some(reason) = skip {
            db.skip_latency_probe(&check.target(), reason, now)
                .map_err(|e| unavailable(&e))?;
            return Ok(false);
        }
        db.begin_latency_probe(&check.target(), &reservation, now)
            .map_err(|e| unavailable(&e))
    })
    .await?
    {
        return Ok(());
    }
    let outcome = measure(
        &state.provider_client,
        wire,
        &candidate.provider,
        secret.as_deref().map(Vec::as_slice),
    )
    .await;
    change_metrics(state, candidate, move |db, target, now| {
        db.finish_latency_probe(target, &attempt, outcome, now)
    })
    .await
}

async fn change_metrics<T: Send + 'static>(
    state: &AppState,
    candidate: Candidate,
    change: impl FnOnce(&ObservationStore, &Target<'_>, i64) -> Result<T, String> + Send + 'static,
) -> Result<T, ConfigError> {
    let observation = state.observation.clone();
    crate::blocking::run(move || {
        let db = ObservationStore::open(&observation.directory)?;
        change(
            &db,
            &candidate.target(),
            chrono::Utc::now().timestamp_millis(),
        )
    })
    .await
    .map_err(crate::blocking::config_error)?
    .map_err(|e| unavailable(&e))
}

fn failed(result: &'static str, status: Option<u16>) -> Outcome {
    Outcome {
        result,
        ttft_ms: None,
        total_tokens: None,
        http_status: status,
        blocked_until_ms: None,
    }
}

async fn measure(
    client: &reqwest::Client,
    wire: &dyn crate::gateway::capabilities::WireProtocol,
    provider: &Provider,
    secret: Option<&[u8]>,
) -> Outcome {
    let mut body = wire.verification_body(&provider.model);
    body["stream"] = serde_json::json!(true);
    if wire.id() == "messages"
        && !local_agent_core::providers::subscription::intrinsic_reasoning(provider)
    {
        body["thinking"] = serde_json::json!({"type": "disabled"});
    }
    if wire.id() == "chat-completions" {
        body["stream_options"] = serde_json::json!({"include_usage": true});
        if provider.vendor == "ollama" {
            body["reasoning_effort"] = serde_json::json!("none");
        }
    }
    let mut request = client
        .post(wire.endpoint(&provider.endpoint))
        .timeout(TIMEOUT)
        .header("accept", "text/event-stream")
        .header("accept-encoding", "identity")
        .json(&body);
    if let Some(key) = secret {
        let Ok(key) = std::str::from_utf8(key) else {
            return failed("invalidCredential", None);
        };
        request = request.bearer_auth(key);
        if wire.api_key_header()
            && !local_agent_core::providers::subscription::minimax_plan(provider)
        {
            request = request.header("x-api-key", key);
        }
    }
    for (name, value) in wire.headers() {
        request = request.header(*name, *value);
    }
    let start = Instant::now();
    let Ok(mut response) = request.send().await else {
        return failed("network", None);
    };
    let status = response.status().as_u16();
    if !response.status().is_success() {
        let mut outcome = failed("rejected", Some(status));
        if matches!(status, 401 | 403) {
            outcome.result = "authRejected";
            outcome.blocked_until_ms = Some(i64::MAX);
        } else if status == 429 {
            let now = chrono::Utc::now();
            let seconds = super::policy::single_retry_after(response.headers())
                .and_then(|v| super::policy::retry_after_seconds(v, now))
                .unwrap_or(60)
                .clamp(1, 86_400) as i64;
            outcome.blocked_until_ms = Some(now.timestamp_millis() + seconds * 1000);
        }
        return outcome;
    }
    if !super::stream::is_event_stream(response.headers()) {
        return failed("invalidStream", Some(status));
    }
    let mut decoder = wire.metric_stream();
    let mut state = Sample::default();
    let mut received = 0_usize;
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                received += chunk.len();
                if received > RESPONSE_LIMIT {
                    return failed("invalidStream", Some(status));
                }
                for update in decoder.feed(&chunk) {
                    state.apply(update, start.elapsed().as_secs_f64() * 1000.0);
                }
                if state.terminal.is_some() {
                    break;
                }
            }
            Ok(None) => {
                for update in decoder.end() {
                    state.apply(update, start.elapsed().as_secs_f64() * 1000.0);
                }
                break;
            }
            Err(_) => return failed("network", Some(status)),
        }
    }
    state.finish(status)
}

#[derive(Default)]
struct Sample {
    ttft: Option<f64>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
    terminal: Option<&'static str>,
    tool: bool,
    damaged: bool,
}

impl Sample {
    fn apply(&mut self, update: super::stream::Update, elapsed: f64) {
        if update.text && self.ttft.is_none() {
            self.ttft = Some(elapsed);
        }
        if let Some(usage) = update.usage {
            self.input_tokens = usage.input_tokens.or(self.input_tokens);
            if self.ttft.is_some()
                || usage.output_tokens.is_some_and(|n| n > 0)
                || update.terminal.is_some()
            {
                self.output_tokens = usage.output_tokens.or(self.output_tokens);
                self.total_tokens = usage.total_tokens.or(self.total_tokens);
            }
        }
        self.terminal = update.terminal.or(self.terminal);
        self.tool |= update.tool;
        self.damaged |= update.issue;
    }

    fn finish(self, status: u16) -> Outcome {
        let finished = !self.damaged && matches!(self.terminal, Some("success" | "incomplete"));
        let useful = finished && !self.tool && self.ttft.is_some();
        Outcome {
            result: if useful { "measured" } else { "invalidStream" },
            ttft_ms: if useful { self.ttft } else { None },
            total_tokens: if finished {
                self.total_tokens.or_else(|| {
                    self.input_tokens
                        .zip(self.output_tokens)
                        .map(|(i, o)| i.saturating_add(o))
                })
            } else {
                None
            },
            http_status: Some(status),
            blocked_until_ms: None,
        }
    }
}

pub(super) async fn prioritize(
    state: &AppState,
    candidates: &mut Vec<local_agent_core::routing::Selection>,
) {
    use local_agent_core::routing::Selection;

    let Some(first) = candidates.first() else {
        return;
    };
    let Some(service) = &first.service else {
        return;
    };
    if service.mode != "default"
        || service.routing_rule.is_some()
        || service.pending_child.is_some()
    {
        return;
    }
    let model = &first.version.provider.model;
    let same_group = |left: &Selection, right: &Selection| {
        left.service
            .as_ref()
            .zip(right.service.as_ref())
            .is_some_and(|(a, b)| a.model_id == b.model_id)
    };
    let groups: Vec<_> = candidates.chunk_by(same_group).collect();
    // Account policies choose accounts within a candidate. Keep each group's
    // order intact and only compare direct candidates for the same wire model.
    let slots: Vec<_> = groups
        .iter()
        .enumerate()
        .filter_map(|(index, group)| {
            let head = &group[0];
            let route = head.service.as_ref()?;
            (route.pending_child.is_none() && &head.version.provider.model == model)
                .then_some(index)
        })
        .collect();
    if slots.len() < 2 {
        return;
    }

    let choices: Vec<_> = slots.iter().map(|&slot| groups[slot][0].clone()).collect();
    let service_id = service.service_id.clone();
    let version_id = service.service_version_id.clone();
    let context = state.clone();
    let task = crate::blocking::run(move || {
        let scope = Scope::Service {
            id: service_id.clone(),
        };
        let prepared = context.store_readers.read(
            || unavailable("延迟配置暂不可读取"),
            |store| {
                let Some(profile) = store.latency_profile(&scope)? else {
                    return Ok(None);
                };
                let Some(preference) = profile.preference else {
                    return Ok(None);
                };
                let service = store.model_service(&service_id)?;
                if service.version_id != version_id || service.revision != profile.target_revision {
                    return Ok(None);
                }
                let cooldowns = super::policy::CooldownSnapshot::read(&context, store)
                    .ok_or_else(|| unavailable("无法确认上游冷却状态"))?;
                let now = chrono::Utc::now();
                let billing = context
                    .billing
                    .lock()
                    .map_err(|_| unavailable("无法确认上游额度状态"))?;
                let resolved = choices
                    .into_iter()
                    .map(|selection| {
                        let source = selection.version.provider;
                        let account = selection.service.and_then(|s| s.upstream_account);
                        let provider = match &account {
                            Some(account) => {
                                store.upstream_account_target(&source, account).ok()?.0
                            }
                            None => source,
                        };
                        if cooldowns.target(&provider).is_some()
                            || billing.route_budget(store, &provider, now).exhausted
                        {
                            return None;
                        }
                        Some(Candidate {
                            provider,
                            account,
                            account_label: None,
                        })
                    })
                    .collect::<Vec<_>>();
                Ok::<_, ConfigError>(Some((preference, resolved, now.timestamp_millis())))
            },
        );
        let Ok(Some((preference, resolved, now))) = prepared else {
            return None;
        };
        let cutoff = now - i64::from(preference.freshness_seconds) * 1000;
        let scores = context
            .observation
            .cached_sql_query(|db| {
                resolved
                    .iter()
                    .map(|candidate| {
                        let Some(candidate) = candidate else {
                            return Ok(None);
                        };
                        let target = candidate.target();
                        let traffic = db.latency_traffic(&target, cutoff, now)?;
                        let probe = db.latency_probe_metrics(&target)?;
                        if traffic.rejected
                            || probe.blocked_until_ms.is_some_and(|until| now < until)
                        {
                            return Ok(None);
                        }
                        let probe_sample = probe
                            .sample_ms
                            .filter(|at| (cutoff..=now).contains(at))
                            .and(probe.probe_ttft_ms);
                        Ok(match (traffic.ttft_ms, probe_sample) {
                            (Some(traffic), Some(probe)) => Some(traffic * 0.7 + probe * 0.3),
                            (traffic, probe) => traffic.or(probe),
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .ok()?;
        Some(local_agent_core::model_latency::latency_order(
            &scores,
            preference.slow_threshold_ms,
        ))
    });
    let Ok(Ok(Some(order))) = tokio::time::timeout(Duration::from_millis(250), task).await else {
        return;
    };
    let mut layout: Vec<_> = (0..groups.len()).collect();
    for (&slot, replacement) in slots.iter().zip(order) {
        layout[slot] = slots[replacement];
    }
    if layout.iter().copied().eq(0..groups.len()) {
        return;
    }
    *candidates = layout
        .into_iter()
        .flat_map(|index| groups[index].iter().cloned())
        .collect();
}
