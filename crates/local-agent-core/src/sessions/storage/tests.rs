use super::*;
fn fixture(home: &Path, id: &str, day: u32, tokens: u32) -> PathBuf {
    let path = home
        .join(".claude/projects/fixture")
        .join(format!("{id}.jsonl"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let stamp = format!("2026-09-{day:02}T00:00:00Z");
    let rows = [
        json!({"type":"user","sessionId":id,"uuid":"u","timestamp":stamp,"message":{"content":format!("查找 {id}")}}),
        json!({"type":"assistant","sessionId":id,"uuid":"a","timestamp":stamp,"message":{
            "id":format!("msg-{id}"),"model":"test-model","usage":{"input_tokens":tokens,"output_tokens":2},
            "content":[{"type":"text","text":"private reply sentinel"}]}}),
    ];
    fs::write(&path, format!("{}\n{}\n", rows[0], rows[1])).unwrap();
    path
}
fn open(home: &Path, data: &Path) -> NativeSessions {
    NativeSessions::new(home.into(), &["claude".into()]).with_usage_cache(data)
}
fn set(s: &NativeSessions, settings: Settings, rebuild: bool) {
    let status = s.storage_status().unwrap();
    s.save_storage(
        status["storeId"].as_str().unwrap(),
        status["revision"].as_u64().unwrap(),
        settings,
        None,
        rebuild,
    )
    .unwrap();
    s.refresh().unwrap();
    let status = s.storage_status().unwrap();
    assert!(status["error"].is_null(), "{status}");
}
fn search(s: &NativeSessions, query: &str) -> usize {
    s.query(SessionQuery {
        query: Some(query.into()),
        ..Default::default()
    })
    .unwrap()
    .total
}
#[test]
fn optional_storage_restores_live_calls_search_and_daily_facts() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let open = || open(home.path(), data.path());
    let path = fixture(home.path(), "alpha", 10, 8);
    let s = open();
    s.refresh().unwrap();
    let status = s.storage_status().unwrap();
    assert_eq!(status["value"]["maxMib"], 900);
    assert_eq!(status["value"]["enabled"], false);
    assert!(!Path::new(status["path"].as_str().unwrap()).exists());
    let settings = Settings {
        enabled: true,
        local_warehouse: true,
        directory: Some(external.path().into()),
        ..Default::default()
    };
    set(&s, settings.clone(), false);
    let status = s.storage_status().unwrap();
    assert_eq!(status["count"], 1);
    assert_eq!(status["daily"][0]["tokens"], 10);
    assert!(
        Path::new(status["path"].as_str().unwrap())
            .starts_with(external.path().canonicalize().unwrap())
    );
    assert_eq!(search(&s, "private reply"), 0);
    drop(s);
    let s = open();
    s.refresh().unwrap();
    assert_eq!(s.storage_status().unwrap()["restored"], 1);
    assert_eq!(s.index_cache.lock().unwrap().snapshots, 0);
    assert_eq!(search(&s, "ALPHA"), 1);
    assert_eq!(s.usage_records("claude").unwrap().0.len(), 1);
    let f = s.storage.as_ref().unwrap().search("alpha").unwrap();
    assert_eq!(f.matches(unique_files(&s.lock().unwrap())[0]), Some(true));
    fixture(home.path(), "alpha", 10, 5);
    s.refresh().unwrap();
    assert_eq!(s.storage_status().unwrap()["daily"][0]["tokens"], 7);
    set(
        &s,
        Settings {
            bodies: true,
            ..settings.clone()
        },
        true,
    );
    assert_eq!(search(&s, "private reply"), 1);
    set(&s, settings, false);
    assert_eq!(search(&s, "private reply"), 0);
    fs::remove_file(path).unwrap();
    s.refresh().unwrap();
    assert_eq!(s.storage_status().unwrap()["count"], 0);
    s.set_enabled("claude", false).unwrap();
    assert_eq!(s.storage_status().unwrap()["facts"], 0);
}
#[test]
fn legacy_recency_migration_rechecks_tied_seconds_only_once() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE entries(key TEXT,updated INTEGER,payload BLOB,generation TEXT);
         CREATE INDEX recent ON entries(updated,key) WHERE payload IS NOT NULL;
         INSERT INTO entries VALUES ('old',8,X'01','a'),('kept',9,X'02','b'),('evicted',9,NULL,'c');",
    )
    .unwrap();
    index::init_recency(&mut db).unwrap();
    let generations = |db: &Connection| {
        db.query_row(
            "SELECT group_concat(generation,',' ORDER BY key) FROM entries",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
    };
    assert_eq!(generations(&db), ",,a");
    db.execute(
        "UPDATE entries SET millis=600,generation='z' WHERE key='kept'",
        [],
    )
    .unwrap();
    index::init_recency(&mut db).unwrap();
    assert_eq!(generations(&db), ",z,a");
}

