//! Controlled, backend-computed onboarding prechecks and guided setup for known agents.
//! Renderer code never supplies arbitrary filesystem paths; every target path is resolved
//! and validated strictly by Rust from the local home directory and bundled manifests.
use crate::backend::Backend;
use local_agent_core::plugin::full;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use tauri::{Manager, path::BaseDirectory};

const ANTIGRAVITY_PLUGIN_ID: &str = "net.worksha.antigravity.source";
const DSH_PLUGIN_ID: &str = "net.worksha.dsh-desktop";
const ANTIGRAVITY_BRIDGE_NAME: &str = "worksha-readonly-bridge";
const ANTIGRAVITY_BRIDGE_FILES: &[&str] = &[
    "plugin.json",
    "hooks.json",
    "hook.mjs",
    "normalize.mjs",
    "run-hook.sh",
    "README.md",
    "skills/worksha-observability/SKILL.md",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnboardingInspectInput {
    pub kind: String,
    #[serde(default)]
    pub agent_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnboardingSurface {
    pub id: String,
    pub name: String,
    pub found: bool,
    pub path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnboardingPathCheck {
    pub id: String,
    pub label: String,
    pub path: String,
    pub kind: String,
    pub status: String,
    pub detail: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnboardingPreview {
    pub agent_kind: String,
    pub detected_surfaces: Vec<OnboardingSurface>,
    pub paths: Vec<OnboardingPathCheck>,
    pub can_install_bridge: bool,
    pub bridge_already_installed: bool,
    pub can_authorize_default_source: bool,
    pub default_source_ready: bool,
    pub can_persist_watch: bool,
    pub notes: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnboardingApplyInput {
    pub plugin_id: String,
    pub digest: String,
    #[serde(default)]
    pub install_bridge: bool,
    #[serde(default)]
    pub authorize_default_source: bool,
    #[serde(default)]
    pub enable_unified_display: bool,
    #[serde(default)]
    pub persist_watch: bool,
    #[serde(default)]
    pub persist_metadata: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnboardingStepResult {
    pub id: String,
    pub label: String,
    pub status: String,
    pub detail: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnboardingApplyResult {
    pub completed: bool,
    pub steps: Vec<OnboardingStepResult>,
    pub error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundledDecl {
    digest: String,
}

fn resolve_home() -> Result<PathBuf, String> {
    std::env::var_os("LOCAL_AGENT_SOURCE_HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("HOME").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| "无法确定当前用户主目录".to_owned())
}

fn path_str(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn check_dir_status(path: &Path) -> (&'static str, Option<String>) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => (
            "unmanaged_conflict",
            Some("目标路径为符号链接，已拒绝自动访问".to_owned()),
        ),
        Ok(meta) if meta.is_dir() => ("present", Some("已发现".to_owned())),
        Ok(_) => ("unmanaged_conflict", Some("目标路径不是目录".to_owned())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ("missing", Some("未找到".to_owned()))
        }
        Err(_) => ("unavailable", Some("当前无权访问该路径".to_owned())),
    }
}

fn check_regular_file_status(
    path: &Path,
    present_detail: &str,
    missing_detail: &str,
) -> (&'static str, Option<String>) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => (
            "unmanaged_conflict",
            Some("目标路径为符号链接，已拒绝自动授权".to_owned()),
        ),
        Ok(meta) if meta.is_file() => ("present", Some(present_detail.to_owned())),
        Ok(_) => (
            "unmanaged_conflict",
            Some("目标路径不是普通文件".to_owned()),
        ),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ("missing", Some(missing_detail.to_owned()))
        }
        Err(_) => ("unavailable", Some("当前无权读取该路径".to_owned())),
    }
}

fn antigravity_bridge_dir(home: &Path) -> PathBuf {
    home.join(".gemini")
        .join("config")
        .join("plugins")
        .join(ANTIGRAVITY_BRIDGE_NAME)
}

fn antigravity_snapshot_path(home: &Path) -> PathBuf {
    home.join(".local")
        .join("share")
        .join("local-agent")
        .join("antigravity")
        .join("facts.jsonl")
}

fn dsh_snapshot_path(home: &Path) -> PathBuf {
    home.join(".local")
        .join("share")
        .join("local-agent")
        .join("dsh-desktop")
        .join("facts.jsonl")
}

fn is_managed_antigravity_bridge(dir: &Path) -> Result<bool, String> {
    let manifest_path = dir.join("plugin.json");
    let meta = match fs::symlink_metadata(&manifest_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("无法核对已有插件目录中的 plugin.json".to_owned()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(false);
    }
    let bytes = fs::read(&manifest_path).map_err(|_| "无法读取已有 plugin.json".to_owned())?;
    let parsed: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "已有 plugin.json 格式无效".to_owned())?;
    Ok(parsed.get("name").and_then(serde_json::Value::as_str) == Some(ANTIGRAVITY_BRIDGE_NAME))
}

fn inspect_antigravity_bridge(home: &Path) -> (&'static str, Option<String>) {
    for ancestor in [
        home.join(".gemini"),
        home.join(".gemini").join("config"),
        home.join(".gemini").join("config").join("plugins"),
    ] {
        if let Ok(meta) = fs::symlink_metadata(&ancestor)
            && (meta.file_type().is_symlink() || !meta.is_dir())
        {
            return (
                "unmanaged_conflict",
                Some("上级目录存在符号链接或非目录项，已拒绝自动写入".to_owned()),
            );
        }
    }
    let target = antigravity_bridge_dir(home);
    match fs::symlink_metadata(&target) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (
            "missing",
            Some("确认后将自动安装随附的只读桥接插件".to_owned()),
        ),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => (
            "unmanaged_conflict",
            Some("目标路径为符号链接或非目录，已拒绝覆盖".to_owned()),
        ),
        Ok(_) => match is_managed_antigravity_bridge(&target) {
            Ok(true) => (
                "present",
                Some("已安装受管的只读桥接插件，确认后可同步最新版本".to_owned()),
            ),
            Ok(false) => (
                "unmanaged_conflict",
                Some("目录已存在且不是受管的 worksha-readonly-bridge，已拒绝覆盖".to_owned()),
            ),
            Err(message) => ("unmanaged_conflict", Some(message)),
        },
        Err(_) => (
            "unavailable",
            Some("无法检查 Antigravity 插件目录".to_owned()),
        ),
    }
}

fn preview_for_home(
    home: &Path,
    input: &OnboardingInspectInput,
) -> Result<OnboardingPreview, String> {
    match input.kind.as_str() {
        "antigravity" => {
            let surfaces = [
                ("app", "Antigravity App", home.join(".gemini").join("antigravity")),
                ("cli", "Antigravity CLI", home.join(".gemini").join("antigravity-cli")),
                ("ide", "Antigravity IDE", home.join(".gemini").join("antigravity-ide")),
            ]
            .into_iter()
            .map(|(id, name, path)| OnboardingSurface {
                id: id.to_owned(),
                name: name.to_owned(),
                found: fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()),
                path: path_str(&path),
            })
            .collect();
            let bridge_path = antigravity_bridge_dir(home);
            let (bridge_status, bridge_detail) = inspect_antigravity_bridge(home);
            let snapshot_path = antigravity_snapshot_path(home);
            let (snapshot_status, snapshot_detail) = check_regular_file_status(
                &snapshot_path,
                "已发现快照文件，可直接授权读取",
                "尚未生成，确认后将初始化受保护空快照（0600）等待首次对话",
            );
            let can_install_bridge = matches!(bridge_status, "missing" | "present");
            let can_authorize_default_source = matches!(snapshot_status, "missing" | "present");
            Ok(OnboardingPreview {
                agent_kind: "antigravity".to_owned(),
                detected_surfaces: surfaces,
                paths: vec![
                    OnboardingPathCheck {
                        id: "antigravity-bridge".to_owned(),
                        label: "Antigravity 只读桥接插件目录".to_owned(),
                        path: path_str(&bridge_path),
                        kind: "bridge-install".to_owned(),
                        status: bridge_status.to_owned(),
                        detail: bridge_detail,
                    },
                    OnboardingPathCheck {
                        id: "antigravity-snapshot".to_owned(),
                        label: "只读快照文件（facts.jsonl）".to_owned(),
                        path: path_str(&snapshot_path),
                        kind: "export-file".to_owned(),
                        status: snapshot_status.to_owned(),
                        detail: snapshot_detail,
                    },
                ],
                can_install_bridge,
                bridge_already_installed: bridge_status == "present",
                can_authorize_default_source,
                default_source_ready: snapshot_status == "present",
                can_persist_watch: true,
                notes: vec![
                    "仅向 Antigravity 官方插件发现目录写入只读桥接，不修改 config.json、settings.json 或系统钥匙串。".to_owned(),
                    "完成授权后，如尚未在 Antigravity 发起新对话，Worksha 会等待首次对话触发钩子后自动更新。".to_owned(),
                ],
            })
        }
        "dsh" => {
            let dir = home
                .join(".local")
                .join("share")
                .join("local-agent")
                .join("dsh-desktop");
            let snapshot_path = dsh_snapshot_path(home);
            let (snapshot_status, snapshot_detail) = check_regular_file_status(
                &snapshot_path,
                "已发现 DeepSeek Harness 桥接导出的快照，可直接一键授权",
                "尚未检测到快照；请先在 DeepSeek Harness 中安装并启用只读桥接，或点击重新检测",
            );
            Ok(OnboardingPreview {
                agent_kind: "dsh".to_owned(),
                detected_surfaces: vec![OnboardingSurface {
                    id: "desktop".to_owned(),
                    name: "DeepSeek Harness 桌面端".to_owned(),
                    found: fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()),
                    path: path_str(&dir),
                }],
                paths: vec![OnboardingPathCheck {
                    id: "dsh-snapshot".to_owned(),
                    label: "默认快照文件（facts.jsonl）".to_owned(),
                    path: path_str(&snapshot_path),
                    kind: "export-file".to_owned(),
                    status: snapshot_status.to_owned(),
                    detail: snapshot_detail,
                }],
                can_install_bridge: false,
                bridge_already_installed: snapshot_status == "present",
                can_authorize_default_source: snapshot_status == "present",
                default_source_ready: snapshot_status == "present",
                can_persist_watch: true,
                notes: vec![
                    "启用默认快照授权后，无需手动翻找隐藏目录；如使用自定义导出位置，仍可在详情页手动选择其他文件。".to_owned(),
                ],
            })
        }
        "grok" => {
            let root = std::env::var_os("GROK_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".grok"));
            let (status, detail) = check_dir_status(&root);
            Ok(OnboardingPreview {
                agent_kind: "grok".to_owned(),
                detected_surfaces: vec![OnboardingSurface {
                    id: "cli".to_owned(),
                    name: "Grok CLI".to_owned(),
                    found: status == "present",
                    path: path_str(&root),
                }],
                paths: vec![OnboardingPathCheck {
                    id: "grok-root".to_owned(),
                    label: "Grok CLI 本机数据目录".to_owned(),
                    path: path_str(&root),
                    kind: "read-dir".to_owned(),
                    status: status.to_owned(),
                    detail,
                }],
                can_install_bridge: false,
                bridge_already_installed: false,
                can_authorize_default_source: status == "present",
                default_source_ready: status == "present",
                can_persist_watch: true,
                notes: vec![
                    "由后台按 GROK_HOME 或 ~/.grok 固定解析并只读同步本机会话，不接受前端传入任意路径。".to_owned(),
                ],
            })
        }
        "native" => {
            let agent = input
                .agent_id
                .as_deref()
                .ok_or_else(|| "缺少原生来源标识".to_owned())?;
            let paths = match agent {
                "claude" => {
                    let projects = home.join(".claude").join("projects");
                    let (status, detail) = check_dir_status(&projects);
                    vec![OnboardingPathCheck {
                        id: "claude-projects".to_owned(),
                        label: "Claude 原生会话目录".to_owned(),
                        path: path_str(&projects),
                        kind: "read-dir".to_owned(),
                        status: status.to_owned(),
                        detail,
                    }]
                }
                "codex" => {
                    let sessions = home.join(".codex").join("sessions");
                    let logs = home.join(".codex").join("logs_2.sqlite");
                    let (s_status, s_detail) = check_dir_status(&sessions);
                    let (l_status, l_detail) =
                        check_regular_file_status(&logs, "已发现执行元数据库", "未找到（可选）");
                    vec![
                        OnboardingPathCheck {
                            id: "codex-sessions".to_owned(),
                            label: "Codex 原生会话目录".to_owned(),
                            path: path_str(&sessions),
                            kind: "read-dir".to_owned(),
                            status: s_status.to_owned(),
                            detail: s_detail,
                        },
                        OnboardingPathCheck {
                            id: "codex-logs".to_owned(),
                            label: "Codex 执行元数据库".to_owned(),
                            path: path_str(&logs),
                            kind: "read-file".to_owned(),
                            status: l_status.to_owned(),
                            detail: l_detail,
                        },
                    ]
                }
                "opencode" => {
                    let data = home.join(".local").join("share").join("opencode");
                    let config = home.join(".config").join("opencode");
                    let (d_status, d_detail) = check_dir_status(&data);
                    let (c_status, c_detail) = check_dir_status(&config);
                    vec![
                        OnboardingPathCheck {
                            id: "opencode-data".to_owned(),
                            label: "OpenCode 会话与日志目录".to_owned(),
                            path: path_str(&data),
                            kind: "read-dir".to_owned(),
                            status: d_status.to_owned(),
                            detail: d_detail,
                        },
                        OnboardingPathCheck {
                            id: "opencode-config".to_owned(),
                            label: "OpenCode MCP 配置目录".to_owned(),
                            path: path_str(&config),
                            kind: "read-dir".to_owned(),
                            status: c_status.to_owned(),
                            detail: c_detail,
                        },
                    ]
                }
                "hermes" => {
                    let main_db = home.join(".hermes").join("state.db");
                    let profiles = home.join(".hermes").join("profiles");
                    let (m_status, m_detail) = check_regular_file_status(
                        &main_db,
                        "已发现主会话库",
                        "未找到主会话库",
                    );
                    let (p_status, p_detail) = match fs::read_dir(&profiles) {
                        Ok(entries) => {
                            let count = entries
                                .flatten()
                                .filter(|entry| entry.path().join("state.db").is_file())
                                .count();
                            if count > 0 {
                                ("present", Some(format!("已发现 {count} 个 profile 会话库")))
                            } else {
                                ("missing", Some("目录存在，但尚未发现 profile 会话库".to_owned()))
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                            ("missing", Some("未找到（可选）".to_owned()))
                        }
                        Err(_) => ("unavailable", Some("无法读取 profiles 目录".to_owned())),
                    };
                    vec![
                        OnboardingPathCheck {
                            id: "hermes-main-db".to_owned(),
                            label: "Hermes 主会话库".to_owned(),
                            path: path_str(&main_db),
                            kind: "read-file".to_owned(),
                            status: m_status.to_owned(),
                            detail: m_detail,
                        },
                        OnboardingPathCheck {
                            id: "hermes-profiles".to_owned(),
                            label: "Hermes Profile 会话库".to_owned(),
                            path: format!("{}/profiles/*/state.db", path_str(&home.join(".hermes"))),
                            kind: "read-dir".to_owned(),
                            status: p_status.to_owned(),
                            detail: p_detail,
                        },
                    ]
                }
                _ => return Err("不支持的原生来源类型".to_owned()),
            };
            Ok(OnboardingPreview {
                agent_kind: "native".to_owned(),
                detected_surfaces: vec![],
                can_authorize_default_source: true,
                default_source_ready: paths.iter().any(|item| item.status == "present"),
                paths,
                can_install_bridge: false,
                bridge_already_installed: false,
                can_persist_watch: false,
                notes: vec![
                    "以上路径由后台按官方约定推导并只读访问，不会修改 Agent 配置或读取凭据。".to_owned(),
                ],
            })
        }
        "external" => Ok(OnboardingPreview {
            agent_kind: "external".to_owned(),
            detected_surfaces: vec![],
            paths: vec![],
            can_install_bridge: false,
            bridge_already_installed: false,
            can_authorize_default_source: false,
            default_source_ready: false,
            can_persist_watch: false,
            notes: vec![
                "第三方上传来源插件需通过系统原生文件对话框显式选择并授权数据文件，不能自动预填路径。".to_owned(),
            ],
        }),
        _ => Err("不支持的接入预检类型".to_owned()),
    }
}

fn ensure_safe_directory(path: &Path, mode: u32) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!("路径 {} 不是安全目录，已停止操作", path_str(path)));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|_| format!("无法创建目录 {}", path_str(path)))?;
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .map_err(|_| format!("无法设置目录权限 {}", path_str(path)))?;
            Ok(())
        }
        Err(_) => Err(format!("无法访问目录 {}", path_str(path))),
    }
}

