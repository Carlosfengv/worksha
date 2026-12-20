//! The service owns the install destination and the exact, compile-time payload.
use serde::Serialize;
use std::{
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

macro_rules! bridge_files {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../sdk/plugins/examples/antigravity/bridge/", $name)).as_slice())),*]
    }
}
const ANTIGRAVITY_BRIDGE_NAME: &str = "worksha-readonly-bridge";
const ANTIGRAVITY_BRIDGE_FILES: &[(&str, &[u8])] = bridge_files![
    "hooks.json",
    "hook.mjs",
    "normalize.mjs",
    "run-hook.sh",
    "README.md",
    "skills/worksha-observability/SKILL.md",
    // Publish the manifest only once all files for this version are in place.
    "plugin.json",
];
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

fn path_str(path: &Path) -> String {
    path.to_string_lossy().into_owned()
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

pub(super) fn antigravity_snapshot_path(home: &Path) -> PathBuf {
    home.join(".local")
        .join("share")
        .join("local-agent")
        .join("antigravity")
        .join("facts.jsonl")
}

fn antigravity_node_check(home: &Path) -> OnboardingPathCheck {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(
            std::env::split_paths(&path)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("node")),
        );
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/node"));
    candidates.push(PathBuf::from("/usr/local/bin/node"));
    if let Ok(entries) = fs::read_dir(home.join(".nvm/versions/node")) {
        candidates.extend(entries.flatten().map(|entry| entry.path().join("bin/node")));
    }
    candidates.push(home.join(".volta/bin/node"));
    candidates.push(home.join(".fnm/current/bin/node"));
    let found = candidates
        .into_iter()
        .find(|p| fs::metadata(p).is_ok_and(|stat| stat.is_file() && stat.mode() & 0o111 != 0));
    OnboardingPathCheck {
        id: "antigravity-node".into(),
        label: "桥接运行环境".into(),
        path: found
            .as_deref()
            .map(path_str)
            .unwrap_or_else(|| "Node.js".into()),
        kind: "runtime".into(),
        status: if found.is_some() {
            "present"
        } else {
            "missing"
        }
        .into(),
        detail: Some(
            if found.is_some() {
                "已发现可执行文件，实际运行以收到快照为准。"
            } else {
                "未找到 Node.js，桥接可能无法生成快照。请检查 Antigravity 运行环境。"
            }
            .into(),
        ),
    }
}

fn bundled_bridge_version() -> String {
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../sdk/plugins/examples/antigravity/bridge/plugin.json"
    ))
    .expect("bundled Antigravity plugin.json");
    manifest["version"]
        .as_str()
        .expect("bundled bridge version")
        .to_owned()
}

// Only display a version number, never arbitrary text from a local manifest.
fn bridge_version(value: &str) -> Option<[u32; 3]> {
    let mut parts = value.split('.');
    let mut version = [0; 3];
    for part in &mut version {
        let s = parts.next()?;
        if !s.bytes().all(|c| c.is_ascii_digit()) || s.len() > 10 {
            return None;
        }
        *part = s.parse().ok()?;
    }
    parts.next().is_none().then_some(version)
}

