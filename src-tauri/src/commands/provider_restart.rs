use crate::backend::{Backend, ConnectionContext};
use local_agent_core::providers::Transaction;
use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
mod processes;

static RESTARTING: AtomicBool = AtomicBool::new(false);
struct RestartGuard;
impl Drop for RestartGuard {
    fn drop(&mut self) {
        RESTARTING.store(false, Ordering::Release);
    }
}

fn desktop(product: &str) -> Result<(&'static str, &'static str), String> {
    match product {
        "claude-code-desktop" => Ok(("claude-desktop", "com.anthropic.claudefordesktop")),
        "codex-desktop" => Ok(("codex", "com.openai.codex")),
        "opencode" | "opencode-desktop" => Ok(("opencode", "ai.opencode.desktop")),
        _ => Err("CLI 请在原终端退出，确认应用后再使用原启动方式启动。".into()),
    }
}
fn validate_scope(transaction: &Transaction, agent: &str, id: &str) -> Result<(), String> {
    if transaction.id != id
        || transaction.agent_id != agent
        || transaction.before.agent_id != agent
        || !["pending", "applied"].contains(&transaction.state.as_str())
    {
        return Err("配置事务与当前 Agent 不一致或已结束，请重新读取。".into());
    }
    Ok(())
}
fn validate_applied(transaction: &Transaction, agent: &str, id: &str) -> Result<(), String> {
    validate_scope(transaction, agent, id)?;
    if transaction.state != "applied" {
        return Err("事务尚未确认应用，未自动启动 Agent；请核查原后台。".into());
    }
    Ok(())
}
fn validate_processes(processes: Option<u64>, total: usize, owned: usize) -> Result<(), String> {
    match processes {
        None => Err("无法确认相关进程，尚未退出或修改 Agent。请稍后重新检查。".into()),
        Some(count) if count != total as u64 => Err("检查期间相关进程已变化，尚未退出或修改 Agent。请重新检查后重试。".into()),
        Some(_) if total != owned => Err("还有其他相关进程（可能包含 CLI）。请先保存任务并退出相关 CLI，再重试；当前配置未修改，桌面端未退出。".into()),
        _ => Ok(()),
    }
}
fn reason(error: &str) -> String {
    serde_json::from_str::<Value>(error)
        .ok()
        .and_then(|value| value["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| error.to_owned())
}
fn transaction_state<'a>(status: &'a Value, id: &str) -> Option<&'a str> {
    status["transactions"]
        .as_array()?
        .iter()
        .find(|t| t["id"] == id)?["state"]
        .as_str()
}

