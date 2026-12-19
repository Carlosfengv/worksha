//! Multi-file packages are staged below a fresh private directory. No archive
//! path is followed through a link and a package cannot replace another one.
#[cfg(test)]
mod tests;
use super::{ARCHIVE, CORRUPT, Result, STORAGE, checksum, files, managed, releases};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink},
    path::{Component, Path},
};

const MAX_APP: u64 = 2 * 1024 * 1024 * 1024;
const TRIPLE: &str = if cfg!(target_arch = "aarch64") {
    "aarch64-apple-darwin"
} else {
    "x86_64-apple-darwin"
};

fn clean(name: &Path) -> bool {
    !name.as_os_str().is_empty()
        && name.as_os_str().len() <= 1024
        && name.components().all(|c| matches!(c, Component::Normal(_)))
        && name.components().count() <= 64
}

fn write_member(path: &Path, size: u64, executable: bool, reader: impl Read) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or(ARCHIVE)?).map_err(|_| STORAGE)?;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(if executable { 0o500 } else { 0o400 })
        .open(path)
        .map_err(|_| STORAGE)?;
    let actual = std::io::copy(&mut reader.take(size + 1), &mut file).map_err(|_| ARCHIVE)?;
    if actual != size {
        return Err(ARCHIVE);
    }
    file.flush().map_err(|_| STORAGE)
}

pub(super) fn unpack_codex(archive: &Path, runtime: &Path, limit: u64) -> Result<()> {
    let file = fs::File::open(archive).map_err(|_| STORAGE)?;
    let gz = flate2::read::GzDecoder::new(file);
    let mut tar = tar::Archive::new(gz.take(limit + 4 * 1024 * 1024));
    let prefix = Path::new("package/vendor").join(TRIPLE);
    let mut remaining = limit;
    for (index, entry) in tar.entries().map_err(|_| ARCHIVE)?.enumerate() {
        let entry = entry.map_err(|_| ARCHIVE)?;
        let path = entry.path().map_err(|_| ARCHIVE)?.into_owned();
        if index >= 1024 || !clean(&path) || !entry.header().entry_type().is_file() {
            return Err(ARCHIVE);
        }
        let size = entry.size();
        remaining = remaining.checked_sub(size).ok_or(ARCHIVE)?;
        if let Ok(relative) = path.strip_prefix(&prefix) {
            if !clean(relative) {
                return Err(ARCHIVE);
            }
            let execute = entry.header().mode().map_err(|_| ARCHIVE)? & 0o111 != 0;
            write_member(&runtime.join(relative), size, execute, entry)?;
        } else if !matches!(
            path.to_str(),
            Some("package/package.json" | "package/README.md" | "package/LICENSE")
        ) {
            return Err(ARCHIVE);
        }
    }
    Ok(())
}

fn codex_tree(
    root: &Path,
    dir: &Path,
    hasher: &mut Sha256,
    remaining: &mut u64,
    count: &mut usize,
) -> Result<()> {
    let entries = fs::read_dir(dir).map_err(|_| CORRUPT)?;
    let mut paths = entries
        .take(1025)
        .map(|e| e.map(|e| e.path()).map_err(|_| CORRUPT))
        .collect::<Result<Vec<_>>>()?;
    paths.sort_unstable();
    for path in paths {
        *count = count.checked_sub(1).ok_or(CORRUPT)?;
        let relative = path.strip_prefix(root).map_err(|_| CORRUPT)?;
        if !clean(relative) {
            return Err(CORRUPT);
        }
        let m = fs::symlink_metadata(&path).map_err(|_| CORRUPT)?;
        if m.is_dir() {
            codex_tree(root, &path, hasher, remaining, count)?;
        } else {
            if !m.is_file() {
                return Err(CORRUPT);
            }
            *remaining = remaining.checked_sub(m.len()).ok_or(CORRUPT)?;
            hasher.update(relative.as_os_str().as_encoded_bytes());
            hasher.update([0]);
            hasher.update(m.permissions().mode().to_le_bytes());
            hasher.update(checksum(&path)?);
        }
    }
    Ok(())
}