fn install_antigravity_bridge(source_dir: &Path, home: &Path) -> Result<PathBuf, String> {
    if !source_dir.join("plugin.json").is_file() || !source_dir.join("hooks.json").is_file() {
        return Err("当前应用缺少随附的 Antigravity 只读桥接文件，请重新安装应用。".to_owned());
    }
    let gemini = home.join(".gemini");
    let config = gemini.join("config");
    let plugins = config.join("plugins");
    ensure_safe_directory(&gemini, 0o755)?;
    ensure_safe_directory(&config, 0o755)?;
    ensure_safe_directory(&plugins, 0o755)?;

    let target = plugins.join(ANTIGRAVITY_BRIDGE_NAME);
    match fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            return Err("目标路径为符号链接或非目录，已拒绝覆盖。".to_owned());
        }
        Ok(_) => {
            if !is_managed_antigravity_bridge(&target)? {
                return Err(
                    "目标目录已存在且不是受管的 worksha-readonly-bridge，已拒绝覆盖。".to_owned(),
                );
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ensure_safe_directory(&target, 0o755)?;
        }
        Err(_) => return Err("无法检查 Antigravity 桥接安装目录".to_owned()),
    }

    ensure_safe_directory(&target.join("skills"), 0o755)?;
    ensure_safe_directory(&target.join("skills").join("worksha-observability"), 0o755)?;

    for relative in ANTIGRAVITY_BRIDGE_FILES {
        let src = source_dir.join(relative);
        let dst = target.join(relative);
        let bytes = fs::read(&src).map_err(|_| format!("无法读取随附桥接文件 {relative}"))?;
        if let Ok(meta) = fs::symlink_metadata(&dst)
            && (meta.file_type().is_symlink() || !meta.is_file())
        {
            return Err(format!(
                "目标文件 {relative} 为符号链接或非普通文件，已拒绝覆盖"
            ));
        }
        let temp = target.join(format!(
            ".{}.{}.tmp",
            relative.replace('/', "_"),
            uuid::Uuid::new_v4()
        ));
        let mode = if relative.ends_with(".sh") {
            0o755
        } else {
            0o644
        };
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&temp)
            .map_err(|_| format!("无法写入临时桥接文件 {relative}"))?;
        if out.write_all(&bytes).and_then(|()| out.sync_all()).is_err() {
            let _ = fs::remove_file(&temp);
            return Err(format!("写入桥接文件 {relative} 失败"));
        }
        drop(out);
        if fs::rename(&temp, &dst).is_err() {
            let _ = fs::remove_file(&temp);
            return Err(format!("更新桥接文件 {relative} 失败"));
        }
    }
    Ok(target)
}