#[test]
fn warehouse_backfills_unchanged_sessions_after_an_interrupted_settings_change() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let open = || open(home.path(), data.path());
    fixture(home.path(), "one", 1, 4);
    fixture(home.path(), "two", 2, 7);
    let s = open();
    let mut settings = Settings {
        enabled: true,
        max_sessions: 1,
        ..Default::default()
    };
    set(&s, settings.clone(), false);
    let status = s.storage_status().unwrap();
    assert_eq!(status["facts"], 0);
    assert_eq!(status["evicted"], 1);

    // A quit after saving and before the background scan must not permanently
    // exclude unchanged sessions, including those with only an eviction marker.
    settings.local_warehouse = true;
    settings.clickhouse = Some(Destination {
        url: "http://127.0.0.1:8123".into(),
        database: "default".into(),
        user: "tester".into(),
    });
    s.save_storage(
        status["storeId"].as_str().unwrap(),
        status["revision"].as_u64().unwrap(),
        settings,
        None,
        false,
    )
    .unwrap();
    drop(s);
    let s = open();
    s.refresh().unwrap();
    let status = s.storage_status().unwrap();
    assert_eq!(status["restored"], 1);
    assert_eq!(status["facts"], 2);
    assert_eq!(status["count"], 1);
    let batch = s.export_batch().unwrap().unwrap();
    assert_eq!(batch.body.lines().count(), 2);
    s.finish_export(&batch, None).unwrap();
    drop(s);
    let s = open();
    s.refresh().unwrap();
    assert_eq!(s.storage_status().unwrap()["facts"], 2);
    assert!(s.export_batch().unwrap().is_none());
    assert_eq!(s.index_cache.lock().unwrap().snapshots, 0);
}

