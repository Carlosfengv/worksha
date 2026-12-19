use super::*;
use crate::domain::Fixture;
use local_agent_core::plugin::external::{InstallRequest, StateAction, StateRequest, Status};

#[tokio::test]
async fn skill_observation_task_vote_is_shared_bounded_and_distinct_from_contribution() {
    use serde_json::json;
    use std::io::Write;
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let plugin = install(
        state,
        include_str!("../../../../../../sdk/plugins/examples/skill-observation/plugin.yaml"),
    )
    .await;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(
            state
                .sessions
                .home()
                .join(".claude/projects/fixture/fixture.jsonl"),
        )
        .unwrap();
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    for n in 0..27 {
        let at = (start + chrono::Duration::seconds(n)).to_rfc3339();
        for (i,(role, content)) in [
            ("user",json!("fixture task")),
            ("assistant",json!([
                {"type":"tool_use","name":"Skill","id":format!("a{n}"),"input":{"skill":"review"}},
                {"type":"tool_use","name":"Skill","id":format!("b{n}"),"input":{"skill":"verify"}}
            ])),
            ("user",json!([
                {"type":"tool_result","tool_use_id":format!("a{n}"),"content":"loaded"},
                {"type":"tool_result","tool_use_id":format!("b{n}"),"content":"loaded"}
            ])),
            ("assistant",json!([{"type":"text","text":"private answer"}])),
        ].into_iter().enumerate() {
            if n == 26 && i == 3 { continue; }
            let id = format!("task-{n}-{i}");
            writeln!(file,"{}",json!({"type":role,"sessionId":"activity-fixture","uuid":id,
                "timestamp":at,"message":{"id":id,"role":role,"content":content}})).unwrap();
        }
    }
    state.sessions.refresh().unwrap();
    let mut req = PlatformSlotQuery {
        plugin_id: plugin.manifest.id.clone(),
        digest: plugin.digest.clone(),
        context: None,
        slot_or_view_id: "skill_usage".into(),
        cursor: None,
        filter: serde_json::from_value(json!({"calls":true,"tasks":true,"days":0})).unwrap(),
    };
    let page = query_slot(state.clone(), req.clone()).await.unwrap();
    let data = &page["skills"];
    assert_eq!(data["total"], 26);
    assert_eq!(data["tasks"].as_array().unwrap().len(), 25);
    assert_eq!(data["tasks"][0]["skillCount"], 2);
    assert_eq!(data["totals"]["insights"]["tasks"]["shared"], 26);
    assert!(!page.to_string().contains("private answer"));
    let target = data["tasks"][0]["targetId"].as_str().unwrap();
    let save = |request: &PlatformSlotQuery,
                id: &str,
                satisfied: Option<bool>,
                version: Option<String>| {
        skills::edit(
            state,
            plugin.manifest.id.clone(),
            plugin.digest.clone(),
            page["grantRevision"].as_str().unwrap().into(),
            skills::Edit::Task(SkillTaskChange {
                view_id: request.slot_or_view_id.clone(),
                filter: request.filter.clone(),
                cursor: request.cursor.clone(),
                expected_epoch: page["epoch"].as_str().unwrap().into(),
                target_id: id.into(),
                expected_version: version,
                satisfied,
            }),
        )
    };
    req.cursor = Some(page["nextCursor"].as_str().unwrap().into());
    let last = query_slot(state.clone(), req.clone()).await.unwrap();
    assert_eq!(last["skills"]["tasks"].as_array().unwrap().len(), 1);
    assert!(save(&req, target, Some(true), None).is_err());
    req.cursor = None;
    assert!(save(&req, "not-visible", Some(true), None).is_err());
    save(&req, target, Some(false), None).unwrap();
    assert!(save(&req, target, Some(true), None).is_err());
    req.filter.insert("query".into(), json!("verify"));
    let rated = query_slot(state.clone(), req.clone()).await.unwrap();
    let reviewed = &rated["skills"]["tasks"][0];
    assert_eq!(reviewed["targetId"], target);
    assert_eq!(reviewed["skillCount"], 2);
    assert_eq!(reviewed["feedback"]["satisfied"], false);
    let version = reviewed["feedback"]["version"].as_str().unwrap().to_owned();
    req.filter.clear();
    let matrix = query_slot(state.clone(), req.clone()).await.unwrap();
    let totals = &matrix["skills"]["totals"];
    assert_eq!(totals["insights"]["tasks"]["dissatisfied"], 1);
    assert_eq!(totals["insights"]["contributions"]["rejected"], 0);
    assert_eq!(totals["quality"], json!({"pass":52,"fail":0,"unknown":2}));
    assert_eq!(matrix["skills"]["qualityRevision"], data["qualityRevision"]);
    for row in matrix["skills"]["rows"].as_array().unwrap() {
        assert_eq!(row["totals"]["insights"]["tasks"]["dissatisfied"], 1);
    }
    req.filter.insert("calls".into(), json!(true));
    assert!(save(&req, target, None, Some(version.clone())).is_err());
    req.filter.insert("tasks".into(), json!(true));
    save(&req, target, Some(true), Some(version)).unwrap();
    let read = query_slot(state.clone(), req.clone()).await.unwrap();
    let vote = &read["skills"]["tasks"][0]["feedback"];
    assert_eq!(vote["satisfied"], true);
    save(
        &req,
        target,
        None,
        Some(vote["version"].as_str().unwrap().to_owned()),
    )
    .unwrap();
    let read = query_slot(state.clone(), req.clone()).await.unwrap();
    assert!(read["skills"]["tasks"][0]["feedback"].is_null());
    state.sessions.set_enabled("claude", false).unwrap();
    assert!(save(&req, target, Some(true), None).is_err());
    assert_eq!(
        query_slot(state.clone(), req).await.unwrap()["skills"]["total"],
        0
    );
}
async fn change(state: &AppState, plugin: &Status, action: StateAction) -> Status {
    state
        .plugins
        .change(StateRequest {
            plugin_id: plugin.manifest.id.clone(),
            digest: plugin.digest.clone(),
            action,
        })
        .await
        .unwrap()
}

