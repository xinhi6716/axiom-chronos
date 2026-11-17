use axiom::{base::schema, research_program::plan_schema::{validate_audit, PacketContext}, seams::{contracts::{PacketLeaf, PacketManifest}, sha256_hex}};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn plan() -> Value {
    json!({
        "schema_version":2, "summary":"Boundary regression", "coverage":{"read":[],"not_read":[]}, "out_of_scope":[],
        "restated_goal":"Reject malformed boundaries", "problem":"Unchecked input", "restated_problem":"Unvalidated input passes the parser",
        "done_predicate":"cargo test parser", "rigor":{"level":"high","reason":"Input boundary"},
        "changes":[{
            "id":"C1", "area":"correctness", "location":"src/parser.rs", "evidence":"commit:abcdef1", "problem":"Bad input",
            "change":"Check shape", "verify":"Run parser test", "tier":"sol", "effort":"high", "risk":"standard", "reason":"Regression",
            "user":"CLI callers", "justification":"Avoid partial output", "baseline":"cargo test parser before change",
            "raw_material":[], "outside_check":"Existing parser integration test"
        }]
    })
}

fn assert_refused(plan: &Value, field: &str) {
    let dir = tempfile::tempdir().unwrap();
    let result = validate_audit(plan, dir.path(), None);
    assert!(result.is_err_and(|e| e.message.contains(field)), "audit must name invalid field {field}");
}

fn missing(path: &str, key: &str) {
    let mut plan = plan();
    plan.pointer_mut(path).unwrap().as_object_mut().unwrap().remove(key);
    assert_refused(&plan, key);
}

#[test]
fn plan_without_done_predicate_rejected() { missing("", "done_predicate"); }

#[test]
fn change_without_baseline_rejected() { missing("/changes/0", "baseline"); }

#[test]
fn change_without_user_or_justification_refused() {
    missing("/changes/0", "user");
    missing("/changes/0", "justification");
}

#[test]
fn plan_without_restated_goal_rejected() { missing("", "restated_goal"); }

#[test]
fn plan_without_restated_problem_refused() { missing("", "restated_problem"); }

#[test]
fn change_without_outside_check_rejected() { missing("/changes/0", "outside_check"); }

#[test]
fn raw_material_path_must_exist() {
    let mut plan = plan();
    plan["changes"][0]["raw_material"] = json!(["receipts/run.log"]);
    assert_refused(&plan, "raw_material");
}

#[test]
fn experiment_choice_without_prototype_and_recommendation_rejected() {
    let mut plan = plan();
    plan["open_choices"] = json!([{"question":"Which parser?","settle_by":"experiment"}]);
    assert_refused(&plan, "prototype");
    plan["open_choices"][0]["prototype"] = json!("Run both against the fixture");
    assert_refused(&plan, "recommendation");
}

#[test]
fn change_evidence_must_cite_commit_pr_memory_or_no_record() {
    let mut plan = plan();
    plan["changes"][0]["evidence"] = json!("probably true");
    assert_refused(&plan, "evidence");
}

#[test]
fn perf_items_out_of_mantra_order_flagged() {
    let mut plan = plan();
    let mut copy = plan["changes"][0].clone();
    copy["mantra"] = json!(1);
    plan["changes"][0]["mantra"] = json!(7);
    plan["playbook"] = json!("perf-issue");
    plan["changes"].as_array_mut().unwrap().push(copy);
    assert_refused(&plan, "mantra order");
}

#[test]
fn refactoring_plan_without_target_shape_refused() {
    let mut plan = plan();
    plan["playbook"] = json!("refactoring");
    assert_refused(&plan, "target_shape");
}

#[test]
fn principle_citation_without_decision_refused() {
    let mut plan = plan();
    plan["changes"][0]["principles"] = json!([{"id":"boundary-discipline","decision_changed":"  "}]);
    assert_refused(&plan, "decision_changed");
}

#[test]
fn principle_cited_without_leaf_in_packet_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "skills/principle-boundary-discipline/SKILL.md";
    let vendor = root.join("third_party/pstack");
    let leaf = vendor.join(path);
    fs::create_dir_all(leaf.parent().unwrap()).unwrap();
    fs::write(&leaf, b"A vendored principle.").unwrap();
    fs::create_dir(root.join("packets")).unwrap();
    let manifest_path = root.join("packets/session-a.json");
    let mut manifest = PacketManifest { version: 1, session: "session-a".into(), leaves: vec![PacketLeaf { path: "principle-index.md".into(), sha256: sha256_hex(b"index") }] };
    let mut plan = plan();
    plan["changes"][0]["principles"] = json!([{"id":"boundary-discipline","decision_changed":"Validate before dispatch"}]);
    let validate = |plan: &Value, root: &Path| validate_audit(plan, root, Some(PacketContext { store: root, session: "session-a", vendored_root: &vendor }));
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(validate(&plan, root).is_err_and(|e| e.message.contains("not in session packet")), "the index alone must not satisfy a principle citation");
    manifest.leaves.push(PacketLeaf { path: path.into(), sha256: sha256_hex(b"wrong text") });
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(validate(&plan, root).is_err_and(|e| e.message.contains("hash")), "a stale leaf hash must not satisfy a principle citation");
    manifest.leaves.last_mut().unwrap().sha256 = sha256_hex(b"A vendored principle.");
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(validate(&plan, root).is_ok(), "the session's matching leaf must satisfy a principle citation");
}

#[test]
fn critic_goal_mismatch_check_accepted() {
    let shape = serde_json::from_str(include_str!("../engine/research/review.schema.json")).unwrap();
    for check in ["goal_mismatch", "misread", "target_shape"] {
        assert!(schema::validate(&shape, &json!({"verdict":"revise","findings":[{"check":check,"item":"C1","reason":"Scope mismatch"}]})).is_ok(), "critic schema must accept {check}");
    }
}

#[test]
fn critic_schema_excludes_bug_classes() {
    let shape = serde_json::from_str(include_str!("../engine/research/review.schema.json")).unwrap();
    for check in ["bug", "regression"] {
        assert!(schema::validate(&shape, &json!({"verdict":"revise","findings":[{"check":check,"item":"C1","reason":"Scope mismatch"}]})).is_err(), "critic must not run bug or regression review on abstract plans");
    }
}

#[test]
fn current_and_legacy_audits_are_readable() {
    let dir = tempfile::tempdir().unwrap();
    assert!(validate_audit(&plan(), dir.path(), None).is_ok(), "a complete versioned audit must validate");
    let legacy = json!({"summary":"Legacy","coverage":{"read":[],"not_read":[]},"changes":[],"out_of_scope":[]});
    assert!(validate_audit(&legacy, dir.path(), None).is_ok(), "a beta plan remains readable");
}
