use super::{Checked, Lease, Manager, Query, Result};
use crate::plugin_host::external::{
    ErrorCategory, fail_with, run_sync,
    transport::{
        ExchangePolicy, ExchangeWait, HostCallPolicy, RejectHostCalls, WorkerErrorPolicy,
        WorkerProcess, monitor_rss,
    },
};
use local_agent_core::plugin::{advanced::API_VERSION, external::Initialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::OwnedMutexGuard;

/// One worker is held for one stream; every chunk checks the immutable lease.
pub(super) struct Worker {
    manager: Arc<Manager>,
    lease: Lease,
    process: WorkerProcess,
    _gate: OwnedMutexGuard<()>,
    deadline: tokio::time::Instant,
}

impl Worker {
    pub(super) async fn open(manager: Arc<Manager>, q: &Query) -> Result<Self> {
        let permit = manager.workers.try_acquire().await?;
        let lease_rx = manager.subscribe_lease_changes();
        let copy = manager.clone();
        let query = q.clone();
        let (p, lease, gate) = run_sync(move || {
            let (p, _, lease) = copy.extension(&query)?;
            Ok((p, lease, copy.gate(&query.plugin_id)?))
        })
        .await?;
        let gate = gate
            .try_lock_owned()
            .checked_with("resource_limit", ErrorCategory::WorkerResourceLimit)?;
        let mode = if manager.development {
            "development"
        } else {
            "signed"
        };
        let process = WorkerProcess::spawn(&p.path, &q.digest, Some(mode), lease_rx, permit)?;
        let mut worker = Self {
            manager,
            lease: lease.clone(),
            process,
            _gate: gate,
            deadline: tokio::time::Instant::now() + Duration::from_secs(300),
        };
        let init = Initialize {
            settings: BTreeMap::new(),
            api_version: API_VERSION.into(),
            capabilities: p.manifest.capabilities,
            package_digest: q.digest.clone(),
            activation_epoch: lease.epoch,
            grant_revision: lease.revision,
            context_id: uuid::Uuid::new_v4().to_string(),
            fuel: "100000000".into(),
            max_memory_bytes: "134217728".into(),
        };
        for (method, params) in [
            (
                "plugin.initialize",
                serde_json::to_value(init).checked("invalid_input")?,
            ),
            ("plugin.prepare", json!({})),
            ("plugin.activate", json!({})),
            ("plugin.health", json!({})),
        ] {
            worker.call(method, params).await?;
        }
        Ok(worker)
    }

    pub(super) async fn check(&self) -> Result<()> {
        if tokio::time::Instant::now() >= self.deadline {
            return Err(fail_with("deadline_exceeded", ErrorCategory::WorkerTimeout));
        }
        tokio::time::timeout_at(self.deadline, self.lease.check_async(&self.manager))
            .await
            .checked_with("deadline_exceeded", ErrorCategory::WorkerTimeout)?
    }

    pub(super) async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.check().await?;
        let pid = self.process.pid()?;
        let deadline = self
            .deadline
            .min(tokio::time::Instant::now() + Duration::from_secs(10));
        let manager = self.manager.clone();
        let lease = self.lease.clone();
        let policy = ExchangePolicy {
            wait: ExchangeWait::WatchOnly,
            max_sequence: Some(20_000),
            host_calls: HostCallPolicy::Reject("worker_crashed"),
            error_policy: WorkerErrorPolicy::Strict,
        };
        let mut reject = RejectHostCalls;
        let work = self.process.exchange(
            &policy,
            method,
            params,
            || lease.check_async(&manager),
            &mut reject,
        );
        tokio::select! {
            r = tokio::time::timeout_at(deadline, work) => {
                r.checked_with("deadline_exceeded", ErrorCategory::WorkerTimeout)?
            }
            _ = monitor_rss(pid) => {
                Err(fail_with("resource_limit", ErrorCategory::WorkerResourceLimit))
            }
        }
    }

    pub(super) async fn close(mut self) -> Result<()> {
        self.call("plugin.deactivate", json!({})).await?;
        self.call("plugin.dispose", json!({})).await?;
        let deadline = self
            .deadline
            .min(tokio::time::Instant::now() + Duration::from_secs(1));
        self.process.wait_exit(deadline).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_host::external::{
        StateAction, StateRequest,
        tests::{install, manifest, new_host},
    };

    async fn worker_fixture(command: &mut tokio::process::Command) -> (tempfile::TempDir, Worker) {
        let root = tempfile::tempdir().unwrap();
        let manager = new_host(root.path());
        let installed = install(&manager, root.path(), &manifest());
        let status = manager
            .change(StateRequest {
                plugin_id: installed.manifest.id,
                digest: installed.digest,
                action: StateAction::Enable,
            })
            .await
            .unwrap();
        let gate = manager.gate(&status.manifest.id).unwrap();
        let child = command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let worker = Worker {
            manager: manager.clone(),
            lease: Lease::from(&status),
            process: WorkerProcess::from_child(
                child,
                manager.subscribe_lease_changes(),
                manager.workers.try_acquire().await.unwrap(),
            )
            .unwrap(),
            _gate: gate.try_lock_owned().unwrap(),
            deadline: tokio::time::Instant::now() + Duration::from_millis(100),
        };
        (root, worker)
    }

    #[tokio::test]
    async fn worker_call_obeys_the_remaining_lifetime_and_releases_its_resources() {
        let (_root, mut worker) =
            worker_fixture(tokio::process::Command::new("/bin/sleep").arg("30")).await;
        let manager = worker.manager.clone();
        let gate = manager.gate(&worker.lease.id).unwrap();
        let capacity = manager.workers.available_permits();
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            worker.call("protocol.feed", json!({"bytes":[]})),
        )
        .await;
        // Reap the fixture even if the lifetime assertion fails.
        worker.process.kill().await.unwrap();
        drop(worker);
        assert_eq!(manager.workers.available_permits(), capacity + 1);
        assert!(gate.try_lock_owned().is_ok());
        assert_eq!(
            result
                .expect("worker call exceeded its remaining lifetime")
                .unwrap_err()
                .code,
            "deadline_exceeded"
        );
    }

    #[tokio::test]
    async fn worker_close_obeys_the_remaining_lifetime_and_releases_its_resources() {
        let script = concat!(
            "read -r line; printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":\"host-1\",\"result\":{}}'; ",
            "read -r line; printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":\"host-2\",\"result\":{}}'; ",
            "exec /bin/sleep 30"
        );
        let (_root, worker) =
            worker_fixture(tokio::process::Command::new("/bin/sh").args(["-c", script])).await;
        let manager = worker.manager.clone();
        let gate = manager.gate(&worker.lease.id).unwrap();
        let capacity = manager.workers.available_permits();
        let result = tokio::time::timeout(Duration::from_millis(500), worker.close())
            .await
            .expect("worker close exceeded its remaining lifetime");
        assert_eq!(result.unwrap_err().code, "deadline_exceeded");
        assert!(manager.workers.drain(Duration::from_secs(1)).await);
        assert_eq!(manager.workers.available_permits(), capacity + 1);
        assert!(gate.try_lock_owned().is_ok());
    }
}