#[test]
fn quotas_and_retries_survive_restart_and_consent_revocation() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let open = || open(home.path(), data.path());
    fixture(home.path(), "one", 1, 4);
    fixture(home.path(), "two", 2, 7);
    let s = open();
    let config = Settings {
        enabled: true,
        max_sessions: 1,
        max_mib: 16,
        clickhouse: Some(Destination {
            url: "http://127.0.0.1:8123".into(),
            database: "default".into(),
            user: "tester".into(),
        }),
        ..Default::default()
    };
    set(&s, config.clone(), false);
    let status = s.storage_status().unwrap();
    assert_eq!(status["count"], 1);
    assert_eq!(status["evicted"], 1);
    assert!(status["bytes"].as_u64().unwrap() < 16 * MIB);
    let first = s.export_batch().unwrap().unwrap();
    assert!(!first.body.contains("private") && !first.body.contains("查找"));
    s.finish_export(&first, Some("offline".into())).unwrap();
    drop(s);
    let s = open();
    s.refresh().unwrap();
    assert_eq!(s.index_cache.lock().unwrap().snapshots, 0);
    assert_eq!(s.storage_status().unwrap()["restored"], 1);
    let next = s.export_batch().unwrap().unwrap();
    assert_eq!(next.body, first.body);
    s.finish_export(&next, None).unwrap();
    assert!(s.export_batch().unwrap().is_none());
    fixture(home.path(), "two", 3, 15);
    s.refresh().unwrap();
    let new = s.export_batch().unwrap().unwrap();
    assert_eq!(new.body.lines().count(), 1);
    s.set_enabled("claude", false).unwrap();
    assert!(!s.export_allowed(&new));
    assert_eq!(s.storage_status().unwrap()["count"], 0);
    assert_eq!(s.storage_status().unwrap()["pending"], 0);
}
#[test]
fn restart_reuses_all_native_adapters_and_repairs_invalid_snapshots() {
    use crate::sessions::opencode_tests;
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let roots = home.path();
    let db = opencode_tests::fixture(roots);
    opencode_tests::message(
        &db,
        "model",
        1000,
        json!({"role":"assistant","modelID":"actual-model",
        "providerID":"fixture","time":{"completed":2000},"tokens":{"input":3,"output":2}}),
    );
    let hermes = roots.join(".hermes");
    fs::create_dir_all(&hermes).unwrap();
    Connection::open(hermes.join("state.db")).unwrap().execute_batch(
        "CREATE TABLE sessions(id TEXT PRIMARY KEY,started_at REAL,input_tokens INTEGER,output_tokens INTEGER);
         CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT,role TEXT,content TEXT,timestamp REAL);
         INSERT INTO sessions VALUES('test',1700000000,20,30);
         INSERT INTO messages VALUES(1,'test','user','private-hermes-body',1700000001);"
    ).unwrap();
    fixture(roots, "alpha", 1, 8);
    let codex = roots.join(".codex/sessions/2026/01/01");
    fs::create_dir_all(&codex).unwrap();
    let rows = [
        json!({"type":"session_meta","timestamp":"2026-01-01T00:00:00Z","payload":{"id":"offline","originator":"codex_cli_rs"}}),
        json!({"type":"turn_context","timestamp":"2026-01-01T00:00:01Z","payload":{"model":"fixture-model","turn_id":"turn"}}),
        json!({"type":"token_usage_record","timestamp":"2026-01-01T00:00:05Z","payload":{"response_id":"r","usage":{"input_tokens":10,"output_tokens":2}}}),
    ];
    fs::write(
        codex.join("rollout-offline.jsonl"),
        format!("{}\n{}\n{}\n", rows[0], rows[1], rows[2]),
    )
    .unwrap();
    let open = || {
        NativeSessions::new(
            roots.into(),
            &[
                "claude".into(),
                "codex".into(),
                "opencode".into(),
                "hermes".into(),
            ],
        )
        .with_usage_cache(data.path())
    };
    let s = open();
    set(
        &s,
        Settings {
            enabled: true,
            local_warehouse: true,
            ..Default::default()
        },
        false,
    );
    let status = s.storage_status().unwrap();
    assert_eq!(status["count"], 4, "{status}");
    assert_eq!(
        status["daily"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["tokens"].as_u64().unwrap())
            .sum::<u64>(),
        77
    );
    drop(s);
    let s = open();
    s.refresh().unwrap();
    let warm = s.storage_status().unwrap();
    assert_eq!(warm["restored"], 4, "{warm}");
    assert_eq!(warm["daily"], status["daily"]);
    drop(s);
    Connection::open(status["path"].as_str().unwrap())
        .unwrap()
        .execute("UPDATE entries SET checksum=x'00' WHERE agent='claude'", [])
        .unwrap();
    let s = open();
    s.refresh().unwrap();
    assert_eq!(s.storage_status().unwrap()["restored"], 3);
    assert_eq!(search(&s, "alpha"), 1);
    drop(s);
    let s = open();
    s.refresh().unwrap();
    assert_eq!(s.storage_status().unwrap()["restored"], 4);
}

