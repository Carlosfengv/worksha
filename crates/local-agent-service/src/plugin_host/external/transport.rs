//! Shared worker transport, process lifetime, framing, and RSS monitoring.
use super::{Checked, ErrorCategory, Result, fail, fail_with, worker::RpcRequest};
use local_agent_core::plugin::external::MAX_FRAME;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    future::Future,
    path::Path,
    process::ExitStatus,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout},
    sync::{OwnedSemaphorePermit, Semaphore, oneshot, watch},
    task::JoinHandle,
    time::Instant,
};

pub(super) const MAX_WORKER_RSS_BYTES: u64 = 512 * 1024 * 1024;

/// A monotonic host-state revision wakes active jobs and expires idle workers.
#[derive(Clone)]
pub(crate) struct LeaseWatch {
    tx: watch::Sender<u64>,
    idle: Weak<Mutex<IdleWorkers>>,
}

pub(crate) struct LeaseSubscription {
    rx: watch::Receiver<u64>,
    initial: u64,
}

impl LeaseWatch {
    pub(crate) fn new() -> Self {
        let (tx, _) = watch::channel(0);
        Self {
            tx,
            idle: Weak::new(),
        }
    }

    pub(super) fn with_workers(mut self, workers: &WorkerLimiter) -> Self {
        self.idle = Arc::downgrade(&workers.idle);
        self
    }

    pub(crate) fn notify(&self) {
        // Serialize invalidation with check-in. Idle workers cannot be put
        // back by a job from a previous authorization revision, and evicted
        // child processes are dropped only after releasing the pool lock.
        let retired = {
            let idle = self.idle.upgrade();
            let mut idle = idle
                .as_ref()
                .map(|pool| pool.lock().unwrap_or_else(|e| e.into_inner()));
            self.tx.send_modify(|revision| {
                *revision = revision.wrapping_add(1);
            });
            idle.as_mut()
                .map(|pool| std::mem::take(&mut pool.workers))
                .unwrap_or_default()
        };
        drop(retired);
    }

    pub(crate) fn subscribe(&self) -> LeaseSubscription {
        let mut rx = self.tx.subscribe();
        let initial = *rx.borrow_and_update();
        LeaseSubscription { rx, initial }
    }
}

impl Default for LeaseWatch {
    fn default() -> Self {
        Self::new()
    }
}

impl LeaseSubscription {
    fn is_current(&self) -> bool {
        *self.rx.borrow() == self.initial
    }

