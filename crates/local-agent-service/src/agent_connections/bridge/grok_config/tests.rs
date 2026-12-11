use super::super::Model;
use super::*;

fn sample_profile(endpoint: &str) -> Profile {
    Profile {
        route: format!("local-agent-{}", uuid::Uuid::new_v4().simple()),
        endpoint: endpoint.into(),
        name: "Demo".into(),
        default_model: "local-agent-default".into(),
        models: vec![Model {
            id: "local-agent-default".into(),
            name: "Upstream".into(),
            context_window: 32_000,
            max_output_tokens: 8_192,
        }],
    }
}

#[test]
fn grok_switch_preserves_user_catalog_and_rejects_stale_preview() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("grok");
    let locks = tmp.path().canonicalize().unwrap().join("locks");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("config.toml");
    let original =
        "# personal\n[models]\ndefault = 'my-model'\n[model.my-model]\nmodel='upstream-model'\n";
    std::fs::write(&path, original).unwrap();
    let profile = sample_profile("http://127.0.0.1:3000/gateway/binding");
    let reviewed = read(&root, None).unwrap();
    std::fs::write(&path, format!("{original}# edited\n")).unwrap();
    assert!(apply(&root, &locks, &reviewed, &profile, "local-only").is_err());
    let current = read(&root, None).unwrap();
    let selected = apply(&root, &locks, &current, &profile, "local-only").unwrap();
    assert_eq!(selected.selected, Some(profile.selection()));
    assert!(!root.join(".local-agent-model.lock").exists());
    let doc = Config::open(&root).unwrap().doc;
    let managed = &doc["model"][&catalog_key(&profile.route, &profile.default_model)];
    assert_eq!(managed["api_backend"].as_str(), Some("chat_completions"));
    assert_eq!(managed["max_completion_tokens"].as_integer(), Some(8_192));
    assert_eq!(managed["context_window"].as_integer(), Some(32_000));
    let restored = restore(&root, &locks, &profile, current.selected.as_ref().unwrap()).unwrap();
    assert_eq!(restored.selected, current.selected);
    let result = std::fs::read_to_string(&path).unwrap();
    assert!(
        result.contains("# personal")
            && result.contains("# edited")
            && result.contains("upstream-model")
    );
    assert!(!result.contains("local-only") && !result.contains(&profile.route));
}

#[test]
fn grok_switch_prunes_older_managed_routes_while_keeping_immediate_restore_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("grok");
    let locks = tmp.path().canonicalize().unwrap().join("locks");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("config.toml");

    // Start with no config.toml at all (grok-default)
    let p_a = sample_profile("http://127.0.0.1:3000/gateway/a");
    let p_b = sample_profile("http://127.0.0.1:3000/gateway/b");
    let p_c = sample_profile("http://127.0.0.1:3000/gateway/c");

    let s0 = read(&root, None).unwrap();
    assert_eq!(s0.selected.as_ref().unwrap().provider, "grok-default");

    let s1 = apply(&root, &locks, &s0, &p_a, "token-a").unwrap();
    let s2 = apply(&root, &locks, &s1, &p_b, "token-b").unwrap();
    let _s3 = apply(&root, &locks, &s2, &p_c, "token-c").unwrap();

    // Route A should have been pruned when switching B -> C, while B stays for 1-step restore.
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(!raw.contains(&p_a.route) && !raw.contains("token-a"));
    assert!(raw.contains(&p_b.route) && raw.contains(&p_c.route));

    // Restore C -> B succeeds cleanly.
    let back_to_b = restore(&root, &locks, &p_c, s2.selected.as_ref().unwrap()).unwrap();
    assert_eq!(back_to_b.selected, s2.selected);
    let after_restore = std::fs::read_to_string(&path).unwrap();
    assert!(!after_restore.contains(&p_c.route) && !after_restore.contains("token-c"));

    // Restore B -> grok-default removes managed tables cleanly.
    let back_to_default = restore(&root, &locks, &p_b, s0.selected.as_ref().unwrap()).unwrap();
    assert_eq!(back_to_default.selected, s0.selected);
    let empty_doc = Config::open(&root).unwrap().doc;
    assert!(empty_doc.get("model").is_none() && empty_doc.get("models").is_none());
}
