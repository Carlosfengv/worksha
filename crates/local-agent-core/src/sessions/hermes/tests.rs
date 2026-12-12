use super::{AGENT, DATABASE};
use crate::sessions::{NativeSessions, SessionQuery};
use rusqlite::{Connection, params};
use std::path::Path;

fn fixture(path: &Path) -> Connection {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = Connection::open(path).unwrap();
    db.execute_batch(
        r#"PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         CREATE TABLE sessions(id TEXT PRIMARY KEY, source TEXT, started_at REAL,
           title TEXT, input_tokens INTEGER, output_tokens INTEGER, message_count INTEGER);
         CREATE TABLE messages(id INTEGER PRIMARY KEY, session_id TEXT, role TEXT,
           content TEXT, timestamp REAL, tool_call_id TEXT, tool_calls TEXT,
           active INTEGER DEFAULT 1, compacted INTEGER DEFAULT 0);
         CREATE INDEX idx_messages_session ON messages(session_id, id);
         INSERT INTO sessions VALUES('session-a','cli',1700000000,'Hermes conversation',110,40,45);
         INSERT INTO messages VALUES
           (1,'session-a','user','old compacted content',1700000001,NULL,NULL,0,1),
           (2,'session-a','assistant',NULL,1700000002,NULL,
             '[{"id":"tool-a","function":{"name":"read_file","arguments":"{}"}}]',1,0),
           (3,'session-a','tool','fixture output',1700000003,'tool-a',NULL,1,0),
           (4,'session-a','user','hidden rewind',1700000004,NULL,NULL,0,0);"#,
    )
    .unwrap();
    for id in 5..=46 {
        db.execute(
            "INSERT INTO messages (id, session_id, role, content, timestamp)
             VALUES(?1,'session-a','assistant',?2,1700000000+?1)",
            params![id, format!("message {id}")],
        )
        .unwrap();
    }
    db
}

#[test]
fn native_hermes_respects_grants_and_reads_committed_wal_across_profiles() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let db_path = home.join(".hermes").join(DATABASE);
    let writer = fixture(&db_path);
    let _profile = fixture(&home.join(".hermes/profiles/test").join(DATABASE));
    let native = NativeSessions::new(home, &[]);
    let query = || SessionQuery {
        agent: Some(AGENT.into()),
        ..Default::default()
    };
    let read = || native.query(query()).unwrap();

    native.refresh().unwrap();
    assert!(read().items.is_empty());
    let original = std::fs::read(&db_path).unwrap();
    let wal_path = db_path.with_file_name("state.db-wal");
    let original_wal = std::fs::read(&wal_path).unwrap();
    native.set_enabled(AGENT, true).unwrap();
    native.refresh().unwrap();
    let page = read();
    assert_eq!(page.items.len(), 2);
    assert_ne!(page.items[0].id, page.items[1].id);
    assert!(
        page.items
            .iter()
            .all(|item| item.usage.total_tokens == Some(150))
    );
    let local = page
        .items
        .iter()
        .find(|s| s.source_path == db_path.to_str().unwrap())
        .unwrap();
    let first = native.conversation(&local.id, None, None).unwrap();
    assert_eq!(first.items.len(), 40);
    assert_eq!(
        first.items[0].text.as_deref(),
        Some("old compacted content")
    );
    assert_eq!(first.items[1].output.as_deref(), Some("fixture output"));
    assert_eq!(first.items[1].kind, "tool");
    assert_eq!(first.items[1].status, "returned");
    assert!(
        first
            .items
            .iter()
            .all(|event| event.text.as_deref() != Some("hidden rewind"))
    );
    assert_eq!(std::fs::read(&db_path).unwrap(), original);
    assert_eq!(std::fs::read(&wal_path).unwrap(), original_wal);

    writer
        .execute(
            "UPDATE messages SET content='edited content' WHERE id=46",
            [],
        )
        .unwrap();
    assert_eq!(
        native
            .conversation(&local.id, first.next_cursor.as_deref(), None)
            .unwrap_err()
            .code,
        "stale_snapshot",
    );
    writer
        .execute(
            "UPDATE sessions SET input_tokens=120 WHERE id='session-a'",
            [],
        )
        .unwrap();
    native.refresh().unwrap();
    assert!(
        read()
            .items
            .iter()
            .any(|item| item.usage.total_tokens == Some(160))
    );
    native.set_enabled(AGENT, false).unwrap();
    assert!(read().items.is_empty());
    assert!(native.conversation(&local.id, None, None).is_err());
}

