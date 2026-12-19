use super::*;

fn event(path: &str, root: &str, sid: &str) -> RawWriteEvent {
    RawWriteEvent {
        previous_path: None,
        path: path.into(),
        source_id: None,
        agent_id: sid.into(),
        agent_label: sid.into(),
        session_id: sid.into(),
        session_title: format!("工作 {sid}"),
        session_project_path: Some(root.into()),
        call_id: format!("{sid}:{path}"),
        tool: "Write".into(),
        added: None,
        removed: None,
        operation: "write".into(),
        occurred_at: Some("2026-12-12T12:00:00Z".into()),
    }
}

fn read(
    events: &[RawWriteEvent],
    filter: serde_json::Value,
    allowed: Option<&ProjectDir<'_>>,
) -> DeliverablesSnapshot {
    let filter = parse_filter(&serde_json::from_value(filter).unwrap()).unwrap();
    with_filter(events, &filter, allowed)
}

fn with_filter(
    events: &[RawWriteEvent],
    filter: &QueryFilter,
    allowed: Option<&ProjectDir<'_>>,
) -> DeliverablesSnapshot {
    build_snapshot(
        events,
        allowed,
        Some(Path::new("/Users/demo")),
        &DeliverablesDef {
            default_days: 30,
            include_git_commits: false,
            include_uncommitted_git: false,
            separate_non_code_files: true,
        },
        filter,
        parse_rfc3339_utc(Some("2026-12-12T15:00:00Z")).unwrap(),
        false,
        &|| Ok(()),
    )
    .unwrap()
}

use DeliverablePurpose as Role;
use serde_json::json;

#[test]
fn manual_links_are_scoped_to_the_file_generation_and_can_be_undone() {
    let old = "/Users/demo/output/报价单-v1.xlsx";
    let next = "/Users/demo/output/报价单-v2.xlsx";
    let mut events = vec![
        timed(old, "a", "exported", 1),
        timed(next, "a", "exported", 2),
    ];
    let mut filter =
        parse_filter(&serde_json::from_value(json!({"arrangement":"outcome"})).unwrap()).unwrap();
    let initial = with_filter(&events, &filter, None);
    assert_eq!(initial.stats.total_deliverables, 1);
    assert_eq!(
        initial.stats.inventory.unwrap().purposes[&Role::Delivery],
        2
    );
    let rows = initial.nodes.unwrap();
    let id = |path: &str| {
        rows.iter()
            .find(|n| n.path == path)
            .unwrap()
            .file
            .as_ref()
            .unwrap()
            .classification
            .as_ref()
            .unwrap()
            .target_id
            .clone()
    };
    filter.choices.insert(id(old), DeliverableChoice::Separate);
    assert_eq!(
        with_filter(&events, &filter, None).stats.total_deliverables,
        2
    );
    filter.choices.insert(
        id(old),
        DeliverableChoice::Superseded {
            current_id: id(next),
        },
    );
    let after = with_filter(&events, &filter, None);
    assert_eq!(
        after.stats.inventory.unwrap().purposes,
        BTreeMap::from([(Role::Delivery, 1), (Role::History, 1)])
    );
    filter.query = Some("v1".into());
    let scoped = with_filter(&events, &filter, None);
    assert_eq!(
        scoped.stats.inventory.unwrap().purposes,
        BTreeMap::from([(Role::History, 1)])
    );
    assert!(
        !serde_json::to_string(&scoped.nodes)
            .unwrap()
            .contains("报价单-v2")
    );
    filter.choices.clear();
    assert_eq!(
        with_filter(&events, &filter, None)
            .stats
            .inventory
            .unwrap()
            .purposes[&Role::Delivery],
        1
    );
    filter.choices.insert(id(old), DeliverableChoice::Deliver);
    events.push(timed(old, "a", "delete", 3));
    assert_eq!(
        with_filter(&events, &filter, None)
            .stats
            .inventory
            .unwrap()
            .purposes[&Role::History],
        1
    );
    events.push(timed(old, "b", "add", 4));
    assert_eq!(
        with_filter(&events, &filter, None)
            .stats
            .inventory
            .unwrap()
            .purposes[&Role::Pending],
        1
    );
}

