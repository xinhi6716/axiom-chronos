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
        assert!(axiom::base::parse_timestamp(ts).is_some(), "must be engine timestamp: {ts}");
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
