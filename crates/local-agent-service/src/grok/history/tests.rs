use super::*;
use rusqlite::{Connection, params};

#[test]
fn daemon_reads_only_current_ordered_messages_and_legacy_chunks_are_joined() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let dir = root.join("agent-host/sessions/active");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("meta.json"),
        r#"{"sessionId":"active","title":"Active","workspacePaths":["/project"]}"#,
    )
    .unwrap();
    let db = Connection::open(dir.join("session.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE ItemTable(key TEXT PRIMARY KEY,value TEXT);CREATE TABLE cursorDiskKV(key TEXT PRIMARY KEY,value BLOB)").unwrap();
    let root_id = "11".repeat(32);
    db.execute(
        "INSERT INTO ItemTable VALUES('agentHost:sessionManifest',?1)",
        [
            json!({"manifestVersion":1,"sessionId":"active","latestRootBlobIdHex":root_id})
                .to_string(),
        ],
    )
    .unwrap();
    let mut ordered: Vec<u8> = vec![];
    for (key, text, role) in [
        (0x21, "old branch", "assistant"),
        (0x22, "<user_query>hello</user_query>", "user"),
        (0x23, "world", "assistant"),
    ] {
        let bytes = [key; 32];
        let id = format!("{key:02x}").repeat(32);
        db.execute(
            "INSERT INTO cursorDiskKV VALUES(?1,?2)",
            params![
                format!("agentKv:blob:{id}"),
                json!({"role":role,"content":if key==0x23 {
                    json!([{"type":"text","text":text},{"type":"tool-call","toolName":"read","args":{}}])
                } else {json!(text)}}).to_string().into_bytes()
            ],
        )
        .unwrap();
        if key != 0x21 {
            ordered.extend([10, 32]);
            ordered.extend(bytes);
        }
    }
    db.execute(
        "INSERT INTO cursorDiskKV VALUES(?1,?2)",
        params![format!("agentKv:blob:{root_id}"), ordered],
    )
    .unwrap();
    drop(db);
    let legacy = root.join("sessions/project/older");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(
        legacy.join("summary.json"),
        r#"{"generated_title":"Older","current_model_id":"model-a"}"#,
    )
    .unwrap();
    let chunks=["one ","two"].map(|text|json!({"params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}}}).to_string()).join("\n");
    fs::write(legacy.join("updates.jsonl"), chunks).unwrap();

    let first = fingerprint(&root).unwrap();
    let body = String::from_utf8(snapshot(&root).unwrap()).unwrap();
    let lines: Vec<Value> = body
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(lines[0]["snapshot"], lines.last().unwrap()["commit"]);
    assert_eq!(lines[0]["records"], lines.len() - 2);
    assert!(!body.contains("old branch"));
    let session = |name: &str| {
        lines
            .iter()
            .find(|l| l["fact"]["kind"] == "session" && l["fact"]["value"]["nativeId"] == name)
            .unwrap()
    };
    let events = session("active")["conversation"].as_array().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e["kind"] == "message")
            .map(|e| e["text"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["hello", "world"]
    );
    assert_eq!(events[1]["responseId"], events[2]["responseId"]);
    assert_eq!(
        lines
            .iter()
            .filter(
                |l| l["fact"]["kind"] == "response" && l["fact"]["value"]["sessionRef"] == "active"
            )
            .count(),
        1
    );
    assert_eq!(session("older")["conversation"][0]["text"], "one two");
    fs::write(dir.join("grok-session-model"), "model-b").unwrap();
    assert_ne!(first, fingerprint(&root).unwrap());
}