fn ensure_antigravity_snapshot(home: &Path) -> Result<(PathBuf, bool), String> {
    let local = home.join(".local");
    let share = local.join("share");
    let app_dir = share.join("local-agent");
    let export_dir = app_dir.join("antigravity");
    ensure_safe_directory(&local, 0o755)?;
    ensure_safe_directory(&share, 0o755)?;
    ensure_safe_directory(&app_dir, 0o700)?;
    ensure_safe_directory(&export_dir, 0o700)?;

    let export_meta = fs::symlink_metadata(&export_dir)
        .map_err(|_| "无法核对 Antigravity 快照目录权限".to_owned())?;
    if export_meta.mode() & 0o077 != 0 {
        fs::set_permissions(&export_dir, fs::Permissions::from_mode(0o700))
            .map_err(|_| "无法收紧 Antigravity 快照目录权限为 0700".to_owned())?;
    }

    let snapshot = export_dir.join("facts.jsonl");
    match fs::symlink_metadata(&snapshot) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() || meta.nlink() != 1 {
                return Err(
                    "Antigravity 默认快照路径存在不安全文件或符号链接，已拒绝授权".to_owned(),
                );
            }
            Ok((snapshot, false))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let generation = uuid::Uuid::new_v4().to_string();
            let content = format!(
                "{{\"snapshot\":\"{generation}\",\"records\":0}}\n{{\"commit\":\"{generation}\"}}\n"
            );
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&snapshot)
                .map_err(|_| "无法初始化 Antigravity 默认快照文件".to_owned())?;
            if file
                .write_all(content.as_bytes())
                .and_then(|()| file.sync_all())
                .is_err()
            {
                let _ = fs::remove_file(&snapshot);
                return Err("初始化 Antigravity 默认快照内容失败".to_owned());
            }
            Ok((snapshot, true))
        }
        Err(_) => Err("无法检查 Antigravity 默认快照文件".to_owned()),
    }
}

