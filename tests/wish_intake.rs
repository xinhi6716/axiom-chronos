use axiom::playbook::{self, Playbook};
use serde_json::json;
use std::{fs, path::Path};

fn goal(path: &Path, wish: &str) {
    fs::write(
        path.join("goal.json"),
        json!({"playbook":"figure-it-out","status":"active","wish":wish}).to_string(),
    )
    .unwrap();
}

#[test]
fn stated_done_check_mapped_to_plan_verify() {
    let wish = "Build a counter\nDONE: count is 12\nPROOF: CLI transcript\nKNOWN: fixture available\nCONSTRAINTS: repro first";
    let parsed = playbook::intake(wish);
    assert_eq!(
        parsed.done.as_deref(),
        Some("count is 12"),
        "intake preserves stated DONE"
    );
    assert_eq!(parsed.proof.as_deref(), Some("CLI transcript"));
    assert_eq!(parsed.known, ["fixture available"]);
    assert_eq!(parsed.constraints, ["repro first"]);
    let s = tempfile::tempdir().unwrap();
    goal(s.path(), wish);
    assert_eq!(
        playbook::check_step(s.path(), "plan").unwrap_err().kind,
        "verify_coverage"
    );
    fs::write(
        s.path().join("plan.json"),
        r#"{"verifies":[{"command":"counter --check","covers":["count is 12"]}]}"#,
    )
    .unwrap();
    assert_eq!(
        playbook::check_step(s.path(), "plan").unwrap_err().kind,
        "verify_coverage"
    );
    fs::write(
        s.path().join("plan.json"),
        r#"{"verifies":[{"command":"counter --check","covers":["count is 12","CLI transcript"]}]}"#,
    )
    .unwrap();
    assert!(playbook::check_step(s.path(), "plan").is_ok());
}

#[test]
fn zero_behavior_change_constraint_enables_parity_gate() {
    let s = tempfile::tempdir().unwrap();
    goal(s.path(), "Reorganize\nCONSTRAINTS: zero behaviour change");
    let result = playbook::check_step(s.path(), "VERIFY");
    assert_eq!(
        result.err().map(|e| e.kind).as_deref(),
        Some("parity_required"),
        "zero behavior change requires UNCHANGED evidence"
    );
    assert_eq!(
        playbook::effective_mode(
            Playbook::BugFix,
            "change",
            "Fix it later. Don't change any code yet."
        )
        .unwrap(),
        "answer"
    );
}

#[test]
fn explicit_design_checkpoint_parsed_into_goal() {
    assert!(
        playbook::design_checkpoint("Build a counter; stop and show me before implementing"),
        "recognize explicit design checkpoint"
    );
    assert!(playbook::design_checkpoint(
        "Build a counter\nDESIGN_CHECKPOINT: requested"
    ));
    assert!(!playbook::design_checkpoint("Build a checkpoint mechanism"));
}

#[test]
fn stored_design_checkpoint_holds_implementation_but_allows_the_scaffold() {
    let s = tempfile::tempdir().unwrap();
    let p = s.path();
    fs::write(
        p.join("goal.json"),
        r#"{"playbook":"figure-it-out","wish":"Build a counter","design_checkpoint":"requested"}"#,
    )
    .unwrap();
    let result = playbook::check_step(p, "dispatch");
    assert_eq!(
        result.as_ref().err().map(|err| err.kind.as_str()),
        Some("checkpoint_required"),
        "dispatch honors a recorded checkpoint from a standing order: {result:?}"
    );
    fs::write(p.join("unit.json"), r#"{"id":"types","kind":"scaffold"}"#).unwrap();
    assert!(
        playbook::check_step(p, "dispatch").is_ok(),
        "the design scaffold can run before sign-off"
    );
    assert_eq!(
        playbook::done_gate(p).err().map(|err| err.kind).as_deref(),
        Some("checkpoint_required"),
        "a scaffold cannot close the whole goal before sign-off"
    );
}

#[test]
fn unattended_wish_requires_done_predicate_and_decision_rows() {
    let s = tempfile::tempdir().unwrap();
    let wish = "I am stepping away; keep going";
    assert!(
        playbook::intake(wish).unattended,
        "intake detects unattended run"
    );
    goal(s.path(), wish);
    assert_eq!(
        playbook::check_step(s.path(), "dispatch").unwrap_err().kind,
        "done_predicate_required"
    );
    goal(s.path(), "Keep going\nDONE: Count is 12");
    fs::write(
        s.path().join("plan.json"),
        r#"{"verifies":[{"command":"counter --check","covers":["Count is 12"]}]}"#,
    )
    .unwrap();
    assert_eq!(
        playbook::done_gate(s.path()).unwrap_err().kind,
        "decision_rows_required"
    );
}

#[test]
fn read_only_wording_inside_a_build_wish_does_not_force_answer_mode() {
    let wish = "Add a read-only flag to the CLI";
    assert_eq!(
        playbook::classify(wish, "change"),
        Some(Playbook::Feature),
        "a read-only feature is still a feature"
    );
    assert_eq!(
        playbook::effective_mode(Playbook::Feature, "change", wish).unwrap(),
        "change",
        "a read-only flag does not make the wish read-only"
    );
    for wish in [
        "Add a flag\nCONSTRAINTS: read-only",
        "Read-only: look at how the counter starts",
        "Diagnosis only. The counter starts at one.",
        "Fix the counter, no code changes please",
    ] {
        assert_eq!(
            playbook::effective_mode(Playbook::BugFix, "change", wish).unwrap(),
            "answer",
            "{wish}"
        );
    }
}

#[test]
fn a_read_only_feature_description_is_not_a_no_change_directive() {
    for wish in [
        "Read-only flag: implement support in the CLI",
        "Add a flag\nCONSTRAINTS: preserve the existing read-only output",
        "Add a flag\nCONSTRAINTS: keep the diagnosis only label",
        "Add a message that says 'no code changes'",
    ] {
        assert_eq!(
            playbook::classify(wish, "change"),
            Some(Playbook::Feature),
            "feature wording must not switch the route to investigation: {wish}"
        );
        assert_eq!(
            playbook::effective_mode(Playbook::Feature, "change", wish).unwrap(),
            "change",
            "the feature stays writable: {wish}"
        );
    }
    for wish in [
        "Read-only investigation of startup",
        "Add a flag\nCONSTRAINTS: repro first; read-only",
        "Fix the counter, please do not change code yet",
    ] {
        assert_eq!(
            playbook::effective_mode(Playbook::BugFix, "change", wish).unwrap(),
            "answer",
            "an explicit no-change directive still wins: {wish}"
        );
    }
}

#[test]
fn an_explicit_no_change_clause_applies_after_a_build_request() {
    for wish in [
        "Fix the counter but don't change any code yet",
        "Investigate the counter and do not change code",
    ] {
        assert_eq!(
            playbook::effective_mode(Playbook::BugFix, "change", wish).unwrap(),
            "answer",
            "a joined no-change instruction must keep work read-only: {wish}"
        );
    }
}