pub(super) async fn install(state: &AppState, rules: &str) -> Status {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("plugin.yaml"), rules).unwrap();
    let archive = dir.path().join("fixture.laplug");
    let bytes = super::super::sdk::pack(
        dir.path(),
        Some(&ed25519_dalek::SigningKey::from_bytes(&[17; 32])),
    )
    .unwrap();
    std::fs::write(&archive, bytes).unwrap();
    let review = state.plugins.inspect(&archive).unwrap();
    let plugin = state
        .plugins
        .install(&InstallRequest {
            package_ref: review.package_ref,
            digest: review.digest,
            approve_publisher: true,
        })
        .unwrap();
    change(state, &plugin, StateAction::Enable).await
}

fn listed(state: &AppState) -> PlatformContribution {
    list_contributions(
        state,
        &state.plugins.list().unwrap(),
        open_store(state).map(Some),
    )
    .0
    .pop()
    .unwrap()
}

#[tokio::test]
async fn journal_upgrades_keep_current_grants_and_one_catalog_entry_only() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let rules = JOURNAL.replace("test-journal", "journal-upgrades");
    let mut plugin = install(state, &rules).await;
    let id = plugin.manifest.id.clone();
    let target = register_receiver(state, "http://127.0.0.1:1".to_owned());
    let dir = tempfile::tempdir().unwrap();
    directory::grant(
        state,
        DirectorySelection {
            request: DirectoryGrantRequest {
                append_images: false,
                save_snapshots: false,
                plugin_id: id.clone(),
                digest: plugin.digest.clone(),
                purpose: DirectoryPurpose::JournalOutput,
            },
            path: dir.path().canonicalize().unwrap(),
            expected_grant_revision: listed(state).grant_revision,
        },
    )
    .unwrap();
    let store = open_store(state).unwrap();
    let (initial, def) = state.plugins.active_platform(&id, &plugin.digest).unwrap();
    let def = def.journal.unwrap();
    let status = |selection: &Selection| {
        journal::slot_status(state, &store.0, &id, selection, &def, None).unwrap()
    };
    journal::configure(
        &store.0,
        &id,
        &initial,
        &def,
        JournalCadence::Hourly2,
        Some(JournalTargetKind::Provider),
        Some(target),
    )
    .unwrap();
    let review = status(&initial).send_review.unwrap();
    journal::authorize(state, &store.0, &id, &initial, &def, &review, (true, false)).unwrap();
    for minor in 1..=5 {
        let previous = plugin.digest;
        plugin = install(
            state,
            &rules.replace("version: 1.0.0", &format!("version: 1.{minor}.0")),
        )
        .await;
        assert_eq!(plugin.previous_digest.as_ref(), Some(&previous));
        let list = state.plugins.list().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].digest, plugin.digest);
        let current = status(&state.plugins.selection(&id).unwrap());
        assert!(current.send_authorized && current.excerpts && !current.diagnostics);
        assert_eq!(current.send_review.as_ref(), Some(&review));
        assert_eq!(current.cadence, JournalCadence::Hourly2);
        assert!(matches!(
            current.storage_mode,
            JournalStorageMode::CustomDirectory
        ));
        assert!(!status(&initial).send_authorized);
    }
    // Replacing a recipient invalidates the grant, including across a later upgrade.
    let other = register_receiver(state, "http://127.0.0.1:2".to_owned());
    let selected = state.plugins.selection(&id).unwrap();
    journal::configure(
        &store.0,
        &id,
        &selected,
        &def,
        JournalCadence::Daily,
        Some(JournalTargetKind::Provider),
        Some(other),
    )
    .unwrap();
    assert!(!status(&selected).send_authorized);
    let newer = install(state, &rules.replace("version: 1.0.0", "version: 1.6.0")).await;
    let selected = state.plugins.selection(&id).unwrap();
    assert!(!status(&selected).send_authorized);
    let next_review = status(&selected).send_review.unwrap();
    journal::authorize(
        state,
        &store.0,
        &id,
        &selected,
        &def,
        &next_review,
        (false, true),
    )
    .unwrap();
    let restored = change(state, &newer, StateAction::Rollback).await;
    assert_eq!(restored.digest, plugin.digest);
    assert!(!status(&state.plugins.selection(&id).unwrap()).send_authorized);
    assert_eq!(state.plugins.list().unwrap().len(), 1);
    change(state, &restored, StateAction::Remove).await;
    assert!(state.plugins.list().unwrap().is_empty());
}

