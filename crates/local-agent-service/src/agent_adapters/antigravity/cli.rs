//! Bounded, redacted native reads. Do not invoke anything from shell PATH.
use super::bridge::antigravity_snapshot_path;
use local_agent_core::billing::{AccountSnapshot, QuotaWindow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub(crate) const CLI_FAILED: &str = "CLI 查询未成功，请检查 CLI 版本和登录方式。";
pub(crate) const QUOTA_DENIED: &str = "额度不可用。请检查 CLI 登录方式，API Key 登录不支持此查询。";
const INVALID: &str = "无法识别 Antigravity CLI 额度格式，请更新 CLI 后重试。";
pub(super) const MISSING: &str =
    "未找到可用的官方 CLI，请在版本管理中安装或检查 ~/.local/bin/agy。";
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

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bucket {
    id: String,
    remaining: Option<f64>,
    amount: Option<u64>,
    reset: Option<String>,
    disabled: bool,
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 120
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._:/".contains(&c))
}

fn valid_reset(s: &str) -> bool {
    s.len() <= 40 && chrono::DateTime::parse_from_rfc3339(s).is_ok_and(|t| t.timestamp() > 0)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(super) fn read_status(home: &Path) -> Result<Value, String> {
    let raw = read_export(home, "cli-status.json", 4096)?;
    let invalid = "状态文件无效，请核对桥接版本";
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

fn read_export(home: &Path, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let path = antigravity_snapshot_path(home).with_file_name(name);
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
        || stat.len() > limit
        || (stat.mode() | parent.mode()) & 0o077 != 0
        || stat.uid() != parent.uid()
        || stat.uid() != fs::metadata(home).map_err(|_| invalid)?.uid()
    {
        return Err(invalid.into());
    }
    let mut raw = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut raw)
        .map_err(|_| invalid)?;
    if raw.len() as u64 > limit {
        return Err(invalid.into());
    }
    Ok(raw)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Export {
    observed_at_ms: u64,
    buckets: Vec<Bucket>,
}

pub(super) fn exported_quota(home: &Path) -> Option<AccountSnapshot> {
    let raw = read_export(home, "cli-quota.json", 65536).ok()?;
    let sample: Export = serde_json::from_slice(&raw).ok()?;
    if sample.observed_at_ms > now_ms()
        || sample.buckets.len() > 128
        || sample.buckets.iter().any(|b| {
            !valid_id(&b.id)
                || b.remaining.is_some_and(|n| !(0.0..=1.0).contains(&n))
                || b.amount.is_some_and(|n| n > 9_007_199_254_740_991)
                || b.reset.as_deref().is_some_and(|s| !valid_reset(s))
        })
    {
        return None;
    }
    snapshot(sample, "Antigravity CLI · 状态栏").ok()
}

fn snapshot(export: Export, source: &str) -> Result<AccountSnapshot, &'static str> {
    let mut snapshot = AccountSnapshot::new("subscription", source);
    snapshot.as_of = chrono::DateTime::from_timestamp_millis(
        export.observed_at_ms.try_into().map_err(|_| INVALID)?,
    )
    .ok_or(INVALID)?
    .to_rfc3339();
    snapshot.reset_credits.access_mode = "unsupported".into();
    snapshot.reset_credits.reason = "来源未提供".into();
    snapshot.windows = export
        .buckets
        .into_iter()
        .enumerate()
        .map(|(index, b)| {
            let remaining = b
                .remaining
                .filter(|_| !b.disabled)
                .map(|fraction| (fraction * 1_000_000.).round() / 10_000.);
            QuotaWindow {
                id: format!("{}-{index}", b.id),
                label: b.id,
                remaining_percent: remaining,
                used_percent: remaining.map(|v| 100. - v),
                remaining_amount: b.amount.filter(|_| !b.disabled),
                disabled: b.disabled,
                resets_at: b
                    .reset
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
                    .map(|t| t.timestamp()),
                duration_mins: None,
            }
        })
        .collect();
    Ok(snapshot)
}

pub(super) async fn quota(home: &Path, path: &Path) -> Result<AccountSnapshot, &'static str> {
    let raw = timeout(Duration::from_secs(15), signed_query(home, path, false))
        .await
        .map_err(|_| "CLI 查询超时，请稍后重试。")??;
    snapshot(
        serde_json::from_value(raw).map_err(|_| INVALID)?,
        "Antigravity CLI · agy usage",
    )
}

pub(super) async fn history(home: &Path, path: &Path) -> Result<Value, &'static str> {
    timeout(Duration::from_secs(15), signed_query(home, path, true))
        .await
        .map_err(|_| "CLI 查询超时，请稍后重试。")?
}
async fn run_cli(exe: &Path, home: &Path, args: &[&str]) -> Result<Vec<u8>, &'static str> {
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
        return Err(INVALID);
    }
    if !child.wait().await.is_ok_and(|status| status.success()) {
        return Err(CLI_FAILED);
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

async fn signed_query(home: &Path, path: &Path, history: bool) -> Result<Value, &'static str> {
    let exe = path.canonicalize().map_err(|_| MISSING)?;
    let before = fs::metadata(&exe).map_err(|_| MISSING)?;
    if !before.is_file() || before.mode() & 0o022 != 0 {
        return Err("CLI 文件权限不安全。");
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
        return Err("无法验证 Google 官方 CLI 签名，未执行查询。");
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
        return Err(MISSING);
    }
    let version = run_cli(&exe, home, &["--version"]).await?;
    if !supported_version(&String::from_utf8_lossy(&version)) {
        return Err("查询需要 Antigravity CLI 1.5.22 或更新版本。");
    }
    if !unchanged() {
        return Err(MISSING);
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

fn parse_history(bytes: &[u8]) -> Result<Value, &'static str> {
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
            return Err(ERROR);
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
                return Err(ERROR);
            }
            ids.push(id);
        }
        if ids.len() != total.min(100) {
            return Err(ERROR);
        }
    }
    Ok(json!({"observedAtMs":now_ms(),"ids":ids,"limited":total >= 100}))
}

