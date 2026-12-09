use super::super::Model;
use super::*;

#[test]
fn grok_switch_preserves_user_catalog_and_rejects_stale_preview() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let path = root.join("config.toml");
    let original =
        "# personal\n[models]\ndefault = 'my-model'\n[model.my-model]\nmodel='upstream-model'\n";
    std::fs::write(&path, original).unwrap();
    let profile = Profile {
        route: format!("local-agent-{}", uuid::Uuid::new_v4().simple()),
        endpoint: "http://127.0.0.1:3000/gateway/binding".into(),
        name: "Demo".into(),
        default_model: "local-agent-default".into(),
        models: vec![Model {
            id: "local-agent-default".into(),
            name: "Upstream".into(),
            context_window: 8192,
            max_output_tokens: 1024,
        }],
    };
    let reviewed = read(&root, None).unwrap();
    std::fs::write(&path, format!("{original}# edited\n")).unwrap();
    assert!(apply(&root, &reviewed, &profile, "local-only").is_err());
    let current = read(&root, None).unwrap();
    let selected = apply(&root, &current, &profile, "local-only").unwrap();
    assert_eq!(selected.selected, Some(profile.selection()));
    let doc = Config::open(&root).unwrap().doc;
    let managed = &doc["model"][&catalog_key(&profile.route, &profile.default_model)];
    assert_eq!(managed["api_backend"].as_str(), Some("chat_completions"));
    assert_eq!(managed["max_completion_tokens"].as_integer(), Some(1024));
    assert_eq!(managed["context_window"].as_integer(), Some(8192));
    let restored = restore(&root, &profile, current.selected.as_ref().unwrap()).unwrap();
    assert_eq!(restored.selected, current.selected);
    let result = std::fs::read_to_string(&path).unwrap();
    assert!(
        result.contains("# personal")
            && result.contains("# edited")
            && result.contains("upstream-model")
    );
    assert!(!result.contains("local-only") && !result.contains(&profile.route));
}
