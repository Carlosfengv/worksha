use super::*;
use crate::{
    model_usage::UsageQuery,
    observation::{ObservationStore, sql::History},
};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, sync::atomic::Ordering};

fn query(agent: &str) -> UsageQuery {
    UsageQuery {
        agent: agent.into(),
        source: "native".into(),
        days: None,
        window: None,
        model: None,
        provider: None,
        cursor: None,
    }
}

fn at() -> DateTime<Utc> {
    "2026-10-20T12:00:00Z".parse().unwrap()
}

fn write(home: &Path, id: &str, calls: &[(&str, &str, Option<u64>)]) -> std::path::PathBuf {
    let root = home.join(".claude/projects/fixture");
    fs::create_dir_all(&root).unwrap();
    let path = root.join(format!("{id}.jsonl"));
    let mut raw = format!(
        "{}\n",
        json!({"type":"user","sessionId":id,"uuid":"turn","timestamp":"2026-10-18T00:00:00Z","message":{"content":"private-user-sentinel"}})
    );
    for (i, (model, when, input)) in calls.iter().enumerate() {
        let row = json!({
            "type":"assistant","sessionId":id,"uuid":format!("a{i}"),"timestamp":when,
            "message":{"id":format!("private-response-{id}-{i}"),"model":model,
                "content":[{"type":"text","text":"private-body-sentinel"}],
                "usage":input.map(|n| json!({"input_tokens":n,"output_tokens":2,"cache_read_input_tokens":1}))}
        });
        raw.push_str(&row.to_string());
        raw.push('\n');
    }
    fs::write(&path, raw).unwrap();
    path
}

fn sessions(home: &Path, data: &Path) -> NativeSessions {
    NativeSessions::new(home.to_path_buf(), &["claude".into()]).with_usage_cache(data)
}

fn saved(sessions: &NativeSessions) -> Vec<String> {
    let db = sessions.usage_store.as_ref().unwrap().db.lock().unwrap();
    db.prepare("SELECT summary FROM session_usage_v1 ORDER BY file_key")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn restart_reuses_only_current_authorized_statistics_and_forgets_revoked_sources() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let calls = [
        ("model-a", "2026-10-19T10:00:00Z", Some(2)),
        ("model-a", "2026-10-19T11:00:00Z", Some(5)),
    ];
    let first = write(home.path(), "private-session-one", &calls);
    let second = write(home.path(), "private-session-two", &calls);
    let raw = fs::read(&first).unwrap();
    let open = || sessions(home.path(), data.path());
    let q = query("claude");
    let count = |s: &NativeSessions| {
        s.indexed_usage(&q, at(), false).unwrap().unwrap()["summary"]["attempts"]
            .as_u64()
            .unwrap()
    };
    let initial = open();
    initial.refresh().unwrap();
    let original = saved(&initial);
    assert_eq!(original.len(), 2);
    for raw in &original {
        assert!(!raw.contains("private-"));
        assert!(!raw.contains(home.path().to_str().unwrap()));
        let data: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(data["groups"].as_array().unwrap().len(), 1);
        assert_eq!(data["groups"][0]["model"], "model-a");
        assert_eq!(data["groups"][0]["totals"]["attempts"], 2);
        assert_eq!(data["groups"][0]["totals"]["usage"]["totalTokens"], 13);
    }
    assert_eq!(count(&initial), 4);
    assert_eq!(fs::read(&first).unwrap(), raw);
    drop(initial);
    let restarted = open();
    assert_eq!(count(&restarted), 0, "disk alone cannot authorize data");
    restarted.refresh().unwrap();
    let store = restarted.usage_store.as_ref().unwrap();
    assert_eq!(store.hits.load(Ordering::Relaxed), 2);
    assert_eq!(count(&restarted), 4);
    let writes = || store.db.lock().unwrap().total_changes();
    let before = writes();
    restarted.refresh().unwrap();
    assert_eq!(writes(), before, "unchanged scan wrote SQL rows");
    fs::remove_file(second).unwrap();
    assert_eq!(count(&restarted), 4);
    restarted.refresh().unwrap();
    assert_eq!(count(&restarted), 2);
    assert_eq!(saved(&restarted).len(), 1);
    write(
        home.path(),
        "private-session-one",
        &[calls[0], ("model-b", calls[1].1, Some(9))],
    );
    restarted.refresh().unwrap();
    let report = restarted.indexed_usage(&q, at(), false).unwrap().unwrap();
    assert_eq!(report["summary"]["usage"]["totalTokens"], 17);
    assert_eq!(report["items"][0]["model"], "model-b");
    assert_eq!(saved(&restarted).len(), 1);
    restarted.set_enabled("claude", false).unwrap();
    assert_eq!(count(&restarted), 0);
    assert!(saved(&restarted).is_empty());
    restarted.set_enabled("claude", true).unwrap();
    assert_eq!(count(&restarted), 0);
    restarted.refresh().unwrap();
    assert_eq!(count(&restarted), 2);
}

