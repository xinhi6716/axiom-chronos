use axiom::{base, orch};
use serde_json::Value;
use std::{fs, path::Path};

pub fn assert_current_evidence(store: &Path, repo: &Path) {
    let path = store.join("evidence/full.jsonl");
    let text = fs::read_to_string(path).unwrap_or_default();
    let records: Vec<Value> = text.lines().map(|s| serde_json::from_str(s).unwrap()).collect();
    assert!(!records.is_empty(), "completion requires fresh Windows and Linux evidence for the goal repository");
    assert!(repo.is_absolute() && repo.join(".git").is_dir(), "completion requires a real goal repository");
    let tree = orch::snapshot(repo, &[".".into()]);
    assert!(!tree.is_empty());
    let mut latest = String::new();
    for unit in orch::read_units(store).unwrap() {
        let rows = orch::evidence(store, &unit.id).unwrap();
        if let Some(ts) = rows.iter().map(|r| &r.ts).max() {
            latest = latest.max(ts.clone());
        }
        if unit.superseded_by().is_none() {
            let scope = orch::unit_brief(store, &unit.id).unwrap().scope;
            let tree = orch::snapshot(repo, &scope);
            assert!(rows.iter().rfind(|r| r.kind == "review").is_some_and(|r| r.exit_code == 0 && r.commit == tree),
                "standing unit {} requires current passing review evidence", unit.id);
        }
    }
    let now = base::now_iso();
    for platform in ["windows", "linux"] {
        assert!(records.iter().rfind(|r| r["platform"] == platform && r["tree"] == tree).is_some_and(|r|
            r["exit"] == 0 && r["ts"].as_str().is_some_and(|ts| ts > latest.as_str() && ts <= now.as_str())),
            "{platform} completion evidence must pass on the current tree after the latest unit evidence");
    }
}