#[tauri::command]
pub(crate) async fn restart_agent_provider(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    transaction_id: String,
    agent_product_id: String,
) -> Result<Value, String> {
    uuid::Uuid::parse_str(&transaction_id).map_err(|_| "配置事务 ID 无效")?;
    if agent_product_id == "hermes" {
        RESTARTING
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| "已有 Agent 重启操作，请等待完成。")?;
        let _guard = RestartGuard;
        let context = backend.context()?;
        return restart_hermes(&context, &transaction_id).await;
    }
    let (agent, bundle) = desktop(&agent_product_id)?;
    RESTARTING
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .map_err(|_| "已有 Agent 重启操作，请等待完成。")?;
    let _guard = RestartGuard;
    let context = backend.context()?;
    let path = format!("/api/provider-switches/{transaction_id}");
    let checked = context
        .request(reqwest::Method::POST, &format!("{path}/check"), None)
        .await?;
    let transaction: Transaction =
        serde_json::from_value(checked).map_err(|_| "配置事务内容无效")?;
    validate_scope(&transaction, agent, &transaction_id)?;
    let status = context
        .request(reqwest::Method::GET, "/api/provider-status", None)
        .await?;
    let processes = status["runtimes"]
        .as_array()
        .and_then(|items| items.iter().find(|r| r["agentId"] == agent))
        .and_then(|r| r["processes"].as_u64());
    let roots = native(&app, &context, bundle, Operation::Inspect).await?;
    let coverage = processes::read(agent, &roots).await?;
    validate_processes(processes, coverage.0, coverage.1)?;
    native(&app, &context, bundle, Operation::Quit).await?;
    let exited = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if native(&app, &context, bundle, Operation::Inspect)
                .await?
                .is_empty()
                && processes::read(agent, &[]).await?.0 == 0
            {
                return Ok::<_, String>(());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    })
    .await;
    match exited {
        Ok(Ok(())) => (),
        _ => return Err("Agent 尚未确认退出，配置未写入。请完成客户端的保存或退出提示后重试；不会强制结束任务。".into()),
    }
    let applied = context
        .request(reqwest::Method::POST, &format!("{path}/apply"), None)
        .await;
    if let Err(error) = applied {
        // A timed-out IPC request may still commit. Read under the service's manager lock
        // before reopening, so the client cannot race an unconfirmed file write.
        let readback = context
            .origin_request(reqwest::Method::GET, "/api/provider-status", None)
            .await
            .ok();
        match readback.as_ref().and_then(|status| transaction_state(status, &transaction_id)) {
            Some("applied") => (),
            Some("pending" | "conflict" | "cancelled") => {
                let recovery = if !roots.is_empty() { native(&app, &context, bundle, Operation::Launch).await } else { Ok(vec![]) };
                return Err(format!("配置应用未完成：{}。{}", reason(&error), if recovery.is_ok() && !roots.is_empty() {
                    "已请求重新打开原 Agent，请重新读取配置"
                } else { "请重新读取配置，必要时手动打开 Agent" }));
            }
            _ => return Err("无法确认配置写入结果，尚未自动重新打开客户端。请重新读取事务状态后再手动启动；备份仍保留。".into()),
        }
    }
    let checked = context
        .request(reqwest::Method::POST, &format!("{path}/check"), None)
        .await
        .map_err(|e| {
            format!(
                "原后台配置已写入，但重启前核对未完成：{}。请核对后手动打开 Agent。",
                reason(&e)
            )
        })?;
    let checked: Transaction = serde_json::from_value(checked)
        .map_err(|_| "重启前回读内容不可核对，未自动启动 Agent；请核查原后台。")?;
    validate_applied(&checked, agent, &transaction_id)?;
    native(&app, &context, bundle, Operation::Launch)
        .await
        .map_err(|e| {
            format!("配置已写入，但启动请求未完成：{e}。请手动打开 Agent；备份仍保留。")
        })?;
    context
        .origin_request(reqwest::Method::POST, &format!("{path}/launched"), None)
        .await
        .map_err(|e| format!("配置已写入并已请求启动，但状态记录未完成：{e}。请重新读取。"))
}

const SYSTEM_BASE_DIRS: &[&str] = &["/usr/bin", "/bin", "/usr/sbin", "/sbin"];

fn push_unique_path(paths: &mut Vec<std::path::PathBuf>, dir: std::path::PathBuf) {
    if !paths.contains(&dir) {
        paths.push(dir);
    }
}

fn is_executable_file(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        {
            meta.is_file()
        }
    })
}

fn hermes_search_path(binary: Option<&std::path::Path>) -> std::ffi::OsString {
    let mut dirs = Vec::new();
    let mut inherited_system = Vec::new();
    if let Some(binary) = binary {
        if let Some(parent) = binary.parent() {
            push_unique_path(&mut dirs, parent.to_path_buf());
        }
        if let Some(parent) = std::fs::canonicalize(binary)
            .ok()
            .and_then(|resolved| resolved.parent().map(std::path::Path::to_path_buf))
        {
            push_unique_path(&mut dirs, parent);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths).filter(|dir| dir.is_absolute()) {
            if dir
                .to_str()
                .is_some_and(|text| SYSTEM_BASE_DIRS.contains(&text))
            {
                push_unique_path(&mut inherited_system, dir);
            } else {
                push_unique_path(&mut dirs, dir);
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let home = std::path::PathBuf::from(home);
        for rel in [
            ".local/bin",
            ".hermes/hermes-agent/venv/bin",
            ".hermes/bin",
            ".cargo/bin",
        ] {
            push_unique_path(&mut dirs, home.join(rel));
        }
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"] {
        push_unique_path(&mut dirs, std::path::PathBuf::from(dir));
    }
    for dir in inherited_system {
        push_unique_path(&mut dirs, dir);
    }
    for dir in SYSTEM_BASE_DIRS {
        push_unique_path(&mut dirs, std::path::PathBuf::from(dir));
    }
    std::env::join_paths(&dirs).unwrap_or_default()
}

async fn find_hermes_binary() -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let home = std::path::PathBuf::from(home);
        push_unique_path(&mut candidates, home.join(".local/bin/hermes"));
        push_unique_path(
            &mut candidates,
            home.join(".hermes/hermes-agent/venv/bin/hermes"),
        );
        push_unique_path(&mut candidates, home.join(".hermes/bin/hermes"));
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"] {
        push_unique_path(
            &mut candidates,
            std::path::PathBuf::from(dir).join("hermes"),
        );
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths).filter(|dir| dir.is_absolute()) {
            push_unique_path(&mut candidates, dir.join("hermes"));
        }
    }
    let executables: Vec<_> = candidates
        .into_iter()
        .filter(|path| is_executable_file(path))
        .collect();
    for candidate in &executables {
        let mut command = tokio::process::Command::new(candidate);
        command
            .arg("--version")
            .env("PATH", hermes_search_path(Some(candidate)))
            .current_dir("/")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        if let Ok(mut child) = command.spawn()
            && let Ok(Ok(status)) = tokio::time::timeout(Duration::from_secs(3), child.wait()).await
            && status.success()
        {
            return Some(candidate.clone());
        }
    }
    executables.into_iter().next()
}

