use axiom::orch;
use serde_json::{json, Value};
use std::fs;

fn row() -> Value {
    json!({"phase":"review", "decision":"=test\npassed", "why":"a\tb\rc", "evidence":"proof.txt", "result":"+ok"})
}

fn decide(store: &std::path::Path, row: &Value) -> orch::Output {
    orch::run(store, &["decide".into(), row.to_string()], false, true)
}

#[test]
fn cells_sanitized_and_formula_quoted() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("proof.txt"), "check passed").unwrap();
    let result = decide(dir.path(), &row());
    assert_eq!(result.exit_code, 0, "valid decision must append a TSV row: {result:?}");
    let result = decide(dir.path(), &row());
    assert_eq!(result.exit_code, 0, "second decision must append: {result:?}");
    let actual = fs::read_to_string(dir.path().join("decisions.tsv")).unwrap();
    let lines = actual.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 3, "only one header and two rows");
    assert_eq!(lines[0], "ts\tphase\tdecision\twhy\tevidence\tresult");
    for line in &lines[1..] {
        let (ts, data) = line.split_once('\t').unwrap();
        assert!(ts.contains('T') && ts.ends_with('Z'), "must be engine timestamp: {ts}");
        assert_eq!(data, "review\t'=test passed\ta b c\tproof.txt\t'+ok");
    }
}

#[test]
fn decision_row_without_evidence_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut row = row();
    row.as_object_mut().unwrap().remove("evidence");
    let result = decide(dir.path(), &row);
    assert!(result.exit_code != 0 && format!("{result:?}").contains("evidence"), "missing evidence must be named: {result:?}");
    assert!(!dir.path().join("decisions.tsv").exists());
}

#[test]
fn unknown_principle_id_refused() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("proof.txt"), "check passed").unwrap();
    let mut row = row();
    row["principles"] = json!([{"id":"principle-no-such-leaf", "decision_changed":"run another check"}]);
    let result = decide(dir.path(), &row);
    assert!(result.exit_code != 0 && format!("{result:?}").contains("principle-no-such-leaf"), "unknown principle id must be named: {result:?}");
    assert!(!dir.path().join("decisions.tsv").exists());
}

#[test]
fn principle_not_in_session_packet_refused() {
    let dir = tempfile::tempdir().unwrap();
    let principle = "principle-make-operations-idempotent";
    let leaf = format!("skills/{principle}/SKILL.md");
    let path = dir.path().join("third_party/pstack").join(&leaf);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let bytes = b"# Make operations idempotent\n";
    fs::write(path, bytes).unwrap();
    fs::create_dir(dir.path().join("packets")).unwrap();
    fs::write(dir.path().join("proof.txt"), "check passed").unwrap();
    let packet = dir.path().join("packets/session.json");
    let mut row = row();
    row["principles"] = json!([{"id":principle,"decision_changed":"reuse the recorded proof"}]);
    row["session"] = json!("session");
    row["repo"] = json!(dir.path());
    let digest = axiom::seams::sha256_hex(bytes);
    for entry in [json!({"path":"skills/poteto-mode/SKILL.md","sha256":digest}), json!({"path":leaf,"sha256":"stale"})] {
        fs::write(&packet, json!({"version":1,"session":"session","leaves":[entry]}).to_string()).unwrap();
        let result = decide(dir.path(), &row);
        assert!(result.exit_code != 0 && result.stderr.contains("deciding session's packet"), "an index or stale digest must not count as reading the leaf: {result:?}");
    }
    assert!(!dir.path().join("decisions.tsv").exists());
    let leaves = json!([{"path":leaf,"sha256":digest}]);
    fs::write(&packet, json!({"version":1,"session":"other","leaves":leaves}).to_string()).unwrap();
    assert_ne!(decide(dir.path(), &row).exit_code, 0, "another session's manifest must not authorize this decision");
    fs::write(&packet, json!({"version":1,"session":"session","leaves":leaves}).to_string()).unwrap();
    let result = decide(dir.path(), &row);
    assert_eq!(result.exit_code, 0, "the matching leaf and digest must authorize the citation: {result:?}");
}

#[test]
fn decide_once_appends_one_row_under_concurrent_calls() {
    let store = tempfile::tempdir().unwrap();
    let row = serde_json::json!({
        "phase":"map", "decision":"choose a", "why":"fixture", "evidence":"arena/map/closed.json",
        "result":"accepted"
    });
    let start = std::sync::Barrier::new(2);
    let inserted = std::thread::scope(|scope| {
        let decide = || {
            start.wait();
            axiom::orch::decide::decide_once(store.path(), &row).unwrap()
        };
        let first = scope.spawn(decide);
        let second = scope.spawn(decide);
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert_ne!(inserted[0], inserted[1], "only one writer should append");
    assert_eq!(std::fs::read_to_string(store.path().join("decisions.tsv")).unwrap().lines().count(), 2);
}
