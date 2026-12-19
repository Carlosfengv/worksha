//! One-shot, user-initiated reads. Never expose CLI credentials, raw output or arbitrary arguments.
use super::onboarding::{antigravity_snapshot_path, resolve_home};
use crate::backend::{Backend, ConnectionContext};
use local_agent_core::plugin::full;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

const ID: &str = "net.worksha.antigravity.source";
const INVALID: &str = "无法识别 Antigravity CLI 额度格式，请更新 CLI 后重试。";
const MISSING: &str = "未找到可用的官方 CLI，请在版本管理中安装或检查 ~/.local/bin/agy。";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CliRead {
    Quota,
    Status,
    History,
}

async fn authorized(origin: &ConnectionContext) -> Result<(u64, u64), String> {
    let catalog: full::Catalog = serde_json::from_value(
        origin
            .request(reqwest::Method::GET, "/api/plugin-sources", None)
            .await?,
    )
    .map_err(|_| "无法验证来源状态")?;
    let bundled: Value =
        serde_json::from_str(include_str!("../../../sdk/plugins/bundled-sources.json"))
            .map_err(|_| "来源声明异常")?;
    catalog
        .items
        .into_iter()
        .find(|s| {
            s.manifest.id == ID
                && s.enabled
                && s.runtime_active
                && s.source_authorized
                && !s.native_history
                && s.publisher_trusted
                && bundled[ID]["digest"] == s.digest
                && bundled[ID]["signingKey"] == s.signing_key
        })
        .map(|s| (s.activation_epoch.value(), s.grant_revision.value()))
        .ok_or_else(|| "请先启用随附的 Antigravity 来源并授权读取快照。".into())
}

#[tauri::command]
pub(crate) async fn read_antigravity_cli(
    backend: tauri::State<'_, Backend>,
    kind: CliRead,
) -> Result<Value, String> {
    let origin = backend.context()?;
    let grant = authorized(&origin).await?;
    let home = resolve_home()?;
    let result = match kind {
        CliRead::Quota | CliRead::History => {
            let selection = origin
                .request(
                    reqwest::Method::POST,
                    "/api/agents/versions",
                    Some(json!({"action":"managedPath","agentId":"antigravity"})),
                )
                .await?;
            let path = match selection.get("path") {
                Some(Value::String(p)) => std::path::PathBuf::from(p),
                Some(Value::Null) => home.join(".local/bin/agy"),
                _ => return Err(MISSING.into()),
            };
            timeout(
                Duration::from_secs(15),
                signed_query(&home, &path, matches!(kind, CliRead::History)),
            )
            .await
            .map_err(|_| "CLI 查询超时，请稍后重试。")??
        }
        CliRead::Status => tokio::task::spawn_blocking(move || read_status(&home))
            .await
            .map_err(|_| "未能读取 CLI 状态")??,
    };
    if authorized(&origin).await? != grant {
        return Err("来源授权已经变化，请重新读取。".into());
    }
    Ok(result)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Status {
    observed_at_ms: u64,
    used_percent: Option<f64>,
    running_agents: Option<u32>,
    completed_agents: Option<u32>,
    background_tasks: Option<u32>,
    confirmation_pending: bool,
    estimated_usd: Option<f64>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn read_status(home: &Path) -> Result<Value, String> {
    let path = antigravity_snapshot_path(home).with_file_name("cli-status.json");
    let missing = "尚未收到状态。请确认已单独启用 CLI 状态栏导出并开始会话。";
    let invalid = "状态文件无效或权限不安全，请核对桥接版本与导出目录。";
    let canonical = path.canonicalize().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => missing,
        _ => "无权读取 CLI 状态文件",
    })?;
    let expected = fs::symlink_metadata(&path).map_err(|_| invalid)?;
    if canonical != path || !expected.is_file() {
        return Err(invalid.into());
    }
    let parent = fs::metadata(path.parent().ok_or(invalid)?).map_err(|_| invalid)?;
    let file = fs::File::open(&path).map_err(|_| "无权读取 CLI 状态文件")?;
    let stat = file.metadata().map_err(|_| invalid)?;
    if !stat.is_file()
        || stat.dev() != expected.dev()
        || stat.ino() != expected.ino()
        || stat.nlink() != 1
        || stat.len() > 4096
        || (stat.mode() | parent.mode()) & 0o077 != 0
        || stat.uid() != parent.uid()
        || stat.uid() != fs::metadata(home).map_err(|_| invalid)?.uid()
    {
        return Err(invalid.into());
    }
    let mut raw = Vec::new();
    file.take(4097).read_to_end(&mut raw).map_err(|_| invalid)?;
    let sample: Status = serde_json::from_slice(&raw).map_err(|_| invalid)?;
    if sample.observed_at_ms > now_ms() + 5000
        || sample
            .used_percent
            .is_some_and(|n| !(0.0..=100.0).contains(&n))
        || sample.estimated_usd.is_some_and(|n| n < 0.0)
    {
        return Err(invalid.into());
    }
    serde_json::to_value(sample).map_err(|_| invalid.to_owned())
}

