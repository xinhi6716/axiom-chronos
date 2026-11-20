use axiom::{base, goal, orch};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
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

#[allow(dead_code)]
pub fn revision(repo: &Path) -> String {
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).current_dir(repo).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "--allow-empty", "-qm", "fixture"]);
    git(&["rev-parse", "HEAD"])
}

#[allow(dead_code)]
pub fn quality_receipt(store: &Path, unit: &str, attempt: &str, revision: &str, tree: &str) {
    orch::proof::record(store, unit, &json!({
        "v":1, "unit":unit, "attempt_id":attempt, "tree":tree,
        "e01_revision":{"status":"PASS","commit":revision},
        "e02_repro":{"status":"NOT_RUN"},
        "e03_run":[
            {"kind":"types","status":"PASS","command":"echo types","exit":0},
            {"kind":"lint","status":"PASS","command":"axiom lint --code","exit":0},
            {"kind":"matrix","status":"PASS","command":"echo ok","exit":0}
        ],
        "e04_proof":{"kind":"log","status":"PASS","artifact":format!("reports/{unit}.verify.txt")},
        "e05_limits":{"status":"PASS","not_run":[]}
    })).unwrap();
}

pub fn full_passes(store: &Path, repo: &Path, sample: impl FnMut() -> String) {
    let latest = orch::read_units(store)
        .unwrap()
        .into_iter()
        .flat_map(|u| orch::evidence(store, &u.id).unwrap())
        .map(|r| r.ts)
        .max()
        .unwrap_or_default();
    write_full(store, repo, || observed_after(&latest, sample));
}

fn observed_after(previous: &str, mut sample: impl FnMut() -> String) -> String {
    let start = Instant::now();
    loop {
        let now = sample();
        if now.as_str() > previous {
            return now;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "fixture clock {now} did not advance past {previous}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub fn write_full(store: &Path, repo: &Path, timestamp: impl FnOnce() -> String) {
    let command = "git diff --check";
    let run = Command::new("git")
        .args(["diff", "--check"])
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let tree = orch::snapshot(repo, &[".".into()]);
    let ts = timestamp();
    orch::append_evidence(
        store,
        "_full",
        &orch::Evidence {
            kind: "full".into(),
            command: command.into(),
            exit_code: run.status.code().unwrap(),
            commit: tree.clone(),
            ts: ts.clone(),
        },
    )
    .unwrap();
    let dir = store.join("evidence");
    fs::create_dir_all(&dir).unwrap();
    let mut journal = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("full.jsonl"))
        .unwrap();
    for platform in ["windows", "linux"] {
        let row = json!({"tree": tree, "platform": platform, "toolchain": format!("{platform} fixture"),
            "command": command, "exit": run.status.code(), "provenance": "local", "ts": ts});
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
    let last_full = records
        .iter()
        .filter_map(|r| r["ts"].as_str())
        .max()
        .unwrap();
    let now = observed_after(last_full, base::now_iso);
    for platform in ["windows", "linux"] {
        assert!(records.iter().rfind(|r| r["platform"] == platform && r["tree"] == tree).is_some_and(|r|
            r["exit"] == 0 && r["ts"].as_str().is_some_and(|ts| ts > latest.as_str() && ts <= now.as_str())),
            "{platform} completion evidence must pass on the current tree after the latest unit evidence: tree={tree}, latest={latest}, now={now}, records={records:?}");
    }
}
