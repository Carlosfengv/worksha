//! IPC and the native file picker only. The service verifies the grant and owns CLI reads.
use super::onboarding::resolve_home;
use crate::backend::{Backend, ConnectionContext};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, io::Read, os::unix::fs::MetadataExt, path::Path};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CliRead {
    Quota,
    Status,
    History,
}

const READ: &str = "/api/agents/antigravity/cli";

async fn authorized(origin: &ConnectionContext) -> Result<Value, String> {
    origin
        .request(reqwest::Method::POST, READ, Some(json!({"kind":"access"})))
        .await
}

#[tauri::command]
pub(crate) async fn read_antigravity_cli(
    backend: tauri::State<'_, Backend>,
    kind: CliRead,
) -> Result<Value, String> {
    backend
        .request(reqwest::Method::POST, READ, Some(json!({"kind":kind})))
        .await
}

#[tauri::command]
pub(crate) async fn preview_antigravity_rule(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
) -> Result<Option<Value>, String> {
    use tauri::Manager;
    use tauri_plugin_dialog::DialogExt;
    let origin = backend.context()?;
    let grant = authorized(&origin).await?;
    let home = resolve_home()?;
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let file = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title("仅预览所选 Antigravity 规则文件")
            .add_filter("Markdown", &["md"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "未完成选择")?;
    let Some(file) = file else { return Ok(None) };
    let path = file.into_path().map_err(|_| "请选择本机文件")?;
    if authorized(&origin).await? != grant {
        return Err("来源授权已变化，请重新选择文件。".into());
    }
    let rule = tokio::task::spawn_blocking(move || read_rule(&home, &path))
        .await
        .map_err(|_| "无法预览规则文件")??;
    if authorized(&origin).await? != grant {
        return Err("来源授权已变化，请重新选择文件。".into());
    }
    Ok(Some(rule))
}

fn read_rule(home: &Path, path: &Path) -> Result<Value, String> {
    const INVALID_RULE: &str = "请选择本人拥有的普通 Markdown 规则文件，文件大小不能超过 64 KiB。";
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(INVALID_RULE)?;
    let parent = path.parent().ok_or(INVALID_RULE)?;
    if !matches!(name, "AGENTS.md" | "GEMINI.md")
        && !(path.extension().is_some_and(|ext| ext == "md")
            && (parent.ends_with(".agents/rules") || parent == home.join(".gemini/config/rules")))
    {
        return Err("支持 AGENTS.md、GEMINI.md 和官方 rules 目录下的 Markdown 文件。".into());
    }
    let expected = fs::symlink_metadata(path).map_err(|_| INVALID_RULE)?;
    if !expected.is_file() || path.canonicalize().map_err(|_| INVALID_RULE)? != path {
        return Err(INVALID_RULE.into());
    }
    let file = fs::File::open(path).map_err(|_| INVALID_RULE)?;
    let stat = file.metadata().map_err(|_| INVALID_RULE)?;
    if !stat.is_file()
        || stat.nlink() != 1
        || stat.ino() != expected.ino()
        || stat.dev() != expected.dev()
        || stat.uid() != fs::metadata(home).map_err(|_| INVALID_RULE)?.uid()
        || stat.len() > 65536
    {
        return Err(INVALID_RULE.into());
    }
    let mut body = String::new();
    file.take(65537)
        .read_to_string(&mut body)
        .map_err(|_| INVALID_RULE)?;
    if body.len() > 65536 || body.contains('\0') {
        return Err(INVALID_RULE.into());
    }
    use local_agent_core::sessions::sanitize_label;
    Ok(json!({"name":sanitize_label(name,255),"text":sanitize_label(&body,65536)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rule_preview_is_bounded_and_redacted() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let base = home.join(".agents/rules");
        fs::create_dir_all(&base).unwrap();
        let path = base.join("style.md");
        fs::write(&path, "# Style\nAuthorization: Bearer test-secret-000000").unwrap();
        let result = read_rule(&home, &path).unwrap();
        assert!(!result.to_string().contains("test-secret"));
        assert!(result["text"].as_str().unwrap().contains("Style"));
        std::os::unix::fs::symlink(&path, home.join("GEMINI.md")).unwrap();
        assert!(read_rule(&home, &home.join("GEMINI.md")).is_err());
        fs::write(home.join("other.md"), "unrelated").unwrap();
        assert!(read_rule(&home, &home.join("other.md")).is_err());
        fs::write(&path, vec![b'x'; 65537]).unwrap();
        assert!(read_rule(&home, &path).is_err());
    }
}
