use super::*;
use crate::agent_adapters::ADAPTERS;
use serde_json::json;

fn adapter(id: &str) -> &'static Adapter {
    ADAPTERS.iter().find(|a| a.id == id).unwrap()
}

fn platform_package(feed: Feed, version: &str) -> Value {
    let name = feed.package();
    let file = name.rsplit('/').next().unwrap();
    json!({
        "name": name,
        "os": ["darwin"],
        "cpu": [ARCH],
        "version": version,
        "dist": {
            "tarball": format!("https://registry.npmjs.org/{name}/-/{file}-{version}.tgz"),
            "integrity": format!("sha512-{}", STANDARD.encode([0u8; 64])),
            "unpackedSize": 12345
        }
    })
}

#[test]
fn exact_install_is_limited_to_known_native_stable_packages() {
    let v = exact("opencode", "2.5.1").unwrap();
    assert!(exact("opencode", "1.19.6").is_ok());
    for version in [
        "latest",
        "02.5.1",
        "2.5",
        "2.5.1-rc.1",
        "2.5.1+local",
        "../2.5.1",
        "3.1.0",
    ] {
        assert!(exact("opencode", version).is_err(), "{version}");
    }
    assert!(exact("claude", "1.19.6").is_err());
    assert!(exact("codex", "0.177.4").is_ok());
    let feed = feeds("opencode")[1];
    let data = platform_package(feed, "2.5.1");
    let info = feed.artifact(&data, Some(&v)).unwrap();
    assert_eq!(info.version, "2.5.1");
    assert_eq!(
        feed.artifact(&data, Some(&Version::new(2, 5, 0))),
        Err(INVALID)
    );
    for (key, value) in [
        ("/name", json!("unrelated")),
        ("/cpu", json!(["other"])),
        ("/os", json!(["linux"])),
        ("/dist/integrity", json!("sha512-eA==")),
        ("/dist/tarball", json!("https://example.invalid/cli.tgz")),
        ("/dist/unpackedSize", json!(MAX_BINARY + 1)),
    ] {
        let mut altered = data.clone();
        *altered.pointer_mut(key).unwrap() = value;
        assert_eq!(feed.artifact(&altered, Some(&v)), Err(INVALID), "{key}");
    }
    assert!(feed.release(&platform_package(feed, "1.19.6")).is_err());
    assert!(feed.release(&platform_package(feed, "2.5.1-rc.1")).is_err());
}

#[test]
fn codex_requires_the_matching_platform_build_of_the_requested_release() {
    let version = exact("codex", "0.177.4").unwrap();
    let data = platform_package(Codex, &format!("{version}-darwin-{ARCH}"));
    let info = Codex.artifact(&data, Some(&version)).unwrap();
    assert_eq!(info.version, "0.177.4");
    assert_eq!(info.size, Some(12345));
    assert!(Codex.artifact(&data, None).is_err());
    assert!(
        Codex
            .artifact(&data, Some(&Version::new(0, 177, 5)))
            .is_err()
    );
    assert!(
        Codex
            .artifact(
                &platform_package(Codex, "0.177.4-linux-x64"),
                Some(&version)
            )
            .is_err()
    );
    assert!(exact("codex", "0.177.4-darwin-arm64").is_err());
    assert!(exact("codex", "0.177.4-beta.1").is_err());
}

#[test]
fn vendor_artifacts_pin_version_origin_architecture_and_integrity() {
    let agy = json!({
        "version": "1.5.30",
        "url": format!("https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.30-9876/darwin-{}/cli_mac_{ARCH}.tar.gz", if ARCH == "x64" {"x64"} else {"arm"}),
        "sha512": "bb".repeat(64)
    });
    let dsh = json!({
        "token": "deepseek-harness",
        "version": "0.3.0-rc.1",
        "url": "https://download.deepseek.com/dsh-desk/bin/mac-arm64/stable/deepseek-harness-0.3.0-rc.1-mac-arm64.zip",
        "sha256": "aa".repeat(32)
    });
    for (feed, data, hash, expected) in [
        (AntigravityCli, agy, "sha512", STANDARD.encode([0xbb; 64])),
        (
            Cask("deepseek-harness"),
            dsh,
            "sha256",
            STANDARD.encode([0xaa; 32]),
        ),
    ] {
        let version = feed.release(&data).unwrap();
        let info = feed.artifact(&data, Some(&version)).unwrap();
        assert_eq!(info.integrity, format!("{hash}-{expected}"));
        assert_eq!(info.size, None);
        assert!(feed.artifact(&data, Some(&Version::new(1, 0, 0))).is_err());
        for (key, value) in [
            ("url", json!("https://example.invalid/file")),
            ("url", json!(format!("{}?other", info.url))),
            ("version", json!("1.5.29")),
            (hash, json!("00")),
        ] {
            let mut changed = data.clone();
            changed[key] = value;
            assert!(feed.release(&changed).is_err());
        }
    }
    assert!(exact("dsh", "0.3.0-beta.1").is_err());
    assert!(exact("antigravity", "1.5.30-preview").is_err());
}

