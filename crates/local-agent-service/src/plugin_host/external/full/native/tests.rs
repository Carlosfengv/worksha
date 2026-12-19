use super::*;

fn home() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    (temp, root)
}

fn publish(path: &Path, kind: History) -> Vec<Value> {
    let fp = fingerprint(path, kind).unwrap();
    let bytes = snapshot(path, kind, &fp).unwrap();
    let mut lines = std::str::from_utf8(&bytes)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap());
    let header = lines.next().unwrap();
    assert_eq!(header["snapshot"], fp);
    assert_eq!(lines.next_back().unwrap()["commit"], fp);
    let rows = lines.collect::<Vec<_>>();
    assert_eq!(header["records"], rows.len());
    rows
}

#[test]
fn zstd_frames_are_bounded_and_torn_tail_is_partial() {
    let first = zstd::encode_all("头部\n".as_bytes(), 1).unwrap();
    let second = zstd::encode_all("消息\n".as_bytes(), 1).unwrap();
    let mut bytes = [first, second].concat();
    let (body, torn) = decode(&bytes, 1024).unwrap();
    assert_eq!(body, "头部\n消息\n".as_bytes());
    assert!(!torn);
    assert_eq!(decode(&bytes, 3).unwrap_err().code, "resource_limit");
    bytes.pop();
    let (body, torn) = decode(&bytes, 1024).unwrap();
    assert_eq!(body, "头部\n".as_bytes());
    assert!(torn);
    assert!(decode(b"not zstd", 1024).is_err());
}

#[test]
fn latest_generation_ignores_legacy_seed_tool_payload_and_duplicate_step() {
    let (_temp, home) = home();
    let dir = home.join(".dsh/sessions/project/one");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("session.jsonl"), "invalid legacy").unwrap();
    fs::write(dir.join("session.v2.jsonl"), "invalid old").unwrap();
    let log = dir.join("session.v4.jsonl");
    fs::write(&log,concat!(
        "{\"type\":\"session\",\"id\":\"id\",\"version\":4,\"isSeeded\":true}\n",
        "{\"seq\":0,\"type\":\"user/message\",\"data\":{\"content\":\"seed private\"}}\n",
        "{\"seq\":1,\"type\":\"session/end-seed\",\"data\":{\"inherited\":true}}\n",
        "{\"seq\":2,\"type\":\"user/message\",\"data\":{\"content\":\"question\"}}\n",
        "{\"seq\":3,\"type\":\"assistant/message\",\"data\":{\"usage\":{\"inputTokens\":3,\"cacheReadTokens\":2,\"outputTokens\":4}}}\n",
        "{\"seq\":3,\"type\":\"assistant/message\",\"data\":{\"content\":\"private\"}}\n",
        "{\"seq\":4,\"type\":\"tool/result\",\"data\":{\"content\":\"private\"}}\n",
        "{\"seq\":5,\"type\":\"user/message\",\"data\":{\"source\":{\"kind\":\"plugin\"},\"content\":\"private\"}}\n",
    )).unwrap();
    let root = root(&home, History::Dsh).unwrap();
    let fp = fingerprint(&root, History::Dsh).unwrap();
    let rows = publish(&root, History::Dsh);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["fact"]["value"]["title"], "question");
    assert_eq!(rows[0]["fact"]["value"]["usage"]["totalTokens"], "9");
    assert!(!json!(rows).to_string().contains("private"));
    fs::write(
        &log,
        "{\"type\":\"session\",\"version\":99,\"id\":\"id\"}\n",
    )
    .unwrap();
    assert_ne!(fp, fingerprint(&root, History::Dsh).unwrap());
    assert!(snapshot(&root, History::Dsh, &fp).is_err());
    assert!(generation("session.v10.jsonl") > generation("session.v9.jsonl.zstd"));
}

#[test]
fn bounded_layout_rejects_links_and_separates_clients() {
    let (_temp, home) = home();
    let h = History::Antigravity;
    assert!(root(&home, h).is_err());
    let mut log = PathBuf::new();
    for (folder, _) in CLIENTS {
        let logs = home
            .join(".gemini")
            .join(folder)
            .join("brain/same/.system_generated/logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("transcript.jsonl"), "not selected").unwrap();
        log = logs.join("transcript_full.jsonl");
        fs::write(&log,"{\"type\":\"USER_INPUT\",\"source\":\"USER_EXPLICIT\",\"content\":\"private<USER_REQUEST>用户</USER_REQUEST>\"}\n").unwrap();
    }
    let root = root(&home, h).unwrap();
    let rows = publish(&root, h);
    assert_eq!(rows.len(), 2);
    assert_ne!(
        rows[0]["fact"]["value"]["nativeId"],
        rows[1]["fact"]["value"]["nativeId"]
    );
    assert!(!json!(rows).to_string().contains("private"));
    fs::hard_link(&log, home.join("link")).unwrap();
    assert!(fingerprint(&root, h).is_err());
    fs::remove_file(&log).unwrap();
    std::os::unix::fs::symlink(home.join("link"), &log).unwrap();
    assert!(fingerprint(&root, h).is_err());
}

#[test]
fn only_pinned_bundles_have_a_native_reader() {
    for h in [History::Dsh, History::Antigravity] {
        let mut q = PackageQuery {
            plugin_id: h.package().to_owned(),
            digest: "0".repeat(64),
        };
        assert!(kind(&q).is_none());
        let manifests: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../sdk/plugins/bundled-sources.json"
        )))
        .unwrap();
        q.digest = manifests[h.package()]["digest"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(kind(&q), Some(h));
    }
}
