//! Install only verified program files. Never run installer or npm lifecycle scripts.
mod packages;
#[cfg(test)]
mod tests;
use super::{
    files,
    maintenance::Job,
    managed::{self, Installed, Result},
    releases::{self, Artifact, MAX_BINARY},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256, Sha512};
use std::{
    fs,
    io::Read,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const STORAGE: &str = "无法写入受管目录，请检查权限及可用空间";
const CORRUPT: &str = "文件大小或摘要校验失败，未切换版本";
const ARCHIVE: &str = "平台包未包含可验证的目标程序";

/// Only called for the fixed standalone agy path. Do not expose credentials
/// or run an unverified executable discovered during a directory scan.
pub(super) fn google_cli_version(path: &Path) -> Option<semver::Version> {
    use std::os::unix::fs::MetadataExt;

    let identity = || {
        files::checked_path(path).ok()?;
        let file = path.symlink_metadata().ok()?;
        file.is_file()
            .then(|| (file.dev(), file.ino(), file.ctime(), file.ctime_nsec()))
    };
    let expected = identity()?;
    packages::verify_signature(path, "antigravity").ok()?;
    let home = tempfile::tempdir().ok()?;
    if identity()? != expected {
        return None;
    }
    let text = crate::providers::process::isolated_version(path, home.path())?;
    (identity()? == expected).then(|| super::super::parse(&text))?
}

fn valid_sri(digest: Sha512, expected: &str) -> bool {
    format!("sha512-{}", STANDARD.encode(digest.finalize())) == expected
}

async fn download(info: &Artifact, archive: &Path, job: &Job) -> Result<()> {
    let mut response = releases::client()?
        .get(&info.url)
        .timeout(Duration::from_secs(240))
        .send()
        .await
        .map_err(|_| releases::NETWORK)?;
    if response.status() != reqwest::StatusCode::OK
        || response.content_length().is_some_and(|s| s > MAX_BINARY)
    {
        return Err("无法下载目标平台包或文件过大");
    }
    let mut file = tokio::fs::File::create_new(archive)
        .await
        .map_err(|_| STORAGE)?;
    let mut digest = Sha512::new();
    let mut sha256 = Sha256::new();
    let uses_sha256 = info.integrity.starts_with("sha256-");
    let mut total = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(|_| releases::NETWORK)? {
        total += chunk.len() as u64;
        if total > MAX_BINARY {
            return Err(CORRUPT);
        }
        job.downloaded(total);
        if uses_sha256 {
            sha256.update(&chunk);
        } else {
            digest.update(&chunk);
        }
        file.write_all(&chunk).await.map_err(|_| STORAGE)?;
    }
    file.flush().await.map_err(|_| STORAGE)?;
    let valid = if uses_sha256 {
        format!("sha256-{}", STANDARD.encode(sha256.finalize())) == info.integrity
    } else {
        valid_sri(digest, &info.integrity)
    };
    if total == 0 || !valid {
        return Err(CORRUPT);
    }
    Ok(())
}

async fn unpack(agent: &str, archive: &Path, output: &Path, limit: u64) -> Result<()> {
    let member = match agent {
        "claude" => "package/claude",
        "opencode" => "package/bin/opencode",
        "antigravity" => "antigravity",
        _ => return Err(ARCHIVE),
    };
    let mut child = tokio::process::Command::new("/usr/bin/tar")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .current_dir("/")
        .arg("-xOzf")
        .arg(archive)
        .arg(member)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| ARCHIVE)?;
    let mut out = child.stdout.take().ok_or(ARCHIVE)?.take(limit + 1);
    let mut file = tokio::fs::File::create_new(output)
        .await
        .map_err(|_| STORAGE)?;
    let count = tokio::io::copy(&mut out, &mut file)
        .await
        .map_err(|_| STORAGE)?;
    if count == 0 || count > limit || !child.wait().await.map_err(|_| ARCHIVE)?.success() {
        return Err(ARCHIVE);
    }
    file.flush().await.map_err(|_| STORAGE)?;
    file.sync_all().await.map_err(|_| STORAGE)?;
    Ok(())
}

fn checksum(path: &Path) -> Result<String> {
    files::checked_path(path).map_err(|_| CORRUPT)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| CORRUPT)?;
    let m = file.metadata().map_err(|_| CORRUPT)?;
    if !m.is_file() || m.len() > MAX_BINARY || m.len() == 0 {
        return Err(CORRUPT);
    }
    let mut reader = file.take(MAX_BINARY + 1);
    let mut sha = Sha256::new();
    let count = std::io::copy(&mut reader, &mut sha).map_err(|_| CORRUPT)?;
    if count != m.len() {
        return Err(CORRUPT);
    }
    Ok(format!("{:x}", sha.finalize()))
}