fn codex_digest(binary: &Path, version: &str) -> Result<String> {
    let runtime = binary.parent().and_then(Path::parent).ok_or(CORRUPT)?;
    let manifest = runtime.join("codex-package.json");
    files::checked_path(&manifest).map_err(|_| CORRUPT)?;
    let data = super::super::metadata_bytes(&manifest).ok_or(CORRUPT)?;
    let doc: serde_json::Value = serde_json::from_slice(&data).map_err(|_| CORRUPT)?;
    if doc["layoutVersion"] != 1
        || doc["version"] != version
        || doc["target"] != TRIPLE
        || doc["variant"] != "codex"
        || doc["entrypoint"] != "bin/codex"
        || doc["pathDir"] != "codex-path"
        || doc["resourcesDir"] != "codex-resources"
        || ["bin/codex", "codex-path/rg"].iter().any(|file| {
            !runtime
                .join(file)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o100 != 0)
        })
        || !runtime.join("codex-resources").is_dir()
    {
        return Err("Codex 平台包清单、架构或运行资源不匹配，未启用");
    }
    let mut hasher = Sha256::new();
    let mut remaining = releases::MAX_BINARY;
    let mut count = 2048;
    codex_tree(runtime, runtime, &mut hasher, &mut remaining, &mut count)?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn local_link(relative: &Path, target: &Path) -> bool {
    if target.as_os_str().is_empty() {
        return false;
    }
    let mut depth = relative.components().count().saturating_sub(1);
    for part in target.components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::ParentDir if depth > 0 => depth -= 1,
            Component::CurDir => (),
            _ => return false,
        }
    }
    true
}

pub(super) fn unpack_dsh(archive: &Path, app: &Path) -> Result<()> {
    let mut zip =
        zip::ZipArchive::new(fs::File::open(archive).map_err(|_| STORAGE)?).map_err(|_| ARCHIVE)?;
    if zip.len() > 35_000 {
        return Err(ARCHIVE);
    }
    let mut links = vec![];
    let mut remaining = MAX_APP;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|_| ARCHIVE)?;
        let name = entry.name().map_err(|_| ARCHIVE)?.into_owned();
        let path = Path::new(&name);
        if !clean(path) {
            return Err(ARCHIVE);
        }
        let relative = path
            .strip_prefix(managed::entry("dsh"))
            .map_err(|_| ARCHIVE)?;
        let output = app.join(relative);
        let mode = entry.unix_mode().unwrap_or_default();
        let size = entry.size();
        remaining = remaining.checked_sub(size).ok_or(ARCHIVE)?;
        if entry.is_dir() {
            fs::create_dir_all(output).map_err(|_| STORAGE)?;
        } else if mode & 0o170000 == 0o120000 {
            let mut target = String::new();
            entry
                .take(1025)
                .read_to_string(&mut target)
                .map_err(|_| ARCHIVE)?;
            if target.len() > 1024 || !local_link(relative, Path::new(&target)) {
                return Err(ARCHIVE);
            }
            links.push((output, target));
        } else if matches!(mode & 0o170000, 0 | 0o100000) {
            write_member(&output, size, mode & 0o111 != 0, entry)?;
        } else {
            return Err(ARCHIVE);
        }
    }
    // Links are created last, so no file can be written through one of them.
    for (link, target) in &links {
        symlink(target, link).map_err(|_| ARCHIVE)?;
    }
    for (link, _) in links {
        if !link.canonicalize().is_ok_and(|p| p.starts_with(app)) {
            return Err(ARCHIVE);
        }
    }
    Ok(())
}

pub(super) fn verify_signature(path: &Path, agent: &str) -> Result<()> {
    let requirement = match agent {
        "antigravity" => {
            r#"-R=anchor apple generic and identifier "cli" and certificate leaf[subject.OU] = "EQHXZ8M8AV""#
        }
        "dsh" => {
            r#"-R=anchor apple generic and identifier "com.deepseek.dsh" and certificate leaf[subject.OU] = "NAN929V4UM""#
        }
        _ => return Err(ARCHIVE),
    };
    if !crate::providers::process::signed_package(path, requirement) {
        return Err("无法核验发行方的 macOS 代码签名，未启用");
    }
    Ok(())
}

pub(super) fn digest(path: &Path, agent: &str, version: &str) -> Result<String> {
    match agent {
        "codex" => codex_digest(path, version),
        "dsh" => {
            if super::super::bundle_version(path)
                .map(|v| v.to_string())
                .as_deref()
                != Some(version)
            {
                return Err("DeepSeek Harness 的应用版本与发布信息不一致");
            }
            verify_signature(path, agent)?;
            checksum(&managed::executable_path(path, agent))
        }
        "antigravity" => {
            verify_signature(path, agent)?;
            checksum(path)
        }
        _ => checksum(path),
    }
}
