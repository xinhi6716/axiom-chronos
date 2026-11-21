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
