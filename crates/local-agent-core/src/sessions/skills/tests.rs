use super::*;
use serde_json::json;
use std::{fs, io::Write as _};

fn inspect(native: &NativeSessions, insights: bool, writes: bool) -> SkillObservation {
    native
        .skill_observation(SkillQuery {
            filter: &SkillFilter {
                calls: true,
                ..Default::default()
            },
            today: Utc::now().date_naive(),
            offset: 0,
            insights,
            quality: insights.then_some(&Default::default()),
            include_writes: writes,
            feedback: &Default::default(),
            authorized: &SKILL_AGENTS.map(String::from).into(),
            hidden: &[],
            visible: &|_| true,
        })
        .unwrap()
}

#[test]
fn skill_observation_tasks_use_only_visible_results_and_ordered_retry_evidence() {
    use crate::plugin::platform::SkillTaskFeedback;

    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let path = root.join(".claude/projects/fixture");
    fs::create_dir_all(&path).unwrap();
    let mut log = fs::File::create(path.join("task.jsonl")).unwrap();
    let mut second = 0;
    let mut add = |role: &str, content: serde_json::Value| {
        second += 1;
        let id = format!("event-{second}");
        let row = json!({
            "type":role, "sessionId":"task", "uuid":id, "cwd":root,
            "timestamp":format!("2026-10-17T10:00:{second:02}Z"),
            "message":{"id":id, "role":role, "content":content}
        });
        writeln!(log, "{row}").unwrap();
    };
    add("user", json!("review a report"));
    for (id, error) in [("first", true), ("second", false)] {
        add(
            "assistant",
            json!([{"type":"tool_use","name":"Skill","id":id,"input":{"skill":"review"}}]),
        );
        add(
            "user",
            json!([{"type":"tool_result","tool_use_id":id,"is_error":error,"content":"private result"}]),
        );
    }
    for (id, name) in [
        ("w1", "report.md"),
        ("w2", "report.md"),
        ("w3", "hidden.md"),
        ("w4", "unconfirmed.md"),
    ] {
        let file = root.join(name);
        fs::write(&file, "fixture").unwrap();
        add(
            "assistant",
            json!([{"type":"tool_use","name":"Write","id":id,"input":{"file_path":file,"content":"fixture"}}]),
        );
        let receipt = if id == "w4" {
            "saved".to_owned()
        } else {
            format!("File created successfully at: {}", file.display())
        };
        add(
            "user",
            json!([{"type":"tool_result","tool_use_id":id,"content":receipt}]),
        );
    }

    // verify returns after the visible file, before the final reply.
    add(
        "assistant",
        json!([{"type":"tool_use","name":"Skill","id":"verify","input":{"skill":"verify"}}]),
    );
    add(
        "user",
        json!([{"type":"tool_result","tool_use_id":"verify","content":"received"}]),
    );
    let native = NativeSessions::new(root.clone(), &["claude".into()]);
    native.refresh().unwrap();
    let query = |writes, votes| {
        native
            .skill_observation(SkillQuery {
                filter: &SkillFilter {
                    calls: true,
                    tasks: true,
                    ..Default::default()
                },
                today: Utc::now().date_naive(),
                offset: 0,
                insights: true,
                quality: Some(&SkillQualityData {
                    task_feedback: Some(votes),
                    ..Default::default()
                }),
                include_writes: writes,
                feedback: &Default::default(),
                authorized: &["claude".into()].into(),
                hidden: &[],
                visible: &|p| !p.ends_with("hidden.md"),
            })
            .unwrap()
    };
    assert_eq!(query(false, BTreeMap::new()).total, 0);
    let first = query(true, BTreeMap::new());
    assert_eq!(first.total, 1, "{first:?}");
    let task = &first.tasks[0];
    assert_eq!((task.file_count, task.rewritten_files), (Some(1), Some(1)));
    assert!(task.files[0].path.ends_with("/report.md"));
    assert_eq!(task.files[0].changes, 2);
    let process = &task.processes[0];
    assert_eq!((process.errors, process.returned), (1, 1));
    assert!(process.recovered && !process.subsequent_reply);
    assert_eq!(process.subsequent_files, Some(1));
    assert_eq!(task.processes[1].subsequent_files, Some(0));
    assert!(!serde_json::to_string(task).unwrap().contains("hidden.md"));
    let vote = SkillTaskFeedback {
        satisfied: true,
        version: "v1".into(),
    };
    let votes = BTreeMap::from([(task.target_id.clone(), vote)]);
    assert!(query(true, votes.clone()).tasks[0].feedback.is_some());

    add(
        "assistant",
        json!([{"type":"text","text":"private final answer"}]),
    );
    native.refresh().unwrap();
    let latest = query(true, votes);
    let updated = &latest.tasks[0];
    assert_ne!(updated.target_id, task.target_id);
    assert!(updated.feedback.is_none() && updated.reply_id.is_some());
    assert!(updated.processes.iter().all(|p| p.subsequent_reply));
    assert_eq!(updated.processes[1].subsequent_files, Some(0));
    let reply_only = query(false, BTreeMap::new());
    assert_eq!(reply_only.tasks[0].processes[0].subsequent_files, None);
    assert_eq!(reply_only.tasks[0].file_count, None);
    assert!(reply_only.tasks[0].files.is_empty());
}