#[test]
fn duplicate_projects_use_shortest_unique_suffixes_before_pagination() {
    let events = ["甲", "乙"].map(|client| {
        let root = format!("/Users/demo/{client}/产品/atlas");
        event(&format!("{root}/src/main.rs"), &root, client)
    });
    let result = read(&events, json!({"arrangement":"outcome"}), None);
    let roots: BTreeSet<_> = result
        .nodes
        .unwrap()
        .into_iter()
        .filter(|n| n.parent_id.is_none())
        .map(|n| n.name)
        .collect();
    assert_eq!(
        roots,
        BTreeSet::from(["甲/产品/atlas".into(), "乙/产品/atlas".into()])
    );
}

fn timed(path: &str, session: &str, op: &str, minute: u8) -> RawWriteEvent {
    let mut ev = event(path, "/Users/demo/login", session);
    ev.operation = op.into();
    ev.call_id = format!("call-{minute}");
    ev.occurred_at = Some(format!("2026-12-12T12:{minute:02}:00Z"));
    ev
}

#[test]
fn reports_need_delivery_evidence_and_links_never_count_as_writes() {
    let src = "/Users/demo/login/src/login.ts";
    let report = "/Users/demo/login/test-results/验收报告.xlsx";
    let mut events = vec![
        timed(src, "a", "write", 1),
        timed(src, "a", "edit", 2),
        timed("/Users/demo/login/tests/login.test.ts", "a", "write", 3),
        timed(report, "a", "write", 4),
        timed("/Users/demo/login/test-results/trace.zip", "a", "write", 5),
        timed(src, "b", "edit", 6),
        timed(src, "b", "edit", 7),
    ];
    let main = json!({"arrangement":"outcome","purpose":"main"});
    let before = read(&events, main.clone(), None);
    assert_eq!(before.stats.inventory.unwrap().purposes[&Role::Process], 2);
    events.push(timed(report, "a", "shared", 8));
    let result = read(&events, main, None);
    let inventory = result.stats.inventory.unwrap();
    assert_eq!((inventory.path_count, inventory.write_count), (4, 7));
    assert_eq!(
        inventory.purposes,
        BTreeMap::from([(Role::Project, 2), (Role::Process, 1), (Role::Delivery, 1)])
    );
    assert_eq!(
        (
            result.stats.total_deliverables,
            result.stats.total_files_touched
        ),
        (1, 3)
    );
    let nodes = result.nodes.unwrap();
    assert_eq!(
        nodes[0].overview.as_ref().unwrap().primary_file.as_deref(),
        Some("验收报告.xlsx")
    );
    let trace = read(
        &events,
        json!({"arrangement":"outcome","query":"trace.zip"}),
        None,
    );
    assert_eq!(
        trace.stats.inventory.unwrap().purposes,
        BTreeMap::from([(Role::Process, 1)])
    );
}

#[test]
fn office_delivery_stays_together_after_an_edit_and_collapses_previews() {
    let mut events = vec![];
    for (i, name) in ["报告.docx", "数据.xlsx", "演示.pptx"].iter().enumerate() {
        let path = format!("/Users/demo/Desktop/调研/{name}");
        events.push(timed(&path, "a", "write", i as u8));
        events.push(timed(&path, "a", "shared", 9));
    }
    for i in 0..4 {
        events.push(timed(
            &format!("/Users/demo/Desktop/调研/previews/{i}.png"),
            "a",
            "write",
            i + 3,
        ));
    }
    events.push(timed("/Users/demo/Desktop/调研/数据.xlsx", "b", "edit", 11));
    let result = read(
        &events,
        json!({"arrangement":"outcome","purpose":"main"}),
        None,
    );
    assert_eq!(result.stats.total_deliverables, 1);
    assert_eq!(
        result.stats.inventory.unwrap().purposes,
        BTreeMap::from([(Role::Process, 4), (Role::Delivery, 3)])
    );
    let nodes = result.nodes.unwrap();
    assert_eq!(nodes[0].kind, Kind::Task);
    let sheet = nodes.iter().find(|n| n.name == "数据.xlsx").unwrap();
    assert_eq!(sheet.changes.len(), 2);
    assert!(
        sheet
            .file
            .as_ref()
            .unwrap()
            .classification
            .as_ref()
            .unwrap()
            .updated_since_share
    );
}

