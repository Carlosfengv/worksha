//! Only allow the exact vendor URL for the selected Mac architecture.
use super::{ARCH, Artifact, Feed, INVALID, Result, STANDARD, macos_version, os_version};
use base64::Engine;
use semver::Version;
use serde_json::Value;

pub(super) fn check_system(data: &Value) -> Result<()> {
    if ARCH != "arm64" {
        return Err("DeepSeek Harness 安装仅支持 Apple 芯片");
    }
    let required = data
        .pointer("/depends_on/macos/>=/0")
        .and_then(Value::as_str)
        .and_then(os_version)
        .ok_or(INVALID)?;
    if macos_version().is_none_or(|host| host < required) {
        return Err("无法确认当前 macOS 满足该版本的系统要求");
    }
    Ok(())
}

fn digest(data: &Value, algorithm: &str, bytes: usize) -> Result<String> {
    let hash = data[algorithm].as_str().ok_or(INVALID)?;
    if hash.len() != 2 * bytes || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    let raw = (0..hash.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hash[i..i + 2], 16).map_err(|_| INVALID))
        .collect::<Result<Vec<_>>>()?;
    Ok(format!("{algorithm}-{}", STANDARD.encode(raw)))
}

pub(super) fn vendor(feed: Feed, data: &Value, requested: Option<&Version>) -> Result<Artifact> {
    let version = Version::parse(data["version"].as_str().ok_or(INVALID)?).map_err(|_| INVALID)?;
    if !version.build.is_empty() || version.to_string().len() > 40 {
        return Err(INVALID);
    }
    if requested.is_some_and(|v| v != &version) {
        return Err("该渠道只提供当前发布版，请重新在线查新。已受管版本可离线切换。");
    }
    let url = data["url"].as_str().ok_or(INVALID)?;
    let integrity = match feed {
        Feed::AntigravityCli if version.pre.is_empty() => {
            let suffix = if ARCH == "arm64" {
                "/darwin-arm/cli_mac_arm64.tar.gz"
            } else {
                "/darwin-x64/cli_mac_x64.tar.gz"
            };
            let build = url
                .strip_prefix(&format!(
                    "https://storage.googleapis.com/antigravity-public/antigravity-cli/{version}-"
                ))
                .and_then(|s| s.strip_suffix(suffix))
                .ok_or(INVALID)?;
            if !(1..=24).contains(&build.len()) || !build.bytes().all(|b| b.is_ascii_digit()) {
                return Err(INVALID);
            }
            digest(data, "sha512", 64)?
        }
        Feed::Cask("deepseek-harness") if data["token"] == "deepseek-harness" => {
            let expected = format!(
                "https://download.deepseek.com/dsh-desk/bin/mac-arm64/stable/deepseek-harness-{version}-mac-arm64.zip"
            );
            if url != expected {
                return Err(INVALID);
            }
            digest(data, "sha256", 32)?
        }
        _ => return Err(INVALID),
    };
    Ok(Artifact {
        package: feed.package(),
        version: version.to_string(),
        url: url.into(),
        integrity,
        size: None,
    })
}
