//! Release lookups never include local paths, installed versions or credentials.
//! Only explicit, exact-version requests can produce an installable artifact.
mod platform;
#[cfg(test)]
mod tests;

use super::{Adapter, bridges, files};
use crate::agent_adapters::{ADAPTERS, Feed, Feed::*};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use reqwest::{Client, Response};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::Path, time::Duration};

type Result<T> = std::result::Result<T, &'static str>;
pub(super) const INVALID: &str = "发布信息与目标产品、平台或版本不符";
pub(super) const NETWORK: &str = "无法连接发布源，请检查网络后重试";
pub(super) const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};
pub(super) const MAX_BINARY: u64 = 512 * 1024 * 1024;

fn feeds(agent: &str) -> &'static [Feed] {
    ADAPTERS
        .iter()
        .find(|a| a.id == agent)
        .map_or(&[], |a| a.feeds)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Artifact {
    pub package: String,
    pub url: String,
    pub integrity: String,
    pub version: String,
    pub size: Option<u64>,
}

impl Feed {
    pub(super) fn managed(self) -> bool {
        matches!(self, Native(..) | Codex | AntigravityCli)
            || (cfg!(target_arch = "aarch64") && matches!(self, Cask("deepseek-harness")))
    }
    fn package(self) -> String {
        match self {
            Native(name, _) => format!("{name}-darwin-{ARCH}"),
            Cask(name) => name.to_owned(),
            Codex => "@openai/codex".into(),
            AntigravityCli => "antigravity-cli (Google)".into(),
            Hermes => "hermes-agent".into(),
        }
    }
    fn location(self, tag: &str) -> String {
        let package = self.package();
        match self {
            Native(..) | Codex => format!("https://registry.npmjs.org/{package}/{tag}"),
            AntigravityCli => {
                let arch = if ARCH == "arm64" { ARCH } else { "amd64" };
                format!(
                    "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/darwin_{arch}.json"
                )
            }
            Cask(_) => format!("https://formulae.brew.sh/api/cask/{package}.json"),
            Hermes => "https://formulae.brew.sh/api/formula/hermes-agent.json".into(),
        }
    }
    fn description(self) -> String {
        match self {
            Native(_, major) => format!("CLI {major}.x · npm"),
            Codex => "独立 CLI · npm".into(),
            AntigravityCli => "独立 CLI · Google".into(),
            Cask("deepseek-harness") => "桌面应用 · DeepSeek".into(),
            Hermes | Cask("grok-build") => "CLI · Homebrew 参考".into(),
            Cask(_) => "桌面应用 · Homebrew 参考".into(),
        }
    }
    fn release(self, data: &Value) -> Result<Version> {
        let package = self.package();
        match self {
            Native(..) | AntigravityCli | Cask("deepseek-harness") => {
                Version::parse(&self.artifact(data, None)?.version).map_err(|_| INVALID)
            }
            Codex | Hermes if data["name"] == package => {
                let raw = if matches!(self, Hermes) {
                    &data["versions"]["stable"]
                } else {
                    &data["version"]
                };
                Version::parse(raw.as_str().ok_or(INVALID)?).map_err(|_| INVALID)
            }
            Cask(_) if data["token"] == package => {
                let raw = data["version"]
                    .as_str()
                    .ok_or(INVALID)?
                    .split(',')
                    .next()
                    .ok_or(INVALID)?;
                Version::parse(raw).map_err(|_| INVALID)
            }
            _ => Err(INVALID),
        }
    }
    fn artifact(self, data: &Value, requested: Option<&Version>) -> Result<Artifact> {
        if matches!(self, AntigravityCli | Cask("deepseek-harness")) {
            return platform::vendor(self, data, requested);
        }
        let package = self.package();
        let name = package.rsplit('/').next().ok_or(INVALID)?;
        let raw = data["version"].as_str().ok_or(INVALID)?;
        let version = match self {
            Native(_, major) => {
                let v = Version::parse(raw).map_err(|_| INVALID)?;
                if v.major != major {
                    return Err(INVALID);
                }
                v
            }
            Codex => {
                let expected = requested.ok_or(INVALID)?;
                if raw != format!("{expected}-darwin-{ARCH}") {
                    return Err(INVALID);
                }
                expected.clone()
            }
            _ => return Err(INVALID),
        };
        let dist = &data["dist"];
        let url = format!("https://registry.npmjs.org/{package}/-/{name}-{raw}.tgz");
        let integrity = dist["integrity"].as_str().ok_or(INVALID)?;
        let size = dist["unpackedSize"].as_u64().ok_or(INVALID)?;
        if data["name"] != package
            || data["os"] != serde_json::json!(["darwin"])
            || data["cpu"] != serde_json::json!([ARCH])
            || !version.pre.is_empty()
            || !version.build.is_empty()
            || requested.is_some_and(|v| v != &version)
            || data["deprecated"].as_str().is_some_and(|d| !d.is_empty())
            || dist["tarball"] != url
            || !(1..=MAX_BINARY).contains(&size)
            || integrity
                .strip_prefix("sha512-")
                .and_then(|encoded| STANDARD.decode(encoded).ok())
                .is_none_or(|b| b.len() != 64)
        {
            return Err(INVALID);
        }
        Ok(Artifact {
            package,
            url,
            integrity: integrity.into(),
            size: Some(size),
            version: version.to_string(),
        })
    }
}