#[test]
fn package_link_is_pending_until_verified_and_missing_is_historical() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let permit = ProjectDir {
        root: &root,
        handle: File::open(&root).unwrap(),
    };
    let path = root.join("Worksha.dmg");
    let mut events = [timed(path.to_str().unwrap(), "a", "shared", 1)];
    let filter = json!({"arrangement":"file"});
    let check = |events: &[RawWriteEvent], allowed: Option<&ProjectDir<'_>>, expected| {
        let result = read(events, filter.clone(), allowed);
        assert_eq!(result.write_count, 0);
        assert_eq!(
            result.stats.inventory.unwrap().purposes,
            BTreeMap::from([(expected, 1)])
        );
    };
    check(&events, None, Role::Pending);
    std::fs::write(&path, "fixture").unwrap();
    check(&events, Some(&permit), Role::Delivery);
    std::fs::remove_file(&path).unwrap();
    check(&events, Some(&permit), Role::History);
    events[0].operation = "exported".into();
    check(&events, None, Role::Delivery);
    check(&events, Some(&permit), Role::History);
}

#[test]
fn rename_keeps_original_searchable_without_merging_a_recreated_file() {
    let old = "/Users/demo/login/old.ts";
    let new = "/Users/demo/login/current.ts";
    let mut events: Vec<_> = (0..34)
        .map(|i| timed(old, if i % 2 == 0 { "a" } else { "b" }, "edit", i))
        .collect();
    let mut moved = timed(new, "a", "rename", 35);
    moved.previous_path = Some(old.into());
    events.push(moved);
    let result = read(
        &events,
        json!({"arrangement":"file","query":"old.ts"}),
        None,
    );
    assert_eq!(
        (result.stats.total_files_touched, result.write_count),
        (1, 35)
    );
    let files = result.nodes.unwrap();
    assert_eq!(files[0].name, "current.ts");
    assert_eq!(files[0].changes.len(), 30);
    assert_eq!(
        files[0]
            .file
            .as_ref()
            .unwrap()
            .classification
            .as_ref()
            .unwrap()
            .previous_paths,
        vec![old]
    );
    events.push(timed(old, "a", "add", 37));
    let result = read(&events, json!({"arrangement":"file"}), None);
    assert_eq!(
        (result.stats.total_files_touched, result.write_count),
        (2, 36)
    );
}

#[test]
fn nested_temporary_comparison_does_not_hide_sibling_checkout() {
    let events = [
        "trial/base-1/tests/x.ts",
        "trial/repeat/tests/x.ts",
        "trial/src/x.ts",
        "real/src/x.ts",
    ]
    .map(|p| {
        event(
            &format!("/private/tmp/job/{p}"),
            "/private/tmp/job",
            "session",
        )
    });
    let result = read(
        &events,
        json!({"arrangement":"file","purpose":"main"}),
        None,
    );
    assert_eq!(result.stats.total_files_touched, 1);
    assert_eq!(
        result.nodes.unwrap()[0].path,
        "/private/tmp/job/real/src/x.ts"
    );
}

