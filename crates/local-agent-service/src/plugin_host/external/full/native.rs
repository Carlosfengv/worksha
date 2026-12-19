//! Only these fixed layouts can feed the signed bundled readers. Never hand a
//! directory, raw log, tool payload, or arbitrary file name to the guest.
mod records;
#[cfg(test)]
mod tests;

use super::super::{Checked, Result, fail, package};
use crate::agent_adapters::{ADAPTERS, History};
use local_agent_core::{
    plugin::{external::MAX_SOURCE, full::PackageQuery},
    providers::files,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const MAX_SESSIONS: usize = 256;
const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_DECOMPRESSED: u64 = 32 * 1024 * 1024;
const MAX_SCAN: u64 = 96 * 1024 * 1024;
const CLIENTS: [(&str, &str); 2] = [("antigravity", "app"), ("antigravity-cli", "cli")];

pub(super) fn kind(query: &PackageQuery) -> Option<History> {
    let id = super::runtime::bundled_source(&query.digest)?;
    ADAPTERS
        .iter()
        .filter_map(|a| a.history)
        .find(|h| h.package() == id && query.plugin_id == id)
}

pub(super) fn root(home: &Path, kind: History) -> Result<PathBuf> {
    let path = home.join(kind.root());
    files::checked_path(&path).checked("permission_denied")?;
    if !path.is_dir()
        || kind == History::Antigravity
            && !CLIENTS
                .iter()
                .any(|(dir, _)| path.join(dir).join("brain").is_dir())
    {
        return Err(fail("history_not_found"));
    }
    Ok(path)
}

struct Entry {
    path: PathBuf,
    client: &'static str,
    session: String,
    meta: fs::Metadata,
}

fn children(root: &Path, budget: &mut usize) -> Result<Vec<fs::DirEntry>> {
    files::checked_path(root).checked("permission_denied")?;
    let entries = match fs::read_dir(root) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(_) => return Err(fail("permission_denied")),
    };
    entries
        .map(|e| {
            *budget = budget.checked_sub(1).ok_or(fail("resource_limit"))?;
            e.checked("permission_denied")
        })
        .collect()
}

fn generation(name: &str) -> Option<(u32, bool)> {
    let plain = name.strip_suffix(".zstd").unwrap_or(name);
    let stem = plain.strip_suffix(".jsonl")?;
    let n = if stem == "session" {
        0
    } else {
        stem.strip_prefix("session.v")?.parse().ok()?
    };
    Some((n, plain != name))
}

fn entry(path: PathBuf, client: &'static str, session: String) -> Result<Option<Entry>> {
    files::checked_path(&path).checked("permission_denied")?;
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(fail("permission_denied")),
    };
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(fail("permission_denied"));
    }
    Ok(Some(Entry {
        path,
        client,
        session,
        meta,
    }))
}

fn index(root: &Path, kind: History) -> Result<Vec<Entry>> {
    let mut list = Vec::new();
    let mut budget = 32768;
    let directory = |e: &fs::DirEntry| e.file_type().is_ok_and(|t| t.is_dir());
    match kind {
        History::Dsh => {
            for project in children(root, &mut budget)?.into_iter().filter(directory) {
                for dir in children(&project.path(), &mut budget)?
                    .into_iter()
                    .filter(directory)
                {
                    let latest = children(&dir.path(), &mut budget)?
                        .into_iter()
                        .filter_map(|e| Some((generation(e.file_name().to_str()?)?, e.path())))
                        .max();
                    if let Some((_, path)) = latest
                        && let Some(file) = entry(path, "desktop", String::new())?
                    {
                        list.push(file)
                    }
                }
            }
        }
        History::Antigravity => {
            for (folder, client) in CLIENTS {
                for dir in children(&root.join(folder).join("brain"), &mut budget)?
                    .into_iter()
                    .filter(directory)
                {
                    let logs = dir.path().join(".system_generated/logs");
                    let Some(id) = dir.file_name().to_str().map(str::to_owned) else {
                        continue;
                    };
                    for file in ["transcript_full.jsonl", "transcript.jsonl"] {
                        if let Some(file) =
                            entry(logs.join(file), client, format!("{client}:{id}"))?
                        {
                            list.push(file);
                            break;
                        }
                    }
                }
            }
        }
    }
    list.sort_by(|a, b| {
        b.meta
            .modified()
            .ok()
            .cmp(&a.meta.modified().ok())
            .then(a.path.cmp(&b.path))
    });
    Ok(list)
}