#[test]
fn a_title_index_change_replaces_search_text_without_reparsing_messages() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let log = fixture(home.path(), "alpha", 1, 8);
    let title_file = log.with_file_name("sessions-index.json");
    let open = || open(home.path(), data.path());
    let title = |name: &str| {
        fs::write(
            &title_file,
            json!({"entries":[{"sessionId":"alpha","customTitle":name}]}).to_string(),
        )
        .unwrap();
    };
    title("yesterday");
    let s = open();
    set(
        &s,
        Settings {
            enabled: true,
            bodies: true,
            ..Default::default()
        },
        false,
    );
    assert_eq!(search(&s, "yesterday"), 1);
    drop(s);
    title("today");
    let s = open();
    s.refresh().unwrap();
    assert_eq!(s.index_cache.lock().unwrap().snapshots, 0);
    assert_eq!(s.storage_status().unwrap()["restored"], 1);
    assert_eq!(search(&s, "yesterday"), 0);
    assert_eq!(search(&s, "today"), 1);
    assert_eq!(search(&s, "private reply"), 1);
    drop(s);
    let s = open();
    s.refresh().unwrap();
    assert_eq!(search(&s, "today"), 1);
    fs::remove_file(title_file).unwrap();
    s.refresh().unwrap();
    assert_eq!(search(&s, "today"), 0);
    assert_eq!(search(&s, "查找"), 1);
}

#[test]
fn saved_memory_reopens_only_unchanged_authorized_sources_before_scan() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let root = home.path().join("project");
    fs::create_dir_all(root.join(".git")).unwrap();
    let dir = home.path().join(".codex/sessions");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("item.jsonl.zst");
    let row = json!({"type":"session_meta","timestamp":"2026-10-10T10:10:10Z","payload":{"id":"example","cwd":root,"source":"vscode"}});
    let packed = zstd::stream::encode_all(format!("{row}\n").as_bytes(), 1).unwrap();
    fs::write(&path, &packed).unwrap();
    let open =
        || NativeSessions::new(home.path().into(), &["codex".into()]).with_usage_cache(data.path());
    let s = open();
    set(
        &s,
        Settings {
            enabled: true,
            ..Default::default()
        },
        false,
    );
    let current = s
        .memory_sources(&[])
        .unwrap()
        .remove("codex:example")
        .unwrap();
    let ids = HashSet::from(["codex:example"]);
    let project = &current.project_id;
    let fetch = |s: &NativeSessions| s.saved_memory_sources(project, &ids, &[]).unwrap();
    assert!(fetch(&s).is_empty());
    drop(s);
    let s = open();
    assert_eq!(fetch(&s)["codex:example"].0, current.identity);
    assert_eq!(s.storage_status().unwrap()["restored"], 0);
    assert!(s.memory_sources(&[]).unwrap().is_empty());
    assert!(
        s.saved_memory_sources("different", &ids, &[])
            .unwrap()
            .is_empty()
    );
    let hidden = crate::projects::visibility::HiddenProject {
        id: project.clone(),
        name: String::new(),
        path: String::new(),
        hidden_at: String::new(),
    };
    assert!(
        s.saved_memory_sources(project, &ids, &[hidden])
            .unwrap()
            .is_empty()
    );
    fs::write(&path, b"changed").unwrap();
    assert!(fetch(&s).is_empty());
    fs::write(&path, &packed).unwrap();
    s.refresh().unwrap();
    drop(s);
    let s = open();
    assert_eq!(fetch(&s).len(), 1);
    s.set_enabled("codex", false).unwrap();
    assert!(fetch(&s).is_empty());
}