#[test]
fn out_of_tree_review_has_one_root_and_keeps_the_real_subdirectories() {
    let root = "/tmp/zeron-components-6.ztl04z";
    let mut events: Vec<_> = [
        "repeat/tests/a.ts",
        "repeat/tests/b.ts",
        "base-main/tests/a.ts",
        "base-main/tests/b.ts",
        "tests/a.ts",
        "tests/b.ts",
        "packages/ui/tooltip.tsx",
        "packages/ui/dropdown.tsx",
        "scripts/test-consumer-installs.mjs",
        "docs/content/zh-CN/components/tooltip.md",
        "docs/content/zh-CN/components/dropdown.md",
        "docs/content/en/components/tooltip.md",
        "docs/content/en/components/dropdown.md",
        "docs/pages/components/tooltip/page.tsx",
        "docs/pages/components/dropdown/page.tsx",
        "docs/plans/remediation-plan.md",
    ]
    .iter()
    .map(|p| {
        event(
            &format!("{root}/{p}"),
            "/Users/demo/another-project",
            "review",
        )
    })
    .collect();
    events.last_mut().unwrap().occurred_at = Some("2026-12-12T14:35:00Z".into());
    let main = json!({"arrangement":"outcome","purpose":"main"});
    let hidden = read(&events, main.clone(), None);
    assert_eq!(hidden.stats.total_deliverables, 0);
    assert_eq!(
        hidden.stats.inventory.unwrap().purposes,
        BTreeMap::from([(Role::Process, 16)])
    );
    let regular = read(&events[4..], main, None);
    assert_eq!(regular.stats.total_files_touched, 12);
    for mode in ["outcome", "directory"] {
        let result = read(&events, json!({"arrangement":mode}), None);
        assert_eq!(result.stats.total_deliverables, 1);
        let nodes = result.nodes.unwrap();
        assert_eq!(nodes[0].path, root);
        assert_eq!(nodes[0].file_count, 16);
        let overview = nodes[0].overview.as_ref().unwrap();
        assert_eq!(
            overview.category_counts[&DeliverableFileCategory::Document],
            5
        );
        assert_eq!(overview.category_counts[&DeliverableFileCategory::Code], 11);
        assert_eq!(overview.latest_path, "docs/plans/remediation-plan.md");
        assert_eq!(overview.operation, "write");
        assert_eq!(overview.session_title.as_deref(), Some("工作 review"));
        assert!(nodes.iter().all(|n| n.kind != Kind::Task));
        let children: BTreeSet<_> = nodes
            .iter()
            .filter(|n| n.parent_id.as_ref() == Some(&nodes[0].id))
            .map(|n| n.name.as_str())
            .collect();
        assert_eq!(
            children,
            BTreeSet::from([
                "base-main",
                "docs",
                "packages",
                "repeat",
                "scripts",
                "tests"
            ])
        );
    }
    let docs = read(
        &events,
        json!({"arrangement":"outcome","category":"document"}),
        None,
    );
    assert_eq!(docs.nodes.unwrap()[0].path, root);
    let pages = read(
        &events,
        json!({"arrangement":"outcome","query":"page.tsx"}),
        None,
    );
    assert_eq!(pages.stats.total_deliverables, 1);
    assert_eq!(pages.stats.total_files_touched, 2);
    let matched = pages.nodes.unwrap();
    let summary = matched[0].overview.as_ref().unwrap();
    assert_eq!(summary.category_counts.values().sum::<u64>(), 2);
    assert!(summary.latest_path.ends_with("/page.tsx"));
    let flat = read(&events, json!({"arrangement":"file"}), None);
    assert_eq!(flat.stats.total_deliverables, 16);
}

#[test]
fn inferred_roots_respect_session_source_and_distinct_output_boundaries() {
    let mut events = vec![];
    for path in [
        "/tmp/one/src/main.rs",
        "/tmp/one/tests/main.rs",
        "/tmp/two/src/main.rs",
        "/tmp/two/tests/main.rs",
        "/tmp/three/src/lib.rs",
        "/tmp/three/docs/manual.md",
        "/Users/demo/Downloads/src/extra.py",
        "/Users/demo/Downloads/tests/extra.py",
        "/tmp/one-more/report.pdf",
    ] {
        events.push(event(path, "/Users/demo", "s"));
    }
    events[5].source_id = Some("other".into());
    let result = read(&events, json!({"arrangement":"outcome"}), None);
    assert_eq!(result.stats.total_deliverables, 7);
    let nodes = result.nodes.unwrap();
    let projects: Vec<_> = nodes
        .iter()
        .filter(|n| n.kind == Kind::Project)
        .map(|n| n.path.as_str())
        .collect();
    assert_eq!(projects, ["/tmp/one", "/tmp/two"]);
    assert_eq!(
        nodes
            .iter()
            .filter(|n| n.kind == Kind::File && n.parent_id.is_none())
            .count(),
        5
    );
}

