//! Controlled, backend-computed onboarding prechecks and guided setup for known agents.
//! Renderer code never supplies arbitrary filesystem paths; every target path is resolved
//! and validated strictly by Rust from the local home directory and bundled manifests.
use crate::backend::Backend;
use local_agent_core::plugin::full;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const ANTIGRAVITY_PLUGIN_ID: &str = "net.worksha.antigravity.source";
const DSH_PLUGIN_ID: &str = "net.worksha.dsh-desktop";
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

pub(super) fn resolve_home() -> Result<PathBuf, String> {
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

fn dsh_snapshot_path(home: &Path) -> PathBuf {
    home.join(".local")
        .join("share")
        .join("local-agent")
        .join("dsh-desktop")
        .join("facts.jsonl")
}

fn preview_for_home(
    home: &Path,
    input: &OnboardingInspectInput,
) -> Result<OnboardingPreview, String> {
    match input.kind.as_str() {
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
                "尚未检测到快照。如需使用快照，请在 DeepSeek Harness 中启用只读桥接后重新检测",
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
    backend: tauri::State<'_, Backend>,
    input: OnboardingInspectInput,
) -> Result<serde_json::Value, String> {
    if input.kind == "antigravity" {
        return backend
            .request(
                reqwest::Method::POST,
                "/api/agents/antigravity/bridge",
                Some(serde_json::json!({"action":"inspect"})),
            )
            .await;
    }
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
        let installed = origin
            .request(
                reqwest::Method::POST,
                "/api/agents/antigravity/bridge",
                Some(serde_json::json!({"action":"install","digest":input.digest})),
            )
            .await
            .and_then(|v| {
                serde_json::from_value::<PathBuf>(v).map_err(|_| "桥接安装结果无效".to_owned())
            });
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
        let prepared_snapshot = if input.plugin_id == ANTIGRAVITY_PLUGIN_ID {
            origin
                .request(
                    reqwest::Method::POST,
                    "/api/agents/antigravity/bridge",
                    Some(serde_json::json!({"action":"initializeSnapshot","digest":input.digest})),
                )
                .await
                .and_then(|v| {
                    serde_json::from_value::<(PathBuf, bool)>(v)
                        .map_err(|_| "快照初始化结果无效".to_owned())
                })
        } else {
            tokio::task::spawn_blocking(move || {
                let path = dsh_snapshot_path(&home);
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
            }).await.map_err(|_| "默认快照检查任务异常终止".to_owned())?
        };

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
