use super::*;

fn wide_scope_without_run(
    path: &str,
    change: &str,
    drop_verify_tree: bool,
) -> axiom::base::Res<Vec<Value>> {
    let f = Fixture::new("src");
    let repo = f.root.path().join("repo");
    fs::create_dir_all(repo.join("src/desktop")).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("src/lib.rs"), "mod desktop;\n").unwrap();
    fs::write(repo.join("src/desktop/mod.rs"), "pub fn visible() -> bool { true }\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &[
        "-c", "user.name=Fixture", "-c", "user.email=fixture@example.org", "commit", "-qm", "base",
    ]);
    let head = Command::new("git")
        .current_dir(&repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(head.status.success());
    let revision = std::str::from_utf8(&head.stdout).unwrap().trim();
    fs::write(repo.join(path), change).unwrap();
    let tree = orch::snapshot(&repo, &["src".into()]);
    orch::append_evidence(
        &f.store,
        "one",
        &orch::Evidence {
            kind: "verify".into(),
            command: "cargo test".into(),
            exit_code: 0,
            commit: tree.clone(),
            ts: "now".into(),
        },
    ).unwrap();
    let mut r = receipt();
    r["tree"] = json!(tree);
    r["e01_revision"]["commit"] = json!(revision);
    proof::record(&f.store, "one", &r).unwrap();
    if drop_verify_tree {
        let oid = tree.strip_prefix("tree:").unwrap();
        let (directory, object) = oid.split_at(2);
        fs::remove_file(repo.join(".git/objects").join(directory).join(object)).unwrap();
    }
    orch::hooks::before_review(&f.store, "one", &repo)
}

#[test]
fn wide_scope_without_run_non_desktop_change_uses_quality_proof() {
    for drop_verify_tree in [false, true] {
        let result = wide_scope_without_run("src/lib.rs", "mod desktop;\npub fn other() {}\n", drop_verify_tree);
        assert!(
            result.as_ref().is_ok_and(Vec::is_empty),
            "drop VERIFY tree: {drop_verify_tree}, {result:?}"
        );
    }
}

#[test]
fn wide_scope_without_run_desktop_production_change_requires_journey() {
    let blocked = wide_scope_without_run(
        "src/desktop/mod.rs",
        "pub fn visible() -> bool { false }\n",
        false,
    ).unwrap_err();
    assert_eq!(blocked.kind, "blocked_missing_check");
    assert!(blocked.message.contains("C01 journey"), "{blocked:?}");
}

#[test]
fn wide_scope_without_run_desktop_test_change_uses_quality_proof() {
    let result = wide_scope_without_run(
        "src/desktop/mod.rs",
        "pub fn visible() -> bool { true }\n#[cfg(test)] fn fixture() {}\n",
        false,
    );
    assert!(result.as_ref().is_ok_and(Vec::is_empty), "{result:?}");
}

#[test]
fn f0_test_only_desktop_changes_do_not_require_a_journey() {
    let f = Fixture::new("src/desktop/");
    let repo = f.root.path().join("repo");
    fs::create_dir_all(repo.join("src/desktop")).unwrap();
    git(&repo, &["init", "-q"]);
    let production = "pub fn visible() -> bool { true }\n";
    fs::write(repo.join("src/lib.rs"), "mod desktop;\n").unwrap();
    fs::write(repo.join("src/desktop/mod.rs"), production).unwrap();
    git(&repo, &["add", "."]);
    git(
        &repo,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.org",
            "commit",
            "-qm",
            "base",
        ],
    );
    let revision = Command::new("git")
        .current_dir(&repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let revision = std::str::from_utf8(&revision.stdout).unwrap().trim();
    let scope = ["src/desktop/".to_owned()];
    let base = orch::snapshot(&repo, &scope);
    orch::append_evidence(
        &f.store,
        "one",
        &orch::Evidence {
            kind: "run".into(),
            command: "worker".into(),
            exit_code: 0,
            commit: base,
            ts: "now".into(),
        },
    )
    .unwrap();
    fs::write(
        repo.join("src/desktop/mod.rs"),
        format!("{production}\n#[cfg(test)] mod checks;\n#[cfg(test)] fn fixture() {{}}\n"),
    )
    .unwrap();
    fs::write(repo.join("src/desktop/checks.rs"), "pub fn helper() {}\n").unwrap();
    let verify = |revision: &str| {
        let tree = orch::snapshot(&repo, &scope);
        orch::append_evidence(
            &f.store,
            "one",
            &orch::Evidence {
                kind: "verify".into(),
                command: "cargo test".into(),
                exit_code: 0,
                commit: tree.clone(),
                ts: "now".into(),
            },
        )
        .unwrap();
        let mut r = receipt();
        r["tree"] = json!(tree);
        r["e01_revision"]["commit"] = json!(revision);
        proof::record(&f.store, "one", &r).unwrap();
    };
    verify(revision);
    let result = orch::hooks::before_review(&f.store, "one", &repo);
    assert!(
        result.as_ref().is_ok_and(Vec::is_empty),
        "test-only changes use quality proof: {result:?}"
    );

    fs::write(
        repo.join("src/lib.rs"),
        "mod desktop;\n#[path = \"desktop/checks.rs\"] mod runtime;\n",
    )
    .unwrap();
    let blocked = orch::hooks::before_review(&f.store, "one", &repo).unwrap_err();
    assert!(
        blocked.message.contains("C01"),
        "a production module also loads the changed file: {blocked:?}"
    );
    fs::write(repo.join("src/lib.rs"), "mod desktop;\n").unwrap();

    fs::write(
        repo.join("src/desktop/mod.rs"),
        "pub fn visible() -> bool { false }\n#[cfg(test)] mod checks;\n",
    )
    .unwrap();
    verify(revision);
    let blocked = orch::hooks::before_review(&f.store, "one", &repo).unwrap_err();
    assert_eq!(blocked.kind, "blocked_missing_check");
    assert!(blocked.message.contains("C01"), "{blocked:?}");
}
