//! Pure workers never receive source grants, settings, routes or model request bodies.
use super::super::{
    Checked, ErrorCategory, Manager, Result, fail, fail_with, run_sync,
    transport::{
        ExchangePolicy, ExchangeWait, HostCallPolicy, RejectHostCalls, WarmKey, WarmWorker,
        WorkerErrorPolicy, WorkerProcess, monitor_rss,
    },
    worker::WarmPolicyReply,
};
use super::store::{Binding, Installed, Selection};
use local_agent_core::{
    domain::routing_policy as r,
    plugin::{external as common, policy as p},
};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::time::{Instant, timeout_at};

const JOB_LIMIT: Duration = Duration::from_secs(3);

#[derive(Clone)]
pub(super) struct Context {
    pub package: Installed,
    pub path: PathBuf,
    pub selection_marker: Option<PathBuf>,
    pub before: Selection,
    pub epoch: u64,
    pub publisher_revision: u64,
    pub preflight: bool,
    pub binding: Option<Binding>,
}

impl Context {
    pub(super) fn check_selection_marker(&self) -> Result<()> {
        self.selection_marker
            .as_deref()
            .map_or(Ok(()), |marker| check_marker(marker, &self.package.digest))
    }

    async fn files_alive(&self) -> Result<()> {
        let Some(marker) = self.selection_marker.clone() else {
            return Ok(());
        };
        let digest = self.package.digest.clone();
        run_sync(move || check_marker(&marker, &digest)).await
    }

    fn initialize(&self) -> common::Initialize {
        common::Initialize {
            api_version: p::API_VERSION.into(),
            capabilities: vec![p::CAPABILITY.into()],
            package_digest: self.package.digest.clone(),
            activation_epoch: self.epoch.to_string(),
            grant_revision: self.publisher_revision.to_string(),
            context_id: uuid::Uuid::new_v4().to_string(),
            fuel: "100000000".into(),
            max_memory_bytes: "134217728".into(),
            settings: Default::default(),
        }
    }

    fn exchange_policy(&self) -> ExchangePolicy {
        ExchangePolicy {
            wait: if self.selection_marker.is_some() {
                ExchangeWait::WatchAndFilePoll {
                    interval: Duration::from_millis(25),
                }
            } else {
                ExchangeWait::WatchOnly
            },
            max_sequence: None,
            host_calls: HostCallPolicy::Reject("permission_denied"),
            error_policy: WorkerErrorPolicy::Policy,
        }
    }
}

fn check_marker(marker: &Path, digest: &str) -> Result<()> {
    if !super::super::package::read_file(marker, 64).is_ok_and(|bytes| bytes == digest.as_bytes()) {
        return Err(fail("grant_revoked"));
    }
    Ok(())
}

fn rank_invocation(request: &r::RankRequest) -> p::RankInvocation {
    p::RankInvocation {
        request_identity: request.identity(),
        request: request.clone(),
    }
}

fn inspect_rank(request: &r::RankRequest, value: Value) -> Result<r::RankResult> {
    if serde_json::to_vec(&value)
        .checked_with("invalid_record", ErrorCategory::SchemaMismatch)?
        .len()
        > 16_384
    {
        return Err(fail_with(
            "resource_limit",
            ErrorCategory::WorkerResourceLimit,
        ));
    }
    let ranked: r::RankResult = serde_json::from_value(value)
        .checked_with("invalid_record", ErrorCategory::SchemaMismatch)?;
    if ranked.reason != r::RankReason::ExtensionOrder {
        return Err(fail_with("invalid_record", ErrorCategory::SchemaMismatch));
    }
    r::inspect_result(request, ranked).map_err(|e| fail(e.code()))
}

impl Manager {
    async fn policy_alive(self: &Arc<Self>, c: &Context) -> Result<()> {
        let manager = self.clone();
        let c = c.clone();
        run_sync(move || manager.policy_check(&c)).await
    }

    pub(super) async fn policy_run(
        self: &Arc<Self>,
        c: Context,
        request: Option<r::RankRequest>,
    ) -> Result<Option<r::RankResult>> {
        if let Some(request) = &request {
            request.validate().map_err(|e| fail(e.code()))?;
            if serde_json::to_vec(request).checked("invalid_input")?.len() > 32_768 {
                return Err(fail_with(
                    "resource_limit",
                    ErrorCategory::WorkerResourceLimit,
                ));
            }
        }
        match request {
            Some(request)
                if std::env::var_os("LOCAL_AGENT_POLICY_WORKER").as_deref()
                    != Some(OsStr::new("cold")) =>
            {
                self.policy_rank_warm(c, request).await.map(Some)
            }
            request => self.policy_run_cold(c, request).await,
        }
    }