#[test]
fn hermes_snapshot_only_tokens_cover_the_full_session_selection() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let db = fixture(&home.join(".hermes").join(DATABASE));
    db.execute_batch(
        "ALTER TABLE sessions ADD COLUMN cwd TEXT; ALTER TABLE sessions ADD COLUMN ended_at REAL;",
    )
    .unwrap();
    let project = home.join("workspace");
    db.execute(
        "UPDATE sessions SET cwd=?1,input_tokens=80000,output_tokens=20000,ended_at=started_at+86400",
        [project.to_str().unwrap()],
    )
    .unwrap();
    for index in 0..40 {
        db.execute(
            "INSERT INTO sessions(id,source,started_at,cwd) VALUES(?1,'cli',?2,?3)",
            params![
                format!("newer-{index}"),
                1700172800 + index,
                project.to_str().unwrap()
            ],
        )
        .unwrap();
    }
    let native = NativeSessions::new(home, &[AGENT.into()]);
    native.refresh().unwrap();
    let read = |cursor| {
        native
            .query_with_gateway(
                SessionQuery {
                    agent: Some(AGENT.into()),
                    cursor,
                    ..Default::default()
                },
                Vec::new(),
                false,
                &Default::default(),
            )
            .unwrap()
    };
    let first = read(None);
    assert_eq!(first.total, 41);
    assert_eq!(first.items.len(), 40);
    assert!(
        first
            .items
            .iter()
            .all(|session| session.native_id != "session-a")
    );
    assert_eq!(first.cumulative_tokens, Some(100_000));
    let second = read(first.next_cursor);
    assert_eq!(second.items[0].native_id, "session-a");
    assert_eq!(second.cumulative_tokens, Some(100_000));
    let project = crate::projects::query(
        &native.project_catalog().unwrap(),
        crate::projects::ProjectQuery {
            agent: Some(AGENT.into()),
            ..Default::default()
        },
        &Default::default(),
    )
    .unwrap();
    assert_eq!(project.summary.cumulative_tokens, Some(100_000));
    assert_eq!(project.items[0].totals.cumulative_tokens, Some(100_000));
    assert_eq!(project.summary.model_calls, 0);
    assert!(native.analysis_rows().unwrap().is_empty());
}

#[test]
fn native_hermes_never_creates_a_missing_database_or_follows_an_alias() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let native = NativeSessions::new(home.clone(), &[AGENT.into()]);
    let db_path = home.join(".hermes").join(DATABASE);
    native.refresh().unwrap();
    assert!(!db_path.exists());
    #[cfg(unix)]
    {
        let unrelated = home.join("unrelated.db");
        let _writer = fixture(&unrelated);
        std::fs::create_dir(db_path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(unrelated, db_path).unwrap();
        native.refresh().unwrap();
        let result = native
            .query(SessionQuery {
                agent: Some(AGENT.into()),
                ..Default::default()
            })
            .unwrap();
        assert!(result.items.is_empty());
        assert_eq!(result.coverage, "partial");
    }
}

#[test]
fn native_hermes_displays_structured_messages_and_uses_native_display_order() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let writer = fixture(&home.join(".hermes").join(DATABASE));
    writer.execute_batch(r#"
        ALTER TABLE messages ADD COLUMN display_order INTEGER;
        ALTER TABLE messages ADD COLUMN display_metadata TEXT;
        INSERT INTO sessions VALUES ('display-test', 'cli', 1700000010, 'Display history', 0, 0, 3);
        INSERT INTO messages (id, session_id, role, content, timestamp, active, compacted, display_order, display_metadata)
        VALUES (50, 'display-test', 'user', 'archived copy', 1700000010, 0, 1, 50, NULL),
               (51, 'display-test', 'assistant', 'response', 1700000011, 1, 0, 51, NULL),
               (52, 'display-test', 'user', 'model-only context', 1700000012, 1, 0, 52, '{"model_only": true}');
    "#).unwrap();
    writer
        .execute(
            "INSERT INTO messages (id, session_id, role, content, timestamp, display_order)
         VALUES (53, 'display-test', 'user', ?1, 1700000010, 50)",
            ["\0json:[{\"type\":\"text\",\"text\":\"结构化提问\"}]"],
        )
        .unwrap();
    let native = NativeSessions::new(home, &[AGENT.into()]);
    native.refresh().unwrap();
    let session = native
        .query(SessionQuery::default())
        .unwrap()
        .items
        .into_iter()
        .find(|session| session.native_id == "display-test")
        .unwrap();
    let history = native.conversation(&session.id, None, None).unwrap();
    let text: Vec<_> = history
        .items
        .iter()
        .filter_map(|event| event.text.as_deref())
        .collect();
    assert_eq!(text, ["结构化提问", "response"]);
}