#[test]
fn page_changes_reuse_the_same_report_and_reject_stale_cursors_after_an_edit() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let names: Vec<_> = (0..25).map(|i| format!("model-{i:02}")).collect();
    let calls: Vec<_> = names
        .iter()
        .map(|model| (model.as_str(), "2026-10-19T10:00:00Z", Some(1)))
        .collect();
    let file = write(home.path(), "page", &calls);
    let s = sessions(home.path(), data.path());
    s.refresh().unwrap();
    let mut q = query("claude");
    let first = s.indexed_usage(&q, at(), false).unwrap().unwrap();
    assert_eq!(first["total"], 25);
    assert_eq!(first["items"].as_array().unwrap().len(), 20);
    q.cursor = Some(first["nextCursor"].as_str().unwrap().to_string());
    let store = s.usage_store.as_ref().unwrap();
    let cached = || store.reports.lock().unwrap()[0].report.clone();
    let original = cached();
    s.lock()
        .unwrap()
        .sources
        .iter_mut()
        .find(|x| x.agent_id == "claude")
        .unwrap()
        .status = "scanning".into();
    let next = s.indexed_usage(&q, at(), false).unwrap().unwrap();
    assert!(Arc::ptr_eq(&cached(), &original));
    assert_eq!(next["sourceState"], "scanning");
    assert_eq!(next["summary"], first["summary"]);
    assert_eq!(next["items"].as_array().unwrap().len(), 5);
    assert_eq!(next["items"][0]["model"], "model-20");
    write(home.path(), "page", &calls[..24]);
    s.refresh().unwrap();
    assert!(s.indexed_usage(&q, at(), false).is_err());
    drop(s);
    fs::remove_file(file).unwrap();
    let s = sessions(home.path(), data.path());
    s.refresh().unwrap();
    assert!(
        saved(&s).is_empty(),
        "startup with an empty directory must prune stale entries"
    );
}