async fn run_hermes_gateway(binary: &std::path::Path, action: &str) -> Result<(), String> {
    let mut command = tokio::process::Command::new(binary);
    command
        .args(["gateway", action])
        .env("PATH", hermes_search_path(Some(binary)))
        .current_dir("/")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|_| format!("无法执行 hermes gateway {action}"))?;
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .map_err(|_| format!("执行 hermes gateway {action} 超时"))?
        .map_err(|_| format!("等待 hermes gateway {action} 结束失败"))?;
    if !status.success() {
        return Err(format!("hermes gateway {action} 返回非零退出码"));
    }
    Ok(())
}

async fn signal_hermes_pids(signal: &str, pids: &[u32]) {
    if pids.is_empty() {
        return;
    }
    let mut args = vec!["-s".to_owned(), signal.to_owned()];
    args.extend(pids.iter().map(u32::to_string));
    if let Ok(mut child) = tokio::process::Command::new("/bin/kill")
        .args(&args)
        .current_dir("/")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
    {
        let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
    }
}

async fn wait_hermes_exit(limit: Duration) -> Result<bool, String> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if processes::read_hermes().await?.pids.is_empty() {
            return Ok(true);
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn restart_hermes(
    context: &ConnectionContext,
    transaction_id: &str,
) -> Result<Value, String> {
    let path = format!("/api/provider-switches/{transaction_id}");
    let checked = context
        .request(reqwest::Method::POST, &format!("{path}/check"), None)
        .await?;
    let transaction: Transaction =
        serde_json::from_value(checked).map_err(|_| "配置事务内容无效")?;
    validate_scope(&transaction, "hermes", transaction_id)?;

    let initial = processes::read_hermes().await?;
    let was_gateway_running = initial.gateway_running;
    let hermes_bin = find_hermes_binary().await;

    if !initial.pids.is_empty() {
        if let Ok(snapshot) = context
            .request(reqwest::Method::GET, "/api/snapshot", None)
            .await
            && snapshot["agentConnections"]["items"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["agentId"] == "hermes"))
                .and_then(|item| item["activeRequests"].as_u64())
                .is_some_and(|active| active > 0)
        {
            return Err(
                "本机网关仍有 Hermes Agent 的请求未结束，尚未停止进程或写入配置。请等待当前回复完成后重试。"
                    .into(),
            );
        }
        if was_gateway_running && let Some(binary) = &hermes_bin {
            let _ = run_hermes_gateway(binary, "stop").await;
            let _ = wait_hermes_exit(Duration::from_secs(3)).await?;
        }
        let remaining = processes::read_hermes().await?;
        if !remaining.pids.is_empty() {
            signal_hermes_pids("TERM", &remaining.pids).await;
            let _ = wait_hermes_exit(Duration::from_secs(6)).await?;
        }
        let stubborn = processes::read_hermes().await?;
        if !stubborn.pids.is_empty() {
            signal_hermes_pids("KILL", &stubborn.pids).await;
            if !wait_hermes_exit(Duration::from_secs(3)).await? {
                return Err("Hermes Agent 进程未能完全退出，配置尚未写入。请稍后重试。".into());
            }
        }
    }

    let applied = context
        .request(reqwest::Method::POST, &format!("{path}/apply"), None)
        .await;
    if let Err(error) = applied {
        let readback = context
            .origin_request(reqwest::Method::GET, "/api/provider-status", None)
            .await
            .ok();
        match readback
            .as_ref()
            .and_then(|status| transaction_state(status, transaction_id))
        {
            Some("applied") => (),
            Some("pending" | "conflict" | "cancelled") => {
                let restarted = if was_gateway_running && let Some(binary) = &hermes_bin {
                    run_hermes_gateway(binary, "start").await.is_ok()
                } else {
                    false
                };
                return Err(format!(
                    "配置应用未完成：{}。{}",
                    reason(&error),
                    if restarted {
                        "已恢复原 Hermes Gateway 运行，请重新读取配置"
                    } else {
                        "请重新读取配置，必要时手动启动 Hermes"
                    }
                ));
            }
            _ => {
                return Err(
                    "无法确认配置写入结果，尚未自动重启 Hermes。请重新读取事务状态后再操作；备份仍保留。"
                        .into(),
                );
            }
        }
    }

    let checked_value = context
        .request(reqwest::Method::POST, &format!("{path}/check"), None)
        .await
        .map_err(|e| {
            format!(
                "配置已写入，但重启前核对未完成：{}。请核对后手动启动 Hermes。",
                reason(&e)
            )
        })?;
    let checked: Transaction = serde_json::from_value(checked_value.clone())
        .map_err(|_| "重启前回读内容不可核对，未自动启动 Hermes；请核查原后台。")?;
    validate_applied(&checked, "hermes", transaction_id)?;

    if was_gateway_running && let Some(binary) = &hermes_bin {
        run_hermes_gateway(binary, "start").await.map_err(|e| {
            format!("配置已写入，但 Hermes Gateway 自动启动失败（{e}）。请手动执行 hermes gateway start；备份仍保留。")
        })?;
        return context
            .origin_request(reqwest::Method::POST, &format!("{path}/launched"), None)
            .await
            .map_err(|e| {
                format!("配置已写入并已重启 Hermes Gateway，但状态记录未完成：{e}。请重新读取。")
            });
    }

    Ok(checked_value)
}

