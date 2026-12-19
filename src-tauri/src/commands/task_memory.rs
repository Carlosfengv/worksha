use crate::backend::Backend;
use serde_json::Value;
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
pub(crate) async fn manage_task_memory(
    backend: tauri::State<'_, Backend>,
    input: Value,
) -> Result<Value, String> {
    let endpoint = match input["action"]["action"].as_str() {
        Some("modelStatus" | "retryModels") => "/api/task-memory/models",
        _ => "/api/task-memory",
    };
    backend
        .request(reqwest::Method::POST, endpoint, Some(input))
        .await
}

#[tauri::command]
pub(crate) async fn export_task_memory(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    input: Value,
) -> Result<bool, String> {
    let origin = backend.context()?;
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let file = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title("导出单项任务的只读 MCP 凭据，仅交给可信客户端")
            .set_file_name("worksha-memory.json")
            .blocking_save_file()
    })
    .await
    .map_err(|_| "未完成选择")?;
    let Some(file) = file else { return Ok(false) };
    let path = file.into_path().map_err(|_| "请选择本机文件")?;
    if path.try_exists().map_err(|_| "无法核对文件")? {
        return Err("请使用新文件名，避免覆盖已有配置。".into());
    }
    let config = origin
        .request(
            reqwest::Method::POST,
            "/api/task-memory/export",
            Some(input),
        )
        .await?;
    origin.ensure_current()?;
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let bytes = serde_json::to_vec_pretty(&config).map_err(|_| "连接文件格式无效")?;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|_| "创建文件失败，请核对授权并撤销本次连接。")?;
        output
            .write_all(&bytes)
            .and_then(|_| output.sync_all())
            .map_err(|_| "保存未完成，请撤销本次连接。")?;
        Ok(true)
    })
    .await
    .map_err(|_| "保存结果未知，请先核对授权。")?
}
