use super::*;
use std::{
    ffi::OsStr,
    os::unix::fs::{PermissionsExt, symlink},
};

fn bin(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"#!/bin/sh\nexit 7\n").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}
fn adapter(id: &str) -> &'static Adapter {
    ADAPTERS.iter().find(|a| a.id == id).unwrap()
}

#[test]
fn path_aliases_coalesce_but_distinct_versions_stay_selectable() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let path = home.join("bin");
    let other = home.join(".local/bin");
    let nvm = home.join(".nvm/versions/node/v22.0.1");
    let old = nvm.join("lib/node_modules/@anthropic-ai/claude-code");
    let new = home.join(".local/share/claude/versions/2.1.34-rc.1");
    bin(&new);
    bin(&old.join("cli.js"));
    fs::write(
        old.join("package.json"),
        r#"{"name":"@anthropic-ai/claude-code","version":"1.0.58"}"#,
    )
    .unwrap();
    for p in [&path, &other, &nvm.join("bin")] {
        fs::create_dir_all(p).unwrap()
    }
    symlink(&new, path.join("claude")).unwrap();
    symlink(&new, other.join("claude")).unwrap();
    symlink(old.join("cli.js"), nvm.join("bin/claude")).unwrap();
    let loc = Locations::new(
        Some(&home),
        path.as_os_str(),
        &home.join("system"),
        [],
        None,
    );
    let rows = scan(&loc, adapter("claude"), true);
    assert_eq!(rows.len(), 2);
    assert!(rows[0].on_path);
    assert_eq!(rows[0].aliases, vec![other.join("claude")]);
    assert_eq!(rows[0].below_baseline, Some(true));
    assert_eq!(rows[1].version.as_deref(), Some("1.0.58"));
    assert_eq!(rows[1].channel, "npm");
    let root = home.join("state");
    let id = rows[1].id.as_str();
    save(&root, &loc, "claude", None, Some(id)).unwrap();
    assert_eq!(preference(&root, "claude").unwrap().as_deref(), Some(id));
    assert_eq!(
        selected(&loc, "claude", id).unwrap(),
        nvm.join("bin/claude")
    );
    assert!(save(&root, &loc, "claude", None, None).is_err());
    assert!(save(&root, &loc, "opencode", None, Some(id)).is_err());
    assert!(save(&root, &loc, "../bad", None, None).is_err());
    fs::write(old.join("cli.js"), "changed").unwrap();
    assert!(selected(&loc, "claude", id).is_err());
    save(&root, &loc, "claude", Some(id), None).unwrap();
    assert_eq!(preference(&root, "claude").unwrap(), None);
}

#[test]
fn standalone_codex_uses_the_manifest_and_a_config_directory_is_not_an_install() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let root = home.join(".codex/packages/standalone/current");
    fs::create_dir_all(&root).unwrap();
    let loc = Locations::new(Some(&home), OsStr::new(""), &home.join("Apps"), [], None);
    assert!(scan(&loc, adapter("codex"), true).is_empty());
    bin(&root.join("bin/codex"));
    let manifest = root.join("codex-package.json");
    fs::write(
        &manifest,
        r#"{"variant":"codex","entrypoint":"bin/codex","version":"0.177.4"}"#,
    )
    .unwrap();
    let rows = scan(&loc, adapter("codex"), true);
    assert_eq!(rows[0].version.as_deref(), Some("0.177.4"));
    fs::write(&manifest, r#"{"variant":"other","version":"0.177.4"}"#).unwrap();
    assert!(scan(&loc, adapter("codex"), true)[0].version.is_none());
}

#[test]
fn app_version_is_never_substituted_for_the_child_and_dsh_checks_prereleases() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let loc = Locations::new(Some(&home), OsStr::new(""), &home.join("system"), [], None);
    for (id, name, version) in [
        ("opencode", "OpenCode", "2.4.5"),
        ("dsh", "DeepSeek Harness", "0.2.2-rc.5"),
        ("codex", "ChatGPT", "26.1209.41427"),
    ] {
        let app = home.join(format!("Applications/{name}.app"));
        let adapter = adapter(id);
        bin(&app.join(adapter.bundled[0]));
        fs::write(app.join("Contents/Info.plist"),format!(r#"<plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"#)).unwrap();
        let rows = scan(&loc, adapter, true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].version.as_deref(), Some(version));
        assert_eq!(rows[1].parent.as_ref(), Some(&app));
        assert!(rows[1].version.is_none());
        assert!(!rows[1].selectable);
        if id == "dsh" {
            assert_eq!(rows[0].bridges.len(), 2);
            assert!(rows[0].bridges.iter().all(|b| b.matches == Some(false)));
        }
        if id == "opencode" {
            fs::write(app.join("Contents/Resources/opencode-cli.version"), "2.4.1").unwrap();
            let child = &scan(&loc, adapter, true)[1];
            assert_eq!(child.version.as_deref(), Some("2.4.1"));
            assert!(child.selectable);
        }
    }
}