#[test]
fn per_channel_errors_keep_only_the_last_success_as_stale() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let a = adapter("opencode");
    let mut records = list(&root, a);
    let feeds = feeds(a.id);
    update_records(
        a,
        &mut records,
        vec![
            Ok(platform_package(feeds[0], "1.19.6")),
            Ok(platform_package(feeds[1], "2.5.1")),
            Ok(json!({"token":"opencode-desktop","version":"2.4.5,123"})),
        ],
    );
    assert!(records.iter().all(|r| !r.stale && r.checked_at.is_some()));
    let last = records[1].checked_at.clone();
    update_records(
        a,
        &mut records,
        vec![
            Ok(platform_package(feeds[0], "1.19.7")),
            Err(NETWORK),
            Ok(json!({"token":"other","version":"9.0.0"})),
        ],
    );
    records[0].checked_at = Some("2020-01-01T00:00:00Z".into());
    files::atomic_write(
        &root.join("releases-opencode.json"),
        &serde_json::to_vec(&records).unwrap(),
        0o600,
    )
    .unwrap();
    let cached = list(&root, a);
    assert!(cached.iter().all(|r| r.stale));
    assert_eq!(cached[0].latest.as_deref(), Some("1.19.7"));
    assert_eq!(cached[1].latest.as_deref(), Some("2.5.1"));
    assert_eq!(cached[1].checked_at, last);
    assert_eq!(cached[1].error.as_deref(), Some(NETWORK));
    assert_eq!(cached[2].latest.as_deref(), Some("2.4.5"));
    assert!(cached[2].desktop && !cached[2].managed);
}

#[test]
fn preview_badge_requires_a_newer_release_on_the_same_channel() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("DeepSeek Harness.app/Contents");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("Info.plist"), r#"<plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>0.3.0-rc.2</string></dict></plist>"#).unwrap();
    let loc = super::super::Locations::new(None, std::ffi::OsStr::new(""), dir.path(), [], None);
    let agent = adapter("dsh");
    let rows = super::super::scan(&loc, agent, false);
    let mut releases = list(dir.path(), agent);
    for (latest, status) in [
        ("0.3.0-rc.1", "ahead"),
        ("0.3.0-rc.2", "current"),
        ("0.3.0-rc.10", "preview"),
        ("0.3.0", "update"),
    ] {
        releases[0].latest = Some(latest.into());
        assert_eq!(compare(&rows[0], &releases).unwrap().status, status);
    }
    releases[0].stale = true;
    assert_eq!(compare(&rows[0], &releases).unwrap().status, "stale");
}

#[test]
fn history_and_optional_abilities_have_distinct_requirements() {
    let dsh = adapter("dsh");
    let notes = warnings(
        dsh,
        feeds(dsh.id)[0],
        &Version::parse("0.3.0-rc.5").unwrap(),
        &json!({
            "depends_on": {"arch":[{"type":"other"}], "macos":{">=":["99"]}}
        }),
    );
    assert!(notes.iter().any(|n| n.contains("预发布")));
    assert!(
        notes
            .iter()
            .any(|n| n.contains("模型桥接") && n.contains("不影响原生历史"))
    );
    assert!(notes.iter().any(|n| n.contains("架构")));
    assert!(notes.iter().any(|n| n.contains("99")));
    let agy = adapter("antigravity");
    let test = |patch| {
        warnings(
            agy,
            feeds(agy.id)[1],
            &Version::new(1, 5, patch),
            &Value::Null,
        )
    };
    assert!(test(21).iter().any(|n| n.contains("额度查询")));
    assert!(test(22).is_empty());
    assert_eq!(os_version("13"), Some(Version::new(13, 0, 0)));
    assert_eq!(os_version("13.10"), Some(Version::new(13, 10, 0)));
    assert_eq!(os_version("13.x"), None);
}
