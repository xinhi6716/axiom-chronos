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
        ),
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
