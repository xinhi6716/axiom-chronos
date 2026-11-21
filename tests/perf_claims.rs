mod common;
use serde_json::{json, Value};
use std::{fs, process::Command};

fn result() -> Value {
    serde_json::from_str(include_str!("../tools/bench/fixtures/vetted.json")).unwrap()
}

fn check(mut baseline: Value, mut after: Value, profile: bool) -> Value {
    let temp = common::temp();
    let root = temp.path();
    baseline["method"]["profile_artifact"] = json!("profile.txt");
    after["method"]["profile_artifact"] = json!("profile.txt");
    fs::write(root.join("baseline.json"), baseline.to_string()).unwrap();
    fs::write(root.join("after.json"), after.to_string()).unwrap();
    if profile {
        fs::write(root.join("profile.txt"), "separate profiling run").unwrap();
    }
    fs::write(root.join("unit.json"), json!({"baseline":"baseline.json", "after":"after.json", "profile":"profile.txt"}).to_string()).unwrap();
    let output = Command::new(common::python())
        .arg(common::repo_root().join("tools/bench/gate.py"))
        .arg("--validate-unit").arg(root.join("unit.json"))
        .arg("--base-tree").arg(common::repo_root())
        .env("AXIOM_HOME", root.join("home"))
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .output().unwrap();
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("numbers gate must emit JSON: {}", String::from_utf8_lossy(&output.stderr)))
}

#[test]
fn performance_unit_not_done_without_vetted_results() {
    let mut after = result();
    after["checklist"]["limiter"]["evidence"] = json!([]);
    let got = check(result(), after, true);
    assert_eq!(got["verdict"], "inconclusive", "unvetted performance unit must refuse done");
    assert_eq!(got["passed"], false);
}

#[test]
fn performance_unit_without_profile_artifact_refused() {
    let got = check(result(), result(), false);
    assert_eq!(got["verdict"], "inconclusive", "missing profile artifact must refuse done");
    assert_eq!(got["passed"], false);
}

#[test]
fn performance_unit_with_vetted_results_accepted() {
    assert_eq!(check(result(), result(), true)["passed"], true, "complete performance evidence must pass");
}

#[test]
fn amdahl_claim_above_measured_bound_refused() {
    let mut after = result();
    after["method"]["claimed_speedup"] = json!(10);
    let got = check(result(), after, true);
    assert_eq!(got["verdict"], "inconclusive", "impossible Amdahl speedup must be refused");
}

#[test]
fn checklist_without_evidence_refused() {
    let mut after = result();
    after["checklist"]["end_to_end"]["evidence"] = json!([]);
    assert_eq!(check(result(), after, true)["verdict"], "inconclusive", "checklist text alone is insufficient");
}
