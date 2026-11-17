use axiom::playbook::{check_step, done_gate};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn put(s: &Path, file: &str, value: Value) {
    fs::write(s.join(file), value.to_string()).unwrap();
}

fn store() -> tempfile::TempDir {
    let s = tempfile::tempdir().unwrap();
    let p = s.path();
    put(
        p,
        "goal.json",
        json!({"playbook":"hillclimb","wish":"Hillclimb","status":"active"}),
    );
    fs::create_dir(p.join("grounding")).unwrap();
    fs::write(
        p.join("grounding/how.md"),
        "The runner is in `src/main.rs:7`",
    )
    .unwrap();
    fs::write(p.join("measure"), "stable harness").unwrap();
    put(
        p,
        "hillclimb.json",
        json!({"metric":"elapsed_ms","direction":"lower","target":9,"min_attempts":2,"baseline":12,"harness":{"measure":format!("{:x}",Sha256::digest(b"stable harness"))}}),
    );
    s
}

fn attempts(p: &Path, rows: &[Value]) {
    fs::write(
        p.join("attempts.jsonl"),
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
}

fn attempt(id: &str, after: u32, outcome: &str) -> Value {
    json!({"id":id,"hypothesis":{"mechanism":"src/main.rs:7","prediction":"fewer allocations"},"after":after,"regression_passed":true,"outcome":outcome})
}

#[test]
fn hillclimb_done_refused_before_min_attempts() {
    let s = store();
    attempts(s.path(), &[attempt("one", 8, "kept")]);
    assert_eq!(
        done_gate(s.path()).err().map(|e| e.kind).as_deref(),
        Some("attempt_floor"),
        "meeting target does not bypass attempt floor"
    );
}

#[test]
fn hillclimb_below_target_needs_marginal_ruling() {
    let s = store();
    attempts(
        s.path(),
        &[attempt("one", 11, "kept"), attempt("two", 12, "reverted")],
    );
    assert_eq!(
        done_gate(s.path()).err().map(|e| e.kind).as_deref(),
        Some("target_not_met"),
        "plateau requires adjudicated marginal ruling"
    );
    put(
        s.path(),
        "marginal.json",
        json!({"verdict":"marginal","adjudicated_by":"independent reviewer","reason":"Remaining ideas require a redesign"}),
    );
    assert_eq!(done_gate(s.path()).unwrap_err().kind, "unresolved_step");
}

#[test]
fn harness_change_mid_loop_aborts() {
    let s = store();
    fs::write(s.path().join("measure"), "changed harness").unwrap();
    assert_eq!(
        check_step(s.path(), "dispatch")
            .err()
            .map(|e| e.kind)
            .as_deref(),
        Some("harness_changed"),
        "changed harness aborts the loop"
    );
}

#[test]
fn hypothesis_without_grounded_mechanism_refused() {
    let s = store();
    put(
        s.path(),
        "unit.json",
        json!({"hypothesis":{"mechanism":"src/other.rs:8","prediction":"faster"}}),
    );
    assert_eq!(
        check_step(s.path(), "dispatch")
            .err()
            .map(|e| e.kind)
            .as_deref(),
        Some("ungrounded_hypothesis"),
        "a location must occur in the grounding"
    );
}

#[test]
fn non_improving_unit_reverted() {
    let s = store();
    attempts(s.path(), &[attempt("one", 13, "kept")]);
    assert_eq!(
        check_step(s.path(), "dispatch")
            .err()
            .map(|e| e.kind)
            .as_deref(),
        Some("revert_required"),
        "non-improving attempt cannot be kept"
    );
}
