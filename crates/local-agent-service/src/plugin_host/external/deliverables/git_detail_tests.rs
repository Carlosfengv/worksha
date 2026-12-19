use super::*;
use serde_json::json;
use std::process::Command;

#[test]
fn review_responses_are_scoped_and_ambiguous_links_stay_unfolded() {
    let remote = "github.com/team/repo";
    let pr = json!({"number":17,"title":"导航分组","state":"closed","merged_at":"2026-12-12",
        "base":{"ref":"main"},"head":{"ref":"topic"},"html_url":"https://github.com/team/repo/pull/17"});
    let result = combine(
        remote,
        vec![
            ("first".into(), Some(vec![pr.clone()])),
            ("second".into(), Some(vec![pr.clone()])),
            (
                "third".into(),
                Some(vec![
                    pr.clone(),
                    json!({"number":18,"title":"修复","state":"open","html_url":"https://github.com/team/repo/pull/18"}),
                ]),
            ),
            ("fourth".into(), None),
        ],
        4,
    );
    assert_eq!(result.reviews.len(), 1);
    let m = &result.reviews[0];
    assert_eq!(m.commits, ["first", "second"]);
    assert_eq!(m.state, "merged");
    assert_eq!(m.source_branch, "topic");
    assert!(
        result
            .notice
            .unwrap()
            .contains("third 的候选关联为 PR #17、PR #18")
    );
    assert!(review("github.com/other/repo", &pr).is_none());
    let gitlab = "gitlab.com/my/group/project";
    let mr = json!({"iid":24,"title":"修复", "draft":true, "state":"opened",
        "web_url":"https://gitlab.com/my/group/project/-/merge_requests/24",
        "source_branch":"draft","target_branch":"main"});
    assert_eq!(review(gitlab, &mr).unwrap().state, "draft");
    assert_eq!(
        endpoint(gitlab, "abc").unwrap().1,
        "projects/my%2Fgroup%2Fproject/repository/commits/abc/merge_requests"
    );
    assert_eq!(
        endpoint("gitlab.com/gitlab.com/team/repo", "abc")
            .unwrap()
            .1,
        "projects/gitlab.com%2Fteam%2Frepo/repository/commits/abc/merge_requests"
    );
    assert!(endpoint("other.example/team/repo", "abc").is_none());
    assert!(
        serde_json::from_value::<Request>(json!({"kind":"diff","id":"test","revision":"v1"}))
            .is_ok()
    );
    assert!(
        serde_json::from_value::<Request>(
            json!({"kind":"diff","id":"test","revision":"v1","path":"outside"})
        )
        .is_err()
    );
}

