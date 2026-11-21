mod common;

use axiom::{base::events, engine::lanes::{self, Confidence, Lane, LaneFinding}};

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
