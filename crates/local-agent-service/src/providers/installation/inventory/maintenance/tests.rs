use super::*;
use crate::agent_adapters::ADAPTERS;
use std::os::unix::fs::PermissionsExt;

fn adapter() -> &'static Adapter {
    ADAPTERS.iter().find(|a| a.id == "opencode").unwrap()
}

fn fixture() -> (tempfile::TempDir, PathBuf, Book) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let a = adapter();
    let mut book = Book::load(&root, a.id).unwrap();
    for v in ["1.19.6", "2.5.1"] {
        let path = managed::target(&root, a.id, v).unwrap();
        files::private_dir(path.parent().unwrap()).unwrap();
        fs::write(&path, v).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o500)).unwrap();
        let sha256 = files::hash(v.as_bytes());
        book.copies.push(managed::Installed {
            version: v.into(),
            id: managed::stamp(&path, &sha256).unwrap(),
            integrity: "offline".into(),
            sha256,
        });
    }
    book.current = Some(book.copies[0].id.clone());
    book.save(&root, a.id).unwrap();
    (dir, root, book)
}

fn upgrade(root: &Path, book: &Book) -> Plan {
    prepare(
        root,
        adapter(),
        book.current.as_deref(),
        Some("2.5.1".into()),
        false,
    )
    .unwrap()
}

#[test]
fn offline_switch_rollback_and_downgrade_keep_both_copies() {
    let (_dir, root, book) = fixture();
    let a = adapter();
    let apply = |plan: Plan| {
        assert!(plan.download.is_none());
        let tx = Transaction::begin(root.clone(), a, &plan).unwrap();
        assert!(managed::lock(&root, a.id).is_err());
        tx.finish(&plan, Ok(None), &Job::new(plan.view.id.clone()))
            .unwrap();
        Book::load(&root, a.id).unwrap()
    };
    let plan = upgrade(&root, &book);
    assert_eq!(plan.view.action, "跨主版本升级");
    let newer = apply(plan);
    assert_eq!(newer.current.as_ref(), Some(&book.copies[1].id));
    assert_eq!(newer.previous.unwrap().id, book.current);
    let plan = prepare(&root, a, newer.current.as_deref(), None, true).unwrap();
    assert_eq!(plan.view.action, "回滚");
    assert!(plan.view.warnings.iter().any(|n| n.contains("验证基线")));
    assert!(plan.view.warnings.iter().any(|n| n.contains("跨主版本")));
    let older = apply(plan);
    assert_eq!(older.current, book.current);
    let newer = apply(upgrade(&root, &older));
    let plan = prepare(
        &root,
        a,
        newer.current.as_deref(),
        Some("1.19.6".into()),
        false,
    )
    .unwrap();
    assert_eq!(plan.view.action, "跨主版本降级");
    let result = apply(plan);
    assert_eq!(result.current, book.current);
    assert_eq!(result.copies.len(), 2);
    assert_eq!(result.history.len(), 4);
    assert!(result.history.iter().all(|e| e.result == "succeeded"));
}

#[test]
fn vendor_upgrades_keep_the_selected_copy_when_the_new_signature_is_invalid() {
    for (id, old, new) in [
        ("antigravity", "1.5.28", "1.5.30"),
        ("dsh", "0.2.2-rc.1", "0.3.0-rc.1"),
    ] {
        if !super::super::selectable_agent(id) {
            continue;
        }
        let adapter = ADAPTERS.iter().find(|a| a.id == id).unwrap();
        assert!(!adapter.task_cli);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut book = Book::load(&root, id).unwrap();
        for version in [old, new] {
            let target = managed::target(&root, id, version).unwrap();
            let path = managed::executable_path(&target, id);
            files::private_dir(path.parent().unwrap()).unwrap();
            fs::write(&path, version).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o500)).unwrap();
            if id == "dsh" {
                fs::write(target.join("Contents/Info.plist"),format!("<plist version=\"1.0\"><dict><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>")).unwrap();
            }
            let sha256 = files::hash(version.as_bytes());
            book.copies.push(managed::Installed {
                version: version.into(),
                id: managed::stamp(&path, &sha256).unwrap(),
                sha256,
                integrity: "offline".into(),
            });
        }
        book.current = Some(book.copies[0].id.clone());
        book.save(&root, id).unwrap();
        let plan = prepare(
            &root,
            adapter,
            book.current.as_deref(),
            Some(new.into()),
            false,
        )
        .unwrap();
        assert_eq!(plan.view.action, "升级");
        if id == "dsh" {
            assert!(plan.view.warnings.iter().any(|n| n.contains("模型桥接")));
        }
        let tx = Transaction::begin(root.clone(), adapter, &plan).unwrap();
        let message = tx
            .finish(&plan, Ok(None), &Job::new(plan.view.id.clone()))
            .unwrap_err();
        assert!(message.contains("签名"), "{message}");
        let unchanged = Book::load(&root, id).unwrap();
        assert_eq!(unchanged.current, book.current);
        assert!(unchanged.previous.is_none());
        assert_eq!(unchanged.history[0].result, "failed");
    }
}