#[test]
fn native_hermes_accepts_iso_text_and_millisecond_timestamps_without_source_column() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let db_path = home.join(".hermes").join(DATABASE);
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let db = Connection::open(&db_path).unwrap();
    db.execute_batch(
        r#"CREATE TABLE sessions(id TEXT PRIMARY KEY, started_at TEXT, title TEXT);
         CREATE TABLE messages(id INTEGER PRIMARY KEY, session_id TEXT, role TEXT,
           content TEXT, timestamp TEXT);
         INSERT INTO sessions VALUES('iso-session','2026-12-09T12:00:00Z','ISO timestamp session');
         INSERT INTO sessions VALUES('ms-session','1765281600000','Millis timestamp session');
         INSERT INTO messages VALUES(1,'iso-session','user','hello iso','2026-12-09T12:00:05Z');
         INSERT INTO messages VALUES(2,'ms-session','user','hello ms','1765281605000');"#,
    )
    .unwrap();
    drop(db);
    let native = NativeSessions::new(home, &[AGENT.into()]);
    native.refresh().unwrap();
    let page = native
        .query(SessionQuery {
            agent: Some(AGENT.into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page.items.len(), 2);
    let iso = page
        .items
        .iter()
        .find(|item| item.native_id == "iso-session")
        .unwrap();
    assert_eq!(iso.created_at.as_deref(), Some("2026-12-09T12:00:00.000Z"));
    assert_eq!(iso.updated_at.as_deref(), Some("2026-12-09T12:00:05.000Z"));
    let conversation = native.conversation(&iso.id, None, None).unwrap();
    assert_eq!(conversation.items.len(), 1);
    assert_eq!(conversation.items[0].text.as_deref(), Some("hello iso"));
    assert_eq!(
        conversation.items[0].timestamp.as_deref(),
        Some("2026-12-09T12:00:05.000Z")
    );
}

#[test]
fn on_demand_receipts_use_profile_session_and_cwd_across_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let root = home.join("project");
    let cwd = root.join("src");
    std::fs::create_dir_all(&cwd).unwrap();
    for (path, ok) in [
        (home.join(".hermes/state.db"), true),
        (home.join(".hermes/profiles/other/state.db"), false),
    ] {
        let db = fixture(&path);
        db.execute_batch("ALTER TABLE sessions ADD COLUMN cwd TEXT;
            ALTER TABLE sessions ADD COLUMN git_repo_root TEXT;
            INSERT INTO sessions (id,started_at) VALUES('session-b',1700000001);
            WITH RECURSIVE n(x) AS (VALUES(100) UNION ALL SELECT x+1 FROM n WHERE x<10200)
            INSERT INTO messages(id,session_id,role,timestamp,tool_calls) SELECT x,'session-a','assistant',1700000000+x,'[]' FROM n;").unwrap();
        db.execute(
            "UPDATE sessions SET cwd=?1,git_repo_root=?2",
            params![cwd.to_str(), root.to_str()],
        )
        .unwrap();
        for (n, id) in ["session-a", "session-b"].iter().enumerate() {
            let calls = serde_json::json!([{"id":"same","function":{"name":"write_file","arguments":{"path":format!("{id}.md")}}}]);
            db.execute("INSERT INTO messages(id,session_id,role,timestamp,tool_calls) VALUES(?1,?2,'assistant',1700030000,?3)",
                params![11000+n as i64,id,calls.to_string()]).unwrap();
            db.execute("INSERT INTO messages(id,session_id,role,timestamp,tool_call_id,content) VALUES(?1,?2,'tool',1700031000,'same',?3)",
                params![13000+n as i64,id,serde_json::json!({"success":ok && n==0}).to_string()]).unwrap();
        }
        db.execute_batch("WITH RECURSIVE n(x) AS (VALUES(11500) UNION ALL SELECT x+1 FROM n WHERE x<12200)
            INSERT INTO messages(id,session_id,role,timestamp,tool_calls) SELECT x,'session-b','assistant',1700000000+x,'[]' FROM n;").unwrap();
    }
    let sessions = NativeSessions::new(home, &[AGENT.into()]);
    sessions.refresh().unwrap();
    assert!(
        sessions
            .lock()
            .unwrap()
            .files
            .values()
            .all(|f| f.deliverable_writes.is_empty())
    );
    let sources = std::collections::BTreeSet::from([AGENT.to_owned()]);
    for _ in 0..2 {
        let data = sessions
            .deliverable_writes(&[], &sources, &|| true)
            .unwrap();
        assert_eq!(data.writes.len(), 1);
        assert_eq!(
            data.writes[0].files[0].path,
            cwd.join("session-a.md").to_str().unwrap()
        );
    }
    sessions.set_enabled(AGENT, false).unwrap();
    assert!(
        sessions
            .deliverable_writes(&[], &sources, &|| true)
            .unwrap()
            .writes
            .is_empty()
    );
}
