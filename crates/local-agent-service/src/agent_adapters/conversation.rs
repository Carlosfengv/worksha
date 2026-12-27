//! Text conversations have their own admission criteria. Neither installation
//! preference nor a successful account probe grants execution.
use semver::Version;
use std::{os::unix::fs::MetadataExt, path::Path, process::Stdio, time::Duration};
use tokio::{process::Command, time::timeout};

pub(crate) fn compatible(id: &str, version: &str) -> bool {
    let (major, min) = match id {
        "claude" => (2, Version::new(2, 1, 259)),
        "opencode" => (2, Version::new(2, 0, 8)),
        _ => return false,
    };
    super::ADAPTERS
        .iter()
        .any(|a| a.id == id && a.cli.is_some())
        && Version::parse(version.trim_start_matches('v'))
            .is_ok_and(|v| v.major == major && v >= min && v.pre.is_empty())
}

pub(crate) fn identity(path: &Path) -> Option<String> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file()
        || meta.mode() & 0o022 != 0
        || !(meta.uid() == 0
            || Some(meta.uid()) == dirs::home_dir()?.metadata().ok().map(|h| h.uid()))
    {
        return None;
    }
    Some(format!(
        "{}:{}:{}:{}:{}",
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.ctime(),
        meta.ctime_nsec()
    ))
}

pub(crate) async fn verify(id: &str, path: &Path) -> Option<String> {
    let before = identity(path)?;
    let requirement = match id {
        "claude" => {
            r#"=anchor apple generic and identifier "com.anthropic.claude-code" and certificate leaf[subject.OU] = "Q6L2SF6YDW""#
        }
        "opencode" => {
            r#"=anchor apple generic and certificate leaf[subject.OU] = "5NZ4Q7NXJ4" and (identifier "opencode-cli" or identifier "opencode")"#
        }
        _ => return None,
    };
    let status = timeout(
        Duration::from_secs(5),
        Command::new("/usr/bin/codesign")
            .env_clear()
            .args(["--verify", "--strict", "-R", requirement])
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await
    .ok()?
    .ok()?;
    (status.success() && identity(path)? == before).then_some(before)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn execution_versions_are_independent_from_installation() {
        assert!(!compatible("claude", "2.1.34"));
        assert!(!compatible("claude", "2.1.259-rc.1"));
        assert!(compatible("claude", "2.1.310"));
        assert!(compatible("opencode", "v2.4.5"));
        assert!(!compatible("opencode", "1.18.13"));
        assert!(!compatible("codex", "2.4.5"));
        assert!(!compatible("opencode", "3.0.0"));
    }
}