#[test]
fn expired_preview_or_rewritten_preferences_never_start() {
    let (_dir, root, mut book) = fixture();
    let mut plan = upgrade(&root, &book);
    plan.expires = Instant::now();
    assert!(matches!(
        Transaction::begin(root.clone(), adapter(), &plan),
        Err(STALE)
    ));
    let fresh = upgrade(&root, &book);
    book.save(&root, adapter().id).unwrap();
    assert!(matches!(
        Transaction::begin(root, adapter(), &fresh),
        Err(STALE)
    ));
}

#[test]
fn changed_executable_after_begin_is_a_failure_with_the_original_preference() {
    let (_dir, root, book) = fixture();
    let plan = upgrade(&root, &book);
    let tx = Transaction::begin(root.clone(), adapter(), &plan).unwrap();
    fs::set_permissions(
        plan.view.path.as_ref().unwrap(),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    assert_eq!(
        tx.finish(&plan, Ok(None), &Job::new(plan.view.id.clone())),
        Err(STALE)
    );
    let saved = Book::load(&root, adapter().id).unwrap();
    assert_eq!(saved.current, book.current);
    assert_eq!(saved.history[0].result, "failed");
}

#[test]
fn cancellation_cannot_overwrite_a_concurrent_preference_change() {
    let (_dir, root, book) = fixture();
    let plan = upgrade(&root, &book);
    let tx = Transaction::begin(root.clone(), adapter(), &plan).unwrap();
    let path = root.join("preferred-opencode.json");
    files::atomic_write(&path, b"null", 0o600).unwrap();
    assert_eq!(
        tx.finish(&plan, Err(CANCELLED), &Job::new(plan.view.id.clone())),
        Err(STALE)
    );
    assert_eq!(fs::read(path).unwrap(), b"null");
    let mut legacy = Book::load(&root, adapter().id).unwrap();
    assert_eq!(legacy.current, None);
    files::atomic_write(
        &root.join("preferred-opencode.json"),
        br#""legacy-id""#,
        0o600,
    )
    .unwrap();
    assert!(legacy.save(&root, adapter().id).is_err());
    assert_eq!(
        Book::load(&root, adapter().id).unwrap().current.as_deref(),
        Some("legacy-id")
    );
}

#[test]
fn interrupted_operation_preserves_current_and_cancellation_is_recorded() {
    let (_dir, root, book) = fixture();
    let plan = upgrade(&root, &book);
    drop(Transaction::begin(root.clone(), adapter(), &plan).unwrap());
    let pending = Book::load(&root, adapter().id).unwrap();
    assert_eq!(pending.current, book.current);
    let next = upgrade(&root, &pending);
    let tx = Transaction::begin(root.clone(), adapter(), &next).unwrap();
    assert_eq!(
        tx.finish(&next, Err(CANCELLED), &Job::new(next.view.id.clone())),
        Err(CANCELLED)
    );
    let saved = Book::load(&root, adapter().id).unwrap();
    assert_eq!(saved.current, book.current);
    assert_eq!(saved.history[0].result, "cancelled");
}
