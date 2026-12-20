//! Antigravity operations are bound to the registered product and the exact trusted package.
//! Installing a bridge, granting snapshot access and starting a CLI read are independent actions.
mod bridge;
use super::{
    Bridge, History,
    bridge::{Operation, resolve},
};
use crate::{ApiResult, AppState, blocking, error, json_value};
use local_agent_core::plugin::full::Status;

pub(crate) const KIND: &str = "antigravity";
const DENIED: &str = "请先启用随附的 Antigravity 来源并授权读取桥接快照。";

fn status(state: &AppState) -> Result<Status, &'static str> {
    let (_, Bridge::Antigravity) = resolve(KIND)?;
    state
        .plugins
        .bundled_status(History::Antigravity.package())
        .map_err(|_| DENIED)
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