#[test]
fn saved_memory_segments_restore_as_a_unit_and_invalidate_on_change() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let dir = home.path().join(".codex/sessions");
    fs::create_dir_all(&dir).unwrap();
    let write = |day, name: &str, text: &str| {
        let ts = format!("2026-10-{day}T10:00:00Z");
        let row = json!({"type":"session_meta","timestamp":ts,"payload":{"id":"thread","cwd":"/projects/demo","source":"vscode"}});
        let msg = json!({"type":"response_item","timestamp":ts,"payload":{"type":"message","id":name,"role":"user","content":[{"type":"input_text","text":text}]}});
        fs::write(dir.join(name), format!("{row}\n{msg}\n")).unwrap();
    };
    write(11, "one.jsonl", "first message");
    write(12, "two.jsonl", "second message");
    let open =
        || NativeSessions::new(home.path().into(), &["codex".into()]).with_usage_cache(data.path());
    let s = open();
    set(
        &s,
        Settings {
            enabled: true,
            ..Default::default()
        },
        false,
    );
    drop(s);
    let read = |s: &NativeSessions| {
        s.refresh().unwrap();
        let src = s
            .memory_sources(&[])
            .unwrap()
            .remove("codex:thread")
            .unwrap();
        s.memory_history(&[&src])
            .unwrap()
            .candidates
            .into_iter()
            .map(|x| x.text)
            .collect::<Vec<_>>()
    };
    let s = open();
    assert_eq!(read(&s), ["first message", "second message"]);
    assert_eq!(s.storage_status().unwrap()["restored"], 1);
    drop(s);
    write(11, "one.jsonl", "updated message");
    let s = open();
    assert_eq!(read(&s), ["updated message", "second message"]);
    assert_eq!(s.storage_status().unwrap()["restored"], 0);
    drop(s);
    fs::remove_file(dir.join("one.jsonl")).unwrap();
    assert_eq!(read(&open()), ["second message"]);
}

#[test]
fn rejects_unsafe_destinations() {
    for url in [
        "http://example.org",
        "https://user:pass@example.org",
        "https://host/?query=DROP",
        "file:///tmp/",
        "http://other.localhost",
    ] {
        assert!(
            Destination {
                url: url.into(),
                database: "db".into(),
                user: "u".into()
            }
            .validate()
            .is_err()
        );
    }
}

#[test]
fn cold_pages_recheck_changed_sources_and_honor_revocation() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let root = home.path().join("project");
    fs::create_dir_all(root.join(".git")).unwrap();
    let dir = home.path().join(".codex/sessions");
    fs::create_dir_all(&dir).unwrap();
    for i in 0..69 {
        let row = json!({"type":"session_meta","timestamp":"2026-10-10T10:10:10Z","payload":{"id":format!("row-{i}"),"cwd":root,"source":"vscode"}});
        fs::write(dir.join(format!("session-{i}.jsonl")), format!("{row}\n")).unwrap();
    }
    let open =
        || NativeSessions::new(home.path().into(), &["codex".into()]).with_usage_cache(data.path());
    let s = open();
    set(
        &s,
        Settings {
            enabled: true,
            ..Default::default()
        },
        false,
    );
    assert_eq!(s.memory_sources(&[]).unwrap().len(), 69);
    drop(s);
    let row = json!({"type":"session_meta","timestamp":"2026-10-11T10:10:10Z","payload":{"id":"new-session","cwd":root,"source":"vscode"}});
    fs::write(dir.join("session-7.jsonl"), format!("{row}\n")).unwrap();
    fs::remove_file(dir.join("session-11.jsonl")).unwrap();
    let s = open();
    s.refresh().unwrap();
    let now = s.memory_sources(&[]).unwrap();
    assert_eq!(now.len(), 68);
    assert_eq!(s.storage_status().unwrap()["restored"], 67);
    assert!(!now.contains_key("codex:row-7") && !now.contains_key("codex:row-11"));
    assert!(now.contains_key("codex:new-session"));
    s.set_enabled("codex", false).unwrap();
    assert!(s.memory_sources(&[]).unwrap().is_empty());
}