async fn run_cli(exe: &Path, home: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut child = Command::new(exe)
        .args(args)
        .current_dir("/")
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "无法启动官方 Antigravity CLI。")?;
    let mut data = Vec::new();
    child
        .stdout
        .take()
        .ok_or(INVALID)?
        .take(262145)
        .read_to_end(&mut data)
        .await
        .map_err(|_| INVALID)?;
    if data.len() > 262144 {
        return Err(INVALID.into());
    }
    if !child.wait().await.is_ok_and(|status| status.success()) {
        return Err("CLI 查询未成功，请检查 CLI 版本和登录方式。".into());
    }
    Ok(data)
}

fn supported_version(version: &str) -> bool {
    version.split_whitespace().any(|s| {
        let mut parts = s.trim_start_matches('v').split('.').map(str::parse::<u32>);
        let (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch)), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        (major, minor, patch) >= (1, 5, 22)
    })
}

async fn signed_query(home: &Path, path: &Path, history: bool) -> Result<Value, String> {
    let exe = path.canonicalize().map_err(|_| MISSING)?;
    let before = fs::metadata(&exe).map_err(|_| MISSING)?;
    if !before.is_file() || before.mode() & 0o022 != 0 {
        return Err("CLI 文件权限不安全。".into());
    }
    // Only the Google-signed macOS CLI is eligible. Do not search the workspace or shell PATH.
    let requirement = r#"-R=anchor apple generic and identifier "cli" and certificate leaf[subject.OU] = "EQHXZ8M8AV""#;
    let verified = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", requirement])
        .arg(&exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status()
        .await
        .is_ok_and(|s| s.success());
    if !verified {
        return Err("无法验证 Google 官方 CLI 签名，未执行查询。".into());
    }
    let unchanged = || {
        fs::metadata(&exe).is_ok_and(|s| {
            s.dev() == before.dev()
                && s.ino() == before.ino()
                && s.ctime() == before.ctime()
                && s.ctime_nsec() == before.ctime_nsec()
        })
    };
    if !unchanged() {
        return Err(MISSING.into());
    }
    let version = run_cli(&exe, home, &["--version"]).await?;
    if !supported_version(&String::from_utf8_lossy(&version)) {
        return Err("查询需要 Antigravity CLI 1.5.22 或更新版本。".into());
    }
    if !unchanged() {
        return Err(MISSING.into());
    }
    if history {
        return parse_history(
            &run_cli(
                &exe,
                home,
                &["conversations", "list", "--sort", "age", "--limit", "100"],
            )
            .await?,
        );
    }
    parse_quota(&run_cli(&exe, home, &["usage", "--json"]).await?)
}

fn parse_history(bytes: &[u8]) -> Result<Value, String> {
    const ERROR: &str = "无法核对 CLI 历史列表格式，请检查官方 CLI 版本。";
    let raw = std::str::from_utf8(bytes).map_err(|_| ERROR)?.trim();
    let mut ids = Vec::new();
    let mut total = 0;
    if raw != "No saved conversations found." {
        let mut lines = raw.lines().map(str::trim).filter(|line| !line.is_empty());
        total = lines
            .next()
            .and_then(|l| l.strip_prefix("Saved conversations:"))
            .and_then(|s| s.split_whitespace().next())
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or(ERROR)?;
        if !lines.next().is_some_and(|l| {
            l.split_whitespace()
                .eq(["ID", "SIZE", "MODIFIED", "STATUS", "TITLE"])
        }) {
            return Err(ERROR.into());
        }
        // Titles can include prompts. Return canonical identifiers only, never the display text.
        for line in lines {
            if ids.len() == total.min(100) {
                break;
            }
            let raw_id = line.split_whitespace().next().ok_or(ERROR)?;
            let id = uuid::Uuid::parse_str(raw_id)
                .map_err(|_| ERROR)?
                .to_string();
            if !id.eq_ignore_ascii_case(raw_id) || ids.contains(&id) {
                return Err(ERROR.into());
            }
            ids.push(id);
        }
        if ids.len() != total.min(100) {
            return Err(ERROR.into());
        }
    }
    Ok(json!({"observedAtMs":now_ms(),"ids":ids,"limited":total >= 100}))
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

fn parse_quota(bytes: &[u8]) -> Result<Value, String> {
    let data: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if data["status"] != "SUCCESS" {
        return Err("额度不可用。请检查 CLI 登录方式，API Key 登录不支持此查询。".into());
    }
    let groups = data["command"]["data"]["groups"]
        .as_array()
        .ok_or(INVALID)?;
    let mut rows = Vec::new();
    for group in groups {
        for bucket in group["buckets"].as_array().ok_or(INVALID)? {
            let id = bucket["id"]
                .as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 120
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-._:/".contains(&c))
                })
                .ok_or(INVALID)?;
            if rows.len() >= 128 {
                return Err(INVALID.into());
            }
            let remaining = bucket["remaining_fraction"]
                .as_f64()
                .filter(|n| (0.0..=1.0).contains(n));
            let amount = bucket["remaining_amount"]
                .as_u64()
                .filter(|n| *n <= 9_007_199_254_740_991);
            let reset = bucket["reset_time"].as_str().filter(|s| {
                s.len() <= 40
                    && !s.starts_with("1970-01-01")
                    && s.bytes()
                        .all(|c| c.is_ascii_digit() || b"+-:.TZ".contains(&c))
            });
            rows.push(json!({
                "id": id,
                "remaining": remaining,
                "amount": amount,
                "reset": reset,
                "disabled": bucket["disabled"] == true
            }));
        }
    }
    Ok(json!({"observedAtMs":now_ms(),"buckets":rows}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_has_ids_only_and_rejects_incomplete_rows() {
        let id = "3c587aa5-f234-4b1e-9d04-3a1f8c2b9e41";
        let raw = format!(
            "Saved conversations: 1 (total 8 MB)\n\nID  SIZE   MODIFIED STATUS TITLE\n{id}  8 MB  2026-11-20 14:30  idle  secret prompt"
        );
        let result = parse_history(raw.as_bytes()).unwrap();
        assert_eq!(result["ids"], json!([id]));
        assert!(!result.to_string().contains("secret"));
        assert!(parse_history(raw.replace(id, "invalid").as_bytes()).is_err());
        assert!(parse_history(raw.replace(": 1", ": 2").as_bytes()).is_err());
        assert_eq!(
            parse_history(b"No saved conversations found.\n").unwrap()["ids"],
            json!([])
        );
    }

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

    #[test]
    fn quota_is_structured_and_redacted() {
        for s in ["1.5.22", "agy v1.5.30", "2.0.0"] {
            assert!(supported_version(s));
        }
        for s in ["1.5.21", "1.4.99", "unknown", "1.5.22-beta"] {
            assert!(!supported_version(s));
        }
        let data = json!({"status":"SUCCESS","response":"secret","command":{"data":{"groups":[{"name":"secret","buckets":[
          {"id":"weekly","remaining_fraction":0.51,"reset_time":"1970-01-01T00:00:00Z"},
          {"id":"5h","remaining_amount":0},{"id":"missing","remaining_fraction":-1},{"id":"blocked","disabled":true}
        ]}]}}});
        let result = parse_quota(data.to_string().as_bytes()).unwrap();
        let b = &result["buckets"];
        assert_eq!(b[0]["remaining"], 0.51);
        assert_eq!(b[0]["reset"], Value::Null);
        assert_eq!(b[1]["amount"], 0);
        assert_eq!(b[2]["remaining"], Value::Null);
        assert_eq!(b[2]["amount"], Value::Null);
        assert_eq!(b[3]["disabled"], true);
        assert!(!result.to_string().contains("secret"));
        assert!(parse_quota(br#"{"status":"SUCCESS","response":"secret"}"#).is_err());
    }
    #[test]
    fn status_is_private_and_schema_limited() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let path = antigravity_snapshot_path(&home).with_file_name("cli-status.json");
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent).unwrap();
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).unwrap();
        let save = |value: &Value| {
            fs::write(&path, value.to_string()).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        };
        let mut sample =
            json!({"observedAtMs":now_ms(),"usedPercent":15.5,"confirmationPending":false});
        save(&sample);
        assert_eq!(read_status(&home).unwrap()["usedPercent"], 15.5);
        sample["email"] = json!("never");
        save(&sample);
        assert!(read_status(&home).is_err());
        fs::rename(&path, parent.join("other")).unwrap();
        symlink(parent.join("other"), path).unwrap();
        assert!(read_status(&home).is_err());
    }
}