pub(super) fn fingerprint(root: &Path, kind: History) -> Result<String> {
    let mut hasher = Sha256::new();
    let list = index(root, kind)?;
    hasher.update(list.len().to_le_bytes());
    for file in list.iter().take(MAX_SESSIONS) {
        let m = &file.meta;
        hasher.update(file.path.as_os_str().as_encoded_bytes());
        hasher.update([0]);
        hasher.update(m.dev().to_le_bytes());
        hasher.update(m.ino().to_le_bytes());
        hasher.update(m.len().to_le_bytes());
        hasher.update(m.mtime().to_le_bytes());
        hasher.update(m.mtime_nsec().to_le_bytes());
        hasher.update(m.ctime().to_le_bytes());
        hasher.update(m.ctime_nsec().to_le_bytes());
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn decode(mut bytes: &[u8], limit: u64) -> Result<(Vec<u8>, bool)> {
    let mut output = Vec::new();
    // DSH appends independent zstd frames. An unfinished final frame cannot
    // invalidate earlier frames, nor may its partial output enter the index.
    for _ in 0..8192 {
        if bytes.is_empty() {
            return Ok((output, false));
        }
        let Ok(size) = zstd::zstd_safe::find_frame_compressed_size(bytes) else {
            if !output.is_empty()
                && (bytes.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
                    || [0x28, 0xb5, 0x2f, 0xfd].starts_with(bytes))
            {
                return Ok((output, true));
            }
            return Err(fail("history_invalid"));
        };
        let mut decoder =
            zstd::stream::read::Decoder::with_buffer(&bytes[..size]).checked("history_invalid")?;
        decoder.window_log_max(25).checked("resource_limit")?;
        decoder
            .take(limit + 1 - output.len() as u64)
            .read_to_end(&mut output)
            .checked("history_invalid")?;
        if output.len() as u64 > limit {
            return Err(fail("resource_limit"));
        }
        bytes = &bytes[size..];
    }
    Err(fail("resource_limit"))
}

fn read(file: &Entry, budget: &mut u64) -> Result<(Vec<u8>, bool)> {
    files::checked_path(&file.path).checked("permission_denied")?;
    let data = package::read_granted_file(
        &file.path,
        MAX_FILE.min(*budget),
        file.meta.dev(),
        file.meta.ino(),
    )?;
    *budget -= data.len() as u64;
    if file.path.extension().is_some_and(|e| e == "zstd") {
        let (decoded, partial) = decode(&data, MAX_DECOMPRESSED.min(*budget))?;
        *budget -= decoded.len() as u64;
        Ok((decoded, partial))
    } else {
        Ok((data, false))
    }
}

pub(super) fn snapshot(root: &Path, kind: History, fp: &str) -> Result<Vec<u8>> {
    let list = index(root, kind)?;
    let mut partial = list.len() > MAX_SESSIONS;
    let mut budget = MAX_SCAN;
    let mut sessions = HashSet::new();
    let mut projects = HashSet::new();
    let mut rows: Vec<Value> = Vec::new();
    let mut size = 512;
    for file in list.iter().take(MAX_SESSIONS) {
        if budget == 0 {
            partial = true;
            break;
        }
        let mut batch = match read(file, &mut budget)
            .and_then(|(bytes, torn)| records::parse(kind, file, &bytes, torn))
        {
            Ok(batch) => batch,
            Err(e) if matches!(e.code, "history_invalid" | "resource_limit") => {
                partial = true;
                continue;
            }
            Err(e) => return Err(e),
        };
        if !sessions.insert(batch.id) {
            partial = true;
            continue;
        }
        if let Some((id, row)) = batch.project
            && projects.insert(id)
        {
            batch.rows.push(row)
        }
        size += serde_json::to_vec(&batch.rows)
            .checked("invalid_record")?
            .len();
        if size > MAX_SOURCE as usize || rows.len() + batch.rows.len() > 4096 {
            partial = true;
            break;
        }
        rows.extend(batch.rows);
    }
    if rows.is_empty() && !list.is_empty() {
        return Err(fail(if budget == 0 || size > MAX_SOURCE as usize {
            "resource_limit"
        } else {
            "history_invalid"
        }));
    }
    if partial {
        for row in &mut rows {
            if row["fact"]["kind"] == "session" {
                row["fact"]["value"]["partial"] = Value::Bool(true)
            }
        }
    }
    let mut head = json!({"snapshot":fp,"records":rows.len()});
    if kind == History::Antigravity {
        head["conversationPages"] = json!(1)
    }
    let mut bytes = Vec::with_capacity(size);
    for row in std::iter::once(head)
        .chain(rows)
        .chain([json!({"commit":fp})])
    {
        serde_json::to_writer(&mut bytes, &row).checked("invalid_record")?;
        bytes.push(b'\n');
    }
    if bytes.len() as u64 > MAX_SOURCE {
        return Err(fail("resource_limit"));
    }
    Ok(bytes)
}