#[test]
fn skill_observation_codex_combines_evidence_without_inventing_tool_calls() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".codex/sessions/2026/10/17");
    fs::create_dir_all(&path).unwrap();
    let mut log = fs::File::create(path.join("rollout-skill.jsonl")).unwrap();
    let ts = "2026-10-17T00:01:00Z";
    let mut row = |kind: &str, payload: serde_json::Value| {
        writeln!(
            log,
            "{}",
            json!({"timestamp":ts,"type":kind,"payload":payload})
        )
        .unwrap()
    };
    row("session_meta", json!({"id":"skills-offline"}));
    row("turn_context", json!({"turn_id":"alpha","model":"fixture"}));
    // The first user message is a public session title. Keep the negative
    // mention case separate from that title and from the private document.
    row(
        "response_item",
        json!({"type":"message","role":"user","content":[{"type":"input_text","text":"Review the build"}]}),
    );
    row(
        "response_item",
        json!({"type":"message","role":"user","content":[{"type":"input_text","text":"Mention cat /skills/skipped/SKILL.md"}]}),
    );
    row(
        "response_item",
        json!({"type":"message","role":"user","content":[{"type":"input_text","text":"<skill>\n<name>build</name>\n<path>/private/skills/build/SKILL.md</path>\nprivate-instructions\n</skill>"}]}),
    );
    for (id, cmd, exit) in [
        ("one", "cat /private/skills/build/SKILL.md", 0),
        ("two", "cat /private/skills/build/SKILL.md", 0),
        ("three", "cat /skills/fail/SKILL.md", 1),
        ("four", "cat /skills/review/SKILL.md", 0),
        ("five", "cat /skills/list/SKILL.md && true", 0),
        ("six", "cat /skills/missing/SKILL.md", 2),
    ] {
        row(
            "response_item",
            json!({"type":"function_call","name":"exec_command","call_id":id,"response_id":"resp","arguments":json!({"cmd":cmd}).to_string()}),
        );
        if exit != 2 {
            row(
                "response_item",
                json!({"type":"function_call_output","call_id":id,"output":format!("Process exited with code {exit}\nOutput:\nprivate-instructions")}),
            );
        }
    }
    for _ in 0..2 {
        row(
            "token_usage_record",
            json!({"turn_id":"alpha","response_id":"resp","usage":{"total_tokens":37},"thread_token_usage":{"total_tokens":998877}}),
        );
    }
    row(
        "response_item",
        json!({"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"private-answer [report](/tmp/test.md)"}]}),
    );
    row("turn_context", json!({"turn_id":"beta"}));
    row(
        "response_item",
        json!({"type":"message","role":"user","content":[{"type":"input_text","text":"<skill><name>build</name><path>/private/skills/build/SKILL.md</path></skill>"}]}),
    );
    row(
        "response_item",
        json!({"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"private-progress"}]}),
    );
    let native = NativeSessions::new(home.path().into(), &["codex".into()]);
    native.refresh().unwrap();
    assert!(inspect(&native, false, true).calls.is_empty());
    let data = inspect(&native, true, true);
    assert_eq!(data.calls.len(), 3, "{data:?}");
    let stats = data.totals.insights.as_ref().unwrap();
    assert_eq!(stats.observed, 3);
    assert_eq!(stats.response_tokens.as_deref(), Some("37"));
    assert_eq!(stats.turn_tokens.as_deref(), Some("37"));
    assert_eq!(
        (stats.covered_turns, stats.replies, stats.outcomes.eligible),
        (1, 1, 1)
    );
    assert_eq!(
        (
            data.totals.returned,
            data.totals.errors,
            data.totals.unknown
        ),
        (0, 0, 0)
    );
    let combined = data
        .calls
        .iter()
        .find_map(|c| {
            c.details
                .as_ref()
                .filter(|d| d.signal == SkillSignal::InjectionAndRead)
        })
        .unwrap();
    assert!(combined.read_id.is_some());
    assert_eq!(combined.response_tokens.as_deref(), Some("37"));
    let versions = data
        .calls
        .iter()
        .filter_map(|call| call.assessment.as_ref()?.version.as_ref())
        .collect::<Vec<_>>();
    assert_eq!(
        versions.len(),
        1,
        "only a nonempty injection has a content fingerprint"
    );
    assert_eq!(
        versions[0].label,
        crate::projects::hash("private-instructions")
    );
    assert_eq!(versions[0].origin, SkillVersionOrigin::Fingerprint);
    assert_eq!(data.totals.quality.as_ref().unwrap().unknown, 3);
    assert_eq!(stats.covered_calls, 2);
    assert_eq!(combined.participants, ["build", "review"]);
    let reply = combined.reply.as_ref().unwrap();
    assert!(reply.shared);
    assert!(
        native
            .conversation("codex:skills-offline", None, Some(&reply.id))
            .is_ok()
    );
    assert!(
        data.calls
            .iter()
            .all(|c| c.session_title == "Review the build")
    );
    let serialized = serde_json::to_string(&data).unwrap();
    assert!(
        !serialized.contains("private-")
            && !serialized.contains("SKILL.md")
            && !serialized.contains("998877")
    );
    native.set_enabled("codex", false).unwrap();
    assert!(inspect(&native, true, true).calls.is_empty());
}

#[test]
fn skill_observation_codex_typed_reads_require_one_literal_doc_and_a_receipt() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".codex/sessions/2026/10/17");
    fs::create_dir_all(&path).unwrap();
    let mut log = fs::File::create(path.join("rollout-argv.jsonl")).unwrap();
    let mut row = |kind: &str, payload: serde_json::Value| {
        writeln!(
            log,
            "{}",
            json!({"timestamp":"2026-10-17T00:01:00Z","type":kind,"payload":payload})
        )
        .unwrap()
    };
    row("session_meta", json!({"id":"argv"}));
    row("turn_context", json!({"turn_id":"t"}));
    row(
        "response_item",
        json!({"type":"custom_tool_call","name":"exec","call_id":"wrapped","input":"opaque"}),
    );
    for (id, command) in [
        ("string", json!("cat /skills/plain/SKILL.md")),
        ("direct", json!(["cat", "/skills/doc/SKILL.md"])),
        (
            "duplicate",
            json!(["/bin/cat", "--", "/skills/doc/SKILL.md"]),
        ),
        (
            "wrapped",
            json!(["/bin/zsh", "-lc", "cat -- '/a b/skills/wrapped/SKILL.md'"]),
        ),
        (
            "other",
            json!(["sh", "-c", "cat /other/skills/doc/SKILL.md"]),
        ),
        ("not-cat", json!(["echo", "/skills/echo/SKILL.md"])),
        (
            "many",
            json!(["cat", "/skills/one/SKILL.md", "/skills/two/SKILL.md"]),
        ),
        (
            "script",
            json!(["bash", "-lc", "cat /skills/unsafe/SKILL.md && true"]),
        ),
        (
            "variable",
            json!(["bash", "-c", "cat /$HOME/skills/var/SKILL.md"]),
        ),
        (
            "extra",
            json!(["sh", "-c", "cat /skills/more/SKILL.md", "extra"]),
        ),
        ("failed", json!(["cat", "/skills/failed/SKILL.md"])),
        ("cancelled", json!(["cat", "/skills/cancelled/SKILL.md"])),
    ] {
        row(
            "event_msg",
            json!({"type":"item_completed","turn_id":"t","item":{
                "id":id,"type":"CommandExecution","command":command,
                "status":if id=="cancelled" {"cancelled"} else {"completed"},
                "exit_code":i32::from(id=="failed")
            }}),
        );
    }
    row(
        "response_item",
        json!({"type":"function_call","name":"exec_command","call_id":"unconfirmed","arguments":{"cmd":["cat","/skills/missing/SKILL.md"]}}),
    );
    let native = NativeSessions::new(home.path().into(), &["codex".into()]);
    native.refresh().unwrap();
    let data = inspect(&native, true, false);
    let mut names: Vec<_> = data
        .calls
        .iter()
        .map(|c| c.name.as_deref().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["doc", "doc", "plain", "wrapped"]);
    assert_eq!(data.totals.insights.unwrap().observed, 4);
    assert!(data.calls.iter().all(|c| c.result == SkillResult::Observed));
}

#[test]
fn skill_observation_undated_count_respects_verdict_and_exact_target() {
    use crate::plugin::platform::SkillVerdict;
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".codex/sessions/2026/10/17");
    fs::create_dir_all(&path).unwrap();
    let mut log = fs::File::create(path.join("rollout-undated.jsonl")).unwrap();
    writeln!(
        log,
        "{}",
        json!({"type":"session_meta","payload":{"id":"no-time"}})
    )
    .unwrap();
    for turn in ["first", "second"] {
        writeln!(
            log,
            "{}",
            json!({"type":"turn_context","payload":{"turn_id":turn}})
        )
        .unwrap();
        writeln!(log, "{}", json!({"type":"response_item","payload":{
            "type":"message","role":"user",
            "content":[{"type":"input_text","text":"<skill><name>demo</name><path>/skills/demo/SKILL.md</path></skill>"}]
        }})).unwrap();
    }
    let native = NativeSessions::new(home.path().into(), &["codex".into(), "hermes".into()]);
    native.refresh().unwrap();
    let query = |filter: &SkillFilter| {
        native
            .skill_observation(SkillQuery {
                filter,
                today: Utc::now().date_naive(),
                offset: 0,
                insights: true,
                quality: Some(&Default::default()),
                include_writes: false,
                feedback: &Default::default(),
                authorized: &SKILL_AGENTS.map(String::from).into(),
                hidden: &[],
                visible: &|_| true,
            })
            .unwrap()
    };
    let mut filter = SkillFilter {
        calls: true,
        ..Default::default()
    };
    let all = query(&filter);
    assert_eq!((all.total, all.undated), (2, 2));
    assert!(
        all.sources
            .iter()
            .any(|s| s.agent == "hermes" && s.status == "missing")
    );
    filter.days = Some(30);
    filter.verdict = Some(SkillVerdict::Fail);
    assert_eq!(query(&filter).undated, 0);
    filter.verdict = Some(SkillVerdict::Unknown);
    filter.target_id = Some(
        all.calls[0]
            .details
            .as_ref()
            .unwrap()
            .contribution
            .target_id
            .clone(),
    );
    let recent = query(&filter);
    assert_eq!((recent.total, recent.undated), (0, 1));
    filter.days = Some(0);
    let exact = query(&filter);
    assert_eq!((exact.total, exact.undated), (1, 1));
}

