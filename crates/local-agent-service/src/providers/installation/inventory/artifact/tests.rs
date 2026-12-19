use super::*;

#[test]
fn requires_the_full_sha512_checksum() {
    let expected = format!("sha512-{}", STANDARD.encode(Sha512::digest(b"archive")));
    assert!(valid_sri(Sha512::new().chain_update(b"archive"), &expected));
    assert!(!valid_sri(
        Sha512::new().chain_update(b"changed"),
        &expected
    ));
    assert!(!valid_sri(
        Sha512::new().chain_update(b"archive"),
        "sha512-"
    ));
}

fn staged(root: &Path, version: &str) -> Result<Staged> {
    let temp = tempfile::tempdir_in(root).unwrap();
    let binary = temp.path().join("opencode");
    fs::write(&binary, b"#!/bin/sh\ntest \"$1\" = --version && test -z \"$LOCAL_AGENT_SERVICE_TOKEN\" && echo 2.5.1\n").unwrap();
    verify_program(temp, binary, version)
}

#[test]
fn verify_the_reported_version_and_never_replace_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    assert!(staged(&root, "2.5.0").is_err());
    let info = Artifact {
        package: "fixture".into(),
        url: String::new(),
        integrity: "fixture".into(),
        version: "2.5.1".into(),
        size: Some(300),
    };
    let publish = || {
        staged(&root, "2.5.1")
            .unwrap()
            .publish(&root, "opencode", &info)
    };
    let published = publish().unwrap();
    let original = published.path(&root, "opencode").unwrap();
    assert_eq!(publish().unwrap().id, published.id);
    fs::set_permissions(&original, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(&original, b"someone else").unwrap();
    fs::set_permissions(&original, fs::Permissions::from_mode(0o500)).unwrap();
    assert!(publish().is_err());
    assert_eq!(fs::read(&original).unwrap(), b"someone else");
    assert!(validate(&root, "opencode", &published).is_err());
}