#[tokio::test]
async fn listing_never_collects_or_republishes_disabled_deliverables() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let plugin = install(
        state,
        include_str!("../../../../../../sdk/plugins/examples/deliverables-hub/plugin.yaml"),
    )
    .await;
    let request = PlatformSlotQuery {
        plugin_id: plugin.manifest.id.clone(),
        digest: plugin.digest.clone(),
        slot_or_view_id: "deliverables_main".into(),
        context: None,
        cursor: None,
        filter: Fields::new(),
    };
    let count = || state.plugins.cache.lock().unwrap().deliverable_collections;
    assert!(listed(state).deliverables.is_none());
    assert_eq!(count(), 0);
    query_slot(state.clone(), request.clone()).await.unwrap();
    assert!(listed(state).deliverables.is_some());
    assert_eq!(count(), 1);
    query_slot(state.clone(), request.clone()).await.unwrap();
    deliverables::expire(state, &plugin.manifest.id);
    assert!(listed(state).deliverables.is_none());
    let (selection, def) = state
        .plugins
        .active_platform(&plugin.manifest.id, &plugin.digest)
        .unwrap();
    let revision = listed(state).grant_revision;
    let db = open_store(state).unwrap();
    let reader =
        deliverables::Reader::new(state, &db.0, &plugin.manifest.id, &selection, &revision);
    change(state, &plugin, StateAction::Disable).await;
    assert!(
        reader
            .query(&def.deliverables.unwrap(), &Default::default(), true)
            .is_err()
    );
    for _ in 0..2 {
        let item = listed(state);
        assert!(!item.enabled);
        assert!(item.deliverables.is_none());
        state.plugins.cache.lock().unwrap().deliverables.clear();
    }
    assert!(query_slot(state.clone(), request).await.is_err());
    assert_eq!(count(), 1);
}

