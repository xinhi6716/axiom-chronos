use axiom::{base, cli, goal, orch};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub fn goal_repo(home: &Path) -> (PathBuf, PathBuf) {
    let repo = home.join("repo");
    init_completion_repo(&repo);
    let goal = goal::open(home, "s", "test completion", Some(repo.to_str().unwrap())).unwrap();
    goal::set_mode(home, "s", "change").unwrap();
    (orch::store_for_goal(home, &goal).unwrap(), repo)
}

pub fn init_completion_repo(repo: &Path) {
    init_repo(repo);
    fs::create_dir_all(repo.join("engine/registry")).unwrap();
    fs::write(
        repo.join("engine/registry/gates.json"),
        r#"{"version":1,"entries":[],"ci_suites":["git diff --check"]}"#,
    )
    .unwrap();
}

#[allow(dead_code)]
pub fn compose() {
    cli::compose::compose();
}

pub fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    git(repo, &["init", "-q"]);
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = base::proc::cmd("git").args(args).current_dir(repo).output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[allow(dead_code)]
pub fn baseline(repo: &Path) -> String {
    git(repo, &["add", "-A"]);
    revision(repo)
}

#[allow(dead_code)]
pub fn revision(repo: &Path) -> String {
    git(repo, &["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "--allow-empty", "-qm", "fixture"]);
    git_head(repo)
}

pub fn git_head(repo: &Path) -> String {
    git(repo, &["rev-parse", "HEAD"])
}

#[allow(dead_code)]
pub fn quality_receipt(store: &Path, unit: &str, attempt: &str, revision: &str, tree: &str) {
    orch::proof::record(store, unit, &quality_proof(store, unit, attempt, revision, tree)).unwrap();
}

pub fn quality_proof(store: &Path, unit: &str, attempt: &str, revision: &str, tree: &str) -> Value {
    let brief = orch::unit_brief(store, unit).unwrap();
    let mut runs = vec![
        json!({"kind":"types","status":"PASS","command":"echo types","exit":0}),
        json!({"kind":"lint","status":"PASS","command":"axiom lint --code","exit":0}),
    ];
    let matrix = brief.test_matrix.iter().map(|row| row.command.as_str());
    let fallback = brief.test_matrix.is_empty().then_some("echo ok");
    runs.extend(matrix.chain(fallback).map(|command| {
        json!({"kind":"matrix","status":"PASS","command":command,"exit":0})
    }));
    json!({
        "v":1, "unit":unit, "attempt_id":attempt, "tree":tree,
        "e01_revision":{"status":"PASS","commit":revision},
        "e02_repro":{"status":"NOT_RUN"},
        "e03_run":runs,
        "e04_proof":{"kind":"log","status":"PASS","artifact":format!("reports/{unit}.verify.txt")},
        "e05_limits":{"status":"PASS","not_run":[]}
    })
}

#[allow(dead_code)]
pub fn proof_for_verify(store: &Path, unit: &str, revision: &str) {
    proof_for_verify_with_repo(store, unit, revision, None);
}

pub fn proof_for_verify_with_repo(store: &Path, unit: &str, revision: &str, repo: Option<&Path>) {
    let attempt = orch::current_attempt(store, unit).unwrap().unwrap_or_else(|| "1".into());
    let verify = orch::evidence(store, unit).unwrap().into_iter()
        .rfind(|row| row.kind == "verify").expect("fixture needs a VERIFY row");
    assert_eq!(verify.exit_code, 0);
    assert!(!verify.commit.is_empty());
    quality_receipt(store, unit, &attempt, revision, &verify.commit);
    orch::proof::gate_with_repo(store, unit, repo).unwrap();
}

#[allow(dead_code)]
pub fn verify_with_quality(store: &Path, unit: &str, command: &str) -> String {
    let exe = std::env::current_exe().unwrap();
    let module = module_path!().split_once("::").unwrap().1;
    let test = format!("{module}::seed_verify_quality");
    let quote = |path: &Path| {
        let path = path.to_str().unwrap();
        if cfg!(windows) {
            assert!(!path.contains(['"', '%']));
            format!("\"{path}\"")
        } else {
            format!("'{}'", path.replace('\'', "'\"'\"'"))
        }
    };
    let request = store.join(format!("{unit}.quality-fixture"));
    fs::write(&request, unit).unwrap();
    let request = quote(&request);
    let exe = quote(&exe);
    let assign = if cfg!(windows) {
        format!("set \"AXIOM_TEST_PROOF_REQUEST={}\" &&", request.trim_matches('"'))
    } else {
        format!("AXIOM_TEST_PROOF_REQUEST={request}")
    };
    let sink = if cfg!(windows) { "NUL" } else { "/dev/null" };
    format!("{command} && {assign} {exe} --exact {test} --quiet > {sink}")
}

#[test]
fn seed_verify_quality() {
    let Some(request) = std::env::var_os("AXIOM_TEST_PROOF_REQUEST").map(PathBuf::from) else {
        return;
    };
    let store = request.parent().unwrap();
    let unit = fs::read_to_string(&request).unwrap();
    let repo = std::env::current_dir().unwrap();
    let brief = orch::unit_brief(store, &unit).unwrap();
    let tree = orch::snapshot(&repo, &brief.scope);
    assert!(!tree.is_empty());
    if brief.test_matrix.is_empty() {
        let attempt = orch::current_attempt(store, &unit).unwrap().unwrap_or_else(|| "1".into());
        let head = git_head(&repo);
        quality_receipt(store, &unit, &attempt, &head, &tree);
    } else {
        for (kind, command) in [("types", "echo types"), ("lint", "axiom lint --code")] {
            orch::append_evidence(store, &unit, &orch::Evidence {
                kind: kind.into(), command: command.into(), exit_code: 0,
                commit: tree.clone(), ts: base::now_iso(),
            }).unwrap();
        }
    }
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
    let run = base::proc::cmd("git")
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

#[allow(dead_code)]
pub fn full_passes_after(store: &Path, repo: &Path, previous: &str) {
    write_full(store, repo, || observed_after(previous, base::now_iso));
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
