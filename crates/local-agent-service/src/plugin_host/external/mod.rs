//! External packages are an additive host. They never replace built-in domain services.
pub(crate) mod advanced;
pub(crate) mod api;
mod broker;
pub(crate) mod catalog;
mod contributions;
#[cfg(test)]
mod database_tests;
mod diagnostics;
pub(crate) mod domain;
mod domain_store;
mod fact_query;
pub(crate) mod full;
mod installation;
mod object_contributions;
mod package;
pub(crate) mod platform;
mod platform_package;
mod platform_store;
pub(crate) mod policy;
pub(crate) mod presets;
#[cfg(any(feature = "plugin-sdk", test))]
pub(crate) mod sdk;
mod store;
#[cfg(test)]
mod tests;
pub(crate) mod transport;
mod volume;
pub(crate) mod worker;

use local_agent_core::plugin::external::*;
use local_agent_core::providers::vault::Vault;
#[cfg(test)]
use rusqlite::Connection;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

// A damaged optional catalog must not take the original service offline. Keep
// the failure explicit instead of substituting a new/empty database.
enum Database {
    Ready(store::ControlDatabase),
    Unavailable(Error),
}
impl Database {
    fn lock(&self) -> Result<store::ControlConnection<'_>> {
        match self {
            Self::Ready(db) => db.lock(),
            Self::Unavailable(error) => Err(error.clone()),
        }
    }
}

/// Fixed, desensitized internal failure categories for bounded host diagnostics.
/// Never serialized into public API error responses.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ErrorCategory {
    SqliteBusy,
    WasmTrap,
    WorkerCrashed,
    WorkerTimeout,
    WorkerResourceLimit,
    DnsTimeout,
    NetworkUnavailable,
    SchemaMismatch,
    SignatureInvalid,
    PermissionDenied,
    GrantRevoked,
    Conflict,
    InvalidInput,
    Unsupported,
    Unavailable,
}

