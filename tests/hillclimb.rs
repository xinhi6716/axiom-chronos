use axiom::playbook::{check_reply, check_step, done_gate};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn put(s: &Path, file: &str, value: Value) {
    fs::write(s.join(file), value.to_string()).unwrap();
}

fn unfrozen_store() -> tempfile::TempDir {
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

fn store() -> tempfile::TempDir {
    let s = unfrozen_store();
    check_step(s.path(), "freeze").unwrap();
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
    let s = unfrozen_store();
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
    check_step(s.path(), "freeze").unwrap();
    s
}

fn kind(result: axiom::base::Res<()>) -> Option<String> {
    result.err().map(|e| e.kind)
}

fn config(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p.join("hillclimb.json")).unwrap()).unwrap()
}

fn close_records(p: &Path, rows: &[Value]) {
    let steps = [
        "model",
        "freeze",
        "decision-log",
        "hypothesis",
        "iterate",
        "plateau",
        "stop",
        "open-pr",
    ];
    put(
        p,
        "step-journal.json",
        json!(steps.map(|step| json!({"step":step,"state":"done"}))),
    );
    put(
        p,
        "decisions.jsonl",
        json!({"id":"workload","reason":"Measure the cache workload"}),
    );
    let mut log = String::from("id\tafter\toutcome\n");
    for row in rows {
        log.push_str(&format!(
            "{}\t{}\t{}\n",
            row["id"].as_str().unwrap(),
            row["after"],
            row["outcome"].as_str().unwrap()
        ));
    }
    fs::write(p.join("decision.tsv"), log).unwrap();
    put(
        p,
        "reply-evidence.json",
        json!({"next_idea":"Measure cache misses"}),
    );
}

#[test]
fn frozen_predicate_rejects_each_field_edit_after_attempts() {
    let plateau = [
        attempt("one", 10, "reverted"),
        attempt("two", 10, "reverted"),
    ];
    let early_win = [attempt("one", 20, "kept")];
    let met = [attempt("one", 20, "kept"), attempt("two", 20, "reverted")];
    let mut mismatches = Vec::new();
    for (field, replacement, rows, prior) in [
        ("metric", json!("frames"), &met[..], None),
        (
            "direction",
            json!("lower"),
            &plateau[..],
            Some("target_not_met"),
        ),
        ("target", json!(10), &plateau[..], Some("target_not_met")),
        (
            "min_attempts",
            json!(1),
            &early_win[..],
            Some("attempt_floor"),
        ),
        ("baseline", json!(20), &plateau[..], Some("target_not_met")),
    ] {
        let s = higher_store(10, 20);
        let p = s.path();
        attempts(p, rows);
        close_records(p, rows);
        check_step(p, "freeze").expect("an unchanged freeze can be replayed after attempts");
        assert_eq!(kind(done_gate(p)).as_deref(), prior, "{field} control");
        let mut edited = config(p);
        edited[field] = replacement;
        put(p, "hillclimb.json", edited);
        for (gate, result) in [
            ("dispatch", check_step(p, "dispatch")),
            ("stop", check_step(p, "stop")),
            ("close", done_gate(p)),
            ("reply", check_reply(p)),
            ("freeze", check_step(p, "freeze")),
        ] {
            let observed = kind(result);
            if observed.as_deref() != Some("predicate_changed") {
                mismatches.push((field, gate, observed));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "post-attempt edits must return predicate_changed; mismatches: {mismatches:?}"
    );
}

#[test]
fn only_freeze_can_establish_the_predicate() {
    let s = unfrozen_store();
    let p = s.path();
    assert_eq!(
        kind(check_step(p, "iterate")).as_deref(),
        Some("predicate_not_frozen"),
        "an ordinary audit cannot establish the predicate"
    );
    check_step(p, "freeze").unwrap();
    check_step(p, "iterate").unwrap();
}

#[test]
fn freeze_cannot_backfill_an_existing_attempt() {
    let s = unfrozen_store();
    attempts(s.path(), &[attempt("one", 11, "kept")]);
    assert_eq!(
        kind(check_step(s.path(), "freeze")).as_deref(),
        Some("predicate_not_frozen"),
        "the first freeze must precede every recorded attempt"
    );
}

#[test]
fn retrying_freeze_compares_the_original_manifest() {
    let s = store();
    let p = s.path();
    let mut edited = config(p);
    fs::write(
        p.join("hillclimb.json"),
        serde_json::to_vec_pretty(&edited).unwrap(),
    )
    .unwrap();
    check_step(p, "freeze").expect("formatting alone preserves the frozen configuration");
    fs::write(p.join("measure"), "different harness").unwrap();
    edited["harness"]["measure"] = json!(format!("{:x}", Sha256::digest(b"different harness")));
    put(p, "hillclimb.json", edited);
    assert_eq!(
        kind(check_step(p, "freeze")).as_deref(),
        Some("predicate_changed"),
        "replaying freeze cannot bless a replacement harness and manifest"
    );
    assert_eq!(
        kind(check_step(p, "iterate")).as_deref(),
        Some("predicate_changed")
    );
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
