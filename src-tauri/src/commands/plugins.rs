//! Native user selections never accept a renderer-supplied filesystem path.
use crate::backend::Backend;
use local_agent_core::plugin::external::{ActionRequest, InstallRequest, StateRequest, ViewQuery};
use tauri::Manager;
use tauri::path::BaseDirectory;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub(crate) async fn get_builtin_plugins(
    backend: tauri::State<'_, Backend>,
) -> Result<serde_json::Value, String> {
    backend
        .request(reqwest::Method::GET, "/api/builtin-plugins", None)
        .await
}
#[tauri::command]
pub(crate) async fn configure_builtin_plugins(
    backend: tauri::State<'_, Backend>,
    input: local_agent_core::plugin::builtin::CompositionChange,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/builtin-plugins/changes",
            Some(serde_json::to_value(input).map_err(|_| "内置组合参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn get_builtin_plugin_operation(
    backend: tauri::State<'_, Backend>,
    query: local_agent_core::plugin::builtin::CompositionOperation,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/builtin-plugins/operations",
            Some(serde_json::to_value(query).map_err(|_| "组合操作查询参数无效")?),
        )
        .await
}

#[tauri::command]
pub(crate) async fn list_plugins(
    backend: tauri::State<'_, Backend>,
) -> Result<serde_json::Value, String> {
    backend
        .request(reqwest::Method::GET, "/api/plugins", None)
        .await
}
#[tauri::command]
pub(crate) async fn inspect_plugin_upload(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
) -> Result<serde_json::Value, String> {
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let selected = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title("上传插件：检查兼容性、来源与权限")
            .add_filter("Worksha 插件", &["laplug"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "未完成包选择")?;
    let Some(selected) = selected else {
        return Ok(serde_json::Value::Null);
    };
    let path = selected.into_path().map_err(|_| "请选择本机文件")?;
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugins/upload/inspect",
            Some(serde_json::json!({"path":path})),
        )
        .await
}

#[tauri::command]
pub(crate) async fn open_bundled_dsh_bridges(app: tauri::AppHandle) -> Result<(), String> {
    let path = app
        .path()
        .resolve("dsh", BaseDirectory::Resource)
        .map_err(|_| "无法定位随附的 DeepSeek Harness 桥接")?;
    if !path.join("bridge/package.json").is_file()
        || !path.join("connection-bridge/package.json").is_file()
    {
        return Err("当前应用缺少随附的 DeepSeek Harness 桥接，请重新安装应用。".into());
    }
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|_| "无法打开随附的 DeepSeek Harness 桥接文件夹".into())
}
#[tauri::command]
pub(crate) async fn open_bundled_antigravity_bridge(app: tauri::AppHandle) -> Result<(), String> {
    let path = app
        .path()
        .resolve("antigravity/bridge", BaseDirectory::Resource)
        .map_err(|_| "无法定位随附的 Antigravity 桥接插件")?;
    if !path.join("plugin.json").is_file() || !path.join("hooks.json").is_file() {
        return Err("当前应用缺少随附的 Antigravity 桥接插件，请重新安装应用。".into());
    }
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|_| "无法打开随附的 Antigravity 桥接插件文件夹".into())
}

