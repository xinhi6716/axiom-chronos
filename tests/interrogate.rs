mod common;

use axiom::{base::events, engine::lanes::{self, Confidence, Lane, LaneFinding}};
use std::fs;

#[test]
fn review_without_restated_intent_records_the_skipped_lane() {
    let root = common::temp();
    let result = lanes::run(root.path(), root.path(), "unit", &[Lane::Adversary]);
    assert!(result.is_err(), "missing intent must prevent the review gate from passing");
    let recorded = events::read_events(root.path(), 0).unwrap();
    assert!(recorded.iter().any(|e| {
        e.kind == "review_lane" && e.data["status"] == "not_run" && e.data["reason"] == "intent missing"
    }), "the unavailable lane must record its reason");
}

#[test]
fn finding_without_command_dropped() {
    let root = common::temp();
    let finding = LaneFinding {
        lane: Lane::Adversary,
        severity: "major".into(),
        location: None,
        command: None,
        output: Some("observed failure".into()),
        expected: Some("pass".into()),
        confidence: Confidence::Inferred,
        text: "Potential issue".into(),
    };
    assert!(
        !lanes::rerun_proof(root.path(), root.path(), &finding).unwrap(),
        "a finding with no reproducer must fail the proof gate"
    );
}

#[test]
fn unavailable_sandbox_leaves_all_requested_lanes_unpassed() {
    let home = common::temp();
    fs::create_dir(home.path().join("astra")).unwrap();
    fs::write(home.path().join("astra/plan.json"), r#"{"restated_goal":"verify boundaries"}"#).unwrap();
    let absent_repo = home.path().join("repo-must-not-be-opened");
    let result = lanes::run_with_probe(
        home.path(), &absent_repo, "unit", &[Lane::Adversary, Lane::CommentSicko],
        || Err("fake sandbox failure".into()),
    );
    assert!(matches!(result, Err(error) if error.kind == "sandbox_unavailable"));
    let rows = events::read_events(home.path(), 0).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|e| e.kind == "review_lane"
        && e.data["status"] == "not_run" && e.data["reason"] == "fake sandbox failure"));
    assert!(!absent_repo.exists());
}

#[test]
fn comment_lane_row_snippet_must_match_line() {
    let repo = common::temp();
    fs::write(repo.path().join("lib.rs"), "// actual comment\nfn a() {}\n").unwrap();
    let scope = ["lib.rs".into()];
    assert!(
        matches!(lanes::validate_comment_finding(repo.path(), &scope, "lib.rs:1", "// fabricated"), Err(e) if e.kind == "invalid_comment"),
        "an unrelated snippet cannot authorize deleting a comment"
    );
    assert!(lanes::validate_comment_finding(repo.path(), &scope, "lib.rs:1", "// actual comment").unwrap());
}

#[test]
fn comment_lane_diff_touching_code_refused() {
    let repo = common::temp();
    fs::write(repo.path().join("lib.rs"), "const TEXT: &str = r#\"\n// inside a string\n\"#;\n").unwrap();
    let scope = ["lib.rs".into()];
    assert!(
        matches!(lanes::validate_comment_finding(repo.path(), &scope, "lib.rs:2", "// inside a string"), Err(e) if e.kind == "invalid_comment"),
        "a comment-looking line inside code must not become a deletion"
    );
}

#[test]
fn close_audit_refuses_same_family_record() {
    let store = common::temp();
    fs::write(
        store.path().join("attention.json"),
        r#"{"reviewed_by":"gpt-6.2-astra","core_model":"gpt-6.2-sol","flags":[]}"#,
    ).unwrap();
    assert!(
        lanes::close_audit(store.path()).is_err(),
        "a same-family audit cannot satisfy the close gate"
    );
}

#[test]
fn close_audit_refuses_handwritten_cross_family_record() {
    let store = common::temp();
    fs::write(
        store.path().join("attention.json"),
        r#"{"reviewed_by":"opus","core_model":"gpt-6.2-sol","flags":[]}"#,
    ).unwrap();
    assert!(lanes::close_audit(store.path()).is_err(),
        "a cross-family label alone must not satisfy the close audit");
}

#[test]
fn sandbox_rerun_requires_matching_failure_and_preserves_the_tree() {
    let repo = common::temp();
    let store = common::temp();
    let git = |args: &[&str]| {
        let output = axiom::base::proc::cmd("git").args(args).current_dir(repo.path()).output().unwrap();
        assert!(output.status.success(), "git fixture: {}", String::from_utf8_lossy(&output.stderr));
    };
    git(&["init", "-q"]);
    fs::write(repo.path().join("proof-case.txt"), "read-only fixture").unwrap();
    git(&["add", "proof-case.txt"]);
    git(&["-c", "user.email=fixture@example.invalid", "-c", "user.name=Fixture",
        "-c", "commit.gpgsign=false", "commit", "-qm", "fixture"]);
    let exe = std::env::current_exe().unwrap();
    let command = serde_json::to_string(&[
        exe.to_str().unwrap(), "--exact", "fake_proof_child", "--nocapture",
    ]).unwrap();
    let mut f = LaneFinding {
        lane: Lane::Adversary, severity: "major".into(),
        location: Some("proof-case.txt:1".into()),
        command: Some(command), output: Some("fixture assertion failed".into()),
        expected: Some("success".into()), confidence: Confidence::Inferred,
        text: "read-only fixture".into(),
    };
    let proof = lanes::rerun_proof(store.path(), repo.path(), &f);
    assert!(matches!(proof, Ok(true)), "sandbox must reproduce the failure: {proof:?}");
    assert_eq!(fs::read_to_string(repo.path().join("proof-case.txt")).unwrap(), "read-only fixture");
    f.output = Some("different assertion failed".into());
    assert!(!lanes::rerun_proof(store.path(), repo.path(), &f).unwrap(),
        "a different failing assertion is not the claimed reproduction");
}

#[test]
fn fake_proof_child() {
    let Ok(text) = fs::read_to_string("proof-case.txt") else { return; };
    assert_eq!(text, "read-only fixture");
    assert!(fs::write("proof-case.txt", "unexpected write").is_err());
    eprintln!("fixture assertion failed");
    std::process::exit(38);
}