#[derive(Clone, Copy)]
enum Operation {
    Inspect,
    Quit,
    Launch,
}
struct QueuedOperation(Arc<AtomicBool>);
impl Drop for QueuedOperation {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
#[cfg(any(target_os = "macos", test))]
fn native_scope(context: &ConnectionContext, permitted: &AtomicBool) -> Result<(), String> {
    if !permitted.load(Ordering::Acquire) {
        return Err("本次桌面操作已结束，未继续退出或启动 Agent。".into());
    }
    context.ensure_current()
}

#[cfg(target_os = "macos")]
async fn native(
    app: &tauri::AppHandle,
    context: &ConnectionContext,
    bundle: &'static str,
    operation: Operation,
) -> Result<Vec<u32>, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let permitted = Arc::new(AtomicBool::new(true));
    let _queued = QueuedOperation(permitted.clone());
    let context = context.clone();
    app.run_on_main_thread(move || {
        if !permitted.load(Ordering::Acquire) {
            return;
        }
        use objc2_app_kit::{NSRunningApplication, NSWorkspace};
        use objc2_foundation::NSString;
        let bundle = NSString::from_str(bundle);
        let workspace = NSWorkspace::sharedWorkspace();
        let result = native_scope(&context, &permitted).and_then(|_| {
            let url = workspace
                .URLForApplicationWithBundleIdentifier(&bundle)
                .ok_or_else(|| "未找到对应桌面 App，请选择稍后手动重启。".to_string())?;
            let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&bundle);
            let roots = running
                .iter()
                .map(|application| {
                    u32::try_from(application.processIdentifier())
                        .map_err(|_| "无法确认桌面实例进程，未执行操作。".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?;
            match operation {
                Operation::Inspect => (),
                Operation::Quit => {
                    for application in running.iter() {
                        if !application.terminate() {
                            return Err("客户端未接受退出请求，配置尚未写入。".into());
                        }
                    }
                }
                Operation::Launch => {
                    if !workspace.openURL(&url) {
                        return Err("系统未接受打开客户端的请求。".into());
                    }
                }
            }
            Ok(roots)
        });
        let _ = send.send(result);
    })
    .map_err(|_| "无法联系桌面窗口，请重试。")?;
    tokio::time::timeout(Duration::from_secs(5), receive)
        .await
        .map_err(|_| {
            "桌面操作超时，已发出的退出或启动请求可能仍在处理，请重新检查客户端状态。".to_string()
        })?
        .map_err(|_| "桌面操作未返回，请重试。".to_string())?
}

#[cfg(not(target_os = "macos"))]
async fn native(
    _: &tauri::AppHandle,
    _: &ConnectionContext,
    _: &'static str,
    _: Operation,
) -> Result<Vec<u32>, String> {
    Err("当前系统请手动退出并重新启动 Agent。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_readback_must_match_the_exact_transaction_agent_and_applied_state() {
        let mut receipt:Transaction=serde_json::from_value(serde_json::json!({"id":"target","agentId":"claude-desktop","state":"applied","createdAt":"fixture","before":{"agentId":"claude-desktop","path":"/fixture","state":"configured","mode":"api","providerName":"fixture","credential":"set","warnings":[]},"targetName":"fixture","backupPath":"/fixture-backup"})).unwrap();
        validate_applied(&receipt, "claude-desktop", "target").unwrap();
        receipt.state = "pending".into();
        validate_scope(&receipt, "claude-desktop", "target").unwrap();
        assert!(validate_applied(&receipt, "claude-desktop", "target").is_err());
        receipt.state = "applied".into();
        receipt.id = "other".into();
        assert!(validate_applied(&receipt, "claude-desktop", "target").is_err());
        receipt.id = "target".into();
        receipt.before.agent_id = "codex".into();
        assert!(validate_applied(&receipt, "claude-desktop", "target").is_err());
    }
    #[test]
    fn queued_native_work_cannot_run_after_cancellation_or_connection_change() {
        let backend = Backend::test_connection("http://127.0.0.1:1".into());
        let context = backend.context().unwrap();
        let permitted = AtomicBool::new(true);
        native_scope(&context, &permitted).unwrap();
        permitted.store(false, Ordering::Release);
        assert!(native_scope(&context, &permitted).is_err());
        permitted.store(true, Ordering::Release);
        backend.test_install_connection("http://127.0.0.1:2".into());
        let mut native_calls = 0;
        let result = native_scope(&context, &permitted).map(|_| native_calls += 1);
        assert!(result.is_err());
        assert_eq!(native_calls, 0);
    }
    #[test]
    fn restart_only_targets_known_desktop_products_and_shared_scope() {
        assert_eq!(desktop("claude-code-desktop").unwrap().0, "claude-desktop");
        assert_eq!(desktop("codex-desktop").unwrap().0, "codex");
        assert_eq!(desktop("opencode").unwrap().0, "opencode");
        assert_eq!(
            desktop("opencode-desktop").unwrap(),
            ("opencode", "ai.opencode.desktop")
        );
        for product in [
            "claude-code-cli",
            "codex-cli",
            "opencode-cli",
            "../Applications/Terminal.app",
            "",
        ] {
            assert!(desktop(product).is_err());
        }
    }
    #[test]
    fn unknown_or_extra_processes_never_trigger_shutdown() {
        assert!(validate_processes(None, 1, 1).is_err());
        assert!(validate_processes(Some(2), 2, 1).is_err());
        assert!(validate_processes(Some(1), 2, 2).is_err());
        assert!(validate_processes(Some(3), 3, 3).is_ok());
        assert!(validate_processes(Some(0), 0, 0).is_ok());
    }
    #[test]
    fn abandoned_main_thread_operation_is_cancelled_before_execution() {
        let permitted = Arc::new(AtomicBool::new(true));
        {
            let _operation = QueuedOperation(permitted.clone());
            assert!(permitted.load(Ordering::Acquire));
        }
        assert!(!permitted.load(Ordering::Acquire));
    }
    #[test]
    fn uncertain_write_requires_readback_of_the_exact_transaction() {
        let status = serde_json::json!({"transactions":[{"id":"other","state":"applied"},{"id":"target","state":"pending"}]});
        assert_eq!(transaction_state(&status, "target"), Some("pending"));
        assert_eq!(transaction_state(&status, "missing"), None);
        assert_eq!(transaction_state(&serde_json::json!({}), "target"), None);
    }
}