#[tokio::test]
async fn skill_observation_enforces_permissions_paging_and_source_access() {
    use serde_json::json;
    use std::io::Write;
    const RULES: &str =
        include_str!("../../../../../../sdk/plugins/examples/skill-observation/plugin.yaml");
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    // Exercise the 1.2 package and its contribution-based default without the new feature.
    let plugin = install(
        state,
        &RULES
            .replace(", host.skill-outcomes@1", "")
            .replace("    taskOutcomes: true\n", "")
            .replace("1.3.0", "1.2.0"),
    )
    .await;
    let mut request = PlatformSlotQuery {
        plugin_id: plugin.manifest.id.clone(),
        digest: plugin.digest.clone(),
        slot_or_view_id: "skill_usage".into(),
        context: None,
        cursor: None,
        filter: Fields::new(),
    };
    let initial = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(initial["skills"]["total"], 0);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(
            state
                .sessions
                .home()
                .join(".claude/projects/fixture/fixture.jsonl"),
        )
        .unwrap();
    let at = chrono::Utc::now().to_rfc3339();
    let mut uses: Vec<_> = (0..27)
        .map(|i| {
            json!({
                "type":"tool_use","id":format!("call-{i}"),"name":"Skill",
                "input":{"skill":"build","args":"private-input"}
            })
        })
        .collect();
    // A write already in flight when the skills returned must not count,
    // even when the clock is too coarse to distinguish all four messages.
    uses.push(json!({"type":"tool_use","name":"Write","id":"parallel",
        "input":{"file_path":state.sessions.home().join("parallel.md")}}));
    let mut results: Vec<_> = (0..26)
        .map(|i| {
            json!({
                "type":"tool_result","tool_use_id":format!("call-{i}"),
                "is_error":i==1,"content":"private-output"
            })
        })
        .collect();
    results.push(
        json!({"type":"tool_result","tool_use_id":"parallel","is_error":false,
        "content":"File created successfully at: parallel.md"}),
    );
    for row in [
        json!({"type":"assistant","sessionId":"activity-fixture","uuid":"a2","timestamp":at,"message":{"id":"r2","model":"fixture","usage":{"input_tokens":12,"output_tokens":5},"content":uses}}),
        json!({"type":"user","sessionId":"activity-fixture","uuid":"u2","timestamp":at,"message":{"content":results}}),
        json!({"type":"assistant","sessionId":"activity-fixture","uuid":"a3","timestamp":at,"message":{"id":"r3","model":"fixture","content":[{"type":"tool_use","name":"Write","id":"receipt","input":{"file_path":state.sessions.home().join("report.md")}}]}}),
        json!({"type":"user","sessionId":"activity-fixture","uuid":"u3","timestamp":at,"message":{"content":[{"type":"tool_result","tool_use_id":"receipt","is_error":false,"content":"File created successfully at: report.md"}]}}),
        json!({"type":"assistant","sessionId":"activity-fixture","uuid":"a4","timestamp":at,"message":{"id":"r4","model":"fixture","usage":{"input_tokens":3,"output_tokens":2},"content":[{"type":"text","text":"private-answer"}]}}),
    ] {
        writeln!(file, "{row}").unwrap();
    }
    state.sessions.refresh().unwrap();
    let matrix = query_slot(state.clone(), request.clone()).await.unwrap();
    let data = &matrix["skills"];
    assert_eq!(data["rows"][0]["agents"]["claude"], 27, "{data}");
    assert_eq!(data["totals"]["returned"], 25);
    assert_eq!(data["totals"]["errors"], 1);
    assert_eq!(data["totals"]["unknown"], 1);
    assert_eq!(data["totals"]["writes"], 1);
    request
        .filter
        .insert("skillId".into(), data["rows"][0]["id"].clone());
    request.filter.insert("calls".into(), json!(true));
    let first = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(first["skills"]["calls"].as_array().unwrap().len(), 25);
    assert!(!first.to_string().contains("private-"));
    assert!(!first.to_string().contains("parallel.md"));
    let insights = &first["skills"]["totals"]["insights"];
    assert_eq!(insights["responseTokens"], "17");
    // The fixture's earlier response (13) belongs to this turn as well.
    assert_eq!(insights["turnTokens"], "35");
    assert_eq!(insights["measuredResponses"], 3);
    assert_eq!(insights["turnResponses"], 4);
    assert_eq!(insights["responseCount"], 1);
    assert_eq!(insights["coveredCalls"], 27);
    assert_eq!(insights["outcomes"]["eligible"], 2);
    let record = &first["skills"]["calls"][0];
    let target = record["details"]["reply"]["evaluation"]["targetId"]
        .as_str()
        .unwrap();
    let expected = first["grantRevision"].as_str().unwrap();
    let save = |change: SkillFeedbackChange| {
        skills::save(
            state,
            request.plugin_id.clone(),
            request.digest.clone(),
            expected.to_string(),
            change,
        )
    };
    let mut update = SkillFeedbackChange {
        expected_epoch: first["epoch"].as_str().unwrap().into(),
        view_id: "skill_usage".into(),
        filter: request.filter.clone(),
        cursor: None,
        target_id: target.into(),
        expected_version: None,
        rating: Some(SkillRating::Direct),
        reason: Some(" useful ".into()),
    };
    assert!(
        save(SkillFeedbackChange {
            target_id: "other".into(),
            ..update.clone()
        })
        .is_err()
    );
    assert!(
        save(SkillFeedbackChange {
            reason: Some("a".repeat(201)),
            ..update.clone()
        })
        .is_err()
    );
    assert!(
        save(SkillFeedbackChange {
            expected_epoch: "0".into(),
            ..update.clone()
        })
        .is_err()
    );
    save(update.clone()).unwrap();
    assert!(save(update.clone()).is_err());
    let rated = query_slot(state.clone(), request.clone()).await.unwrap();
    let feedback = &rated["skills"]["calls"][0]["details"]["reply"]["evaluation"]["feedback"];
    assert_eq!(feedback["reason"], "useful");
    let counts = &rated["skills"]["totals"]["insights"];
    assert_eq!(counts["outcomes"]["direct"], 1);
    assert_eq!(counts["contributions"]["direct"], 0);
    assert_eq!(
        rated["skills"]["totals"]["quality"],
        json!({"pass":0,"fail":0,"unknown":27})
    );
    let contribution = record["details"]["contribution"]["targetId"]
        .as_str()
        .unwrap();
    save(SkillFeedbackChange {
        target_id: contribution.into(),
        rating: Some(SkillRating::Modified),
        ..update.clone()
    })
    .unwrap();
    update.expected_version = Some(feedback["version"].as_str().unwrap().into());
    update.rating = None;
    update.reason = None;
    save(update.clone()).unwrap();
    let cleared = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(
        cleared["skills"]["totals"]["insights"]["outcomes"]["direct"],
        0
    );
    assert_eq!(
        cleared["skills"]["totals"]["insights"]["contributions"]["modified"],
        1
    );
    let quality = |payload| {
        skills::edit(
            state,
            plugin.manifest.id.clone(),
            plugin.digest.clone(),
            expected.to_string(),
            skills::Edit::Quality(serde_json::from_value(payload).unwrap()),
        )
    };
    let change_for = |view: &serde_json::Value, filter: &Fields, action: serde_json::Value| {
        json!({
            "expectedEpoch":first["epoch"],"viewId":"skill_usage","filter":filter,
            "revision":view["skills"]["qualityRevision"],"action":action
        })
    };
    assert_eq!(
        cleared["skills"]["totals"]["quality"],
        json!({"pass":1,"fail":0,"unknown":26})
    );
    let call = &cleared["skills"]["calls"][0];
    let target = call["details"]["contribution"]["targetId"]
        .as_str()
        .unwrap();
    let add = change_for(
        &cleared,
        &request.filter,
        json!({"kind":"set-case","targetId":target,"fingerprint":call["assessment"]["fingerprint"],
        "sample":{"scenario":"export","environment":"fixture","version":"v1"}}),
    );
    let mut forged = add.clone();
    forged["action"]["targetId"] = json!("hidden");
    assert!(quality(forged).is_err());
    quality(add.clone()).unwrap();
    assert!(quality(add.clone()).is_err());
    let mut bench = request.clone();
    bench.filter.insert("days".into(), json!(0));
    bench.filter.insert("benchmark".into(), json!(true));
    let now = query_slot(state.clone(), bench.clone()).await.unwrap();
    let lab = &now["skills"]["lab"];
    assert_eq!(lab["samples"].as_array().unwrap().len(), 1);
    let sample = &lab["samples"][0];
    assert_eq!(sample["version"], json!({"label":"v1","origin":"manual"}));
    let run = change_for(
        &now,
        &bench.filter,
        json!({"kind":"run","baseline":sample["version"],"targets":{(target):sample["point"]["fingerprint"]}}),
    );
    let mut forged = run.clone();
    forged["action"]["targets"][target] = json!("forged");
    assert!(quality(forged).is_err());
    quality(run.clone()).unwrap();
    assert!(quality(run).is_err());
    let now = query_slot(state.clone(), bench.clone()).await.unwrap();
    let original = &now["skills"]["lab"]["runs"][0];
    assert_eq!(original["stale"], false);
    let rules = change_for(
        &now,
        &bench.filter,
        json!({"kind":"set-rules","rules":{"output":"reply","minReplyChars":200,"acceptance":"direct"}}),
    );
    let mut invalid = rules.clone();
    invalid["action"]["rules"]["maxTurnTokens"] = json!(0);
    assert!(quality(invalid).is_err());
    quality(rules).unwrap();
    let now = query_slot(state.clone(), bench.clone()).await.unwrap();
    let run = &now["skills"]["lab"]["runs"][0];
    assert_eq!(run["stale"], true);
    assert_eq!(run["points"], original["points"]);
    let remove = change_for(
        &now,
        &bench.filter,
        json!({"kind":"delete-run","id":run["id"]}),
    );
    quality(remove.clone()).unwrap();
    assert!(
        query_slot(state.clone(), bench.clone()).await.unwrap()["skills"]["lab"]["runs"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    request.cursor = Some(first["nextCursor"].as_str().unwrap().to_owned());
    let last = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(last["skills"]["calls"].as_array().unwrap().len(), 2);
    request.filter.insert("result".into(), json!("error"));
    assert!(query_slot(state.clone(), request.clone()).await.is_err());
    request.cursor = None;
    let errors = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(errors["skills"]["total"], 1);
    assert_eq!(errors["skills"]["calls"][0]["fileEvents"], json!([]));
    request.filter.insert("agent".into(), json!("unsupported"));
    assert!(query_slot(state.clone(), request.clone()).await.is_err());
    request.filter.clear();
    state.sessions.set_enabled("claude", false).unwrap();
    let revoked = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(revoked["skills"]["total"], 0);
    assert!(query_slot(state.clone(), bench).await.unwrap()["skills"]["lab"].is_null());
    assert!(quality(add).is_err());
    assert!(
        skills::save(
            state,
            request.plugin_id.clone(),
            request.digest.clone(),
            expected.into(),
            update
        )
        .is_err()
    );
    assert_eq!(revoked["skills"]["sources"][0]["status"], "disabled");
    change(state, &plugin, StateAction::Disable).await;
    assert!(query_slot(state.clone(), request).await.is_err());
}

#[test]
fn skill_observation_rejects_mismatched_declarations() {
    const RULES: &str =
        include_str!("../../../../../../sdk/plugins/examples/skill-observation/plugin.yaml");
    let dir = tempfile::tempdir().unwrap();
    let pack = |yaml: &str| {
        std::fs::write(dir.path().join("plugin.yaml"), yaml).unwrap();
        super::super::sdk::pack(
            dir.path(),
            Some(&ed25519_dalek::SigningKey::from_bytes(&[17; 32])),
        )
    };
    let read_only = RULES
        .replace("    - kind: deliverables.read\n", "")
        .replace("includeWrites: true", "includeWrites: false");
    assert!(pack(&read_only).is_ok());
    let previous = RULES
        .replace(", host.skill-outcomes@1", "")
        .replace("    taskOutcomes: true\n", "")
        .replace(", host.skill-quality@1", "")
        .replace("    quality: true\n", "");
    assert!(pack(&previous).is_ok());
    let legacy = previous
        .replace(", storage.plugin-data@1", "")
        .replace(", host.skill-insights@1", "")
        .replace("    insights: true\n", "");
    assert!(pack(&legacy).is_ok());
    for yaml in [
        RULES.replace(", host.skill-outcomes@1", ""),
        RULES.replace("taskOutcomes: true", "taskOutcomes: false"),
        RULES
            .replace(", host.skill-quality@1", "")
            .replace("    quality: true\n", ""),
        RULES.replace("    - kind: deliverables.read\n", ""),
        RULES.replace("      query: skills.observation@1", "      query: sessions"),
        RULES.replace("includeWrites: true", "includeWrites: false"),
        RULES.replace("skill-explorer", "table"),
        RULES.replace(", storage.plugin-data@1", ""),
        RULES.replace(", host.skill-insights@1", ""),
        RULES.replace("insights: true", "insights: false"),
        RULES.replace(", host.skill-quality@1", ""),
        RULES.replace("quality: true", "quality: false"),
        RULES.replace("host.skill-observation@1", "host.unknown@1"),
    ] {
        assert!(pack(&yaml).is_err(), "{yaml}");
    }
}

#[tokio::test]
async fn deliverables_refresh_reads_new_native_receipts_and_reports_real_coverage() {
    use std::io::Write;
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let plugin = install(
        state,
        include_str!("../../../../../../sdk/plugins/examples/deliverables-hub/plugin.yaml"),
    )
    .await;
    let request = PlatformSlotQuery {
        plugin_id: plugin.manifest.id.clone(),
        digest: plugin.digest.clone(),
        slot_or_view_id: "deliverables_main".into(),
        context: None,
        cursor: None,
        filter: Fields::new(),
    };
    let initial = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(initial["deliverables"]["coverage"], "partial");
    let home = state.sessions.home();
    let project = home.join("project");
    std::fs::create_dir(&project).unwrap();
    directory::grant(
        state,
        DirectorySelection {
            request: DirectoryGrantRequest {
                append_images: false,
                save_snapshots: false,
                plugin_id: plugin.manifest.id.clone(),
                digest: plugin.digest.clone(),
                purpose: DirectoryPurpose::DeliverableProject,
            },
            path: project.clone(),
            expected_grant_revision: listed(state).grant_revision,
        },
    )
    .unwrap();
    let before = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(before["deliverables"]["coverage"], "complete", "{before}");
    assert_eq!(before["deliverables"]["writeCount"], 0);
    let path = project.join("report.md");
    std::fs::write(&path, "report").unwrap();
    let at = chrono::Utc::now().to_rfc3339();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(home.join(".claude/projects/fixture/fixture.jsonl"))
        .unwrap();
    for row in [
        serde_json::json!({"type":"assistant","sessionId":"activity-fixture","uuid":"a2","timestamp":at,"message":{"id":"r2","content":[{"type":"tool_use","name":"Write","id":"new","input":{"file_path":path}}]}}),
        serde_json::json!({"type":"user","sessionId":"activity-fixture","uuid":"u2","timestamp":at,"message":{"content":[{"type":"tool_result","tool_use_id":"new","is_error":false,"content":[{"type":"text","text":"File created successfully at: report.md"}]}]}}),
    ] {
        writeln!(file, "{row}").unwrap();
    }
    let refresh = |revision| {
        manage(
            State(state.clone()),
            Json(PlatformManageRequest {
                plugin_id: plugin.manifest.id.clone(),
                digest: plugin.digest.clone(),
                expected_grant_revision: revision,
                operation: PlatformManagement::RefreshDeliverables,
            }),
        )
    };
    assert!(refresh("stale".into()).await.is_err());
    assert!(state.sessions.project_catalog().unwrap().writes.is_empty());
    let Json(summary) = refresh(listed(state).grant_revision).await.unwrap();
    assert_eq!(summary["coverage"], "complete");
    let after = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(after["deliverables"]["writeCount"], 1, "{after}");
    assert_eq!(after["deliverables"]["files"][0]["fileName"], "report.md");

    use local_agent_core::plugin::platform::DeliverableChoice;
    let mut request = request;
    request.filter.insert("arrangement".into(), "file".into());
    let view = query_slot(state.clone(), request.clone()).await.unwrap();
    let info = &view["deliverables"]["nodes"][0]["file"]["classification"];
    let target = info["targetId"].as_str().unwrap().to_owned();
    let classify = |target_id, choice, revision| {
        manage(
            State(state.clone()),
            Json(PlatformManageRequest {
                plugin_id: plugin.manifest.id.clone(),
                digest: plugin.digest.clone(),
                expected_grant_revision: revision,
                operation: PlatformManagement::SetDeliverable {
                    target_id,
                    choice,
                    filter: request.filter.clone(),
                    expected_epoch: view["epoch"].as_str().unwrap().into(),
                },
            }),
        )
    };
    let rev = listed(state).grant_revision;
    assert!(
        classify("unknown".into(), DeliverableChoice::Deliver, rev.clone())
            .await
            .is_err()
    );
    let _ = classify(target.clone(), DeliverableChoice::Deliver, rev.clone())
        .await
        .unwrap();
    assert!(
        classify(target.clone(), DeliverableChoice::Process, rev)
            .await
            .is_err()
    );
    deliverables::expire(state, &plugin.manifest.id);
    let saved = query_slot(state.clone(), request.clone()).await.unwrap();
    assert_eq!(
        saved["deliverables"]["stats"]["inventory"]["purposes"]["delivery"],
        1
    );
    assert_eq!(saved["deliverables"]["writeCount"], 1);
    let _ = classify(
        target,
        DeliverableChoice::Automatic,
        listed(state).grant_revision,
    )
    .await
    .unwrap();
    let reset = query_slot(state.clone(), request).await.unwrap();
    assert_eq!(
        &reset["deliverables"]["nodes"][0]["file"]["classification"],
        info
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "report");
}

pub(super) const JOURNAL: &str = r#"
manifest:
  manifestVersion: 1
  id: dev.local.test-journal
  publisher: dev.local
  version: 1.0.0
  displayName: Journal
  hostApi: "^1.0.0"
  runtime: {kind: declarative}
  capabilities: [ui.platform@1, activity.journal@1]
  requires: [host.activity-journal@1]
  permissions: [{kind: gateway.logs.read-all}]
platform:
  schemaVersion: 1
  journal: {defaultCadence: manual}
  views:
    notes: {title: Journal, kind: markdown-tree}
  slots:
    - {id: nav_notes, point: nav.home-sidebar, viewId: notes}
"#;

#[tokio::test]
async fn journal_preferences_and_two_runs_never_restore_a_revoked_directory() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    state.sessions.set_enabled("claude", false).unwrap();
    let plugin = install(state, JOURNAL).await;
    let plugin_id = &plugin.manifest.id;
    let dir = tempfile::tempdir().unwrap();
    for configure in [false, true] {
        directory::grant(
            state,
            DirectorySelection {
                request: DirectoryGrantRequest {
                    append_images: false,
                    save_snapshots: false,
                    plugin_id: plugin_id.clone(),
                    digest: plugin.digest.clone(),
                    purpose: DirectoryPurpose::JournalOutput,
                },
                path: dir.path().canonicalize().unwrap(),
                expected_grant_revision: listed(state).grant_revision,
            },
        )
        .unwrap();
        assert_eq!(listed(state).directory_grants.len(), 1);
        change(state, &plugin, StateAction::Disable).await;
        change(state, &plugin, StateAction::Enable).await;
        assert!(listed(state).directory_grants.is_empty());
        if configure {
            let (selection, def) = state
                .plugins
                .active_platform(plugin_id, &plugin.digest)
                .unwrap();
            journal::configure(
                &open_store(state).unwrap().0,
                plugin_id,
                &selection,
                &def.journal.unwrap(),
                JournalCadence::Hourly2,
                None,
                None,
            )
            .unwrap();
            assert!(listed(state).directory_grants.is_empty());
        }
        let mut paths = BTreeSet::new();
        for _ in 0..2 {
            let result = journal::run_now(
                state.clone(),
                plugin_id.clone(),
                plugin.digest.clone(),
                Some(listed(state).grant_revision),
                None,
                false,
            )
            .await
            .unwrap();
            assert!(matches!(
                result.storage_mode,
                JournalStorageMode::AppDefault
            ));
            let path = journal::default_dir(state, plugin_id).join(&result.notes[0].relative_path);
            assert!(path.exists());
            paths.insert(path);
        }
        assert_eq!(paths.len(), 2);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}

pub(super) fn register_receiver(state: &AppState, endpoint: String) -> String {
    let id = format!("custom-{}", uuid::Uuid::new_v4());
    state
        .store
        .lock()
        .unwrap()
        .save_provider(local_agent_core::Provider {
            id: id.clone(),
            name: "Fixture".into(),
            vendor: "custom".into(),
            endpoint,
            protocol: "chat-completions".into(),
            model: "fixture".into(),
            configured: true,
            credential_ref: None,
            credential_label: None,
            models: vec!["fixture".into()],
            disabled_models: vec![],
            model_catalog: None,
            revision: 0,
            category: "cloud".into(),
        })
        .unwrap();
    id
}

#[tokio::test]
async fn revocation_while_a_local_receiver_is_waiting_records_delivery_without_publishing() {
    use axum::{Json, Router, routing::post};
    use std::{sync::Arc, time::Duration};
    use tokio::sync::{Notify, mpsc};
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut receiver) = mpsc::channel(2);
    let release = Arc::new(Notify::new());
    let pause = release.clone();
    let server = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<serde_json::Value>| async move {
            tx.send(body.to_string()).await.unwrap();
            pause.notified().await;
            Json(serde_json::json!({"choices":[{"message":{"content":"fixture output"}}]}))
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let id = register_receiver(state, endpoint);
    let plugin = install(state, &JOURNAL.replace("test-journal", "test-revocation")).await;
    let pid = &plugin.manifest.id;
    let (selection, def) = state.plugins.active_platform(pid, &plugin.digest).unwrap();
    let def = def.journal.unwrap();
    let db = open_store(state).unwrap();
    journal::configure(
        &db.0,
        pid,
        &selection,
        &def,
        JournalCadence::Manual,
        Some(JournalTargetKind::Provider),
        Some(id),
    )
    .unwrap();
    let run = || {
        journal::run_now(
            state.clone(),
            pid.clone(),
            plugin.digest.clone(),
            Some(listed(state).grant_revision),
            None,
            false,
        )
    };
    assert_eq!(run().await.unwrap_err().code, "permission_denied");
    assert!(receiver.try_recv().is_err());
    let review = journal::slot_status(state, &db.0, pid, &selection, &def, None)
        .unwrap()
        .send_review
        .unwrap();
    assert_eq!(
        journal::authorize(state, &db.0, pid, &selection, &def, "stale", (true, true))
            .unwrap_err()
            .code,
        "stale_snapshot"
    );
    journal::authorize(state, &db.0, pid, &selection, &def, &review, (false, false)).unwrap();
    let mut in_flight = tokio::spawn(run());
    let message = tokio::select! {
        result=&mut in_flight=>panic!("unexpected early completion: {result:?}"),
        received=tokio::time::timeout(Duration::from_secs(5),receiver.recv())=>received.unwrap().unwrap()
    };
    assert!(!message.contains("owned reply"));
    change(state, &plugin, StateAction::Disable).await;
    release.notify_one();
    assert!(in_flight.await.unwrap().is_err());
    assert_eq!(
        db.0.query_row("SELECT stage FROM ext_journal_runs", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "returned"
    );
    assert_eq!(
        db.0.query_row("SELECT COUNT(*) FROM ext_journal_notes", [], |r| r
            .get::<_, u32>(0))
            .unwrap(),
        0
    );
    assert!(!journal::default_dir(state, pid).exists());
    change(state, &plugin, StateAction::Enable).await;
    assert!(run().await.is_err());
    assert!(receiver.try_recv().is_err());
    task.abort();
}
