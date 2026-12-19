//! Reusable Core ML output. Only called after authenticating every source file.
//! A missing or incompatible derivative must never block the original package.
use super::{Digest, Sha256, Tokenizer, files};
use std::{ffi::CString, fs, io::Read, os::unix::fs::MetadataExt, path::Path};

unsafe extern "C" {
    fn worksha_coreml_version() -> u64;
    fn worksha_coreml_compile(
        source: *const std::ffi::c_char,
        target: *const std::ffi::c_char,
    ) -> bool;
}

const MODEL: &str = "model.mlmodelc";
const SEAL: &str = "sha256";

fn path(p: &Path) -> Option<CString> {
    CString::new(p.as_os_str().as_encoded_bytes()).ok()
}

fn digest(root: &Path, manifest: &str, version: u64) -> Option<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.update(b"worksha-coreml-v1");
    hash.update(version.to_le_bytes());
    hash.update(std::env::consts::ARCH);
    hash.update(manifest);
    let mut pending = vec![root.join(MODEL)];
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut remaining = 2u64 << 30;
    let mut count = 0;
    while let Some(item) = pending.pop() {
        let meta = item.symlink_metadata().ok()?;
        let name = item.strip_prefix(root).ok()?.as_os_str().as_encoded_bytes();
        hash.update(name.len().to_le_bytes());
        hash.update(name);
        if meta.is_dir() {
            hash.update([0]);
            let mut children = Vec::new();
            for child in fs::read_dir(item).ok()? {
                count += 1;
                if count > 4096 {
                    return None;
                }
                children.push(child.ok()?.path());
            }
            children.sort_unstable();
            pending.extend(children);
        } else if meta.is_file() && meta.nlink() == 1 {
            remaining = remaining.checked_sub(meta.len())?;
            hash.update([1]);
            hash.update(meta.len().to_le_bytes());
            let mut input = fs::File::open(item).ok()?.take(meta.len());
            while input.limit() != 0 {
                let n = input.read(&mut buffer).ok()?;
                if n == 0 {
                    return None;
                }
                hash.update(&buffer[..n]);
            }
        } else {
            return None;
        }
    }
    (count > 0).then(|| hash.finalize().into())
}

fn valid(root: &Path, manifest: &str, version: u64) -> bool {
    let seal = root.join(SEAL);
    files::checked_path(&seal).is_ok()
        && seal
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == 32 && m.nlink() == 1)
        && digest(root, manifest, version).is_some_and(|h| fs::read(seal).is_ok_and(|s| s == h))
}

fn rebuild(dir: &Path, source: &CString, root: &Path, manifest: &str, version: u64) -> Option<()> {
    files::checked_path(root).ok()?;
    let stage = tempfile::Builder::new()
        .prefix(".compile-")
        .tempdir_in(dir)
        .ok()?;
    let target = path(&stage.path().join(MODEL))?;
    // SAFETY: the two paths are live for the entire synchronous compile.
    if !unsafe { worksha_coreml_compile(source.as_ptr(), target.as_ptr()) } {
        return None;
    }
    let seal = digest(stage.path(), manifest, version)?;
    fs::write(stage.path().join(SEAL), seal).ok()?;
    // Publish a complete directory. Only retire our own reserved cache slot.
    if root.exists() {
        // Never retire an unrelated directory that happens to use this name.
        for entry in fs::read_dir(root).ok()? {
            if !matches!(entry.ok()?.file_name().to_str(), Some(MODEL | SEAL)) {
                return None;
            }
        }
        let old = tempfile::tempdir_in(dir).ok()?;
        fs::rename(root, old.path().join("stale")).ok()?;
    }
    fs::rename(stage.path(), root).ok()
}

pub(super) fn open(
    dir: &Path,
    package: &str,
    manifest: &str,
    load: fn(Tokenizer, CString) -> bool,
) -> bool {
    let Some(source) = path(&dir.join(package)) else {
        return false;
    };
    let slot = dir.join("worksha-coreml");
    // SAFETY: this obtains a process-wide OS version without borrowing memory.
    let version = unsafe { worksha_coreml_version() };
    // Parsing the verified vocabulary is independent of the cached model.
    let parse = || Tokenizer::from_file(dir.join("tokenizer.json")).ok();
    let (hit, mut first) = std::thread::scope(|scope| {
        let handle = std::thread::Builder::new().spawn_scoped(scope, parse);
        let hit = valid(&slot, manifest, version);
        let tokenizer = match handle {
            Ok(thread) => thread.join().ok().flatten(),
            Err(_) => parse(),
        };
        (hit, tokenizer)
    });
    if first.is_none() {
        return false;
    }
    let mut try_load = |location| {
        first
            .take()
            .or_else(parse)
            .is_some_and(|tok| load(tok, location))
    };
    if let Some(compiled) = path(&slot.join(MODEL)) {
        if hit && try_load(compiled.clone()) {
            return true;
        }
        if rebuild(dir, &source, &slot, manifest, version).is_some() && try_load(compiled) {
            return true;
        }
    }
    try_load(source)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compiled_artifacts_are_bound_to_model_os_and_content() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let model = root.join(MODEL);
        fs::create_dir(&model).unwrap();
        let f = model.join("weights");
        fs::write(&f, b"abcd").unwrap();
        fs::write(root.join(SEAL), digest(&root, "one", 1).unwrap()).unwrap();
        assert!(valid(&root, "one", 1));
        assert!(!valid(&root, "two", 1));
        assert!(!valid(&root, "one", 2));
        fs::write(&f, b"abce").unwrap();
        assert!(!valid(&root, "one", 1));
        std::os::unix::fs::symlink(&f, model.join("alias")).unwrap();
        assert!(digest(&root, "one", 1).is_none());
    }
}