#[test]
fn skill_observation_hermes_respects_profiles_rewind_outcomes_and_turns() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let path = root.join(".hermes/profiles/team");
    fs::create_dir_all(&path).unwrap();
    let db = rusqlite::Connection::open(path.join("state.db")).unwrap();
    db.execute_batch(r#"CREATE TABLE sessions(id TEXT PRIMARY KEY, source TEXT, started_at REAL,title TEXT,input_tokens INTEGER,output_tokens INTEGER,message_count INTEGER);
      CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT,role TEXT,content TEXT,timestamp REAL,tool_call_id TEXT,tool_calls TEXT,active INTEGER DEFAULT 1,display_metadata TEXT);
      INSERT INTO sessions VALUES('a','cli',1700000000,'test',156,44,12);
      INSERT INTO messages VALUES
        (1,'a','user','fixture',1700000001,NULL,NULL,1,NULL),
        (2,'a','assistant',NULL,1700000002,NULL,'[{"id":"x","function":{"name":"skill_view","arguments":"{\"name\":\"review\"}"}},{"id":"f","function":{"name":"skill_view","arguments":{"name":"review","path":"ref.md"}}},{"id":"l","function":{"name":"skills_list","arguments":{}}}]',1,NULL),
        (3,'a','tool','private-doc',1700000003,'x',NULL,1,NULL),
        (4,'a','assistant',NULL,1700000004,NULL,'[{"id":"w","function":{"name":"write_file","arguments":{"path":"/tmp/report.md"}}}]',1,NULL),
        (5,'a','tool','{"success":true}',1700000005,'w',NULL,1,NULL),
        (6,'a','assistant','private-reply',1700000006,NULL,NULL,1,NULL),
        (7,'a','assistant',NULL,1700000007,NULL,'[{"function":{"name":"skill_view","arguments":{"name":"private-hidden"}}}]',0,NULL),
        (8,'a','assistant',NULL,1700000008,NULL,'[{"function":{"name":"skill_view","arguments":{"name":"private-hidden"}}}]',1,'{"model_only":true}'),
        (9,'a','user','next',1700000009,NULL,NULL,1,NULL),
        (10,'a','assistant',NULL,1700000010,NULL,'[{"id":"bad","function":{"name":"skill_view","arguments":{"name":"missing"}}},{"id":"late","function":{"name":"skill_view","arguments":{"name":"late"}}}]',1,NULL),
        (11,'a','tool','{"success":false}',1700000011,'bad',NULL,1,NULL),
        (12,'a','user','next',1700000012,NULL,NULL,1,NULL),
        (13,'a','tool','late',1700000013,'late',NULL,1,NULL);"#).unwrap();
    let native = NativeSessions::new(root, &["hermes".into()]);
    native.refresh().unwrap();
    assert!(inspect(&native, false, true).calls.is_empty());
    let data = inspect(&native, true, true);
    assert_eq!(
        (
            data.totals.returned,
            data.totals.errors,
            data.totals.unknown
        ),
        (1, 1, 1),
        "{data:?}"
    );
    let stats = data.totals.insights.as_ref().unwrap();
    assert_eq!(stats.turn_tokens, None);
    assert_eq!((stats.replies, stats.outcomes.eligible), (1, 2));
    let call = data
        .calls
        .iter()
        .find(|c| c.result == SkillResult::Returned)
        .unwrap();
    assert_eq!(
        call.details.as_ref().unwrap().profile.as_deref(),
        Some("team")
    );
    assert_eq!(call.file_events[0].path, "/tmp/report.md");
    assert!(
        native
            .conversation(&call.session_id, None, Some(&call.id))
            .is_ok()
    );
    assert!(!serde_json::to_string(&data).unwrap().contains("private-"));
    let masked = inspect(&native, true, false);
    assert!(
        !serde_json::to_string(&masked)
            .unwrap()
            .contains("report.md")
    );
    native.set_enabled("hermes", false).unwrap();
    assert!(inspect(&native, true, true).calls.is_empty());
}
