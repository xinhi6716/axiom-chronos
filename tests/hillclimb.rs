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

fn higher_store(baseline: u32, target: u32) -> tempfile::TempDir {
    let s = store();
    put(
        s.path(),
        "hillclimb.json",
        json!({"metric":"score","direction":"higher","target":target,"min_attempts":2,"baseline":baseline,"harness":{"measure":format!("{:x}",Sha256::digest(b"stable harness"))}}),
    );
    put(
        s.path(),
        "unit.json",
        json!({"hypothesis":{"mechanism":"src/main.rs:7","prediction":"more cache hits"}}),
    );
    s
}

fn kind(result: axiom::base::Res<()>) -> Option<String> {
    result.err().map(|e| e.kind)
}

#[test]
fn higher_is_better_direction_keeps_increases_and_reverts_drops() {
    let s = higher_store(10, 20);
    attempts(s.path(), &[attempt("one", 15, "kept")]);
    assert_eq!(
        kind(check_step(s.path(), "dispatch")),
        None,
        "an increase is kept"
    );
    attempts(s.path(), &[attempt("one", 9, "kept")]);
    assert_eq!(
        kind(check_step(s.path(), "dispatch")).as_deref(),
        Some("revert_required"),
        "a decrease cannot be kept when higher is better"
    );
    attempts(
        s.path(),
        &[attempt("one", 12, "kept"), attempt("two", 11, "kept")],
    );
    assert_eq!(
        kind(check_step(s.path(), "dispatch")).as_deref(),
        Some("revert_required"),
        "improvement is measured against the last kept value"
    );
    attempts(
        s.path(),
        &[attempt("one", 12, "kept"), attempt("two", 21, "reverted")],
    );
    assert_eq!(
        kind(done_gate(s.path())).as_deref(),
        Some("target_not_met"),
        "a reverted attempt does not move the final value"
    );
    attempts(
        s.path(),
        &[attempt("one", 12, "kept"), attempt("two", 21, "kept")],
    );
    assert_eq!(
        kind(done_gate(s.path())).as_deref(),
        Some("unresolved_step"),
        "meeting a higher target passes the target check"
    );
}

#[test]
fn equal_value_keep_needs_a_simplification_proof() {
    let s = store();
    let p = s.path();
    put(
        p,
        "unit.json",
        json!({"hypothesis":{"mechanism":"src/main.rs:7","prediction":"fewer allocations"}}),
    );
    let equal = |proof: Option<&str>, regression: bool| {
        let mut row = attempt("one", 12, "kept");
        row["regression_passed"] = json!(regression);
        if let Some(path) = proof {
            row["simplification_proof"] = json!(path);
        }
        row
    };
    fs::write(p.join("simplified.md"), "removed a wrapper").unwrap();
    fs::write(p.join("empty.md"), "").unwrap();
    for (label, row) in [
        ("no proof", equal(None, true)),
        ("missing proof file", equal(Some("none.md"), true)),
        ("empty proof file", equal(Some("empty.md"), true)),
        (
            "proof outside the store",
            equal(Some("../simplified.md"), true),
        ),
        ("regression failed", equal(Some("simplified.md"), false)),
    ] {
        attempts(p, &[row]);
        assert_eq!(
            kind(check_step(p, "dispatch")).as_deref(),
            Some("revert_required"),
            "{label}"
        );
    }
    attempts(p, &[equal(Some("simplified.md"), true)]);
    assert_eq!(
        kind(check_step(p, "dispatch")),
        None,
        "a proven simplification is kept"
    );
    let mut improving = attempt("one", 11, "kept");
    improving["regression_passed"] = json!(false);
    attempts(p, &[improving]);
    assert_eq!(
        kind(check_step(p, "dispatch")).as_deref(),
        Some("revert_required"),
        "an improvement that fails regression is reverted"
    );
}
