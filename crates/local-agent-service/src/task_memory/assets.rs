//! Download pinned files into the service's private data directory. Only a
//! complete, verified set is passed to Core ML. Completed files survive retries.
use super::{Models, bge, e5, models::Status};
use local_agent_core::providers::files;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path, time::Duration};
use tokenizers::Tokenizer;
use tokio::io::{AsyncWriteExt, BufWriter};

mod compiled;
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, &'static str>;
const STORAGE: &str = "无法保存模型，请检查数据目录权限和可用空间。";
const NETWORK: &str = "无法从 Hugging Face 下载模型，请检查网络连接。";
const INVALID: &str = "模型文件校验失败，未使用该文件。";
const LOAD: &str = "本机无法加载模型，请检查系统版本和可用空间。";

#[derive(Deserialize)]
struct Manifest {
    model: String,
    tokenizer: Option<String>,
    files: BTreeMap<String, String>,
    bytes: u64,
}

impl Manifest {
    fn url(&self, name: &str) -> String {
        let repo = if name == "tokenizer.json" {
            self.tokenizer.as_ref().unwrap_or(&self.model)
        } else {
            &self.model
        };
        format!("https://huggingface.co/{repo}/{name}")
    }
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .https_only(true)
        .referer(false)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(1800))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() < 8
                && url.scheme() == "https"
                && url.host_str().is_some_and(|h| {
                    h == "huggingface.co" || h.ends_with(".huggingface.co") || h.ends_with(".hf.co")
                })
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| NETWORK)
}

async fn cached(path: &Path, expected: &str, limit: u64) -> Result<Option<u64>> {
    files::checked_path(path).map_err(|_| STORAGE)?;
    let meta = match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(STORAGE),
    };
    if meta.len() > limit {
        return Ok(None);
    }
    // One job per file. Avoid dispatching thousands of blocking reads and
    // copying the weights back onto the async executor to hash them.
    let path = path.to_owned();
    let (size, digest) = tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut file = std::fs::File::open(path)?.take(limit.saturating_add(1));
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1024 * 1024];
        let mut size = 0;
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                return std::io::Result::Ok((size, format!("{:x}", hash.finalize())));
            }
            size += n as u64;
            hash.update(&buffer[..n]);
        }
    })
    .await
    .map_err(|_| STORAGE)?
    .map_err(|_| STORAGE)?;
    Ok((size <= limit && digest == expected).then_some(size))
}

async fn save(
    mut response: reqwest::Response,
    path: &Path,
    expected: &str,
    limit: u64,
    progress: impl Fn(u64),
) -> Result<u64> {
    if response.status() != reqwest::StatusCode::OK {
        return Err(NETWORK);
    }
    if response.content_length().is_some_and(|size| size > limit) {
        return Err(INVALID);
    }
    let parent = path.parent().ok_or(STORAGE)?;
    files::private_dir(parent).map_err(|_| STORAGE)?;
    let temp = tempfile::NamedTempFile::new_in(parent).map_err(|_| STORAGE)?;
    let (file, staging) = temp.into_parts();
    let mut output = BufWriter::with_capacity(256 * 1024, tokio::fs::File::from_std(file));
    let mut hash = Sha256::new();
    let mut size = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
        size += chunk.len() as u64;
        if size > limit {
            return Err(INVALID);
        }
        hash.update(&chunk);
        output.write_all(&chunk).await.map_err(|_| STORAGE)?;
        progress(size);
    }
    if format!("{:x}", hash.finalize()) != expected {
        return Err(INVALID);
    }
    output.flush().await.map_err(|_| STORAGE)?;
    output.get_ref().sync_all().await.map_err(|_| STORAGE)?;
    staging.persist(path).map_err(|_| STORAGE)?;
    Ok(size)
}

pub(super) async fn prepare(
    root: &Path,
    model: &'static str,
    worker: &Models,
    load_local: bool,
) -> Result<()> {
    let (manifest, package) = match model {
        "E5" => (include_str!("e5.json"), "e5-small.mlpackage"),
        "BGE" => (include_str!("bge.json"), "model.mlpackage"),
        _ => return Err(INVALID),
    };
    let spec: Manifest = serde_json::from_str(manifest).map_err(|_| INVALID)?;
    let dir = root.join(model.to_ascii_lowercase());
    files::private_dir(root).map_err(|_| STORAGE)?;
    let mut completed = 0;
    let mut client = None;
    for (name, digest) in &spec.files {
        let path = dir.join(name);
        let remaining = spec.bytes - completed;
        if let Some(bytes) = cached(&path, digest, remaining).await? {
            completed += bytes;
            continue;
        }
        // A search may wake local inference, never a network download.
        if load_local {
            return Err(INVALID);
        }
        #[cfg(debug_assertions)]
        if std::env::var_os("LOCAL_AGENT_TEST_MEMORY_VAULT").is_some() {
            return Err(NETWORK);
        }
        let progress = |bytes| {
            worker.update(Status::Downloading {
                model,
                bytes: completed + bytes,
                total: spec.bytes,
            })
        };
        progress(0);
        let http = match &client {
            Some(http) => http,
            None => client.insert(self::client()?),
        };
        let response = http.get(spec.url(name)).send().await.map_err(|_| NETWORK)?;
        completed += save(response, &path, digest, remaining, progress).await?;
    }
    if completed != spec.bytes {
        return Err(INVALID);
    }
    if !load_local {
        return Ok(());
    }
    tokio::task::spawn_blocking(move || {
        let load = if model == "E5" { e5::load } else { bge::load };
        let ready = compiled::open(&dir, package, manifest, load);
        ready.then_some(()).ok_or(LOAD)
    })
    .await
    .map_err(|_| LOAD)?
}

pub(super) fn supported() -> u32 {
    unsafe extern "C" {
        fn worksha_memory_model_support() -> u32;
    }
    // SAFETY: reports OS availability only, without touching a model.
    unsafe { worksha_memory_model_support() }
}