#[test]
fn unverified_projects_keep_directories_and_distinct_calls() {
    let project = "/Users/demo/code/atlas";
    let mut events: Vec<_> = [
        "src/api/index.ts",
        "src/auth/index.ts",
        "src/auth/login.ts",
        "tests/login.test.ts",
        "README.md",
    ]
    .iter()
    .map(|p| event(&format!("{project}/{p}"), project, "a"))
    .collect();
    events.push(event(&events[2].path, project, "b"));
    let result = read(&events, json!({"arrangement":"outcome"}), None);
    assert_eq!(
        (
            result.stats.total_deliverables,
            result.stats.total_files_touched,
            result.write_count
        ),
        (1, 5, 6)
    );
    let nodes = result.nodes.unwrap();
    assert_eq!(nodes[0].kind, Kind::Project);
    let indices: Vec<_> = nodes.iter().filter(|n| n.name == "index.ts").collect();
    assert_eq!(indices.len(), 2);
    assert_ne!(indices[0].parent_id, indices[1].parent_id);
    let login = nodes.iter().find(|n| n.name == "login.ts").unwrap();
    assert_eq!(login.changes.len(), 2);
    assert_eq!(
        login.file.as_ref().unwrap().disk_state,
        DeliverableDiskState::Unknown
    );
    let doc = read(
        &events,
        json!({"arrangement":"outcome","category":"document"}),
        None,
    );
    assert_eq!(doc.nodes.unwrap()[0].id, nodes[0].id);
    let user = read(&events, json!({"arrangement":"outcome","agent":"b"}), None);
    assert_eq!(user.write_count, 1);
    let leaf = user
        .nodes
        .unwrap()
        .into_iter()
        .find(|n| n.file.is_some())
        .unwrap();
    assert_eq!(leaf.id, login.id);
    assert_eq!(leaf.changes[0].session_id, "b");
    events[1].call_id = events[0].call_id.clone();
    let many = read(&events, json!({"arrangement":"outcome"}), None);
    assert_eq!(many.write_count, 5);
    assert_eq!(many.nodes.unwrap()[0].write_count, 5);
}

#[test]
fn separate_office_outputs_do_not_repeat_the_conversation_title() {
    let events: Vec<_> = ["客户甲", "客户乙"]
        .iter()
        .flat_map(|customer| {
            ["报价单.xlsx", "产品介绍.pptx"].map(|file| {
                event(
                    &format!("/Users/demo/Desktop/{customer}/资料/{file}"),
                    "/Users/demo/Desktop",
                    "s",
                )
            })
        })
        .collect();
    let snap = read(&events, json!({"arrangement":"outcome"}), None);
    assert_eq!(snap.stats.total_deliverables, 2);
    let rows = snap.nodes.unwrap();
    let names: BTreeSet<_> = rows
        .iter()
        .filter(|n| n.kind == Kind::Task)
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(names, BTreeSet::from(["客户甲/资料", "客户乙/资料"]));
}

#[test]
fn generic_desktop_requires_a_shared_final_response_not_just_a_session() {
    let mut events = vec![];
    for (n, name) in ["报告.docx", "数据.xlsx", "演示.pptx", "另一份.xlsx"]
        .iter()
        .enumerate()
    {
        let path = format!("/Users/demo/Desktop/{name}");
        events.push(timed(&path, "a", "write", n as u8));
        events.push(timed(&path, "a", "shared", if n == 3 { 9 } else { 8 }));
    }
    let view = read(
        &events,
        json!({"arrangement":"outcome","purpose":"delivery"}),
        None,
    );
    assert_eq!(view.stats.total_deliverables, 2);
    assert_eq!(view.stats.total_files_touched, 4);
    assert!(
        view.nodes
            .unwrap()
            .iter()
            .any(|n| n.kind == Kind::Task && n.file_count == 3)
    );
}

