use axiom::orch::{
    self,
    validation::{self, ValidationKey},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Barrier,
    },
    time::Duration,
};

fn key() -> ValidationKey {
    ValidationKey {
        tree: "tree:scope".into(),
        command: "cargo test".into(),
        toolchain: "rustc 1; cargo 1".into(),
        contract_rev: "contract1".into(),
        platform: "windows".into(),
    }
}

fn result(exit: i32, timed_out: bool) -> Value {
    json!({"exit_code": exit, "output": "fixture output", "timed_out": timed_out})
}

#[test]
fn concurrent_accepts_run_command_once() {
    let tmp = tempfile::tempdir().unwrap();
    let k = &key();
    let store = tmp.path();
    let starts = &AtomicUsize::new(0);
    let enter = &Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(move || {
                enter.wait();
                let row = validation::run_once(store, k, &mut || {
                    starts.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(100));
                    Ok(result(0, false))
                });
                assert_eq!(
                    row.ok(),
                    Some(result(0, false)),
                    "both callers get the actual pass"
                );
            });
        }
    });
    assert_eq!(
        starts.load(Ordering::SeqCst),
        1,
        "identical callers start only one command"
    );
}

#[test]
fn only_identical_passing_key_is_reused() {
    let tmp = tempfile::tempdir().unwrap();
    let mut starts = 0;
    let mut run = || {
        starts += 1;
        Ok(result(0, false))
    };
    let k = key();
    let variants = [
        ValidationKey {
            tree: "tree:other".into(),
            ..k.clone()
        },
        ValidationKey {
            command: "cargo test --lib".into(),
            ..k.clone()
        },
        ValidationKey {
            toolchain: "rustc 2; cargo 2".into(),
            ..k.clone()
        },
        ValidationKey {
            contract_rev: "contract2".into(),
            ..k.clone()
        },
        ValidationKey {
            platform: "linux".into(),
            ..k.clone()
        },
    ];
    for candidate in [&k, &k].into_iter().chain(&variants) {
        validation::run_once(tmp.path(), candidate, &mut run).unwrap();
    }
    assert_eq!(starts, 6, "only an identical passing key skips the command");
}

#[test]
fn failed_accept_is_not_reused_and_infra_is_retried_once() {
    let tmp = tempfile::tempdir().unwrap();
    let k = key();
    let failed = validation::run_once(tmp.path(), &k, &mut || Ok(result(1, false)));
    assert_eq!(
        failed.ok(),
        Some(result(1, false)),
        "real failures are returned"
    );
    let mut attempts = 0;
    let retried = validation::run_once(tmp.path(), &k, &mut || {
        attempts += 1;
        Ok(result(124, true))
    });
    assert_eq!(
        retried.ok(),
        Some(result(124, true)),
        "a repeated infra failure stays red"
    );
    assert_eq!(
        attempts, 2,
        "infra gets exactly one fresh run; a failed key is not reused"
    );
}

fn repo(path: &Path) -> String {
    let output = Command::new("git")
        .args(["init", "-q"])
        .current_dir(path)
        .output()
        .unwrap();
    assert!(output.status.success(), "git init fixture: {:?}", output);
    fs::write(path.join("candidate.txt"), "candidate").unwrap();
    let tree = orch::snapshot(path, &[".".into()]);
    assert!(!tree.is_empty(), "fixture has a candidate tree");
    tree
}

fn full_row(tree: &str, platform: &str, exit: i32) -> Value {
    json!({"tree": tree, "platform": platform, "toolchain": "rustc fixture; cargo fixture", "command": "full fixture", "exit": exit, "provenance": "local"})
}

fn record_full_rows(store: &Path, rows: &[Value]) {
    fs::create_dir_all(store.join("evidence")).unwrap();
    let lines: String = rows.iter().map(|row| format!("{row}\n")).collect();
    fs::write(store.join("evidence/full.jsonl"), lines).unwrap();
}

#[test]
fn integration_gate_refuses_windows_only_and_red_linux() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    let windows = full_row(&tree, "windows", 0);
    record_full_rows(store.path(), std::slice::from_ref(&windows));
    let windows_only = validation::integration_gate(store.path(), work.path(), &tree);
    let mut rows = vec![windows, full_row(&tree, "linux", 0)];
    record_full_rows(store.path(), &rows);
    let both = validation::integration_gate(store.path(), work.path(), &tree);
    rows.push(full_row(&tree, "linux", 1));
    record_full_rows(store.path(), &rows);
    let linux_red = validation::integration_gate(store.path(), work.path(), &tree);
    assert_eq!(
        (windows_only.is_err(), both.is_ok(), linux_red.is_err()),
        (true, true, true),
        "integration needs the latest result green on both platforms"
    );
}

#[test]
fn integration_gate_refuses_pass_on_different_tree() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_full_rows(
        store.path(),
        &[
            full_row(&tree, "windows", 0),
            full_row("tree:other", "linux", 0),
        ],
    );
    assert!(
        validation::integration_gate(store.path(), work.path(), &tree).is_err(),
        "a Linux pass on another tree does not authorize this tree"
    );
}

#[test]
fn fulltest_refuses_uncovered_registry_suite() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::create_dir_all(work.path().join("engine/registry")).unwrap();
    fs::write(
        work.path().join("engine/registry/gates.json"),
        r#"{"version":1,"ci_suites":["cargo test --test missing_suite"],"entries":[]}"#,
    )
    .unwrap();
    fs::write(
        store.path().join("modules.md"),
        "FULL TEST echo not-a-suite\n",
    )
    .unwrap();
    let message = validation::fulltest(store.path(), work.path(), Some("windows"))
        .err()
        .map(|e| e.message)
        .unwrap_or_default();
    assert!(
        message.contains("missing_suite"),
        "fulltest names the uncovered CI suite, got {message:?}"
    );
}

#[test]
fn portable_shell_rejects_nonportable_syntax_and_keeps_quoted_words() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(
        validation::parse_portable("FOO=1 cargo test | echo bad").is_err(),
        "portable commands reject assignments and pipelines before launch"
    );
    let cmd = validation::parse_portable(
        "echo \"two words\" && git definitely-not-a-command && echo unexpected",
    );
    let outcome =
        cmd.and_then(|cmd| validation::run_portable(&cmd, tmp.path(), Duration::from_secs(5), &[]));
    assert!(
        outcome.is_ok_and(|r| r.exit_code != 0
            && r.output.contains("two words")
            && !r.output.contains("unexpected")),
        "portable commands preserve quoted words and stop on failure"
    );
}