fn resolve_antigravity_bridge_source(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    if let Ok(path) = app
        .path()
        .resolve("antigravity/bridge", BaseDirectory::Resource)
        && path.join("plugin.json").is_file()
        && path.join("hooks.json").is_file()
    {
        return Ok(path);
    }
    #[cfg(debug_assertions)]
    {
        let dev_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../sdk/plugins/examples/antigravity/bridge");
        if dev_path.join("plugin.json").is_file() && dev_path.join("hooks.json").is_file() {
            return Ok(dev_path);
        }
    }
    Err("当前应用缺少随附的 Antigravity 只读桥接资源，请重新安装应用。".to_owned())
}

fn verify_bundled_target(plugin_id: &str, digest: &str) -> Result<(), String> {
    if plugin_id != ANTIGRAVITY_PLUGIN_ID && plugin_id != DSH_PLUGIN_ID {
        return Err("仅支持对应用随附的可信插件执行默认路径一键接入".to_owned());
    }
    let bundles: HashMap<String, BundledDecl> =
        serde_json::from_str(include_str!("../../../sdk/plugins/bundled-sources.json"))
            .map_err(|_| "无法读取应用随附来源声明".to_owned())?;
    let Some(decl) = bundles.get(plugin_id) else {
        return Err("未找到对应的随附插件声明".to_owned());
    };
    if decl.digest != digest {
        return Err("插件摘要与当前应用随附版本不符，请刷新插件目录后重试".to_owned());
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn inspect_agent_onboarding(
    input: OnboardingInspectInput,
) -> Result<serde_json::Value, String> {
    let home = resolve_home()?;
    let preview = tokio::task::spawn_blocking(move || preview_for_home(&home, &input))
        .await
        .map_err(|_| "接入预检未能完成".to_owned())??;
    serde_json::to_value(preview).map_err(|_| "接入预检结果格式无效".to_owned())
}

#[tauri::command]
pub(crate) async fn apply_agent_onboarding(
    app: tauri::AppHandle,
    backend: tauri::State<'_, Backend>,
    input: OnboardingApplyInput,
) -> Result<serde_json::Value, String> {
    verify_bundled_target(&input.plugin_id, &input.digest)?;
    let home = resolve_home()?;
    let origin = backend.context()?;
    let package = full::PackageQuery {
        plugin_id: input.plugin_id.clone(),
        digest: input.digest.clone(),
    };
    let mut steps: Vec<OnboardingStepResult> = Vec::new();

    // Step 1: Install & enable the exact signed bundled plugin.
    if let Err(err) = super::domain::prepare_bundled_source(&app, &origin, &package).await {
        steps.push(OnboardingStepResult {
            id: "enable-plugin".to_owned(),
            label: "安装并启用随附来源插件".to_owned(),
            status: "failed".to_owned(),
            detail: Some(err.clone()),
        });
        return serde_json::to_value(OnboardingApplyResult {
            completed: false,
            steps,
            error: Some(err),
        })
        .map_err(|_| "接入结果序列化失败".to_owned());
    }
    if let Err(err) = origin
        .request(
            reqwest::Method::POST,
            "/api/plugin-sources/state",
            Some(serde_json::json!({
                "package": package,
                "action": "enable",
            })),
        )
        .await
    {
        steps.push(OnboardingStepResult {
            id: "enable-plugin".to_owned(),
            label: "安装并启用随附来源插件".to_owned(),
            status: "failed".to_owned(),
            detail: Some(err.clone()),
        });
        return serde_json::to_value(OnboardingApplyResult {
            completed: false,
            steps,
            error: Some(err),
        })
        .map_err(|_| "接入结果序列化失败".to_owned());
    }
    steps.push(OnboardingStepResult {
        id: "enable-plugin".to_owned(),
        label: "安装并启用随附来源插件".to_owned(),
        status: "done".to_owned(),
        detail: Some("插件已完成验签并处于运行中".to_owned()),
    });

    // Step 2: Optional Antigravity read-only bridge installation.
    if input.plugin_id == ANTIGRAVITY_PLUGIN_ID && input.install_bridge {
        let source_dir = match resolve_antigravity_bridge_source(&app) {
            Ok(dir) => dir,
            Err(err) => {
                steps.push(OnboardingStepResult {
                    id: "install-bridge".to_owned(),
                    label: "安装 Antigravity 只读桥接插件".to_owned(),
                    status: "failed".to_owned(),
                    detail: Some(err.clone()),
                });
                return serde_json::to_value(OnboardingApplyResult {
                    completed: false,
                    steps,
                    error: Some(err),
                })
                .map_err(|_| "接入结果序列化失败".to_owned());
            }
        };
        let home_clone = home.clone();
        let installed = tokio::task::spawn_blocking(move || {
            install_antigravity_bridge(&source_dir, &home_clone)
        })
        .await
        .map_err(|_| "桥接插件安装任务异常终止".to_owned())?;
        match installed {
            Ok(target) => steps.push(OnboardingStepResult {
                id: "install-bridge".to_owned(),
                label: "安装 Antigravity 只读桥接插件".to_owned(),
                status: "done".to_owned(),
                detail: Some(format!("已写入 {}", path_str(&target))),
            }),
            Err(err) => {
                steps.push(OnboardingStepResult {
                    id: "install-bridge".to_owned(),
                    label: "安装 Antigravity 只读桥接插件".to_owned(),
                    status: "failed".to_owned(),
                    detail: Some(err.clone()),
                });
                return serde_json::to_value(OnboardingApplyResult {
                    completed: false,
                    steps,
                    error: Some(err),
                })
                .map_err(|_| "接入结果序列化失败".to_owned());
            }
        }
    }

    // Step 3: Optional default snapshot authorization & initial refresh.
    if input.authorize_default_source {
        let home_clone = home.clone();
        let plugin_id = input.plugin_id.clone();
        let prepared_snapshot = tokio::task::spawn_blocking(move || {
            if plugin_id == ANTIGRAVITY_PLUGIN_ID {
                ensure_antigravity_snapshot(&home_clone)
            } else {
                let path = dsh_snapshot_path(&home_clone);
                match fs::symlink_metadata(&path) {
                    Ok(meta)
                        if !meta.file_type().is_symlink()
                            && meta.is_file()
                            && meta.nlink() == 1 =>
                    {
                        Ok((path, false))
                    }
                    Ok(_) => Err("DeepSeek Harness 默认快照路径存在不安全文件或符号链接".to_owned()),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(
                        "尚未找到 DeepSeek Harness 默认快照，请先在 DeepSeek Harness 中启用只读桥接".to_owned(),
                    ),
                    Err(_) => Err("无法读取 DeepSeek Harness 默认快照文件".to_owned()),
                }
            }
        })
        .await
        .map_err(|_| "默认快照检查任务异常终止".to_owned())?;

        let (snapshot_path, created_empty) = match prepared_snapshot {
            Ok(res) => res,
            Err(err) => {
                steps.push(OnboardingStepResult {
                    id: "authorize-source".to_owned(),
                    label: "授权读取默认快照文件".to_owned(),
                    status: "failed".to_owned(),
                    detail: Some(err.clone()),
                });
                return serde_json::to_value(OnboardingApplyResult {
                    completed: false,
                    steps,
                    error: Some(err),
                })
                .map_err(|_| "接入结果序列化失败".to_owned());
            }
        };

        if let Err(err) = origin
            .request(
                reqwest::Method::POST,
                "/api/domain/source-authorize",
                Some(serde_json::json!({
                    "pluginId": input.plugin_id,
                    "digest": input.digest,
                    "path": snapshot_path,
                })),
            )
            .await
        {
            steps.push(OnboardingStepResult {
                id: "authorize-source".to_owned(),
                label: "授权读取默认快照文件".to_owned(),
                status: "failed".to_owned(),
                detail: Some(err.clone()),
            });
            return serde_json::to_value(OnboardingApplyResult {
                completed: false,
                steps,
                error: Some(err),
            })
            .map_err(|_| "接入结果序列化失败".to_owned());
        }

        if let Err(err) = origin
            .request(
                reqwest::Method::POST,
                "/api/domain/source-refresh",
                Some(serde_json::json!({
                    "pluginId": input.plugin_id,
                    "digest": input.digest,
                })),
            )
            .await
        {
            steps.push(OnboardingStepResult {
                id: "authorize-source".to_owned(),
                label: "授权读取默认快照文件".to_owned(),
                status: "failed".to_owned(),
                detail: Some(err.clone()),
            });
            return serde_json::to_value(OnboardingApplyResult {
                completed: false,
                steps,
                error: Some(err),
            })
            .map_err(|_| "接入结果序列化失败".to_owned());
        }

        steps.push(OnboardingStepResult {
            id: "authorize-source".to_owned(),
            label: "授权读取默认快照文件".to_owned(),
            status: "done".to_owned(),
            detail: Some(if created_empty {
                format!(
                    "已初始化并授权 {}，等待 Antigravity 首次对话发布数据",
                    path_str(&snapshot_path)
                )
            } else {
                format!("已授权并读取 {}", path_str(&snapshot_path))
            }),
        });

        // Step 4: Optional unified display + persistent watch consent.
        if input.enable_unified_display {
            let review = match origin
                .request(
                    reqwest::Method::POST,
                    "/api/domain/consent-review",
                    Some(serde_json::json!({
                        "pluginId": input.plugin_id,
                        "digest": input.digest,
                    })),
                )
                .await
            {
                Ok(value) => value,
                Err(err) => {
                    steps.push(OnboardingStepResult {
                        id: "unified-consent".to_owned(),
                        label: "加入统一会话展示".to_owned(),
                        status: "failed".to_owned(),
                        detail: Some(err.clone()),
                    });
                    return serde_json::to_value(OnboardingApplyResult {
                        completed: false,
                        steps,
                        error: Some(err),
                    })
                    .map_err(|_| "接入结果序列化失败".to_owned());
                }
            };
            let review_ref = review["reviewRef"].as_str().unwrap_or_default().to_owned();
            let can_persist = review["canPersistWatch"].as_bool().unwrap_or(false);
            let persist_watch = input.persist_watch && can_persist;
            if let Err(err) = origin
                .request(
                    reqwest::Method::POST,
                    "/api/domain/consent",
                    Some(serde_json::json!({
                        "pluginId": input.plugin_id,
                        "digest": input.digest,
                        "enabled": true,
                        "persistMetadata": input.persist_metadata,
                        "persistWatch": persist_watch,
                        "reviewRef": review_ref,
                    })),
                )
                .await
            {
                steps.push(OnboardingStepResult {
                    id: "unified-consent".to_owned(),
                    label: "加入统一会话展示".to_owned(),
                    status: "failed".to_owned(),
                    detail: Some(err.clone()),
                });
                return serde_json::to_value(OnboardingApplyResult {
                    completed: false,
                    steps,
                    error: Some(err),
                })
                .map_err(|_| "接入结果序列化失败".to_owned());
            }
            steps.push(OnboardingStepResult {
                id: "unified-consent".to_owned(),
                label: "加入统一会话展示".to_owned(),
                status: "done".to_owned(),
                detail: Some(if persist_watch {
                    "已加入统一展示，并开启重启后自动监听".to_owned()
                } else {
                    "已加入统一展示（仅本次运行）".to_owned()
                }),
            });
        }
    }

    serde_json::to_value(OnboardingApplyResult {
        completed: true,
        steps,
        error: None,
    })
    .map_err(|_| "接入结果序列化失败".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn sample_bridge_source(dir: &Path) {
        fs::create_dir_all(dir.join("skills/worksha-observability")).unwrap();
        fs::write(
            dir.join("plugin.json"),
            r#"{"name":"worksha-readonly-bridge","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(dir.join("hooks.json"), "{}\n").unwrap();
        fs::write(dir.join("hook.mjs"), "// hook\n").unwrap();
        fs::write(dir.join("normalize.mjs"), "// normalize\n").unwrap();
        fs::write(dir.join("run-hook.sh"), "#!/bin/sh\nexit 0\n").unwrap();
        fs::write(dir.join("README.md"), "# bridge\n").unwrap();
        fs::write(
            dir.join("skills/worksha-observability/SKILL.md"),
            "# skill\n",
        )
        .unwrap();
    }

    #[test]
    fn antigravity_bridge_install_is_safe_and_refuses_unmanaged_conflicts() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("src-bridge");
        let home = tmp.path().join("home");
        fs::create_dir_all(&home).unwrap();
        sample_bridge_source(&source);

        // Fresh install succeeds with all files at expected locations.
        let installed = install_antigravity_bridge(&source, &home).unwrap();
        assert_eq!(installed, antigravity_bridge_dir(&home));
        assert!(installed.join("hooks.json").is_file());
        assert!(installed.join("run-hook.sh").is_file());
        assert_eq!(
            fs::metadata(installed.join("run-hook.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
        assert!(
            installed
                .join("skills/worksha-observability/SKILL.md")
                .is_file()
        );

        // Re-installing over managed bridge succeeds.
        install_antigravity_bridge(&source, &home).unwrap();
        let preview = preview_for_home(
            &home,
            &OnboardingInspectInput {
                kind: "antigravity".to_owned(),
                agent_id: None,
            },
        )
        .unwrap();
        assert!(preview.bridge_already_installed);
        assert!(preview.can_install_bridge);

        // Unmanaged directory with another plugin name is refused without overwriting.
        fs::write(
            installed.join("plugin.json"),
            r#"{"name":"other-user-plugin"}"#,
        )
        .unwrap();
        let err = install_antigravity_bridge(&source, &home).unwrap_err();
        assert!(err.contains("拒绝覆盖"));
        assert!(
            fs::read_to_string(installed.join("plugin.json"))
                .unwrap()
                .contains("other-user-plugin")
        );

        // Symlink target is refused.
        let home2 = tmp.path().join("home2");
        let plugins_dir = home2.join(".gemini/config/plugins");
        fs::create_dir_all(&plugins_dir).unwrap();
        symlink(tmp.path(), plugins_dir.join(ANTIGRAVITY_BRIDGE_NAME)).unwrap();
        assert!(install_antigravity_bridge(&source, &home2).is_err());
    }

    #[test]
    fn antigravity_snapshot_initializes_valid_frame_and_preserves_existing() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        fs::create_dir_all(&home).unwrap();

        let (path, created) = ensure_antigravity_snapshot(&home).unwrap();
        assert!(created);
        let meta = fs::symlink_metadata(&path).unwrap();
        assert_eq!(meta.mode() & 0o077, 0);
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["records"], 0);
        assert_eq!(lines[0]["snapshot"], lines[1]["commit"]);

        // Second call preserves existing snapshot bytes untouched.
        fs::write(&path, "custom-existing\n").unwrap();
        let (_, created_again) = ensure_antigravity_snapshot(&home).unwrap();
        assert!(!created_again);
        assert_eq!(fs::read_to_string(&path).unwrap(), "custom-existing\n");
    }

    #[test]
    fn native_and_dsh_previews_report_real_presence_honestly() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        fs::create_dir_all(home.join(".hermes/profiles/work")).unwrap();
        fs::write(home.join(".hermes/state.db"), b"db").unwrap();
        fs::write(home.join(".hermes/profiles/work/state.db"), b"db").unwrap();

        let hermes = preview_for_home(
            &home,
            &OnboardingInspectInput {
                kind: "native".to_owned(),
                agent_id: Some("hermes".to_owned()),
            },
        )
        .unwrap();
        assert!(hermes.default_source_ready);
        assert_eq!(hermes.paths[0].status, "present");
        assert_eq!(hermes.paths[1].status, "present");

        let dsh_missing = preview_for_home(
            &home,
            &OnboardingInspectInput {
                kind: "dsh".to_owned(),
                agent_id: None,
            },
        )
        .unwrap();
        assert!(!dsh_missing.can_authorize_default_source);
        assert_eq!(dsh_missing.paths[0].status, "missing");

        let external = preview_for_home(
            &home,
            &OnboardingInspectInput {
                kind: "external".to_owned(),
                agent_id: None,
            },
        )
        .unwrap();
        assert!(!external.can_authorize_default_source);
        assert!(!external.can_install_bridge);
    }
}