#[test]
fn office_jobs_require_both_output_directory_and_scoped_session() {
    let desktop = "/Users/demo/Desktop";
    let mut events: Vec<_> = [
        "调研/报告.docx",
        "调研/数据.xlsx",
        "调研/演示.PPTX",
        "调研/图/图1.png",
        "调研/图/图2.png",
        "预算表.numbers",
        "简报.key",
    ]
    .iter()
    .map(|file| event(&format!("{desktop}/{file}"), desktop, "s"))
    .collect();
    let mut other = event("/Users/demo/Desktop/调研/说明.pdf", desktop, "s");
    other.source_id = Some("other".into());
    events.push(other);
    let snap = read(&events, json!({"arrangement":"outcome"}), None);
    assert_eq!(snap.stats.total_deliverables, 4);
    let nodes = snap.nodes.unwrap();
    let task = nodes.iter().find(|n| n.kind == Kind::Task).unwrap();
    assert_eq!(task.file_count, 5);
    assert_eq!(task.name, "工作 s");
    assert_eq!(
        nodes
            .iter()
            .filter(|n| n.parent_id.is_none() && n.kind == Kind::File)
            .count(),
        3
    );
    let slides = read(
        &events,
        json!({"arrangement":"outcome","category":"presentation"}),
        None,
    );
    assert_eq!(slides.stats.total_files_touched, 2);
    assert!(slides.nodes.unwrap().iter().any(|n| n.id == task.id));
    let dirs = read(&events, json!({"arrangement":"directory"}), None);
    assert!(dirs.nodes.unwrap().iter().all(|n| n.kind != Kind::Task));
    let flat = read(&events, json!({"arrangement":"file"}), None);
    assert_eq!(flat.nodes.unwrap().len(), 8);
    assert_eq!(flat.stats.total_deliverables, 8);
    let legacy = read(&events, json!({}), None);
    assert!(legacy.nodes.is_none());
    assert!(legacy.files.iter().any(
        |f| f.file_name == "演示.PPTX" && f.file_category == DeliverableFileCategory::Document
    ));
}

#[test]
fn verified_marker_preserves_readme_and_keeps_cross_project_report_outside() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let permit = ProjectDir {
        root: &root,
        handle: File::open(&root).unwrap(),
    };
    std::fs::write(root.join("package.json"), "{}").unwrap();
    std::fs::write(root.join("README.md"), "").unwrap();
    let e = |path: &Path| event(path.to_str().unwrap(), root.to_str().unwrap(), "s");
    let events = [
        e(&root.join("README.md")),
        e(&root.join("main.ts")),
        e(Path::new("/Users/demo/Desktop/report.docx")),
    ];
    let result = read(&events, json!({"arrangement":"outcome"}), Some(&permit));
    assert_eq!(result.stats.total_deliverables, 2);
    assert_eq!(result.stats.existing_files, 1);
    assert_eq!(result.stats.missing_files, 1);
    let nodes = result.nodes.unwrap();
    assert_eq!(nodes.iter().filter(|n| n.name == "README.md").count(), 1);
    assert!(
        nodes
            .iter()
            .any(|n| n.kind == Kind::Workspace && n.file_count == 2)
    );
    assert!(
        nodes
            .iter()
            .any(|n| n.name == "report.docx" && n.parent_id.is_none())
    );
    let filtered = read(
        &events,
        json!({"arrangement":"outcome","onlyExisting":true}),
        Some(&permit),
    );
    assert_eq!(filtered.stats.total_files_touched, 1);
}

#[test]
fn continuation_is_local_to_the_parent_and_bound_to_the_projection() {
    let root = "/Users/demo/code/atlas";
    let events: Vec<_> = (0..501)
        .map(|n| event(&format!("{root}/src/f{n:03}.rs"), root, "a"))
        .collect();
    let snapshot = read(&events, json!({"arrangement":"outcome"}), None);
    let mut first = snapshot.clone();
    assert_eq!(page(&mut first, "scope", None).unwrap(), None);
    let nodes = first.nodes.unwrap();
    assert_eq!(nodes[0].file_count, 501);
    assert_eq!(
        nodes[0].overview.as_ref().unwrap().category_counts[&DeliverableFileCategory::Code],
        501
    );
    let dir = nodes.iter().find(|n| n.name == "src").unwrap();
    let cursor = dir.children_cursor.as_deref();
    assert!(cursor.is_some());
    assert!(page(&mut snapshot.clone(), "revoked", cursor).is_err());
    let mut next = snapshot;
    assert_eq!(page(&mut next, "scope", cursor).unwrap(), None);
    let tail = next.nodes.unwrap();
    assert!(tail.iter().all(|n| n.parent_id.as_ref() == Some(&dir.id)));
    assert_eq!(
        nodes
            .iter()
            .chain(&tail)
            .filter(|n| n.file.is_some())
            .map(|n| &n.id)
            .collect::<BTreeSet<_>>()
            .len(),
        501
    );
    let matched = read(
        &events,
        json!({"arrangement":"outcome","query":"f500.rs"}),
        None,
    );
    assert_eq!(matched.nodes.unwrap().len(), 3);
}