fn resolve_service_binary() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let direct = dir.join(if cfg!(windows) {
        "local-agent-service.exe"
    } else {
        "local-agent-service"
    });
    if direct.is_file() {
        return Some(direct);
    }
    #[cfg(debug_assertions)]
    {
        let binaries = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries");
        if let Ok(entries) = std::fs::read_dir(binaries) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file()
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|name| name.starts_with("local-agent-service"))
                {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn resolve_plugin_sdk_paths(
    app: &tauri::AppHandle,
) -> Option<(
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
)> {
    if let Ok(docs_dir) = app.path().resolve("plugin-sdk", BaseDirectory::Resource) {
        let playbook = docs_dir.join("docs/agent-playbook.md");
        let contracts = docs_dir.join("contracts/plugins");
        let templates = docs_dir.join("templates");
        if playbook.is_file() && contracts.join("manifest.schema.json").is_file() {
            return Some((docs_dir, playbook, contracts, templates));
        }
    }
    #[cfg(debug_assertions)]
    {
        if let Some(root) = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent() {
            let docs_dir = root.join("sdk/plugins");
            let playbook = docs_dir.join("docs/agent-playbook.md");
            let contracts = root.join("contracts/plugins");
            let templates = docs_dir.join("examples");
            if playbook.is_file() && contracts.join("manifest.schema.json").is_file() {
                return Some((docs_dir, playbook, contracts, templates));
            }
        }
    }
    None
}

#[tauri::command]
pub(crate) async fn get_plugin_authoring_kit(
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let (docs_dir, playbook_path, contracts_dir, templates_dir) = resolve_plugin_sdk_paths(&app)
        .ok_or("当前应用缺少随附的插件开发文档与契约文件，请重新安装应用。")?;
    let service_binary = resolve_service_binary()
        .ok_or("当前应用缺少随附的本地服务工具（local-agent-service），请重新安装应用。")?;
    Ok(serde_json::json!({
        "appVersion": app.package_info().version.to_string(),
        "hostApiVersion": local_agent_core::plugin::external::API_VERSION,
        "witAbi": "local-agent:plugin@1.0.0",
        "docsDir": docs_dir.to_string_lossy(),
        "playbookPath": playbook_path.to_string_lossy(),
        "contractsDir": contracts_dir.to_string_lossy(),
        "templatesDir": templates_dir.to_string_lossy(),
        "serviceBinaryPath": service_binary.to_string_lossy(),
    }))
}
#[tauri::command]
pub(crate) async fn inspect_plugin_package(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
) -> Result<serde_json::Value, String> {
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let selected = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title("选择本地插件包以检查来源与权限")
            .add_filter("Worksha 插件", &["laplug"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "未完成包选择")?;
    let Some(selected) = selected else {
        return Ok(serde_json::Value::Null);
    };
    let selected = selected.into_path().map_err(|_| "请选择本机文件")?;
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugins/inspect",
            Some(serde_json::json!({"path":selected})),
        )
        .await
}
#[tauri::command]
pub(crate) async fn install_plugin_package(
    backend: tauri::State<'_, Backend>,
    input: InstallRequest,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugins/install",
            Some(serde_json::to_value(input).map_err(|_| "插件安装参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn change_plugin_state(
    backend: tauri::State<'_, Backend>,
    input: StateRequest,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugins/state",
            Some(serde_json::to_value(input).map_err(|_| "插件状态参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn authorize_plugin_source(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    plugin_id: String,
    digest: String,
) -> Result<serde_json::Value, String> {
    let plugins = backend
        .request(reqwest::Method::GET, "/api/plugins", None)
        .await?;
    let valid = plugins["items"].as_array().is_some_and(|items| {
        items.iter().any(|p| {
            p["manifest"]["id"] == plugin_id
                && p["digest"] == digest
                && p["enabled"] == true
                && p["manifest"]["capabilities"]
                    .as_array()
                    .is_some_and(|caps| caps.iter().any(|v| v == "session.source@1"))
        })
    });
    if !valid {
        return Err("请先启用对应的只读来源插件".into());
    }
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let selected = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title("授权此插件读取所选 JSONL（包含全部正文）")
            .add_filter("JSONL 会话文件", &["jsonl"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "未完成来源选择")?;
    let Some(selected) = selected else {
        return Ok(serde_json::Value::Null);
    };
    let selected = selected.into_path().map_err(|_| "请选择本机会话文件")?;
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugins/source",
            Some(serde_json::json!({"pluginId":plugin_id,"digest":digest,"path":selected})),
        )
        .await
}
#[tauri::command]
pub(crate) async fn query_plugin_view(
    backend: tauri::State<'_, Backend>,
    query: ViewQuery,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugins/view",
            Some(serde_json::to_value(query).map_err(|_| "插件查询参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn perform_plugin_action(
    backend: tauri::State<'_, Backend>,
    input: ActionRequest,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugins/action",
            Some(serde_json::to_value(input).map_err(|_| "插件操作参数无效")?),
        )
        .await
}

#[tauri::command]
pub(crate) async fn query_plugin_extension(
    backend: tauri::State<'_, Backend>,
    query: local_agent_core::plugin::advanced::Query,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugin-extensions/status",
            Some(serde_json::to_value(query).map_err(|_| "扩展查询参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn perform_plugin_extension(
    backend: tauri::State<'_, Backend>,
    input: local_agent_core::plugin::advanced::Request,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugin-extensions/action",
            Some(serde_json::to_value(input).map_err(|_| "扩展操作参数无效")?),
        )
        .await
}
#[tauri::command]
pub(crate) async fn authorize_plugin_resource(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    query: local_agent_core::plugin::advanced::Query,
) -> Result<serde_json::Value, String> {
    let input = serde_json::to_value(&query).map_err(|_| "扩展授权参数无效")?;
    let policy = backend
        .request(
            reqwest::Method::POST,
            "/api/plugin-extensions/status",
            Some(input.clone()),
        )
        .await?;
    let config = policy["policy"]["config"].is_object();
    if !config && !policy["policy"]["connector"].is_string() {
        return Err("此插件未声明文件或连接配置能力".into());
    }
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let selected = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title(if config {
                "授权所选 JSON 配置文件的预览、确认修改与恢复"
            } else {
                "授权读取所选 MCP 连接文件；stdio 服务以当前用户权限运行"
            })
            .add_filter("JSON 文件", &["json"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "未完成文件选择")?;
    let Some(selected) = selected else {
        return Ok(serde_json::Value::Null);
    };
    let path = selected.into_path().map_err(|_| "请选择本机文件")?;
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugin-extensions/resource",
            Some(serde_json::json!({"pluginId":query.plugin_id,"digest":query.digest,"path":path})),
        )
        .await
}
#[tauri::command]
pub(crate) async fn export_plugin_connector(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    query: local_agent_core::plugin::advanced::Query,
) -> Result<serde_json::Value, String> {
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let selected = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title("保存 MCP 连接（包含本机访问凭据，请仅交给可信客户端）")
            .set_file_name("local-agent-mcp.json")
            .blocking_save_file()
    })
    .await
    .map_err(|_| "未完成保存位置选择")?;
    let Some(selected) = selected else {
        return Ok(serde_json::Value::Null);
    };
    let path = selected.into_path().map_err(|_| "请选择本机保存位置")?;
    let value = backend
        .request(
            reqwest::Method::POST,
            "/api/plugin-extensions/export",
            Some(serde_json::to_value(query).map_err(|_| "连接导出参数无效")?),
        )
        .await?;
    local_agent_core::providers::files::atomic_write(
        &path,
        &serde_json::to_vec_pretty(&value).map_err(|_| "连接导出格式无效")?,
        0o600,
    )
    .map_err(|_| "连接文件保存未完成")?;
    Ok(serde_json::json!({"saved":true}))
}

fn journal_document(date: &str, body: &str) -> Result<String, String> {
    if date.len() != 10
        || !date.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
        || body.is_empty()
        || body.len() > 8 * 1024 * 1024
    {
        return Err("报告日期无效或内容超过 8 MiB，请检查笔记或移除配图。".into());
    }
    // The signed plugin supplies the sanitized document and styles. Keep
    // the host's offline policy ahead of all plugin-provided content.
    Ok(format!(
        r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{date}</title></head>
<body>{body}</body></html>"#
    ))
}

// Preserve the existing platform management request on the wire. A snapshot
// export is strictly desktop-local and is never forwarded to a service or guest.
#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum DesktopPlatformRequest {
    Manage(local_agent_core::plugin::platform::PlatformManageRequest),
    Open {
        #[serde(rename = "openJournalDelivery")]
        delivery: JournalDeliveryRequest,
    },
    Export {
        #[serde(rename = "exportJournalReport")]
        report: JournalExport,
    },
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct JournalExport {
    date_key: String,
    body: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct JournalDeliveryRequest {
    plugin_id: String,
    digest: String,
    slot_or_view_id: String,
    note_id: String,
    id: String,
    epoch: String,
    grant_revision: String,
}

// Only the service can resolve a delivery. The renderer cannot pass an
// arbitrary filesystem path, URL, executable or application to the opener.
async fn open_journal_delivery(
    app: tauri::AppHandle,
    backend: &Backend,
    item: JournalDeliveryRequest,
) -> Result<serde_json::Value, String> {
    let context = backend.context()?;
    let result = context
        .request(
            reqwest::Method::POST,
            "/api/plugins/platform/slot",
            Some(serde_json::json!({
                "pluginId":item.plugin_id,"digest":item.digest,"slotOrViewId":item.slot_or_view_id,
                "filter":{"document":"note","noteId":item.note_id,"deliveryId":item.id}
            })),
        )
        .await
        .map_err(|_| "交付记录已变化或来源不可用，请重新打开这篇笔记。")?;
    if result["epoch"] != item.epoch || result["grantRevision"] != item.grant_revision {
        return Err("授权已变化，请重新打开这篇笔记。".into());
    }
    let target = result["target"].as_str().ok_or("交付记录不可用")?;
    context.ensure_current()?;
    match result["kind"].as_str() {
        Some("commit") if local_agent_core::sessions::is_commit_url(target) => {
            app.opener()
                .open_url(target, None::<&str>)
                .map_err(|_| "无法打开提交链接。")?;
        }
        Some("html" | "file") => {
            // Reveal only. A referenced HTML document, package or script
            // must never run as part of opening or exporting a journal.
            let path = std::path::Path::new(target);
            if !path.is_absolute()
                || path.canonicalize().as_deref().ok() != Some(path)
                || !path.symlink_metadata().is_ok_and(|m| m.is_file())
            {
                return Err("文件可能已移动、删除或无法访问，仍可按文件名查找。".into());
            }
            app.opener()
                .reveal_item_in_dir(path)
                .map_err(|_| "无法在访达中显示文件。")?;
        }
        _ => return Err("不支持这个交付记录。".into()),
    }
    Ok(serde_json::Value::Null)
}

async fn export_journal_report(
    app: tauri::AppHandle,
    backend: &Backend,
    report: JournalExport,
) -> Result<Option<String>, String> {
    let context = backend.context()?;
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    tokio::task::spawn_blocking(move || {
        save_journal_report(
            report,
            |name| {
                app.dialog()
                    .file()
                    .set_parent(&window)
                    .set_title(format!("选择文件夹以保存 {name}，同名文件将自动编号"))
                    .blocking_pick_folder()
                    .map(|folder| {
                        folder
                            .into_path()
                            .map_err(|_| "请选择本机文件夹".to_owned())
                    })
                    .transpose()
            },
            || context.ensure_current(),
        )
    })
    .await
    .map_err(|_| "未完成报告导出")?
}

// The native picker selects only a directory. No renderer-supplied path or
// overwrite confirmation is needed, even when exporting a note repeatedly.
fn save_journal_report(
    JournalExport { date_key, body }: JournalExport,
    choose_folder: impl FnOnce(&str) -> Result<Option<std::path::PathBuf>, String>,
    ensure_current: impl FnOnce() -> Result<(), String>,
) -> Result<Option<String>, String> {
    let html = journal_document(&date_key, &body)?;
    let stem = format!("活动洞察-{date_key}");
    let mut name = format!("{stem}.html");
    let Some(folder) = choose_folder(&name)? else {
        return Ok(None);
    };
    ensure_current()?;
    if !folder.is_absolute() || !folder.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("保存位置已变化，请重新选择本机文件夹。".into());
    }
    for index in 1..=1000 {
        if index > 1 {
            name = format!("{stem} ({index}).html");
        }
        let path = folder.join(&name);
        if path.symlink_metadata().is_ok() {
            continue;
        }
        local_agent_core::providers::files::atomic_write_new_private(&path, html.as_bytes())
            .map_err(|_| "报告保存失败，请选择有写入权限的个人文件夹。")?;
        return Ok(Some(name));
    }
    Err("此文件夹中的同名报告过多，请选择其他文件夹。".into())
}

#[cfg(test)]
#[test]
fn journal_report_has_a_restricted_offline_document() {
    let old = serde_json::json!({"pluginId":"notes","digest":"a","expectedGrantRevision":"1.2","operation":{"kind":"revoke-journal"}});
    assert!(matches!(
        serde_json::from_value(old),
        Ok(DesktopPlatformRequest::Manage(_))
    ));
    let export =
        serde_json::json!({"exportJournalReport":{"dateKey":"2026-12-12","body":"<p>笔记</p>"}});
    assert!(matches!(
        serde_json::from_value(export),
        Ok(DesktopPlatformRequest::Export { .. })
    ));
    let html = journal_document("2026-12-12", "<p>活动 &amp; 笔记</p>").unwrap();
    assert!(html.contains("default-src 'none'; img-src data:"));
    assert!(html.contains("<p>活动 &amp; 笔记</p>"));
    assert!(journal_document("<script>xx", "x").is_err());
    assert!(journal_document("2026-12-12", &"x".repeat(8 * 1024 * 1024 + 1)).is_err());
}

#[test]
fn journal_export_writes_private_numbered_files_without_overwriting() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().canonicalize().unwrap();
    let export = |text: &str| {
        save_journal_report(
            JournalExport {
                date_key: "2026-12-12".into(),
                body: text.into(),
            },
            |name| {
                assert_eq!(name, "活动洞察-2026-12-12.html");
                Ok(Some(folder.clone()))
            },
            || Ok(()),
        )
        .unwrap()
        .unwrap()
    };
    let original = folder.join(export("<p>第一版</p>"));
    assert_eq!(original, folder.join("活动洞察-2026-12-12.html"));
    symlink(&original, folder.join("活动洞察-2026-12-12 (2).html")).unwrap();
    let next = export("<p>重新整理</p>");
    assert_eq!(next, "活动洞察-2026-12-12 (3).html");
    for (file, body) in [
        (original, "<p>第一版</p>"),
        (folder.join(next), "<p>重新整理</p>"),
    ] {
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(
            std::fs::read_to_string(file).unwrap(),
            journal_document("2026-12-12", body).unwrap()
        );
    }
}

#[test]
fn journal_export_cancel_invalid_input_and_stale_selection_do_not_write() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().canonicalize().unwrap();
    let report = |date: &str| JournalExport {
        date_key: date.into(),
        body: "<p>笔记</p>".into(),
    };
    let valid = || report("2026-12-12");
    assert_eq!(
        save_journal_report(valid(), |_| Ok(None), || unreachable!()).unwrap(),
        None
    );
    assert!(save_journal_report(report("../invalid"), |_| unreachable!(), || Ok(())).is_err());
    assert!(
        save_journal_report(
            valid(),
            |_| Ok(Some(folder.clone())),
            || Err("已换源".into())
        )
        .is_err()
    );
    assert!(save_journal_report(valid(), |_| Ok(Some(folder.join("removed"))), || Ok(())).is_err());
    assert_eq!(folder.read_dir().unwrap().count(), 0);
}

#[tauri::command]
pub(crate) async fn list_platform_contributions(
    backend: tauri::State<'_, Backend>,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::GET,
            "/api/plugins/platform/contributions",
            None,
        )
        .await
}

#[tauri::command]
pub(crate) async fn query_platform_slot(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    request: local_agent_core::plugin::platform::PlatformSlotQuery,
) -> Result<serde_json::Value, String> {
    // The private resolution response contains a path and must never reach JS.
    if request.filter.contains_key("deliveryId") {
        return Err("交付物只能通过笔记中的操作访问。".into());
    }
    // Keep a one-time review approval bound to the backend that opened the dialog.
    let origin = backend.context()?;
    if let Some(detail) = request.filter.get("gitDetail")
        && detail["kind"] == "reviews"
    {
        let remote = detail["remote"]
            .as_str()
            .filter(|s| {
                s.len() <= 320
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
            })
            .ok_or("无效的远程仓库")?;
        let count = detail["hashes"].as_array().ok_or("缺少待核对的提交")?.len();
        let cli = match remote.split_once('/') {
            Some(("github.com", _)) => "gh",
            Some(("gitlab.com", _)) => "glab",
            _ => return Err("无效的远程仓库".into()),
        };
        let message = format!(
            "将向 {remote} 所在平台查询 {count} 个提交对应的合并请求。仅发送仓库名和提交哈希，不上传本地文件或差异。已安装 {cli} 时使用其登录身份，否则以匿名身份查询。仅本次有效。"
        );
        let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
        let approved = tokio::task::spawn_blocking(move || {
            app.dialog()
                .message(message)
                .title("查询关联的 PR / MR")
                .parent(&window)
                .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancelCustom(
                    "查询一次".into(),
                    "取消".into(),
                ))
                .blocking_show()
        })
        .await
        .map_err(|_| "未能确认仓库查询")?;
        if !approved {
            return Err(crate::backend::local_error("cancelled", "已取消查询"));
        }
    }
    origin
        .request(
            reqwest::Method::POST,
            "/api/plugins/platform/slot",
            Some(serde_json::to_value(request).map_err(|_| "插件插槽查询参数无效")?),
        )
        .await
}

#[tauri::command]
pub(crate) async fn invoke_platform_action(
    backend: tauri::State<'_, Backend>,
    request: local_agent_core::plugin::platform::PlatformActionRequest,
) -> Result<serde_json::Value, String> {
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugins/platform/action",
            Some(serde_json::to_value(request).map_err(|_| "插件数据操作参数无效")?),
        )
        .await
}