pub(super) fn client() -> Result<Client> {
    Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .user_agent("Worksha-AgentVersions/1")
        .build()
        .map_err(|_| NETWORK)
}

async fn metadata(client: &Client, url: String) -> Result<Value> {
    let mut response: Response = client
        .get(url)
        .timeout(Duration::from_secs(18))
        .send()
        .await
        .map_err(|_| NETWORK)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("发布源没有该版本或平台包");
    }
    if !response.status().is_success() {
        return Err("发布源暂不可用或请求受限");
    }
    let mut data = Vec::new();
    while let Some(bytes) = response.chunk().await.map_err(|_| NETWORK)? {
        if data.len() + bytes.len() > 2 * 1024 * 1024 {
            return Err(INVALID);
        }
        data.extend_from_slice(&bytes);
    }
    serde_json::from_slice(&data).map_err(|_| INVALID)
}

fn installer(agent: &str, version: &Version) -> Result<Feed> {
    feeds(agent)
        .iter()
        .copied()
        .find(|f| {
            f.managed()
                && match f {
                    Native(_, major) => version.major == *major && version.pre.is_empty(),
                    Codex => version.pre.is_empty() && version.major == 0,
                    AntigravityCli => version.pre.is_empty(),
                    Cask("deepseek-harness") => {
                        version.pre.is_empty()
                            || version
                                .pre
                                .as_str()
                                .strip_prefix("rc.")
                                .is_some_and(|n| n.parse::<u32>().is_ok())
                    }
                    _ => false,
                }
        })
        .ok_or("此平台、主版本或预发布渠道尚不支持受管安装")
}

pub(super) fn exact(agent: &str, version: &str) -> Result<Version> {
    if version.len() > 40 {
        return Err(INVALID);
    }
    let v = Version::parse(version).map_err(|_| "请输入完整版本号，例如 2.4.5")?;
    if !v.build.is_empty() {
        return Err(INVALID);
    }
    installer(agent, &v)?;
    Ok(v)
}

