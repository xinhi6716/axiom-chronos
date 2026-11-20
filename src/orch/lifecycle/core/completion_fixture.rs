use axiom::{base, goal, orch};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

pub fn goal_repo(home: &Path) -> (PathBuf, PathBuf) {
    let repo = home.join("repo");
    fs::create_dir_all(repo.join("engine/registry")).unwrap();
    assert!(Command::new("git")
        .arg("init")
        .arg("-q")
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    fs::write(
        repo.join("engine/registry/gates.json"),
        r#"{"version":1,"entries":[],"ci_suites":["git diff --check"]}"#,
    )
    .unwrap();
    let goal = goal::open(home, "s", "test completion", Some(repo.to_str().unwrap())).unwrap();
    goal::set_mode(home, "s", "change").unwrap();
    (orch::store_for_goal(home, &goal).unwrap(), repo)
}

pub fn full_passes(store: &Path, repo: &Path) {
    full_passes_with_clock(store, repo, base::now_iso);
}

pub fn full_passes_with_clock(store: &Path, repo: &Path, mut sample: impl FnMut() -> String) {
    let command = "git diff --check";
    let run = orch::record_full(store, repo, Some(command)).unwrap();
    assert_eq!(run.exit_code, 0, "{}", run.output);
    let tree = orch::snapshot(repo, &[".".into()]);
    let dir = store.join("evidence");
    fs::create_dir_all(&dir).unwrap();
    let mut journal = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("full.jsonl"))
        .unwrap();
    for platform in ["windows", "linux"] {
        let row = json!({"tree": tree, "platform": platform, "toolchain": format!("{platform} fixture"),
            "command": command, "exit": 0, "provenance": "local", "ts": sample()});
        writeln!(journal, "{row}").unwrap();
    }
}

pub fn assert_current_evidence(store: &Path, repo: &Path) {
    let path = store.join("evidence/full.jsonl");
    let text = fs::read_to_string(path).unwrap_or_default();
    let records: Vec<Value> = text
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert!(
        !records.is_empty(),
        "completion requires fresh Windows and Linux evidence for the goal repository"
    );
    assert!(
        repo.is_absolute() && repo.join(".git").is_dir(),
        "completion requires a real goal repository"
    );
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
            assert!(
                rows.iter()
                    .rfind(|r| r.kind == "review")
                    .is_some_and(|r| r.exit_code == 0 && r.commit == tree),
                "standing unit {} requires current passing review evidence",
                unit.id
            );
        }
    }
    let now = base::now_iso();
    for platform in ["windows", "linux"] {
        assert!(records.iter().rfind(|r| r["platform"] == platform && r["tree"] == tree).is_some_and(|r|
            r["exit"] == 0 && r["ts"].as_str().is_some_and(|ts| ts > latest.as_str() && ts <= now.as_str())),
            "{platform} completion evidence must pass on the current tree after the latest unit evidence: tree={tree}, latest={latest}, now={now}, records={records:?}");
    }
}