    pub(crate) async fn changed(&mut self) {
        if self.rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

const WARM_POOL_MAX_IDLE: usize = 2;
const WARM_IDLE_TTL: Duration = Duration::from_secs(60);
const WARM_MAX_USES: u64 = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WarmKey {
    pub plugin_id: String,
    pub digest: String,
    pub epoch: u64,
    pub publisher_revision: u64,
}

pub(super) struct WarmWorker {
    key: WarmKey,
    pub process: WorkerProcess,
    uses: u64,
    expires: Instant,
}

impl WarmWorker {
    pub(super) fn new(key: WarmKey, process: WorkerProcess) -> Self {
        Self {
            key,
            process,
            uses: 0,
            expires: Instant::now(),
        }
    }
}

#[derive(Default)]
struct IdleWorkers {
    workers: VecDeque<WarmWorker>,
    timer_active: bool,
}

/// Single authority for cold and warm worker slots.
pub(crate) struct WorkerLimiter {
    limit: u32,
    permits: Arc<Semaphore>,
    idle: Arc<Mutex<IdleWorkers>>,
    stopping: watch::Sender<bool>,
}

#[derive(Clone)]
pub(crate) struct WorkerPermit {
    _permit: Arc<OwnedSemaphorePermit>,
    stopping: watch::Receiver<bool>,
}

impl WorkerPermit {
    fn ensure_running(&self) -> Result<()> {
        if *self.stopping.borrow() {
            Err(fail("unavailable"))
        } else {
            Ok(())
        }
    }
}

impl WorkerLimiter {
    pub(crate) fn new(limit: u32) -> Self {
        let (stopping, _) = watch::channel(false);
        Self {
            limit,
            permits: Arc::new(Semaphore::new(limit as usize)),
            idle: Arc::new(Mutex::new(IdleWorkers::default())),
            stopping,
        }
    }

    pub(crate) async fn try_acquire(&self) -> Result<WorkerPermit> {
        let evicted = {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            if *self.stopping.borrow() {
                return Err(fail("unavailable"));
            }
            if let Ok(permit) = self.permits.clone().try_acquire_owned() {
                return Ok(WorkerPermit {
                    _permit: Arc::new(permit),
                    stopping: self.stopping.subscribe(),
                });
            }
            idle.workers
                .pop_front()
                .ok_or_else(|| fail_with("resource_limit", ErrorCategory::WorkerResourceLimit))?
        };
        // This caller inherits the old slot only after the child has exited.
        // Concurrent requests cannot claim it while the child is reaped.
        let permit = evicted.process.retire().await?;
        permit.ensure_running()?;
        Ok(permit)
    }

    pub(super) fn checkout_warm(&self, key: &WarmKey) -> Option<WarmWorker> {
        let now = Instant::now();
        let mut retired = Vec::new();
        let found = {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            if *self.stopping.borrow() {
                return None;
            }
            let mut kept = VecDeque::with_capacity(idle.workers.len());
            while let Some(worker) = idle.workers.pop_front() {
                if worker.expires > now && worker.process.pid().is_ok_and(rss_within_limit) {
                    kept.push_back(worker);
                } else {
                    retired.push(worker);
                }
            }
            idle.workers = kept;
            let index = idle.workers.iter().position(|worker| worker.key == *key);
            index.and_then(|i| idle.workers.remove(i))
        };
        drop(retired);
        found
    }

    /// Returns false if a lease change raced with the caller's final check.
    pub(super) fn checkin_warm(&self, mut worker: WarmWorker) -> bool {
        worker.uses += 1;
        let rss_ok = worker.process.pid().is_ok_and(rss_within_limit);
        let (ok, rejected) = {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            if *self.stopping.borrow() || !worker.process.lease_rx.is_current() {
                (false, Some(worker))
            } else if idle.workers.len() == WARM_POOL_MAX_IDLE
                || worker.uses >= WARM_MAX_USES
                || !rss_ok
            {
                (true, Some(worker))
            } else {
                worker.expires = Instant::now() + WARM_IDLE_TTL;
                idle.workers.push_back(worker);
                if !idle.timer_active {
                    idle.timer_active = true;
                    tokio::spawn(expire_idle_workers(Arc::downgrade(&self.idle)));
                }
                (true, None)
            }
        };
        drop(rejected);
        ok
    }

    pub(super) fn stop(&self) {
        let retired = {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            self.stopping.send_replace(true);
            std::mem::take(&mut idle.workers)
        };
        drop(retired);
    }

    pub(super) async fn drain(&self, limit: Duration) -> bool {
        matches!(
            tokio::time::timeout(limit, self.permits.acquire_many(self.limit)).await,
            Ok(Ok(_))
        )
    }

    #[cfg(test)]
    pub(crate) fn available_permits(&self) -> usize {
        self.permits.available_permits()
    }
}

async fn expire_idle_workers(pool: Weak<Mutex<IdleWorkers>>) {
    loop {
        let (expires, retired) = {
            let Some(pool) = pool.upgrade() else { return };
            let mut idle = pool.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let mut retired = Vec::new();
            while idle
                .workers
                .front()
                .is_some_and(|worker| worker.expires <= now)
            {
                if let Some(worker) = idle.workers.pop_front() {
                    retired.push(worker);
                }
            }
            let Some(worker) = idle.workers.front() else {
                idle.timer_active = false;
                drop(idle);
                drop(retired);
                return;
            };
            (worker.expires, retired)
        };
        drop(retired);
        tokio::time::sleep_until(expires).await;
    }
}

#[derive(Clone, Copy)]
pub(super) enum HostCallPolicy {
    Reject(&'static str),
    Allow { max_calls: u64 },
}

#[derive(Clone, Copy)]
pub(super) enum WorkerErrorPolicy {
    Strict,
    Standard,
    Policy,
    WithStaleSnapshot,
}

#[derive(Clone, Copy)]
pub(super) enum ExchangeWait {
    WatchOnly,
    WatchAndFilePoll { interval: Duration },
}

pub(super) struct ExchangePolicy {
    pub wait: ExchangeWait,
    pub max_sequence: Option<u64>,
    pub host_calls: HostCallPolicy,
    pub error_policy: WorkerErrorPolicy,
}

pub(super) trait HostCallHandler {
    async fn handle(&mut self, params: Value) -> Result<String>;
}

pub(super) struct RejectHostCalls;
impl HostCallHandler for RejectHostCalls {
    async fn handle(&mut self, _params: Value) -> Result<String> {
        Err(fail_with(
            "permission_denied",
            ErrorCategory::PermissionDenied,
        ))
    }
}

pub(super) struct WorkerProcess {
    child: WorkerChild,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    lease_rx: LeaseSubscription,
    sequence: u64,
    broker_sequence: u64,
}

struct WorkerChild {
    pid: u32,
    terminate: Option<oneshot::Sender<()>>,
    exit: JoinHandle<(std::io::Result<ExitStatus>, WorkerPermit)>,
}

impl WorkerChild {
    fn new(mut child: Child, permit: WorkerPermit) -> Result<Self> {
        let pid = child
            .id()
            .ok_or_else(|| fail_with("worker_crashed", ErrorCategory::WorkerCrashed))?;
        let (terminate, terminate_rx) = oneshot::channel();
        let mut stopping = permit.stopping.clone();
        let exit = tokio::spawn(async move {
            let status = tokio::select! {
                status = child.wait() => status,
                _ = terminate_rx => {
                    let _ = child.start_kill();
                    child.wait().await
                }
                _ = async { let _ = stopping.wait_for(|closed| *closed).await; } => {
                    let _ = child.start_kill();
                    child.wait().await
                }
            };
            (status, permit)
        });
        Ok(Self {
            pid,
            terminate: Some(terminate),
            exit,
        })
    }

    fn terminate(&mut self) {
        if let Some(terminate) = self.terminate.take() {
            let _ = terminate.send(());
        }
    }

    async fn wait(&mut self) -> Result<(ExitStatus, WorkerPermit)> {
        let (status, permit) = (&mut self.exit)
            .await
            .checked_with("worker_crashed", ErrorCategory::WorkerCrashed)?;
        let status = status.checked_with("worker_crashed", ErrorCategory::WorkerCrashed)?;
        Ok((status, permit))
    }
}

impl WorkerProcess {
    pub(super) fn spawn(
        path: &Path,
        digest: &str,
        mode: Option<&str>,
        lease_rx: LeaseSubscription,
        permit: WorkerPermit,
    ) -> Result<Self> {
        permit.ensure_running()?;
        let exe =
            std::env::current_exe().checked_with("unavailable", ErrorCategory::Unavailable)?;
        let mut command = tokio::process::Command::new(exe);
        command.arg("--plugin-worker").arg(path).arg(digest);
        if let Some(mode) = mode {
            command.arg(mode);
        }
        let child = command
            .env_clear()
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .checked_with("worker_crashed", ErrorCategory::WorkerCrashed)?;
        Self::from_child(child, lease_rx, permit)
    }

    pub(super) fn from_child(
        mut child: Child,
        lease_rx: LeaseSubscription,
        permit: WorkerPermit,
    ) -> Result<Self> {
        let input = child.stdin.take();
        let output = child.stdout.take();
        let child = WorkerChild::new(child, permit)?;
        let no_pipe = || fail_with("worker_crashed", ErrorCategory::WorkerCrashed);
        Ok(Self {
            child,
            input: input.ok_or_else(no_pipe)?,
            output: BufReader::new(output.ok_or_else(no_pipe)?),
            lease_rx,
            sequence: 0,
            broker_sequence: 0,
        })
    }

    pub(super) fn pid(&self) -> Result<u32> {
        if self.child.exit.is_finished() {
            Err(fail_with("worker_crashed", ErrorCategory::WorkerCrashed))
        } else {
            Ok(self.child.pid)
        }
    }

    pub(super) fn reset_broker_sequence(&mut self) {
        self.broker_sequence = 0;
    }

    pub(super) fn replace_lease_rx(&mut self, lease_rx: LeaseSubscription) {
        self.lease_rx = lease_rx;
    }

    pub(super) async fn exchange<Check, CheckFut, Handler>(
        &mut self,
        policy: &ExchangePolicy,
        method: &str,
        params: Value,
        check_alive: Check,
        handler: &mut Handler,
    ) -> Result<Value>
    where
        Check: FnMut() -> CheckFut,
        CheckFut: Future<Output = Result<()>>,
        Handler: HostCallHandler,
    {
        self.exchange_with_files(
            policy,
            method,
            params,
            check_alive,
            || async { Ok(()) },
            handler,
        )
        .await
    }

    pub(super) async fn exchange_with_files<Check, CheckFut, FileCheck, FileCheckFut, Handler>(
        &mut self,
        policy: &ExchangePolicy,
        method: &str,
        params: Value,
        mut check_alive: Check,
        mut check_files: FileCheck,
        handler: &mut Handler,
    ) -> Result<Value>
    where
        Check: FnMut() -> CheckFut,
        CheckFut: Future<Output = Result<()>>,
        FileCheck: FnMut() -> FileCheckFut,
        FileCheckFut: Future<Output = Result<()>>,
        Handler: HostCallHandler,
    {
        self.sequence += 1;
        if policy
            .max_sequence
            .is_some_and(|limit| self.sequence > limit)
        {
            return Err(fail_with(
                "resource_limit",
                ErrorCategory::WorkerResourceLimit,
            ));
        }
        let id = format!("host-{}", self.sequence);
        let mut request = serde_json::to_vec(&RpcRequest {
            jsonrpc: "2.0".into(),
            id: id.clone(),
            method: method.into(),
            params,
        })
        .checked_with("invalid_input", ErrorCategory::InvalidInput)?;
        request.push(b'\n');
        if request.len() > MAX_FRAME {
            return Err(fail_with(
                "resource_limit",
                ErrorCategory::WorkerResourceLimit,
            ));
        }
        self.input
            .write_all(&request)
            .await
            .checked_with("worker_crashed", ErrorCategory::WorkerCrashed)?;
        self.input
            .flush()
            .await
            .checked_with("worker_crashed", ErrorCategory::WorkerCrashed)?;
        loop {
            let pending = read_frame(&mut self.output);
            tokio::pin!(pending);
            let bytes = match policy.wait {
                ExchangeWait::WatchOnly => loop {
                    tokio::select! {
                        result = &mut pending => break result?,
                        _ = self.lease_rx.changed() => {
                            check_alive().await?;
                        }
                    }
                },
                ExchangeWait::WatchAndFilePoll { interval } => loop {
                    tokio::select! {
                        result = &mut pending => break result?,
                        _ = self.lease_rx.changed() => {
                            check_alive().await?;
                        }
                        _ = tokio::time::sleep(interval) => {
                            check_files().await?;
                        }
                    }
                },
            };
            let value: Value = serde_json::from_slice(&bytes)
                .checked_with("worker_crashed", ErrorCategory::WorkerCrashed)?;
            if value["jsonrpc"] != "2.0" {
                return Err(fail_with("worker_crashed", ErrorCategory::WorkerCrashed));
            }
            if value["method"] == "host.call" {
                match policy.host_calls {
                    HostCallPolicy::Reject(code) => {
                        return Err(fail_with(
                            code,
                            if code == "permission_denied" {
                                ErrorCategory::PermissionDenied
                            } else {
                                ErrorCategory::WorkerCrashed
                            },
                        ));
                    }
                    HostCallPolicy::Allow { max_calls } => {
                        let request: RpcRequest = serde_json::from_value(value)
                            .checked_with("invalid_input", ErrorCategory::InvalidInput)?;
                        self.broker_sequence += 1;
                        if request.id != format!("runner-{}", self.broker_sequence)
                            || self.broker_sequence > max_calls
                        {
                            return Err(fail_with("invalid_input", ErrorCategory::InvalidInput));
                        }
                        let result = handler.handle(request.params).await?;
                        check_alive().await?;
                        let response = json!({
                            "jsonrpc": "2.0",
                            "id": request.id,
                            "result": result,
                        });
                        let mut encoded = serde_json::to_vec(&response)
                            .checked_with("invalid_input", ErrorCategory::InvalidInput)?;
                        encoded.push(b'\n');
                        if encoded.len() > MAX_FRAME {
                            return Err(fail_with(
                                "resource_limit",
                                ErrorCategory::WorkerResourceLimit,
                            ));
                        }
                        self.input
                            .write_all(&encoded)
                            .await
                            .checked_with("worker_crashed", ErrorCategory::WorkerCrashed)?;
                        self.input
                            .flush()
                            .await
                            .checked_with("worker_crashed", ErrorCategory::WorkerCrashed)?;
                        continue;
                    }
                }
            }
            if value["id"] != id
                || value.get("method").is_some()
                || value.get("result").is_some() == value.get("error").is_some()
            {
                return Err(fail_with("worker_crashed", ErrorCategory::WorkerCrashed));
            }
            if let Some(error) = value.get("error") {
                return Err(map_worker_error(error, policy.error_policy));
            }
            check_alive().await?;
            return value
                .get("result")
                .cloned()
                .ok_or_else(|| fail_with("worker_crashed", ErrorCategory::WorkerCrashed));
        }
    }

    pub(super) async fn finish<T>(mut self, result: Result<T>, wait_limit: Duration) -> Result<T> {
        drop(self.input);
        if result.is_err() {
            self.child.terminate();
        }
        let exited = tokio::time::timeout(wait_limit, self.child.wait()).await;
        if !matches!(exited, Ok(Ok((status, _))) if status.success()) && result.is_ok() {
            self.child.terminate();
            return Err(fail_with("worker_crashed", ErrorCategory::WorkerCrashed));
        }
        result
    }

    pub(super) async fn wait_exit(mut self, deadline: tokio::time::Instant) -> Result<()> {
        drop(self.input);
        tokio::time::timeout_at(deadline, self.child.wait())
            .await
            .checked_with("deadline_exceeded", ErrorCategory::WorkerTimeout)??;
        Ok(())
    }

    async fn retire(mut self) -> Result<WorkerPermit> {
        self.child.terminate();
        self.child.wait().await.map(|(_, permit)| permit)
    }

    #[cfg(test)]
    pub(super) async fn kill(&mut self) -> Result<()> {
        self.child.terminate();
        self.child.wait().await.map(|_| ())
    }
}

fn map_worker_error(error: &Value, policy: WorkerErrorPolicy) -> super::Error {
    if matches!(policy, WorkerErrorPolicy::Strict) {
        return fail_with("worker_crashed", ErrorCategory::WasmTrap);
    }
    let detail = error["data"]["code"].as_str();
    let code = detail.or_else(|| error["code"].as_str());
    if matches!(policy, WorkerErrorPolicy::Policy) && error["code"].as_str().is_none() {
        // The legacy policy API reports guest RPC errors as worker_crashed.
        // Preserve the guest category internally without changing the public code.
        let category = match detail {
            Some("resource_limit") => ErrorCategory::WorkerResourceLimit,
            Some("permission_denied") => ErrorCategory::PermissionDenied,
            _ => ErrorCategory::WasmTrap,
        };
        return fail_with("worker_crashed", category);
    }
    match code {
        Some("resource_limit") => fail_with("resource_limit", ErrorCategory::WorkerResourceLimit),
        Some("permission_denied") => {
            fail_with("permission_denied", ErrorCategory::PermissionDenied)
        }
        Some("stale_snapshot") if matches!(policy, WorkerErrorPolicy::WithStaleSnapshot) => {
            fail_with("stale_snapshot", ErrorCategory::Conflict)
        }
        _ => fail_with("worker_crashed", ErrorCategory::WasmTrap),
    }
}

pub(super) async fn read_frame(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    loop {
        let chunk = reader
            .fill_buf()
            .await
            .checked_with("worker_crashed", ErrorCategory::WorkerCrashed)?;
        if chunk.is_empty() {
            return Err(fail_with("worker_crashed", ErrorCategory::WorkerCrashed));
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        let count = end.map_or(chunk.len(), |n| n + 1);
        if bytes.len() + count > MAX_FRAME {
            return Err(fail_with(
                "resource_limit",
                ErrorCategory::WorkerResourceLimit,
            ));
        }
        bytes.extend_from_slice(&chunk[..count]);
        reader.consume(count);
        if end.is_some() {
            return Ok(bytes);
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) enum RssSample {
    Bytes(u64),
    Exited,
    Failed(&'static str),
}

#[cfg(target_os = "macos")]
pub(super) fn sample_rss_bytes(pid: u32) -> RssSample {
    let Ok(pid_i32) = libc::c_int::try_from(pid) else {
        return RssSample::Failed("unavailable");
    };
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::zeroed();
    let expected = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
    let written = unsafe {
        libc::proc_pidinfo(
            pid_i32,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast::<libc::c_void>(),
            expected,
        )
    };
    if written == expected {
        let info = unsafe { info.assume_init() };
        return RssSample::Bytes(info.pti_resident_size);
    }
    let err = std::io::Error::last_os_error().raw_os_error();
    if err == Some(libc::ESRCH)
        || (unsafe { libc::kill(pid_i32, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH))
    {
        return RssSample::Exited;
    }
    if written == 0 && err == Some(libc::EPERM) {
        return RssSample::Failed("unavailable");
    }
    if written == 0 {
        RssSample::Failed("worker_crashed")
    } else {
        RssSample::Failed("unavailable")
    }
}

pub(super) fn rss_within_limit(pid: u32) -> bool {
    #[cfg(target_os = "macos")]
    {
        matches!(sample_rss_bytes(pid), RssSample::Bytes(bytes) if bytes <= MAX_WORKER_RSS_BYTES)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        true
    }
}

pub(super) async fn monitor_rss(pid: u32) -> Result<Value> {
    monitor_rss_limit(pid, MAX_WORKER_RSS_BYTES).await
}

#[cfg(target_os = "macos")]
pub(super) async fn monitor_rss_limit(pid: u32, limit_bytes: u64) -> Result<Value> {
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        // An observed RSS ceiling, not an exact instantaneous hard memory limit.
        match sample_rss_bytes(pid) {
            RssSample::Bytes(bytes) if bytes > limit_bytes => {
                return Err(fail_with(
                    "resource_limit",
                    ErrorCategory::WorkerResourceLimit,
                ));
            }
            RssSample::Bytes(_) => {}
            RssSample::Exited => {
                // The protocol reader owns exit/EOF handling. A worker may already
                // have sent its successful dispose reply while its waiter is doing
                // the final lease check; do not race that reply with an RSS error.
                return std::future::pending().await;
            }
            RssSample::Failed(code) => {
                return Err(fail_with(
                    code,
                    if code == "worker_crashed" {
                        ErrorCategory::WorkerCrashed
                    } else {
                        ErrorCategory::Unavailable
                    },
                ));
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) async fn monitor_rss_limit(pid: u32, limit_bytes: u64) -> Result<Value> {
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let output = tokio::time::timeout(
            Duration::from_secs(1),
            tokio::process::Command::new("/bin/ps")
                .args(["-p", &pid.to_string(), "-o", "rss="])
                .output(),
        )
        .await
        .checked_with("deadline_exceeded", ErrorCategory::WorkerTimeout)?;
        let sample = output
            .as_ref()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| std::str::from_utf8(&output.stdout).ok())
            .map(str::trim)
            .filter(|text| !text.is_empty());
        let Some(sample) = sample else {
            if unsafe { libc::kill(pid as libc::pid_t, 0) } != 0
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            {
                return std::future::pending().await;
            }
            return Err(fail(if output.is_err() {
                "unavailable"
            } else {
                "worker_crashed"
            }));
        };
        if sample
            .parse::<u64>()
            .checked_with("unavailable", ErrorCategory::Unavailable)?
            .saturating_mul(1024)
            > limit_bytes
        {
            return Err(fail_with(
                "resource_limit",
                ErrorCategory::WorkerResourceLimit,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    async fn spawn_sh(
        workers: &WorkerLimiter,
        script: &str,
        lease_rx: LeaseSubscription,
    ) -> WorkerProcess {
        spawn_with_permit(script, lease_rx, workers.try_acquire().await.unwrap())
    }

    fn spawn_with_permit(
        script: &str,
        lease_rx: LeaseSubscription,
        permit: WorkerPermit,
    ) -> WorkerProcess {
        let child = tokio::process::Command::new("/bin/sh")
            .args(["-c", script])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        WorkerProcess::from_child(child, lease_rx, permit).unwrap()
    }

    fn is_reaped(pid: u32) -> bool {
        (unsafe { libc::kill(pid as libc::pid_t, 0) == -1 })
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }

    fn warm_key() -> WarmKey {
        WarmKey {
            plugin_id: "org.example.policy".into(),
            digest: "a".repeat(64),
            epoch: 1,
            publisher_revision: 1,
        }
    }

    #[tokio::test]
    async fn saturated_cold_admission_reaps_idle_pids_before_reusing_slots() {
        let workers = WorkerLimiter::new(4);
        let watch = LeaseWatch::new().with_workers(&workers);
        let key = warm_key();
        let mut idle_pids = Vec::new();
        for _ in 0..2 {
            let child = spawn_sh(&workers, "exec /bin/sleep 30", watch.subscribe()).await;
            idle_pids.push(child.pid().unwrap());
            assert!(workers.checkin_warm(WarmWorker::new(key.clone(), child)));
        }
        let active_a = spawn_sh(&workers, "exec /bin/sleep 30", watch.subscribe()).await;
        let active_b = spawn_sh(&workers, "exec /bin/sleep 30", watch.subscribe()).await;
        assert_eq!(workers.available_permits(), 0);
        let (a, b) = tokio::join!(workers.try_acquire(), workers.try_acquire());
        assert!(idle_pids.into_iter().all(is_reaped));
        assert!(workers.checkout_warm(&key).is_none());
        let cold_a = spawn_with_permit("exec /bin/sleep 30", watch.subscribe(), a.unwrap());
        let cold_b = spawn_with_permit("exec /bin/sleep 30", watch.subscribe(), b.unwrap());
        assert_eq!(
            workers.try_acquire().await.err().unwrap().code,
            "resource_limit"
        );
        let pids = [&active_a, &active_b, &cold_a, &cold_b].map(|p| p.pid().unwrap());
        drop(active_a); // Request cancellation must also reap its process.
        workers.stop();
        drop((active_b, cold_a, cold_b));
        assert!(workers.drain(Duration::from_secs(2)).await);
        assert!(pids.into_iter().all(is_reaped));
        assert_eq!(workers.available_permits(), 4);
    }

    #[tokio::test]
    async fn lease_change_discards_idle_and_prevents_stale_checkin() {
        let workers = WorkerLimiter::new(2);
        let watch = LeaseWatch::new().with_workers(&workers);
        let key = warm_key();
        let idle = spawn_sh(&workers, "exec /bin/sleep 30", watch.subscribe()).await;
        let active = spawn_sh(&workers, "exec /bin/sleep 30", watch.subscribe()).await;
        let pids = [idle.pid().unwrap(), active.pid().unwrap()];
        assert!(workers.checkin_warm(WarmWorker::new(key.clone(), idle)));
        watch.notify();
        assert!(!workers.checkin_warm(WarmWorker::new(key.clone(), active)));
        assert!(workers.checkout_warm(&key).is_none());
        assert!(workers.drain(Duration::from_secs(2)).await);
        assert!(pids.into_iter().all(is_reaped));
    }

    #[tokio::test]
    async fn expired_idle_worker_is_reaped_without_another_request() {
        let workers = WorkerLimiter::new(1);
        let watch = LeaseWatch::new().with_workers(&workers);
        let worker = spawn_sh(&workers, "exec /bin/sleep 30", watch.subscribe()).await;
        let pid = worker.pid().unwrap();
        assert!(workers.checkin_warm(WarmWorker::new(warm_key(), worker)));
        workers.idle.lock().unwrap().workers[0].expires =
            Instant::now() + Duration::from_millis(20);
        assert!(workers.drain(Duration::from_secs(2)).await);
        assert!(is_reaped(pid));
    }

    #[test]
    fn policy_wire_errors_keep_the_public_cold_code_and_internal_cause() {
        let frame = json!({"code": -32000, "data": {"code": "resource_limit"}});
        let error = map_worker_error(&frame, WorkerErrorPolicy::Policy);
        assert_eq!(error.code, "worker_crashed");
        assert_eq!(error.category(), ErrorCategory::WorkerResourceLimit);
    }

    #[tokio::test]
    async fn watch_only_exchange_performs_zero_lease_polls_while_waiting_and_wakes_immediately() {
        let watch = LeaseWatch::new();
        let workers = WorkerLimiter::new(2);
        let mut process = spawn_sh(
            &workers,
            "read -r line; sleep 0.25; printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":\"host-1\",\"result\":{\"ok\":true}}'",
            watch.subscribe(),
        )
        .await;
        let alive_checks = Arc::new(AtomicUsize::new(0));
        let policy = ExchangePolicy {
            wait: ExchangeWait::WatchOnly,
            max_sequence: None,
            host_calls: HostCallPolicy::Reject("permission_denied"),
            error_policy: WorkerErrorPolicy::Standard,
        };
        let mut reject = RejectHostCalls;
        let checks = alive_checks.clone();
        let result = process
            .exchange(
                &policy,
                "test.echo",
                json!({}),
                || {
                    let checks = checks.clone();
                    async move {
                        checks.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    }
                },
                &mut reject,
            )
            .await
            .unwrap();
        assert_eq!(result, json!({"ok": true}));
        // Only the final post-response check runs; zero periodic polls during the 250ms wait.
        assert_eq!(alive_checks.load(Ordering::SeqCst), 1);

        // Now verify immediate wake on notify() during a blocked worker call.
        let mut blocked = spawn_sh(
            &workers,
            "read -r line; exec /bin/sleep 30",
            watch.subscribe(),
        )
        .await;
        let revoked = Arc::new(AtomicBool::new(false));
        let revoked_flag = revoked.clone();
        let notifier = watch.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            revoked_flag.store(true, Ordering::SeqCst);
            notifier.notify();
        });
        let started = std::time::Instant::now();
        let err = blocked
            .exchange(
                &policy,
                "test.block",
                json!({}),
                || {
                    let revoked = revoked.clone();
                    async move {
                        if revoked.load(Ordering::SeqCst) {
                            Err(fail_with("grant_revoked", ErrorCategory::GrantRevoked))
                        } else {
                            Ok(())
                        }
                    }
                },
                &mut reject,
            )
            .await
            .unwrap_err();
        blocked.kill().await.unwrap();
        assert_eq!(err.code, "grant_revoked");
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "expected immediate watch wakeup, took {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn watch_subscription_before_check_catches_race_and_aba_regrant() {
        let watch = LeaseWatch::new();
        let workers = WorkerLimiter::new(1);
        // Subscribe BEFORE simulating a rapid revoke + re-grant (ABA) prior to exchange wait.
        let rx = watch.subscribe();
        watch.notify(); // revoke
        watch.notify(); // re-grant (different epoch/revision)
        let mut blocked = spawn_sh(&workers, "read -r line; exec /bin/sleep 30", rx).await;
        let policy = ExchangePolicy {
            wait: ExchangeWait::WatchOnly,
            max_sequence: None,
            host_calls: HostCallPolicy::Reject("permission_denied"),
            error_policy: WorkerErrorPolicy::Standard,
        };
        let mut reject = RejectHostCalls;
        let err = tokio::time::timeout(
            Duration::from_millis(300),
            blocked.exchange(
                &policy,
                "test.aba",
                json!({}),
                || async { Err(fail_with("grant_revoked", ErrorCategory::GrantRevoked)) },
                &mut reject,
            ),
        )
        .await
        .expect("must wake immediately for pre-wait notifications")
        .unwrap_err();
        blocked.kill().await.unwrap();
        assert_eq!(err.code, "grant_revoked");
    }

    #[tokio::test]
    async fn watch_and_file_poll_runs_file_check_without_invoking_sql_lease_check() {
        let watch = LeaseWatch::new();
        let workers = WorkerLimiter::new(1);
        let mut blocked = spawn_sh(
            &workers,
            "read -r line; exec /bin/sleep 30",
            watch.subscribe(),
        )
        .await;
        let sql_checks = Arc::new(AtomicUsize::new(0));
        let file_checks = Arc::new(AtomicUsize::new(0));
        let policy = ExchangePolicy {
            wait: ExchangeWait::WatchAndFilePoll {
                interval: Duration::from_millis(20),
            },
            max_sequence: None,
            host_calls: HostCallPolicy::Reject("permission_denied"),
            error_policy: WorkerErrorPolicy::WithStaleSnapshot,
        };
        let mut reject = RejectHostCalls;
        let sql = sql_checks.clone();
        let files = file_checks.clone();
        let err = tokio::time::timeout(
            Duration::from_millis(500),
            blocked.exchange_with_files(
                &policy,
                "test.file_replace",
                json!({}),
                || {
                    let sql = sql.clone();
                    async move {
                        sql.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    }
                },
                || {
                    let files = files.clone();
                    async move {
                        if files.fetch_add(1, Ordering::SeqCst) >= 2 {
                            Err(fail_with("stale_snapshot", ErrorCategory::Conflict))
                        } else {
                            Ok(())
                        }
                    }
                },
                &mut reject,
            ),
        )
        .await
        .expect("file poll should detect replacement")
        .unwrap_err();
        blocked.kill().await.unwrap();
        assert_eq!(err.code, "stale_snapshot");
        assert_eq!(sql_checks.load(Ordering::SeqCst), 0);
        assert!(file_checks.load(Ordering::SeqCst) >= 3);
    }
}
