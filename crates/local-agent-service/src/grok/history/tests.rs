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

#[test]
fn snapshot_sanitizes_for_fact_publication_and_keeps_latest_events_on_long_sessions() {
    use local_agent_core::domain as d;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let dir = root.join("agent-host/sessions/long");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("meta.json"),
        r#"{"sessionId":"long","title":"Bad\u001b\u0000Title","workspacePaths":["/tmp/   "]}"#,
    )
    .unwrap();
    // cachedReadTokens > inputTokens and reasoningTokens > outputTokens must not fail FactPublication
    fs::write(
        dir.join("usage.json"),
        json!({
            "session": {
                "inputTokens": 100,
                "cachedReadTokens": 500,
                "outputTokens": 50,
                "reasoningTokens": 200,
                "totalTokens": 850
            },
            "turns": [{
                "endedAt": 1765296000000_i64,
                "modelCalls": 1,
                "inputTokens": 10,
                "cachedReadTokens": 90,
                "outputTokens": 5,
                "reasoningTokens": 20
            }]
        })
        .to_string(),
    )
    .unwrap();
    // Empty 0-byte WAL without -shm should open cleanly via immutable=1
    fs::write(dir.join("session.sqlite-wal"), b"").unwrap();
    let db = Connection::open(dir.join("session.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE ItemTable(key TEXT PRIMARY KEY,value TEXT);CREATE TABLE cursorDiskKV(key TEXT PRIMARY KEY,value BLOB)").unwrap();
    let root_id = "aa".repeat(32);
    db.execute(
        "INSERT INTO ItemTable VALUES('agentHost:sessionManifest',?1)",
        [
            json!({"manifestVersion":1,"sessionId":"long","latestRootBlobIdHex":root_id})
                .to_string(),
        ],
    )
    .unwrap();
    let mut ordered: Vec<u8> = vec![];
    // 80 turns * 3 events per turn = 240 events > MAX_EVENTS (200)
    for idx in 0..80u16 {
        let mut u_bytes = [0u8; 32];
        u_bytes[0] = 1;
        u_bytes[1..3].copy_from_slice(&idx.to_be_bytes());
        let u_id: String = u_bytes.iter().map(|b| format!("{b:02x}")).collect();
        db.execute(
            "INSERT INTO cursorDiskKV VALUES(?1,?2)",
            params![
                format!("agentKv:blob:{u_id}"),
                json!({"role":"user","content":format!("\n<user_query>\nask-{idx}\n</user_query>\n")})
                    .to_string()
                    .into_bytes()
            ],
        )
        .unwrap();
        ordered.extend([10, 32]);
        ordered.extend(u_bytes);

        let mut a_bytes = [0u8; 32];
        a_bytes[0] = 2;
        a_bytes[1..3].copy_from_slice(&idx.to_be_bytes());
        let a_id: String = a_bytes.iter().map(|b| format!("{b:02x}")).collect();
        db.execute(
            "INSERT INTO cursorDiskKV VALUES(?1,?2)",
            params![
                format!("agentKv:blob:{a_id}"),
                json!({
                    "role": "assistant",
                    "model": if idx == 79 { "" } else { "grok\u{0007}-code" },
                    "content": [
                        {"type": "reasoning", "text": format!("think-{idx}")},
                        {"type": "text", "text": format!("reply-{idx}")}
                    ]
                })
                .to_string()
                .into_bytes()
            ],
        )
        .unwrap();
        ordered.extend([10, 32]);
        ordered.extend(a_bytes);
    }
    db.execute(
        "INSERT INTO cursorDiskKV VALUES(?1,?2)",
        params![format!("agentKv:blob:{root_id}"), ordered],
    )
    .unwrap();
    drop(db);

    // Also add a legacy session with blank current_model_id and malformed signals.json
    let legacy = root.join("sessions/proj/legacy-bad");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(
        legacy.join("summary.json"),
        r#"{"generated_title":"   ","current_model_id":"   "}"#,
    )
    .unwrap();
    fs::write(legacy.join("signals.json"), "{truncated").unwrap();
    fs::write(
        legacy.join("updates.jsonl"),
        format!(
            "{}\n{}\n",
            json!({"params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"legacy-hi"}}}}),
            json!({"params":{"update":{"sessionUpdate":"tool_call","title":"bash","rawInput":{"cmd":"ls"}}}})
        ),
    )
    .unwrap();

    let body = String::from_utf8(snapshot(&root).unwrap()).unwrap();
    let lines: Vec<Value> = body
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let records: Vec<d::facts::FactCandidate> = lines[1..lines.len() - 1]
        .iter()
        .map(|row| serde_json::from_value(row["fact"].clone()).unwrap())
        .collect();

    // Verify all emitted facts pass FactPublication::accept + finish strictly.
    let rev = lines[0]["snapshot"].as_str().unwrap().to_owned();
    let identity = d::facts::FactIdentity {
        provider_key: "dev.grok-build.cli:domain.session-source@1:history".into(),
        source_id: "dev.grok-build.cli:history".into(),
        implementation_identity: "a".repeat(64),
        epoch: 1u64.into(),
        grant_revision: 1u64.into(),
        observed_at: "2026-12-09T12:00:00Z".into(),
        evidence: d::facts::EvidenceLevel::SourceReported,
    };
    let mut publication = d::facts::publication::FactPublication::new(
        identity,
        vec![crate::grok::PRODUCT.into()],
        vec![
            d::facts::FactKind::Project,
            d::facts::FactKind::Session,
            d::facts::FactKind::Response,
            d::facts::FactKind::Activity,
        ],
    )
    .unwrap();
    for (batch_id, chunk) in records.chunks(256).enumerate() {
        publication
            .accept(d::facts::FactBatch {
                batch_id: (batch_id as u64).into(),
                source_revision: rev.clone(),
                records: chunk.to_vec(),
            })
            .unwrap();
    }
    publication
        .finish(&d::Checkpoint {
            source_revision: rev,
            batches: (records.len().div_ceil(256) as u64).into(),
            records: (records.len() as u64).into(),
            complete: true,
            coverage: d::Coverage::Partial,
        })
        .unwrap();

    // Latest events were kept (not oldest!) and last turn's timestamp attached to the latest response.
    let long_session = lines
        .iter()
        .find(|l| l["fact"]["kind"] == "session" && l["fact"]["value"]["nativeId"] == "long")
        .unwrap();
    let events = long_session["conversation"].as_array().unwrap();
    assert_eq!(events.len(), MAX_EVENTS);
    assert_eq!(events.last().unwrap()["text"], "reply-79");
    assert!(events.iter().any(|e| e["text"] == "ask-79"));
    assert!(!events.iter().any(|e| e["text"] == "ask-0"));
    assert_eq!(long_session["fact"]["value"]["partial"], true);

    let last_resp = lines
        .iter()
        .rfind(|l| l["fact"]["kind"] == "response" && l["fact"]["value"]["sessionRef"] == "long")
        .unwrap();
    assert_eq!(
        last_resp["fact"]["value"]["nativeId"],
        events.last().unwrap()["responseId"]
    );
    assert!(last_resp["fact"]["value"]["occurredAt"].is_string());

    // Legacy session survived malformed signals.json and tool_call has assistant role.
    let legacy_session = lines
        .iter()
        .find(|l| l["fact"]["kind"] == "session" && l["fact"]["value"]["nativeId"] == "legacy-bad")
        .unwrap();
    assert_eq!(legacy_session["fact"]["value"]["partial"], true);
    let legacy_events = legacy_session["conversation"].as_array().unwrap();
    assert_eq!(legacy_events[1]["kind"], "tool-call");
    assert_eq!(legacy_events[1]["role"], "assistant");
}

#[test]
fn daemon_attaches_per_turn_timestamps_usage_and_model_across_all_turns() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let dir = root.join("agent-host/sessions/multi-turn");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("meta.json"),
        r#"{"sessionId":"multi-turn","title":"Multi Turn","workspacePaths":["/project"]}"#,
    )
    .unwrap();
    fs::write(dir.join("grok-session-model"), "grok-4.6").unwrap();
    fs::write(
        dir.join("usage.json"),
        json!({
            "session": { "inputTokens": 300, "outputTokens": 70, "totalTokens": 370 },
            "turns": [
                { "endedAt": 1765292400000_i64, "modelCalls": 2, "inputTokens": 100, "outputTokens": 20 },
                { "endedAt": 1765296000000_i64, "modelCalls": 1, "inputTokens": 200, "outputTokens": 50 }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let db = Connection::open(dir.join("session.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE ItemTable(key TEXT PRIMARY KEY,value TEXT);CREATE TABLE cursorDiskKV(key TEXT PRIMARY KEY,value BLOB)").unwrap();
    let root_id = "bb".repeat(32);
    db.execute(
        "INSERT INTO ItemTable VALUES('agentHost:sessionManifest',?1)",
        [
            json!({"manifestVersion":1,"sessionId":"multi-turn","latestRootBlobIdHex":root_id})
                .to_string(),
        ],
    )
    .unwrap();
    let mut ordered: Vec<u8> = vec![];
    for (key, role, text) in [
        (0x31, "user", "<user_query>turn one</user_query>"),
        (0x32, "assistant", "step one"),
        (0x33, "assistant", "answer one"),
        (0x34, "user", "<user_query>turn two</user_query>"),
        (0x35, "assistant", "answer two"),
    ] {
        let bytes = [key; 32];
        let id = format!("{key:02x}").repeat(32);
        db.execute(
            "INSERT INTO cursorDiskKV VALUES(?1,?2)",
            params![
                format!("agentKv:blob:{id}"),
                json!({"role": role, "content": text})
                    .to_string()
                    .into_bytes()
            ],
        )
        .unwrap();
        ordered.extend([10, 32]);
        ordered.extend(bytes);
    }
    db.execute(
        "INSERT INTO cursorDiskKV VALUES(?1,?2)",
        params![format!("agentKv:blob:{root_id}"), ordered],
    )
    .unwrap();
    drop(db);

    let body = String::from_utf8(snapshot(&root).unwrap()).unwrap();
    let responses: Vec<Value> = body
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .filter(|l| l["fact"]["kind"] == "response")
        .collect();
    assert_eq!(responses.len(), 3);
    for r in &responses {
        assert_eq!(r["fact"]["value"]["model"], "grok-4.6");
        assert!(r["fact"]["value"]["occurredAt"].is_string());
    }
    // Turn 1 had two assistant messages: usage attaches once on its final response (no double count).
    assert!(responses[0]["fact"]["value"]["usage"]["totalTokens"].is_null());
    assert_eq!(responses[1]["fact"]["value"]["usage"]["totalTokens"], "120");
    assert_eq!(responses[2]["fact"]["value"]["usage"]["totalTokens"], "250");
    assert_ne!(
        responses[1]["fact"]["value"]["occurredAt"],
        responses[2]["fact"]["value"]["occurredAt"]
    );
}

#[test]
fn grok_titles_prefer_listing_projection_and_clean_first_user_prompt_over_uuid() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();

    // Case 1: Daemon session with missing meta.json title but authoritative listingProjection title.
    let sid1 = "019b7a2f-1111-7000-8000-000000000001";
    let dir1 = root.join(format!("agent-host/sessions/{sid1}"));
    fs::create_dir_all(&dir1).unwrap();
    fs::write(
        dir1.join("meta.json"),
        json!({"sessionId": sid1, "title": "New Session"}).to_string(),
    )
    .unwrap();
    let db1 = Connection::open(dir1.join("session.sqlite")).unwrap();
    db1.execute_batch("CREATE TABLE ItemTable(key TEXT PRIMARY KEY,value TEXT);CREATE TABLE cursorDiskKV(key TEXT PRIMARY KEY,value BLOB)").unwrap();
    let root1 = "cc".repeat(32);
    db1.execute(
        "INSERT INTO ItemTable VALUES('agentHost:sessionManifest',?1)",
        [json!({"manifestVersion":1,"sessionId":sid1,"latestRootBlobIdHex":root1}).to_string()],
    )
    .unwrap();
    db1.execute(
        "INSERT INTO ItemTable VALUES('agentHost:listingProjection',?1)",
        [json!({"title":"修复网关延迟","updatedAtMs":1765296000000_i64}).to_string()],
    )
    .unwrap();
    db1.execute(
        "INSERT INTO cursorDiskKV VALUES(?1,?2)",
        params![format!("agentKv:blob:{root1}"), Vec::<u8>::new()],
    )
    .unwrap();
    drop(db1);

    // Case 2: Daemon session without meta/projection title and T3/XML-wrapped user_info + user_query.
    let sid2 = "019b7a2f-2222-7000-8000-000000000002";
    let dir2 = root.join(format!("agent-host/sessions/{sid2}"));
    fs::create_dir_all(&dir2).unwrap();
    fs::write(
        dir2.join("meta.json"),
        json!({"sessionId": sid2}).to_string(),
    )
    .unwrap();
    let db2 = Connection::open(dir2.join("session.sqlite")).unwrap();
    db2.execute_batch("CREATE TABLE ItemTable(key TEXT PRIMARY KEY,value TEXT);CREATE TABLE cursorDiskKV(key TEXT PRIMARY KEY,value BLOB)").unwrap();
    let root2 = "dd".repeat(32);
    db2.execute(
        "INSERT INTO ItemTable VALUES('agentHost:sessionManifest',?1)",
        [json!({"manifestVersion":1,"sessionId":sid2,"latestRootBlobIdHex":root2}).to_string()],
    )
    .unwrap();
    let msg_bytes = [0x41u8; 32];
    let msg_id = "41".repeat(32);
    db2.execute(
        "INSERT INTO cursorDiskKV VALUES(?1,?2)",
        params![
            format!("agentKv:blob:{msg_id}"),
            json!({
                "role": "user",
                "content": "<user_info>workspace=/repo</user_info>\n<user_query>\n排查 T3 Grok 会话标题异常\n详细说明\n</user_query>"
            })
            .to_string()
            .into_bytes()
        ],
    )
    .unwrap();
    let mut ordered = vec![10u8, 32];
    ordered.extend(msg_bytes);
    db2.execute(
        "INSERT INTO cursorDiskKV VALUES(?1,?2)",
        params![format!("agentKv:blob:{root2}"), ordered],
    )
    .unwrap();
    drop(db2);

    // Case 3: Legacy session where generated_title is empty "" so session_summary must be used.
    let leg1 = root.join("sessions/proj/019b7a2f-3333-7000-8000-000000000003");
    fs::create_dir_all(&leg1).unwrap();
    fs::write(
        leg1.join("summary.json"),
        r#"{"generated_title":"","session_summary":"总结来自 session_summary"}"#,
    )
    .unwrap();
    fs::write(leg1.join("updates.jsonl"), "").unwrap();

    // Case 4: Legacy session with blank generated_title & summary falls back to first user message.
    let leg2 = root.join("sessions/proj/019b7a2f-4444-7000-8000-000000000004");
    fs::create_dir_all(&leg2).unwrap();
    fs::write(
        leg2.join("summary.json"),
        r#"{"generated_title":"   ","session_summary":""}"#,
    )
    .unwrap();
    fs::write(
        leg2.join("updates.jsonl"),
        format!(
            "{}\n",
            json!({"params":{"update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"<context>meta</context>\n首条用户消息标题"}}}})
        ),
    )
    .unwrap();

    let body = String::from_utf8(snapshot(&root).unwrap()).unwrap();
    let lines: Vec<Value> = body
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let title_of = |id: &str| {
        lines
            .iter()
            .find(|l| l["fact"]["kind"] == "session" && l["fact"]["value"]["nativeId"] == id)
            .unwrap()["fact"]["value"]["title"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(title_of(sid1), "修复网关延迟");
    assert_eq!(title_of(sid2), "排查 T3 Grok 会话标题异常");
    assert_eq!(
        title_of("019b7a2f-3333-7000-8000-000000000003"),
        "总结来自 session_summary"
    );
    assert_eq!(
        title_of("019b7a2f-4444-7000-8000-000000000004"),
        "首条用户消息标题"
    );
}
