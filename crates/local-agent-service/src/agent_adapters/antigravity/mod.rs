//! Antigravity operations are bound to the registered product and the exact trusted package.
//! Installing a bridge, granting snapshot access and starting a CLI read are independent actions.
mod bridge;
mod cli;
use super::{
    Bridge, History,
    bridge::{Kind, Operation, resolve},
};
use crate::{ApiResult, AppState, blocking, error, json_value};
use local_agent_core::{billing::AccountSnapshot, plugin::full::Status};
use std::path::PathBuf;

pub(crate) const KIND: &str = "antigravity";
pub(crate) const ACCOUNT: &str = "native-antigravity";
pub(crate) use cli::{CLI_FAILED, QUOTA_DENIED};
const DENIED: &str = "请先启用随附的 Antigravity 来源并授权读取桥接快照。";

fn status(state: &AppState) -> Result<Status, &'static str> {
    let (_, Bridge::Antigravity) = resolve(KIND)?;
    state
        .plugins
        .bundled_status(History::Antigravity.package())
        .map_err(|_| DENIED)
}

pub(crate) fn revision(state: &AppState) -> Result<String, &'static str> {
    grant(state).map(|(revision, _)| revision)
}

pub(crate) fn grant(state: &AppState) -> Result<(String, bool), &'static str> {
    let s = status(state)?;
    if !s.source_authorized || s.native_history {
        return Err(DENIED);
    }
    let local = state.plugins.matches_snapshot(
        &s,
        &bridge::antigravity_snapshot_path(state.sessions.home()),
    );
    let revision = local_agent_core::providers::files::hash(
        format!(
            "{}:{}:{}",
            s.digest,
            s.activation_epoch.value(),
            s.grant_revision.value()
        )
        .as_bytes(),
    );
    Ok((revision, local))
}

pub(super) async fn manage(state: AppState, input: Operation) -> ApiResult {
    blocking::management(move || {
        let home = state.sessions.home();
        let digest = match &input {
            Operation::Inspect => return json_value(bridge::inspect(home)),
            Operation::Install { digest } | Operation::InitializeSnapshot { digest } => digest,
        };
        static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _writer = WRITER
            .try_lock()
            .map_err(|_| error("桥接正在同步，请稍后重试".into()))?;
        if !status(&state).is_ok_and(|s| &s.digest == digest) {
            return Err(error("随附来源未启用或版本已变化，请重新核对".into()));
        }
        if matches!(input, Operation::Install { .. }) {
            json_value(bridge::install(home).map_err(error)?)
        } else {
            json_value(bridge::ensure_antigravity_snapshot(home).map_err(error)?)
        }
    })
    .await
}

fn selected_path(state: &AppState) -> Result<PathBuf, &'static str> {
    let (a, Bridge::Antigravity) = resolve(KIND)?;
    let home = state.sessions.home();
    let name = a.cli.ok_or(cli::MISSING)?;
    Ok(
        crate::providers::inventory::managed_path(&state.plugins.agent_versions_dir(), a.id, None)?
            .unwrap_or_else(|| home.join(".local/bin").join(name)),
    )
}

pub(crate) fn collected(home: &std::path::Path) -> Option<AccountSnapshot> {
    cli::exported_quota(home)
}

pub(crate) async fn query_quota(
    state: &AppState,
    expected: &str,
) -> Result<AccountSnapshot, &'static str> {
    let worker = state.clone();
    let (path, revision) =
        blocking::run(move || Ok::<_, &'static str>((selected_path(&worker)?, revision(&worker)?)))
            .await
            .map_err(|_| "额度查询暂不可用")??;
    if revision != expected {
        return Err(DENIED);
    }
    cli::quota(state.sessions.home(), &path).await
}

pub(super) async fn read(state: AppState, kind: Kind) -> ApiResult {
    if matches!(kind, Kind::Quota) {
        return crate::billing::refresh_cli(state).await;
    }
    let worker = state.clone();
    let (scope, path) = blocking::run(move || {
        let (scope, local) = grant(&worker)?;
        if matches!(kind, Kind::Status) && !local {
            return Err("当前仅授权自定义快照，无法读取默认状态文件");
        }
        let path = matches!(kind, Kind::History)
            .then(|| selected_path(&worker))
            .transpose()?;
        Ok::<_, &'static str>((scope, path))
    })
    .await
    .map_err(|_| error("读取来源暂不可用".into()))?
    .map_err(|e| error(e.into()))?;
    if matches!(kind, Kind::Access) {
        return json_value(scope);
    }
    let value = if let Some(path) = path {
        cli::history(state.sessions.home(), &path)
            .await
            .map_err(|e| error(e.into()))?
    } else {
        let worker = state.clone();
        blocking::run(move || cli::read_status(worker.sessions.home()))
            .await
            .map_err(|_| error("未能读取 CLI 状态".into()))?
            .map_err(error)?
    };
    blocking::management(move || {
        if revision(&state).as_ref() != Ok(&scope) {
            return Err(error(DENIED.into()));
        }
        json_value(value)
    })
    .await
}