#[tauri::command]
pub(crate) async fn choose_plugin_directory_grant(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    request: local_agent_core::plugin::platform::DirectoryGrantRequest,
) -> Result<serde_json::Value, String> {
    use local_agent_core::plugin::platform::DirectoryPurpose;

    let origin = backend.context()?;
    let catalog = origin
        .request(
            reqwest::Method::GET,
            "/api/plugins/platform/contributions",
            None,
        )
        .await?;
    let plugin = catalog["items"]
        .as_array()
        .and_then(|items| {
            items.iter().find(|item| {
                item["pluginId"] == request.plugin_id
                    && item["digest"] == request.digest
                    && item["enabled"] == true
            })
        })
        .ok_or("请先启用对应的插件")?;
    let title = match request.purpose {
        DirectoryPurpose::SourceRead
            if plugin["definition"]["adapter"]["kind"] == "agent-adapter" =>
        {
            "授权此插件读取所选目录中的会话"
        }
        DirectoryPurpose::LogSink if plugin["definition"]["logSink"].is_object() => {
            "授权此插件向所选目录写入脱敏网关日志"
        }
        DirectoryPurpose::DeliverableProject
            if plugin["definition"]["deliverables"].is_object() =>
        {
            "允许核验所选项目内的写入文件及相关 Git 记录"
        }
        DirectoryPurpose::JournalImages
            if plugin["definition"]["wasm"]["journalDocument"] == true =>
        {
            if request.append_images {
                "添加目录，允许在本机保存会话已交付图片的预览，保留原有目录"
            } else if request.save_snapshots {
                "允许读取此目录内会话产出的图片、STL 和 3MF，随笔记在本机保存预览"
            } else {
                "仅在本机读取此目录内会话产出的图片，用于活动笔记和离线报告"
            }
        }
        DirectoryPurpose::JournalOutput if plugin["definition"]["journal"].is_object() => {
            "选择活动日志 Markdown 笔记保存目录"
        }
        _ => return Err("此插件未声明对应的目录能力".into()),
    };
    let revision = plugin["grantRevision"]
        .as_str()
        .ok_or("插件授权版本暂不可读")?;
    let window = app.get_webview_window("main").ok_or("应用窗口不可用")?;
    let selected = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_parent(&window)
            .set_title(title)
            .blocking_pick_folder()
    })
    .await
    .map_err(|_| "未完成目录选择")?;
    let Some(selected) = selected else {
        return Ok(serde_json::Value::Null);
    };
    let path = selected.into_path().map_err(|_| "请选择本机目录")?;
    origin
        .request(
            reqwest::Method::POST,
            "/api/plugins/platform/directory",
            Some(
                serde_json::json!({"request":request,"path":path,"expectedGrantRevision":revision}),
            ),
        )
        .await
}

#[tauri::command]
pub(crate) async fn manage_plugin_platform(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    request: DesktopPlatformRequest,
) -> Result<serde_json::Value, String> {
    let request = match request {
        DesktopPlatformRequest::Manage(request) => request,
        DesktopPlatformRequest::Open { delivery } => {
            return open_journal_delivery(app, &backend, delivery).await;
        }
        DesktopPlatformRequest::Export { report } => {
            return export_journal_report(app, &backend, report)
                .await
                .map(serde_json::Value::from);
        }
    };
    backend
        .request(
            reqwest::Method::POST,
            "/api/plugins/platform/manage",
            Some(serde_json::to_value(request).map_err(|_| "插件管理参数无效")?),
        )
        .await
}
