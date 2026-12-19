use super::super::super::{maintenance, managed_path};
use super::super::{Artifact, Staged, validate};
use super::*;
use crate::agent_adapters::ADAPTERS;
use serde_json::json;
use std::{path::PathBuf, time::Duration};

fn fixture(root: &Path, version: &str, triple: &str) -> PathBuf {
    let path = root.join("fixture.tgz");
    let file = fs::File::create(&path).unwrap();
    let gz = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    let manifest = json!({
        "layoutVersion":1, "variant":"codex", "version":version,
        "target":triple, "entrypoint":"bin/codex", "resourcesDir":"codex-resources",
        "pathDir":"codex-path"
    })
    .to_string();
    for (file, contents, mode) in [
        ("bin/codex", "not an executable", 0o755),
        ("codex-path/rg", "fixture only", 0o755),
        ("codex-resources/test", "mock", 0o644),
        ("codex-package.json", manifest.as_str(), 0o644),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(mode);
        header.set_cksum();
        tar.append_data(
            &mut header,
            format!("package/vendor/{triple}/{file}"),
            contents.as_bytes(),
        )
        .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
    path
}

fn staged(root: &Path, version: &str) -> Staged {
    let temp = tempfile::tempdir_in(root).unwrap();
    let runtime = temp.path().join("runtime");
    unpack_codex(&fixture(temp.path(), version, TRIPLE), &runtime, 8192).unwrap();
    let binary = runtime.join("bin/codex");
    let sha = digest(&binary, "codex", version).unwrap();
    Staged {
        _temp: temp,
        binary,
        sha,
    }
}

#[test]
fn codex_requires_the_native_layout_version_resources_and_size_limit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let version = "0.177.4";
    assert!(unpack_codex(&fixture(&root, version, "other"), &root.join("wrong"), 8192).is_err());
    assert!(unpack_codex(&fixture(&root, version, TRIPLE), &root.join("tiny"), 2).is_err());
    let package = staged(&root, version);
    assert!(codex_digest(&package.binary, "0.177.3").is_err());
    let resource = package._temp.path().join("runtime/codex-path/rg");
    fs::remove_file(&resource).unwrap();
    assert!(codex_digest(&package.binary, version).is_err());
    symlink(&package.binary, &resource).unwrap();
    assert!(codex_digest(&package.binary, version).is_err());
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn offline_codex_upgrade_and_rollback_never_execute_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let adapter = ADAPTERS.iter().find(|a| a.id == "codex").unwrap();
    let mut book = managed::Book::load(&root, adapter.id).unwrap();
    for version in ["0.177.3", "0.177.4"] {
        let info = Artifact {
            package: "@openai/codex".into(),
            version: version.into(),
            integrity: "fixture".into(),
            url: String::new(),
            size: Some(8192),
        };
        let copy = staged(&root, version)
            .publish(&root, adapter.id, &info)
            .unwrap();
        book.copies.push(copy);
    }
    book.current = Some(book.copies[0].id.clone());
    book.save(&root, adapter.id).unwrap();
    for (index, action, target) in [(1, "升级", Some("0.177.4")), (0, "回滚", None)] {
        let plan = maintenance::preview(
            root.clone(),
            adapter,
            book.current.clone(),
            target.map(str::to_owned),
            target.is_none(),
        )
        .await
        .unwrap();
        let view = json!(plan);
        assert_eq!(view["action"], action);
        assert!(view["size"].is_null());
        let id = view["id"].as_str().unwrap();
        maintenance::apply(root.clone(), adapter, id.into()).unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            while maintenance::active(&root, adapter.id).is_some() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        let progress = maintenance::status(&root, adapter.id, id, false).unwrap();
        assert_eq!(json!(progress)["status"], "succeeded");
        book = managed::Book::load(&root, adapter.id).unwrap();
        assert_eq!(book.current.as_ref(), Some(&book.copies[index].id));
        let path = managed_path(&root, adapter.id, None).unwrap().unwrap();
        assert_eq!(view["path"], json!(path));
    }
    let copy = &book.copies[0];
    let file = copy
        .path(&root, adapter.id)
        .unwrap()
        .ancestors()
        .nth(2)
        .unwrap()
        .join("codex-resources/test");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&file, b"modified").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(validate(&root, adapter.id, copy).is_err());
    assert!(managed_path(&root, adapter.id, None).is_err());
}

#[test]
fn dsh_only_allows_links_inside_the_bundle_and_rejects_foreign_files() {
    let link = Path::new("Contents/Frameworks/Version");
    assert!(local_link(link, Path::new("../Resources")));
    for value in ["", "/etc", "../../../outside"] {
        assert!(!local_link(link, Path::new(value)));
    }
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("invalid.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    zip.start_file(
        "Other.app/bin/test",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(b"test").unwrap();
    zip.finish().unwrap();
    assert!(unpack_dsh(&archive, &dir.path().join("app")).is_err());
    assert!(!dir.path().join("Other.app").exists());
}
