use super::*;
use std::{fs, os::unix::fs::symlink};

fn reply(content: &'static str) -> reqwest::Response {
    axum::http::Response::new(content).into()
}

#[tokio::test]
async fn publish_only_verified_files_and_repair_corruption() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let target = root.join("model/weight.bin");
    let digest = files::hash(b"weights");
    assert_eq!(cached(&target, &digest, 7).await, Ok(None));
    assert_eq!(
        save(reply("invalid"), &target, &digest, 7, |_| {}).await,
        Err(INVALID)
    );
    assert!(!target.exists());
    assert_eq!(
        save(reply("weights"), &target, &digest, 7, |_| {}).await,
        Ok(7)
    );
    assert_eq!(cached(&target, &digest, 7).await, Ok(Some(7)));
    assert_eq!(
        save(reply("oversized"), &target, &digest, 7, |_| {}).await,
        Err(INVALID)
    );
    assert_eq!(fs::read(&target).unwrap(), b"weights");
    fs::write(&target, "damaged").unwrap();
    assert_eq!(cached(&target, &digest, 7).await, Ok(None));
    save(reply("weights"), &target, &digest, 7, |_| {})
        .await
        .unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"weights");
    assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
    let alias = root.join("other");
    symlink(&target, &alias).unwrap();
    assert_eq!(cached(&alias, &digest, 7).await, Err(STORAGE));
}

#[tokio::test]
async fn cancelled_download_leaves_no_partial_file() {
    use futures_util::{StreamExt, stream};
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let target = root.join("weight.bin");
    let chunks = stream::iter([Ok::<_, std::io::Error>("partial")]).chain(stream::pending());
    let response = axum::http::Response::new(reqwest::Body::wrap_stream(chunks)).into();
    let started = tokio::sync::Notify::new();
    tokio::select! {
        _ = started.notified() => {},
        result = save(response, &target, "unused", 100, |_| started.notify_one()) => panic!("{result:?}"),
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[tokio::test]
async fn local_demand_requires_verified_files_and_never_requests_a_download() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    for model in ["E5", "BGE"] {
        let result = prepare(&root, model, &Models::default(), true).await;
        assert_eq!(result, Err(INVALID));
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn sources_are_pinned_and_the_e5_tokenizer_uses_its_own_revision() {
    let spec: Manifest = serde_json::from_str(include_str!("../e5.json")).unwrap();
    assert!(
        spec.url("tokenizer.json")
            .starts_with("https://huggingface.co/intfloat/")
    );
    assert!(
        spec.url("LICENSE")
            .starts_with("https://huggingface.co/DayRecall/")
    );
    for manifest in [
        spec,
        serde_json::from_str(include_str!("../bge.json")).unwrap(),
    ] {
        for (name, digest) in &manifest.files {
            let address = manifest.url(name);
            let revision = address
                .split("/resolve/")
                .nth(1)
                .unwrap()
                .split('/')
                .next()
                .unwrap();
            assert_eq!(revision.len(), 40);
            assert_eq!(digest.len(), 64);
        }
    }
}

// Prefer a complete local fixture, including manifests and programs.
// The ignored test may fetch pinned files if the fixture is incomplete.
#[tokio::test]
#[ignore = "requires macOS 15+, pinned model resources or a 709 MB download"]
async fn prepare_and_use_native_models() {
    let scratch =
        tempfile::tempdir_in(std::env::var_os("LOCAL_AGENT_TEST_SCRATCH").unwrap()).unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src-tauri/resources/task-memory");
    for name in ["e5", "bge"] {
        let spec: Manifest = serde_json::from_str(if name == "e5" {
            include_str!("../e5.json")
        } else {
            include_str!("../bge.json")
        })
        .unwrap();
        for file in spec.files.keys() {
            let input = fixtures.join(name).join(file);
            if input.exists() {
                let output = root.join(name).join(file);
                fs::create_dir_all(output.parent().unwrap()).unwrap();
                fs::copy(input, output).unwrap();
            }
        }
    }
    let worker = Models::default();
    for model in ["E5", "BGE"] {
        prepare(&root, model, &worker, false).await.unwrap();
    }
    assert!(!e5::ready() && !bge::MODEL.ready());
    prepare(&root, "E5", &worker, true).await.unwrap();
    assert!(!bge::MODEL.ready());
    let query = e5::embed("导出账单", true).unwrap();
    assert_eq!(query.len(), 384);
    let passages = [
        "invoice export".to_owned(),
        "reschedule a meeting".to_owned(),
    ];
    let similarity = |p: &str| {
        let v = e5::embed(p, false).unwrap();
        query.iter().zip(v).map(|(q, x)| q * x).sum::<f32>()
    };
    assert!(similarity(&passages[0]) > similarity(&passages[1]));
    prepare(&root, "BGE", &worker, true).await.unwrap();
    let scores = bge::score("导出账单", &passages).unwrap();
    assert_eq!(scores.len(), 2);
    assert!(scores[0] > scores[1]);
    bge::MODEL.release_after(Duration::ZERO);
    assert!(bge::score("导出账单", &["invoice export".into()]).is_none());
    assert!(e5::ready());
    e5::MODEL.release_after(Duration::ZERO);
    assert!(!e5::ready());
    prepare(&root, "E5", &worker, true).await.unwrap();
    let again = e5::embed("导出账单", true).unwrap();
    assert!(query.iter().zip(again).map(|(q, x)| q * x).sum::<f32>() > 0.999);
    prepare(&root, "BGE", &worker, true).await.unwrap();
    let scores = bge::score("导出账单", &passages).unwrap();
    assert!(scores[0] > scores[1]);
    bge::MODEL.release_after(Duration::ZERO);
    e5::MODEL.release_after(Duration::ZERO);
}