fn parse_quota(bytes: &[u8]) -> Result<Value, &'static str> {
    let data: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if data["status"] != "SUCCESS" {
        return Err(QUOTA_DENIED);
    }
    let groups = data["command"]["data"]["groups"]
        .as_array()
        .ok_or(INVALID)?;
    let mut rows = Vec::new();
    for group in groups {
        for bucket in group["buckets"].as_array().ok_or(INVALID)? {
            let id = bucket["id"]
                .as_str()
                .filter(|s| valid_id(s))
                .ok_or(INVALID)?;
            if rows.len() >= 128 {
                return Err(INVALID);
            }
            let remaining = bucket["remaining_fraction"]
                .as_f64()
                .filter(|n| (0.0..=1.0).contains(n));
            let amount = bucket["remaining_amount"]
                .as_u64()
                .filter(|n| *n <= 9_007_199_254_740_991);
            let reset = bucket["reset_time"].as_str().filter(|s| valid_reset(s));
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
        let quota_path = parent.join("cli-quota.json");
        let mut sample_quota = json!({"observedAtMs":now_ms(),"buckets":[{"id":"gemini","amount":0,"disabled":false}]});
        let put = |data: &Value| {
            fs::write(&quota_path, data.to_string()).unwrap();
            fs::set_permissions(&quota_path, fs::Permissions::from_mode(0o600)).unwrap();
        };
        put(&sample_quota);
        assert_eq!(
            exported_quota(&home).unwrap().windows[0].remaining_amount,
            Some(0)
        );
        sample_quota["buckets"][0]["email"] = json!("private");
        put(&sample_quota);
        assert!(exported_quota(&home).is_none());
        sample["email"] = json!("never");
        save(&sample);
        assert!(read_status(&home).is_err());
        fs::rename(&path, parent.join("other")).unwrap();
        symlink(parent.join("other"), path).unwrap();
        assert!(read_status(&home).is_err());
    }
}