    async fn policy_rank_warm(
        self: &Arc<Self>,
        c: Context,
        request: r::RankRequest,
    ) -> Result<r::RankResult> {
        let deadline = Instant::now() + JOB_LIMIT;
        let work = async {
            let lease_rx = self.subscribe_lease_changes();
            self.policy_alive(&c).await?;
            let key = WarmKey {
                plugin_id: c.package.manifest.id.clone(),
                digest: c.package.digest.clone(),
                epoch: c.epoch,
                publisher_revision: c.publisher_revision,
            };
            let mut worker = match self.workers.checkout_warm(&key) {
                Some(mut worker) => {
                    worker.process.replace_lease_rx(lease_rx);
                    worker
                }
                None => {
                    let permit = self.workers.try_acquire().await?;
                    let process = WorkerProcess::spawn(
                        &c.path,
                        &c.package.digest,
                        Some("warm-policy"),
                        lease_rx,
                        permit,
                    )?;
                    WarmWorker::new(key, process)
                }
            };
            let pid = worker.process.pid()?;
            let policy = c.exchange_policy();
            let mut reject = RejectHostCalls;
            let exchange = worker.process.exchange_with_files(
                &policy,
                "policy.rank.once",
                json!({
                    "initialize": c.initialize(),
                    "invocation": rank_invocation(&request),
                }),
                || self.policy_alive(&c),
                || c.files_alive(),
                &mut reject,
            );
            let reply = tokio::select! {
                result = exchange => result?,
                result = monitor_rss(pid) => return Err(resource_or_crash(result)),
            };
            let reply: WarmPolicyReply = serde_json::from_value(reply)
                .checked_with("invalid_record", ErrorCategory::SchemaMismatch)?;
            let ranked = inspect_rank(&request, reply.rank)?;
            self.policy_alive(&c).await?;
            if reply.reusable && !self.workers.checkin_warm(worker) {
                // Invalidation between the final check and check-in keeps the
                // old process out of the pool and requires a new delivery check.
                self.policy_alive(&c).await?;
            }
            Ok(ranked)
        };
        timeout_at(deadline, work)
            .await
            .checked_with("deadline_exceeded", ErrorCategory::WorkerTimeout)?
    }

    async fn policy_run_cold(
        self: &Arc<Self>,
        c: Context,
        request: Option<r::RankRequest>,
    ) -> Result<Option<r::RankResult>> {
        let lease_rx = self.subscribe_lease_changes();
        let permit = self.workers.try_acquire().await?;
        self.policy_alive(&c).await?;
        let mut process = WorkerProcess::spawn(&c.path, &c.package.digest, None, lease_rx, permit)?;
        let pid = process.pid()?;
        let deadline = Instant::now() + JOB_LIMIT;
        let work = async {
            let policy = c.exchange_policy();
            let mut reject = RejectHostCalls;
            let mut step = async |method: &str, params: Value| {
                process
                    .exchange_with_files(
                        &policy,
                        method,
                        params,
                        || self.policy_alive(&c),
                        || c.files_alive(),
                        &mut reject,
                    )
                    .await
            };
            let init = serde_json::to_value(c.initialize()).checked("invalid_input")?;
            if step("plugin.initialize", init.clone()).await? != init {
                return Err(fail("incompatible_api"));
            }
            for method in ["plugin.prepare", "plugin.activate", "plugin.health"] {
                if step(method, json!({})).await? != json!({"ready": true}) {
                    return Err(fail("invalid_record"));
                }
            }
            let ranked = if let Some(request) = &request {
                let invocation =
                    serde_json::to_value(rank_invocation(request)).checked("invalid_input")?;
                let value = step("policy.rank", invocation).await?;
                Some(inspect_rank(request, value)?)
            } else {
                None
            };
            for method in ["plugin.deactivate", "plugin.dispose"] {
                if step(method, json!({})).await? != json!({"ready": true}) {
                    return Err(fail("invalid_record"));
                }
            }
            Ok(ranked)
        };
        let monitored = async {
            tokio::select! {
                result = work => result,
                result = monitor_rss(pid) => Err(resource_or_crash(result)),
            }
        };
        let result = timeout_at(deadline, monitored)
            .await
            .checked_with("deadline_exceeded", ErrorCategory::WorkerTimeout)
            .and_then(|result| result);
        let exit_limit =
            Duration::from_secs(1).min(deadline.saturating_duration_since(Instant::now()));
        let ranked = process.finish(result, exit_limit).await?;
        timeout_at(deadline, self.policy_alive(&c))
            .await
            .checked_with("deadline_exceeded", ErrorCategory::WorkerTimeout)??;
        Ok(ranked)
    }
}

fn resource_or_crash(result: Result<Value>) -> super::super::Error {
    result
        .err()
        .unwrap_or_else(|| fail_with("worker_crashed", ErrorCategory::WorkerCrashed))
}