fn managed_bridge_version(dir: &Path) -> Result<Option<String>, String> {
    let manifest_path = dir.join("plugin.json");
    let meta = match fs::symlink_metadata(&manifest_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法核对已有插件目录中的 plugin.json".to_owned()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 64 * 1024 {
        return Ok(None);
    }
    let bytes = fs::read(&manifest_path).map_err(|_| "无法读取已有 plugin.json".to_owned())?;
    let parsed: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "已有 plugin.json 格式无效".to_owned())?;
    if parsed["name"].as_str() != Some(ANTIGRAVITY_BRIDGE_NAME) {
        return Ok(None);
    }
    let version = parsed["version"]
        .as_str()
        .ok_or("无法核对已有桥接版本，已拒绝覆盖")?;
    let installed = bridge_version(version).ok_or("无法核对已有桥接版本，已拒绝覆盖")?;
    let bundled = bundled_bridge_version();
    if installed > bridge_version(&bundled).ok_or("无法核对随附桥接版本")? {
        return Err(format!(
            "本机桥接 {version} 高于随附版本 {bundled}，已拒绝降级"
        ));
    }
    Ok(Some(version.to_owned()))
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
            Some(format!(
                "尚未安装，可勾选安装随附的只读桥接插件 {}",
                bundled_bridge_version()
            )),
        ),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => (
            "unmanaged_conflict",
            Some("目标路径为符号链接或非目录，已拒绝覆盖".to_owned()),
        ),
        Ok(_) => match managed_bridge_version(&target) {
            Ok(Some(installed)) => {
                let bundled = bundled_bridge_version();
                let detail = if installed == bundled {
                    format!("本机桥接 {installed} 与随附版本一致。请通过新对话确认快照是否更新。")
                } else {
                    format!(
                        "本机桥接 {installed}，随附版本 {bundled}。请确认同步后再发起新对话，核对模型调用数和用量。"
                    )
                };
                ("present", Some(detail))
            }
            Ok(None) => (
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

pub(super) fn inspect(home: &Path) -> OnboardingPreview {
    let surfaces = [
        (
            "app",
            "Antigravity App",
            home.join(".gemini").join("antigravity"),
        ),
        (
            "cli",
            "Antigravity CLI",
            home.join(".gemini").join("antigravity-cli"),
        ),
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
    let (snapshot_status, mut snapshot_detail) = check_regular_file_status(
        &snapshot_path,
        "已发现快照文件，可直接授权读取",
        "尚未生成，勾选快照授权后才会创建受保护的空快照（0600）",
    );
    if snapshot_status == "present"
        && let Ok(meta) = fs::symlink_metadata(&snapshot_path)
    {
        if meta.len() <= 128 {
            snapshot_detail = Some("可能仍是初始化快照，等待首次对话发布数据。".into());
        } else if let Some(age) = meta.modified().ok().and_then(|t| t.elapsed().ok()) {
            let hint = if age.as_secs() > 900 {
                "可能已过期，请确认桥接仍在运行。"
            } else {
                "实际内容和覆盖范围以授权后的读取结果为准。"
            };
            let minutes = age.as_secs() / 60;
            snapshot_detail = Some(format!("文件最后更新于 {minutes} 分钟前。{hint}"));
        }
    }
    let can_install_bridge = matches!(bridge_status, "missing" | "present");
    let can_authorize_default_source = matches!(snapshot_status, "missing" | "present");
    OnboardingPreview {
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
                    antigravity_node_check(home),
                ],
                can_install_bridge,
                bridge_already_installed: bridge_status == "present",
                can_authorize_default_source,
                default_source_ready: snapshot_status == "present",
                can_persist_watch: true,
                notes: vec![
                    "全局桥接覆盖所有工作区，默认导出最近 64 个会话的用户与助手正文，按需分页读取。快照上限为 8 MiB、4096 条事实。撤销 Worksha 读取授权后，仍需在 Antigravity 停用桥接才能停止导出。".to_owned(),
                    "桥接需本机 Node.js。不会修改 Antigravity 配置、凭据或工具审批规则。".to_owned(),
                    "使用桥接快照时，在 Antigravity 发起新对话后才会自动更新。".to_owned(),
                ],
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

pub(super) fn install(home: &Path) -> Result<PathBuf, String> {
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
            if managed_bridge_version(&target)?.is_none() {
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

    // Validate all targets before replacing any file. Publish the manifest last.
    for &(relative, _) in ANTIGRAVITY_BRIDGE_FILES {
        let dst = target.join(relative);
        if let Ok(meta) = fs::symlink_metadata(&dst)
            && (meta.file_type().is_symlink() || !meta.is_file())
        {
            return Err(format!(
                "目标文件 {relative} 为符号链接或非普通文件，已拒绝覆盖"
            ));
        }
    }
    for &(relative, bytes) in ANTIGRAVITY_BRIDGE_FILES {
        let dst = target.join(relative);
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
        if out.write_all(bytes).and_then(|()| out.sync_all()).is_err() {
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

pub(super) fn ensure_antigravity_snapshot(home: &Path) -> Result<(PathBuf, bool), String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn antigravity_bridge_install_is_safe_and_refuses_unmanaged_conflicts() {
        let tmp = tempfile::tempdir().unwrap();

        let home = tmp.path().join("home");
        fs::create_dir_all(&home).unwrap();

        // Fresh install succeeds with all files at expected locations.
        let installed = install(&home).unwrap();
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

        fs::write(
            installed.join("plugin.json"),
            r#"{"name":"worksha-readonly-bridge","version":"1.0.0"}"#,
        )
        .unwrap();
        let preview = inspect(&home);
        assert!(preview.bridge_already_installed);
        assert!(preview.can_install_bridge);
        assert_eq!(
            preview
                .detected_surfaces
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["app", "cli"]
        );
        let detail = preview
            .paths
            .iter()
            .find(|p| p.id == "antigravity-bridge")
            .unwrap()
            .detail
            .as_deref()
            .unwrap();
        assert!(detail.contains("1.0.0") && detail.contains(&bundled_bridge_version()));
        assert!(detail.contains("同步"));

        let manifest = installed.join("plugin.json");
        let write_version = |v: &str| {
            fs::write(
                &manifest,
                serde_json::json!({"name":ANTIGRAVITY_BRIDGE_NAME,"version":v}).to_string(),
            )
            .unwrap();
        };
        install(&home).unwrap();
        assert_eq!(
            managed_bridge_version(&installed).unwrap().unwrap(),
            bundled_bridge_version()
        );
        assert_eq!(
            fs::read(installed.join("hook.mjs")).unwrap(),
            ANTIGRAVITY_BRIDGE_FILES[1].1
        );
        install(&home).unwrap();
        assert!(
            inspect_antigravity_bridge(&home)
                .1
                .unwrap()
                .contains("版本一致")
        );
        for version in ["99.0.0", "untrusted text", "1.2.0.1"] {
            write_version(version);
            let (status, message) = inspect_antigravity_bridge(&home);
            assert_eq!(status, "unmanaged_conflict");
            assert!(!message.unwrap().contains("untrusted text"));
            assert!(install(&home).is_err());
            assert!(fs::read_to_string(&manifest).unwrap().contains(version));
        }

        // Unmanaged directory with another plugin name is refused without overwriting.
        fs::write(
            installed.join("plugin.json"),
            r#"{"name":"other-user-plugin"}"#,
        )
        .unwrap();
        let err = install(&home).unwrap_err();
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
        assert!(install(&home2).is_err());
    }

    #[test]
    fn a_link_late_in_the_payload_cannot_partially_replace_a_managed_bridge() {
        let tmp = tempfile::tempdir().unwrap();
        let target = install(tmp.path()).unwrap();
        fs::write(target.join("hook.mjs"), b"old").unwrap();
        let file = target.join("skills/worksha-observability/SKILL.md");
        fs::rename(&file, target.join("original")).unwrap();
        symlink(target.join("original"), &file).unwrap();
        assert!(install(tmp.path()).is_err());
        assert_eq!(fs::read(target.join("hook.mjs")).unwrap(), b"old");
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
}