#[test]
fn rollups_match_the_full_sql_projection_at_exact_window_edges_and_after_clock_reversal() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let calls = [
        ("shared", "2026-10-19T11:00:00Z", Some(2)),
        ("shared", "2026-10-19T12:00:00Z", Some(7)),
        ("shared", "2026-10-19T13:00:00Z", Some(1)),
        ("other", "2026-10-20T11:59:59Z", None),
        ("other", "2026-10-20T12:00:00Z", Some(0)),
        ("other", "2026-10-20T12:00:01Z", Some(2)),
        ("unknown", "", None),
        ("unknown", "", Some(1)),
    ];
    for id in ["z", "a"] {
        write(home.path(), id, &calls);
    }
    let sessions = sessions(home.path(), data.path());
    sessions.refresh().unwrap();
    let mut h = History::open(data.path()).unwrap();
    h.refresh(&[]).unwrap();
    let catalog = sessions.project_catalog().unwrap();
    h.sync_native_catalog("test".into(), &HashMap::new(), &catalog.calls)
        .unwrap();
    for source in ["native", "unified"] {
        if source == "native" {
            h.sync_native_models(&catalog, "claude").unwrap();
        } else {
            h.sync_unified_native_models(&catalog).unwrap();
        }
        for agent in ["claude", "claude-code-cli", "claude-unknown", "unknown"] {
            for days in [None, Some(1), Some(7)] {
                for model in [None, Some("SHARED".into())] {
                    let q = UsageQuery {
                        source: source.into(),
                        days,
                        model,
                        ..query(agent)
                    };
                    for offset in [-1, 0, 1, 1001, 0] {
                        let now = at() + chrono::Duration::milliseconds(offset);
                        let actual = h
                            .indexed_model_usage(&sessions, &q, now, false)
                            .unwrap()
                            .unwrap();
                        let expected = h
                            .model_usage(q.clone(), catalog.as_of.clone(), "ready".into(), now)
                            .unwrap();
                        for field in [
                            "summary",
                            "items",
                            "providers",
                            "total",
                            "missingTime",
                            "sourceAsOf",
                            "asOf",
                        ] {
                            assert_eq!(actual[field], expected[field], "{field} {q:?} {offset}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn database_sources_keep_cumulative_only_usage_separate_and_replace_edited_messages() {
    use crate::sessions::opencode_tests;
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let db = opencode_tests::fixture(home.path());
    let message = |n: usize| {
        json!({"role":"assistant","modelID":"actual-model","providerID":"fixture",
        "time":{"completed":2000},"tokens":{"input":n,"output":2}})
    };
    opencode_tests::message(&db, "model", 1000, message(3));
    let hermes = home.path().join(".hermes");
    fs::create_dir_all(&hermes).unwrap();
    Connection::open(hermes.join("state.db")).unwrap().execute_batch(
        "CREATE TABLE sessions(id TEXT PRIMARY KEY,started_at REAL,input_tokens INTEGER,output_tokens INTEGER);
         CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT,role TEXT,content TEXT,timestamp REAL);
         INSERT INTO sessions VALUES('test',1700000000,20,30);
         INSERT INTO messages VALUES(1,'test','user','private-hermes-body',1700000001);"
    ).unwrap();
    let open = || {
        let s = NativeSessions::new(home.path().into(), &["opencode".into(), "hermes".into()])
            .with_usage_cache(data.path());
        s.refresh().unwrap();
        s
    };
    let s = open();
    let rows = saved(&s);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|raw| {
        let v: Value = serde_json::from_str(raw).unwrap();
        v["groups"] == json!([]) && v["cumulative"]["totalTokens"] == 50
    }));
    let report = |s: &NativeSessions, agent| {
        s.indexed_usage(&query(agent), at(), false)
            .unwrap()
            .unwrap()
    };
    assert_eq!(report(&s, "hermes")["summary"]["attempts"], 0);
    assert_eq!(report(&s, "opencode")["summary"]["usage"]["totalTokens"], 5);
    drop(s);
    db.execute(
        "UPDATE message SET data=?1 WHERE id='model'",
        [message(8).to_string()],
    )
    .unwrap();
    let s = open();
    assert_eq!(
        s.usage_store.as_ref().unwrap().hits.load(Ordering::Relaxed),
        1
    );
    assert_eq!(
        report(&s, "opencode")["summary"]["usage"]["totalTokens"],
        10
    );
}

#[test]
fn corrupt_cache_is_rebuilt_and_late_gateway_evidence_requires_reconciliation() {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    write(
        home.path(),
        "id",
        &[("first", "2026-10-19T10:00:00Z", Some(3))],
    );
    let s = sessions(home.path(), data.path());
    s.refresh().unwrap();
    let original = saved(&s);
    s.usage_store
        .as_ref()
        .unwrap()
        .db
        .lock()
        .unwrap()
        .execute("UPDATE session_usage_v1 SET summary='{}'", [])
        .unwrap();
    drop(s);
    let s = sessions(home.path(), data.path());
    s.refresh().unwrap();
    assert_eq!(saved(&s), original);
    let mut h = History::open(data.path()).unwrap();
    h.refresh(&[]).unwrap();
    let q = query("claude");
    assert_eq!(
        h.indexed_model_usage(&s, &q, at(), false).unwrap().unwrap()["summary"]["attempts"],
        1
    );
    let store = ObservationStore::open(data.path()).unwrap();
    let row = serde_json::from_value(json!({
        "id":"gateway","agentId":"claude","provider":"fixture","bindingRevision":1,
        "endpoint":"https://fixture.invalid","model":"first","protocol":"messages",
        "responseId":"private-response-id-0","startedAt":"2026-10-19T10:00:00Z",
        "status":"success","revision":1,"usage":{"totalTokens":6}
    }))
    .unwrap();
    store.save(&row).unwrap();
    h.refresh(&[]).unwrap();
    for source in ["native", "unified"] {
        let q = UsageQuery {
            source: source.into(),
            ..query("claude")
        };
        assert!(
            h.indexed_model_usage(&s, &q, at(), false)
                .unwrap()
                .is_none()
        );
    }
}