pub(super) fn validate(root: &Path, agent: &str, copy: &Installed) -> Result<()> {
    let path = copy.path(root, agent)?;
    if packages::digest(&path, agent, &copy.version)? != copy.sha256
        || managed::stamp(&managed::executable_path(&path, agent), &copy.sha256)? != copy.id
    {
        return Err(CORRUPT);
    }
    Ok(())
}

pub(super) struct Staged {
    _temp: tempfile::TempDir,
    binary: PathBuf,
    sha: String,
}
pub(super) async fn stage(
    root: &Path,
    agent: &'static str,
    info: &Artifact,
    job: &Job,
) -> Result<Staged> {
    if releases::resolve(agent, &info.version).await? != *info {
        return Err("发布信息已变化，请重新预览");
    }
    let temp = tempfile::Builder::new()
        .prefix(".download-")
        .tempdir_in(root)
        .map_err(|_| STORAGE)?;
    let archive = temp.path().join("release.tgz");
    job.phase(if agent == "dsh" {
        "正在下载并校验 SHA-256"
    } else {
        "正在下载并校验 SHA-512"
    })?;
    download(info, &archive, job).await?;
    job.phase("正在解包并核对程序版本")?;
    let version = info.version.clone();
    let limit = info.size.unwrap_or(MAX_BINARY);
    let binary = temp.path().join(managed::entry(agent));
    if matches!(agent, "codex" | "dsh") {
        return crate::blocking::run(move || {
            if agent == "codex" {
                packages::unpack_codex(&archive, &temp.path().join("runtime"), limit)?;
            } else {
                packages::unpack_dsh(&archive, &binary)?;
            }
            let sha = packages::digest(&binary, agent, &version)?;
            managed::stamp(&managed::executable_path(&binary, agent), &sha)?;
            Ok(Staged {
                _temp: temp,
                binary,
                sha,
            })
        })
        .await
        .map_err(|_| ARCHIVE)?;
    }
    tokio::time::timeout(
        Duration::from_secs(90),
        unpack(agent, &archive, &binary, limit),
    )
    .await
    .map_err(|_| ARCHIVE)??;
    // The probe owns its temporary home even if the caller cancels while it runs.
    crate::blocking::run(move || {
        if agent == "antigravity" {
            packages::verify_signature(&binary, agent)?;
        }
        verify_program(temp, binary, &version)
    })
    .await
    .map_err(|_| "无法完成程序复核")?
}

fn verify_program(temp: tempfile::TempDir, binary: PathBuf, version: &str) -> Result<Staged> {
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o500)).map_err(|_| STORAGE)?;
    let sha = checksum(&binary)?;
    let home = temp.path().join("home");
    files::private_dir(&home).map_err(|_| STORAGE)?;
    let found = crate::providers::process::isolated_version(&binary, &home)
        .and_then(|v| super::super::parse(&v))
        .map(|v| v.to_string());
    if found.as_deref() != Some(version) {
        return Err("程序无法启动或版本与目标不一致，未切换版本");
    }
    Ok(Staged {
        _temp: temp,
        binary,
        sha,
    })
}

#[cfg(target_os = "macos")]
fn publish_directory(source: &Path, dest: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes()).map_err(|_| STORAGE)?;
    let dest = CString::new(dest.as_os_str().as_bytes()).map_err(|_| STORAGE)?;
    // SAFETY: both owned, nul-terminated path buffers live through renamex_np.
    // RENAME_EXCL ensures a concurrent install is never replaced.
    if unsafe { libc::renamex_np(source.as_ptr(), dest.as_ptr(), libc::RENAME_EXCL) } != 0
        && std::io::Error::last_os_error().kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(STORAGE);
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn publish_directory(_: &Path, _: &Path) -> Result<()> {
    Err(STORAGE)
}

impl Staged {
    pub fn publish(self, root: &Path, agent: &str, info: &Artifact) -> Result<Installed> {
        let target = managed::target(root, agent, &info.version)?;
        let destination = if agent == "codex" {
            target.ancestors().nth(2).ok_or(STORAGE)?
        } else {
            &target
        };
        files::private_dir(destination.parent().ok_or(STORAGE)?).map_err(|_| STORAGE)?;
        // An interrupted publication may be adopted only after a fresh validation below.
        if matches!(agent, "codex" | "dsh") {
            let source = if agent == "codex" {
                self._temp.path().join("runtime")
            } else {
                self.binary
            };
            publish_directory(&source, destination)?;
        } else {
            match fs::hard_link(&self.binary, &target) {
                Ok(()) => fs::remove_file(&self.binary).map_err(|_| STORAGE)?,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(_) => return Err(STORAGE),
            }
        }
        let copy = Installed {
            version: info.version.clone(),
            integrity: info.integrity.clone(),
            id: managed::stamp(&managed::executable_path(&target, agent), &self.sha)?,
            sha256: self.sha,
        };
        validate(root, agent, &copy)?;
        Ok(copy)
    }
}