impl ErrorCategory {
    pub(crate) fn from_code(code: &'static str) -> Self {
        match code {
            "busy" => Self::SqliteBusy,
            "deadline_exceeded" => Self::WorkerTimeout,
            "resource_limit" => Self::WorkerResourceLimit,
            "worker_crashed" => Self::WorkerCrashed,
            "signature_invalid" | "publisher_untrusted" | "publisher_changed" => {
                Self::SignatureInvalid
            }
            "permission_denied" => Self::PermissionDenied,
            "grant_revoked" | "plugin_disabled" => Self::GrantRevoked,
            "stale_snapshot" | "operation_conflict" | "record_conflict" | "source_changed" => {
                Self::Conflict
            }
            "invalid_record" | "incompatible_api" => Self::SchemaMismatch,
            "invalid_input" => Self::InvalidInput,
            "unsupported" => Self::Unsupported,
            _ => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Error {
    pub code: &'static str,
    pub(crate) category: Option<ErrorCategory>,
}
impl Error {
    pub(crate) fn category(&self) -> ErrorCategory {
        self.category
            .unwrap_or_else(|| ErrorCategory::from_code(self.code))
    }
}
pub(crate) type Result<T> = std::result::Result<T, Error>;
pub(crate) fn fail(code: &'static str) -> Error {
    Error {
        code,
        category: None,
    }
}
pub(crate) fn fail_with(code: &'static str, category: ErrorCategory) -> Error {
    Error {
        code,
        category: Some(category),
    }
}
pub(crate) async fn run_sync<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let admission = super::intake::ACTIVE_JOB.try_with(Arc::clone).ok();
    crate::blocking::run(move || {
        let _admission = admission;
        work()
    })
    .await
    .map_err(|error| match error {
        crate::blocking::Error::Busy => fail_with("busy", ErrorCategory::SqliteBusy),
        crate::blocking::Error::Unavailable => fail_with("unavailable", ErrorCategory::Unavailable),
    })?
}
pub(crate) trait Checked<T> {
    fn checked(self, code: &'static str) -> Result<T>;
    fn checked_with(self, code: &'static str, category: ErrorCategory) -> Result<T>;
}
impl<T, E> Checked<T> for std::result::Result<T, E> {
    fn checked(self, code: &'static str) -> Result<T> {
        self.map_err(|_| fail(code))
    }
    fn checked_with(self, code: &'static str, category: ErrorCategory) -> Result<T> {
        self.map_err(|_| fail_with(code, category))
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.code)
    }
}
impl std::error::Error for Error {}
pub(crate) fn message(code: &str) -> &'static str {
    match code {
        "journal_failed" => "整理引擎未能生成笔记，请查看本次整理的错误信息。",
        "journal_unconfirmed" => "无法确认整理结果，自动整理已暂停。再次整理可能重复发送。",
        "bridge_unavailable" => "Agent 连接桥接不可用，请确认已启动并启用模型连接桥接。",
        "connection_journal_unavailable" => {
            "无法核对保存的 DeepSeek Harness 授权与配置记录，请重新读取连接状态。"
        }
        "account_unsupported" => "请在 DeepSeek Harness 更新并启用随附的模型连接桥接。",
        "account_signed_out" => "请先在 DeepSeek Harness 登录官方账号，再重新读取模型。",
        "connection_unverified" => "请先在 Providers 或模型服务页面验证目标模型。",
        "connection_result_unknown" => "写入结果待核查。请先查看 Agent 的连接状态。",
        "credential_unavailable" => "本机连接凭据暂不可用。",
        "permission_denied" => "请先授权此插件所需的具体来源或连接。",
        "grant_revoked" => "授权或插件版本已变化，请重新读取。",
        "plugin_disabled" => "插件当前未启用。",
        "incompatible_api" => "插件要求的接口版本不兼容。",
        "dependency_missing" => "请先启用插件所依赖的扩展。",
        "dependency_cycle" => "插件依赖存在循环，未执行插件。",
        "publisher_untrusted" => "请核对发布者公钥后明确同意安装。",
        "publisher_changed" => "发布者公钥与已信任记录不同。",
        "signature_invalid" => "插件签名或文件摘要不一致。",
        "source_changed" => "观测历史已变化，请核对现有归档；选择新目录可从现存记录重新开始。",
        "operation_conflict" => "此操作编号已用于不同的提交，请核对原记录。",
        "record_conflict" => "你修改的字段已在别处更新。请重新打开记录，核对后再保存。",
        "stale_snapshot" => "快照已失效，请重新读取。",
        "object_context_required" => "请从对应对象详情中打开此摘要，并单独确认字段与用途。",
        "deadline_exceeded" => "插件运行超时，任务已终止。",
        "resource_limit" => "插件超过资源限制，任务已终止。",
        "plan_capacity_full" => {
            "配置计划名额已满。请在配置备份与恢复中放弃不再需要的未执行预览；已应用、待核查和带备份的记录会继续保留。"
        }
        "worker_crashed" => "插件运行失败，原有功能继续可用。",
        "protocol_binding_active" => "请先在此插件中解除协议绑定，再卸载插件。",
        "catalog_binding_active" => {
            "请先解除此插件的模型目录绑定，再卸载插件；停用或撤权不会自动改用其他目录。"
        }
        "invalid_record" => "插件扩展记录损坏或版本不兼容，请保留原文件与备份，核对后再操作。",
        "busy" => "本机同步任务繁忙，请稍后重试。",
        "unavailable" => "插件扩展数据暂不可用；请保留原文件并检查权限或备份。现有功能仍可使用。",
        "unsupported" => "此能力尚未对外开放。",
        "grok_not_found" => "未找到本机 Grok CLI 数据目录（~/.grok），请先运行一次 Grok CLI。",
        "history_not_found" => "未找到可读的原生会话目录，请先在 Agent 中创建会话。",
        "history_invalid" => "暂时无法识别原生历史格式，或文件尚未写完。请稍后重试。",
        "not_found" => "插件或视图不可用。",
        _ => "插件操作未完成，请核对包格式和当前状态。",
    }
}

#[derive(Clone)]
pub(crate) struct Cached {
    pub observed_at: String,
    pub report: Option<GatewayReport>,
    pub collected_at: std::time::Instant,
    pub digest: String,
    pub epoch: String,
    pub revision: String,
    pub snapshot: String,
    pub sessions: Vec<SessionCandidate>,
    pub source_revision: Option<String>,
    pub quota: Option<Quota>,
}
#[derive(Default)]
struct PluginCache {
    #[cfg(test)]
    deliverable_collections: usize,
    deliverables: BTreeMap<String, platform::CachedSnapshot>,
    data: BTreeMap<String, Arc<Cached>>,
    reports: BTreeMap<String, BTreeMap<String, Cached>>,
    directory_errors: BTreeMap<String, (String, &'static str, String)>,
    directory_sources: BTreeMap<String, Arc<platform::DirectorySnapshot>>,
}
impl PluginCache {
    fn remove(&mut self, id: &str) {
        self.deliverables.remove(id);
        self.data.remove(id);
        self.reports.remove(id);
        self.directory_sources.remove(id);
        self.directory_errors.remove(id);
    }
}
pub(crate) struct Manager {
    installation: Mutex<()>,
    platform_commit: Mutex<()>,
    objects: Mutex<object_contributions::Host>,
    full: Mutex<full::Host>,
    policy: Mutex<policy::Host>,
    policy_presence: Arc<std::sync::RwLock<policy::Presence>>,
    full_publisher_revisions: Mutex<BTreeMap<String, Option<u64>>>,
    domain: Mutex<domain_store::Host>,
    diagnostics: diagnostics::Diagnostics,
    root: PathBuf,
    db: Database,
    development: bool,
    cache: Mutex<PluginCache>,
    gates: Mutex<BTreeMap<String, Weak<tokio::sync::Mutex<()>>>>,
    activation: Arc<tokio::sync::Mutex<()>>,
    workers: transport::WorkerLimiter,
    leases: transport::LeaseWatch,
    catalog_instance: String,
    vault: Arc<dyn Vault>,
    stopping: AtomicBool,
    advanced: Mutex<advanced::Store>,
    connectors: Mutex<BTreeMap<String, advanced::Live>>,
    source_watches: Mutex<BTreeMap<String, tokio::task::JoinHandle<()>>>,
    bundled_dsh: Option<full::BundledDshConnection>,
    pub(crate) connection_reviews: Mutex<crate::agent_connections::Reviews>,
}
pub(crate) use full::ConnectionAccess;
impl Manager {
    pub(crate) fn agent_versions_dir(&self) -> PathBuf {
        self.root.with_file_name("agent-versions")
    }
    pub(crate) fn gateway_lock_dir(&self) -> PathBuf {
        self.root.with_file_name("gateway")
    }
    pub(crate) fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
        self.workers.stop();
        self.leases.notify();
        for (_, task) in std::mem::take(
            &mut *self
                .source_watches
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        ) {
            task.abort();
        }
        self.connectors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
    pub(crate) async fn drain_workers(&self, limit: std::time::Duration) -> bool {
        self.workers.drain(limit).await
    }

    pub(super) fn notify_lease_change(&self) {
        self.leases.notify();
    }
    pub(super) fn subscribe_lease_changes(&self) -> transport::LeaseSubscription {
        self.leases.subscribe()
    }
    fn gate(&self, id: &str) -> Result<Arc<tokio::sync::Mutex<()>>> {
        let mut gates = self.gates.lock().checked("unavailable")?;
        // Owned guards keep live gates shared; idle plugin identities need no lock.
        gates.retain(|_, gate| gate.strong_count() > 0);
        if let Some(gate) = gates.get(id).and_then(Weak::upgrade) {
            return Ok(gate);
        }
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        gates.insert(id.to_owned(), Arc::downgrade(&gate));
        Ok(gate)
    }
    fn ensure_running(&self) -> Result<()> {
        if self.stopping.load(Ordering::Acquire) {
            Err(fail("plugin_disabled"))
        } else {
            Ok(())
        }
    }
}
