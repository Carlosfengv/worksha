//! Load only pinned local assets on a background worker. Hash the weight
//! files incrementally so loading the models doesn't duplicate them in RAM.
use sha2::{Digest, Sha256};
use std::{ffi::CString, io::Read, path::PathBuf};
use tokenizers::Tokenizer;

fn directory(name: &str) -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let resources = executable
        .parent()?
        .parent()?
        .join("Resources/task-memory")
        .join(name);
    #[cfg(debug_assertions)]
    if !resources.exists() {
        return Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../src-tauri/resources/task-memory")
                .join(name),
        );
    }
    Some(resources)
}

pub(super) fn load(name: &str, manifest: &str, package: &str) -> Option<(Tokenizer, CString)> {
    let dir = directory(name)?;
    let spec: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let mut tokenizer = None;
    let mut buffer = vec![0; 128 * 1024];
    for (name, hash) in spec["files"].as_object()? {
        let path = dir.join(name);
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > 600_000_000 {
            return None;
        }
        let mut file = std::fs::File::open(path).ok()?;
        let mut digest = Sha256::new();
        let mut bytes = Vec::new();
        let vocab = name == "tokenizer.json";
        loop {
            let n = file.read(&mut buffer).ok()?;
            if n == 0 {
                break;
            }
            digest.update(&buffer[..n]);
            if vocab {
                bytes.extend_from_slice(&buffer[..n]);
            }
        }
        if format!("{:x}", digest.finalize()) != hash.as_str()? {
            return None;
        }
        if vocab {
            tokenizer = Some(Tokenizer::from_bytes(bytes).ok()?);
        }
    }
    let path = CString::new(dir.join(package).as_os_str().as_encoded_bytes()).ok()?;
    Some((tokenizer?, path))
}