#[test]
fn git_projection_deduplicates_outcomes_and_allows_only_scoped_patches() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("/usr/bin/git")
            .current_dir(&root)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "tester@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "tester@example.com")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
    };
    git(&["init"]);
    git(&["remote", "add", "origin", "git@github.com:example/test.git"]);
    std::fs::create_dir(root.join("src")).unwrap();
    let name = "src/组件 a.ts";
    std::fs::write(root.join(name), "first\n").unwrap();
    std::fs::write(root.join("unrelated.txt"), "outside\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-m", "feat: 添加新组件"]);
    std::fs::write(root.join(name), "second\n").unwrap();
    git(&["commit", "--allow-empty-message", "-am", ""]);
    std::fs::write(root.join(name), "working\nBinary files are listed here\n").unwrap();
    std::fs::write(root.join("new.ts"), "untracked\n").unwrap();
    let project = ProjectDir {
        handle: File::open(&root).unwrap(),
        root: &root,
    };
    let now = Utc::now();
    let create = |name: &str| RawWriteEvent {
        previous_path: None,
        path: root.join(name).to_string_lossy().into_owned(),
        source_id: None,
        call_id: name.into(),
        operation: "edit".into(),
        added: None,
        removed: None,
        agent_id: "claude".into(),
        agent_label: "Claude Code".into(),
        session_id: "one".into(),
        session_title: "组件优化".into(),
        session_project_path: Some(root.to_string_lossy().into_owned()),
        tool: "Edit".into(),
        occurred_at: Some((now - chrono::Duration::minutes(5)).to_rfc3339()),
    };
    let mut events = vec![create(name), create("new.ts")];
    let read = |events: &[RawWriteEvent], arrangement: &str| {
        build_snapshot(
            events,
            Some(&project),
            None,
            &DeliverablesDef {
                default_days: 30,
                include_git_commits: true,
                include_uncommitted_git: true,
                separate_non_code_files: true,
            },
            &parse_filter(
                &serde_json::from_value(json!({"arrangement":arrangement,"agent":"claude"}))
                    .unwrap(),
            )
            .unwrap(),
            now,
            false,
            &|| Ok(()),
        )
        .unwrap()
    };
    let snap = read(&events, "outcome");
    assert_eq!(
        (
            snap.stats.total_files_touched,
            snap.write_count,
            snap.stats.git_commit_count
        ),
        (2, 2, 2)
    );
    let rows = snap.nodes.as_ref().unwrap();
    let repo = rows[0].git.as_ref().unwrap();
    assert_eq!(repo.remote.as_deref(), Some("github.com/example/test"));
    assert_eq!(repo.commits[0].files, [name]);
    assert_eq!(repo.commits[0].subject, "未填写提交说明");
    assert_eq!(repo.commits[0].insertions, 1);
    assert!(repo.commits.iter().all(|c| c.attributed_agents.is_empty()));
    let direct: Vec<_> = rows
        .iter()
        .filter(|r| r.parent_id.as_ref() == Some(&rows[0].id))
        .map(|r| r.kind)
        .collect();
    assert_eq!(direct, [Kind::Commit, Kind::Commit, Kind::WorkingTree]);
    assert!(
        !serde_json::to_string(&snap)
            .unwrap()
            .contains("unrelated.txt")
    );
    let request = |id: String| resolve(Action::Diff { id }, &snap, &project);
    assert!(request("unrelated.txt".into()).is_err());
    let mut patches = 0;
    for row in rows.iter().filter(|r| r.name == "组件 a.ts") {
        let Job::Patch(data) = request(row.id.clone()).unwrap() else {
            panic!()
        };
        let patch = data.diff.unwrap_or_else(|| panic!("{:?}", data.notice));
        assert!(
            patch.contains(if row.commit_hash.is_some() {
                "+first"
            } else {
                "+working"
            }) || patch.contains("+second")
        );
        assert!(!patch.contains("outside"));
        patches += 1;
    }
    assert_eq!(patches, 3);
    let action = |remote: &str| Action::Reviews {
        id: rows[0].id.clone(),
        remote: remote.into(),
        hashes: repo.commits.iter().map(|c| c.hash.clone()).collect(),
    };
    assert!(resolve(action("github.com/other/project"), &snap, &project).is_err());
    assert!(resolve(action("github.com/example/test"), &snap, &project).is_ok());
    assert!(projects::git::deliverable_patch(&project.handle, ".env", None).is_err());
    assert!(projects::git::deliverable_patch(&project.handle, "../other", None).is_err());
    git(&[
        "remote",
        "set-url",
        "origin",
        "https://user:private@github.com/team/repo.git",
    ]);
    assert!(projects::git::deliverable_origin(&project.handle).is_none());
    assert!(resolve(action("github.com/example/test"), &snap, &project).is_err());
    let dirs = read(&events, "directory");
    assert!(dirs.nodes.unwrap().iter().all(|r| r.kind != Kind::Commit));
    events[0].occurred_at = Some((now + chrono::Duration::seconds(10)).to_rfc3339());
    assert_eq!(read(&events, "outcome").stats.git_commit_count, 0);
}