pub(super) async fn resolve(agent: &str, version: &str) -> Result<Artifact> {
    let v = exact(agent, version)?;
    let feed = installer(agent, &v)?;
    let tag = if matches!(feed, Codex) {
        format!("{v}-darwin-{ARCH}")
    } else {
        version.to_owned()
    };
    let data = metadata(&client()?, feed.location(&tag)).await?;
    if matches!(feed, Cask("deepseek-harness")) {
        platform::check_system(&data)?;
    }
    feed.artifact(&data, Some(&v))
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(super) struct Release {
    pub source: String,
    pub label: String,
    pub managed: bool,
    #[serde(default)]
    pub latest_only: bool,
    pub desktop: bool,
    pub major: Option<u64>,
    pub latest: Option<String>,
    pub checked_at: Option<String>,
    pub stale: bool,
    pub error: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct Comparison {
    version: String,
    status: &'static str,
    source: String,
}

pub(super) fn compare(row: &super::Installation, releases: &[Release]) -> Option<Comparison> {
    if row.kind == "bundled" {
        return None;
    }
    let version = Version::parse(row.version.as_deref()?).ok()?;
    let feed = releases.iter().find(|f| {
        f.desktop == matches!(row.kind, "desktop" | "managedDesktop")
            && f.major.is_none_or(|m| m == version.major)
    })?;
    let latest = Version::parse(feed.latest.as_deref()?).ok()?;
    let status = if feed.stale {
        "stale"
    } else {
        match latest.cmp_precedence(&version) {
            std::cmp::Ordering::Greater if !latest.pre.is_empty() => "preview",
            std::cmp::Ordering::Greater => "update",
            std::cmp::Ordering::Equal => "current",
            std::cmp::Ordering::Less => "ahead",
        }
    };
    Some(Comparison {
        version: latest.to_string(),
        status,
        source: feed.source.clone(),
    })
}

pub(super) fn list(root: &Path, adapter: &Adapter) -> Vec<Release> {
    let cache = files::read(&root.join(format!("releases-{}.json", adapter.id)))
        .ok()
        .and_then(|data| data.bytes)
        .and_then(|b| serde_json::from_slice::<Vec<Release>>(&b).ok())
        .unwrap_or_default();
    adapter
        .feeds
        .iter()
        .map(|&feed| {
            let source = feed.package();
            let stored = cache.iter().find(|r| r.source == source);
            let checked_at = stored.and_then(|r| r.checked_at.clone());
            let latest = stored.and_then(|r| r.latest.clone());
            let error = stored.and_then(|r| r.error.clone());
            let time = checked_at
                .as_deref()
                .and_then(|s| s.parse::<DateTime<Utc>>().ok());
            let stale = error.is_some()
                || latest.is_some()
                    && time.is_none_or(|t| !(0..86400).contains(&(Utc::now() - t).num_seconds()));
            Release {
                source,
                label: feed.description(),
                latest,
                checked_at,
                stale,
                error,
                managed: feed.managed(),
                latest_only: matches!(feed, AntigravityCli | Cask("deepseek-harness")),
                desktop: matches!(feed, Cask(name) if name != "grok-build"),
                major: if let Native(_, major) = feed {
                    Some(major)
                } else {
                    None
                },
                warnings: stored.map(|r| r.warnings.clone()).unwrap_or_default(),
            }
        })
        .collect()
}

fn os_version(text: &str) -> Option<Version> {
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    parts
        .next()
        .is_none()
        .then(|| Version::new(major, minor, patch))
}

fn macos_version() -> Option<Version> {
    let bytes = super::metadata_bytes(Path::new(
        "/System/Library/CoreServices/SystemVersion.plist",
    ))?;
    let plist = plist::Value::from_reader(std::io::Cursor::new(bytes)).ok()?;
    os_version(plist.as_dictionary()?.get("ProductVersion")?.as_string()?)
}

pub(super) fn warnings(adapter: &Adapter, feed: Feed, v: &Version, data: &Value) -> Vec<String> {
    let mut notes = Vec::new();
    if !v.pre.is_empty() {
        notes.push("预发布版本，请核对兼容性".into());
    }
    if matches!(feed, Native(..) | Codex)
        && let Some((base, true)) = super::baseline(adapter.id, Some(&v.to_string()))
    {
        notes.push(format!("低于 Worksha 验证基线 {base}，部分调用能力待验证"));
    }
    if adapter.id == "dsh" {
        for bridge in bridges(Some(v)) {
            if bridge.matches != Some(true) {
                notes.push(format!(
                    "{} {} 要求 DSH {}，不影响原生历史",
                    bridge.name, bridge.version, bridge.requirement
                ));
            }
        }
    }
    if matches!(feed, AntigravityCli) && *v < Version::new(1, 5, 22) {
        notes.push("额度查询需要 CLI 1.5.22 或以上，历史读取不受影响".into());
    }
    if matches!(feed, Cask(_)) {
        if let Some(min) = data
            .pointer("/depends_on/macos/>=/0")
            .and_then(Value::as_str)
        {
            notes.push(match macos_version().zip(os_version(min)) {
                Some((host, required)) if host < required => {
                    format!("当前 macOS {host} 低于最低要求 {min}")
                }
                Some(_) => format!("满足 macOS {min} 或以上的要求"),
                None => format!("要求 macOS {min} 或以上，本机系统版本待核实"),
            });
        }
        if let Some(arches) = data.pointer("/depends_on/arch").and_then(Value::as_array)
            && !arches
                .iter()
                .any(|a| a["type"] == if ARCH == "arm64" { "arm" } else { "intel" })
        {
            notes.push("不支持当前处理器架构".into());
        }
    }
    notes
}

fn update_records(adapter: &Adapter, records: &mut [Release], responses: Vec<Result<Value>>) {
    for ((item, &feed), result) in records.iter_mut().zip(adapter.feeds).zip(responses) {
        let checked = result.and_then(|data| feed.release(&data).map(|v| (v, data)));
        match checked {
            Ok((v, data)) => {
                item.warnings = warnings(adapter, feed, &v, &data);
                item.latest = Some(v.to_string());
                item.checked_at = Some(Utc::now().to_rfc3339());
                item.stale = false;
                item.error = None;
            }
            Err(msg) => {
                item.stale = true;
                item.error = Some(msg.into());
            }
        }
    }
}

pub(crate) async fn check(root: &Path, adapter: &'static Adapter) -> Result<()> {
    const BUSY: &str = "版本检查繁忙，请稍后重试";
    let root = root.to_owned();
    let (root, guard) = crate::blocking::run(move || {
        files::private_dir(&root).map_err(|_| "无法创建版本目录")?;
        let guard = files::exclusive_lock(&root.join(format!("releases-{}.lock", adapter.id)))
            .map_err(|_| BUSY)?;
        Ok::<_, &'static str>((root, guard))
    })
    .await
    .map_err(|_| BUSY)??;
    let client = client()?;
    let checks = adapter
        .feeds
        .iter()
        .map(|feed| metadata(&client, feed.location("latest")));
    let responses = futures_util::future::join_all(checks).await;
    crate::blocking::run(move || {
        let _guard = guard;
        let mut records = list(&root, adapter);
        update_records(adapter, &mut records, responses);
        files::atomic_write(
            &root.join(format!("releases-{}.json", adapter.id)),
            &serde_json::to_vec(&records).map_err(|_| INVALID)?,
            0o600,
        )
        .map_err(|_| "无法保存版本检查结果")
    })
    .await
    .map_err(|_| BUSY)?
}
