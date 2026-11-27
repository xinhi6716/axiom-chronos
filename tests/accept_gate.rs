mod common;
#[path = "common/arena.rs"]
mod arena_fixture;

#[allow(dead_code)]
#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;

use axiom::orch::{
    self,
    validation::{self, ValidationKey},
};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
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

fn record_candidate_verdict(store: &Path, tree: &str) {
    fs::create_dir_all(store.join("evidence")).unwrap();
    fs::write(
        store.join("evidence/candidate-verdict.json"),
        json!({"tree": tree, "verdict": "pass", "reviewer": "claude-review", "worker": "gpt-worker"})
            .to_string(),
    )
    .unwrap();
}

#[test]
fn review_round_ci_requires_independent_full_run_provenance() {
    use validation::{FullTestRecord, CI_FULL_PROVENANCE};

    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_candidate_verdict(store.path(), &tree);
    let mut ci = full_row(&tree, "windows", 0);
    ci["provenance"] = json!("ci");
    ci["run_id"] = json!("fixture-verified-run");
    let attested = work.path().join(".git/fixture-ci-attestation.json");
    fs::write(&attested, ci.to_string()).unwrap();
    let gate = |row: Value| {
        record_full_rows(store.path(), &[row]);
        validation::integration_gate(store.path(), work.path(), &tree)
    };
    assert!(
        gate(ci.clone()).is_err(),
        "CI full evidence cannot authorize integration without a trusted provider"
    );
    CI_FULL_PROVENANCE
        .set(|repo, row| {
            let path = repo.join(".git/fixture-ci-attestation.json");
            Ok(fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<FullTestRecord>(&bytes).ok())
                .as_ref()
                == Some(row))
        })
        .unwrap();

    let mut forged = ci.clone();
    forged["release_gates"] = json!(["forged-release-proof"]);
    forged["verified"] = json!(true);
    assert!(
        gate(forged).is_err(),
        "a real CI run ID cannot attest forged release gate results"
    );
    let mut missing_id = ci.clone();
    missing_id["run_id"] = Value::Null;
    assert!(
        gate(missing_id).is_err(),
        "CI full evidence without a run ID cannot authorize integration"
    );
    let result = gate(ci);
    assert!(
        result.is_ok(),
        "an independently attested CI run for the current candidate must authorize its platform: {result:?}"
    );
}

#[test]
fn am122_integration_requires_windows_evidence_on_the_candidate() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_candidate_verdict(store.path(), &tree);
    let windows = full_row(&tree, "windows", 0);
    record_full_rows(store.path(), std::slice::from_ref(&windows));
    let windows_only = validation::integration_gate(store.path(), work.path(), &tree);
    record_full_rows(store.path(), &[windows, full_row(&tree, "linux", 1)]);
    validation::record_ci_observation(store.path(), &tree, "linux", "linux-red", 1, "cargo test", "fixture toolchain", true).unwrap();
    let linux_red = validation::integration_gate(store.path(), work.path(), &tree);
    assert!(
        windows_only.is_ok() && linux_red.is_ok(),
        "current Windows pass must authorize merge despite absent or red Linux evidence: {windows_only:?}, {linux_red:?}"
    );
    for windows in [
        vec![full_row(&tree, "windows", 0), full_row(&tree, "windows", 1)],
        vec![],
        vec![full_row("tree:other", "windows", 0)],
    ] {
        let mut rows = vec![full_row(&tree, "linux", 0)];
        rows.extend(windows);
        record_full_rows(store.path(), &rows);
        assert!(
            validation::integration_gate(store.path(), work.path(), &tree)
                .is_err_and(|e| e.message.contains("passing windows full test")),
            "red, missing or wrong-tree Windows evidence must refuse merge: {rows:?}"
        );
    }
}

#[test]
fn review_round_requires_an_independent_verdict_for_the_merge_candidate() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_full_rows(
        store.path(),
        &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
    );
    let gate = || validation::integration_gate(store.path(), work.path(), &tree);
    let verdict = store.path().join("evidence/candidate-verdict.json");
    let write = |tree: &str, reviewer: &str| {
        fs::write(
            &verdict,
            json!({"tree": tree, "verdict": "pass", "reviewer": reviewer, "worker": "gpt-worker"})
                .to_string(),
        )
        .unwrap();
    };
    assert!(
        gate().is_err_and(|e| e.message.contains("candidate verdict")),
        "both suite passes without a candidate verdict must refuse merge"
    );
    write("tree:old", "claude-review");
    assert!(gate().is_err(), "an older verdict must refuse merge");
    write(&tree, "gpt-review");
    assert!(gate().is_err(), "a same-family verdict must refuse merge");
    write(&tree, "claude-review");
    assert!(gate().is_ok(), "an independent verdict on this exact tree permits merge");
}

#[test]
fn integration_gate_refuses_pass_on_different_tree() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_candidate_verdict(store.path(), &tree);
    record_full_rows(
        store.path(),
        &[
            full_row(&tree, "linux", 0),
            full_row("tree:other", "windows", 0),
        ],
    );
    assert!(
        validation::integration_gate(store.path(), work.path(), &tree)
            .is_err_and(|e| e.message.contains("passing windows full test")),
        "a Windows pass on another tree does not authorize this tree"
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

#[test]
fn stale_command_does_not_publish_a_pass() {
    let tmp = tempfile::tempdir().unwrap();
    let valid = std::cell::Cell::new(true);
    let outcome =
        validation::run_once_checked(tmp.path(), &key(), &|_| Ok(valid.get()), &mut || {
            valid.set(false);
            Ok(result(0, false))
        });
    assert!(
        outcome.is_err_and(|e| e.kind == "validation_key_stale")
            && validation::lookup(tmp.path(), &key()).unwrap().is_none(),
        "a tree that changes during ACCEPT cannot commit a reusable pass"
    );
}

fn path_tail(tokens: &[TokenTree]) -> Option<&[TokenTree]> {
    match tokens {
        [TokenTree::Punct(a), TokenTree::Punct(b), tail @ ..]
            if a.as_char() == ':' && b.as_char() == ':' =>
        {
            Some(tail)
        }
        _ => None,
    }
}

fn import_starts_with(tokens: &[TokenTree], module: &str) -> bool {
    match tokens {
        [TokenTree::Ident(id), rest @ ..] if id == "super" => {
            path_tail(rest).is_some_and(|tail| import_starts_with(tail, module))
        }
        [TokenTree::Ident(id), ..] => id == module,
        [TokenTree::Group(group), ..] if group.delimiter() == Delimiter::Brace => {
            let items: Vec<_> = group.stream().into_iter().collect();
            items
                .split(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','))
                .any(|branch| import_starts_with(branch, module))
        }
        _ => false,
    }
}

fn references_module(stream: TokenStream, module: &str) -> bool {
    let tokens: Vec<_> = stream.into_iter().collect();
    tokens.iter().enumerate().any(|(i, token)| match token {
        TokenTree::Ident(id) if id == "crate" || id == "super" => {
            path_tail(&tokens[i + 1..]).is_some_and(|tail| import_starts_with(tail, module))
        }
        TokenTree::Group(group) => references_module(group.stream(), module),
        _ => false,
    })
}

fn collect_rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            collect_rust_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}

#[test]
fn core_ruling_hook_sources_stay_under_800_lines() {
    let mut files = Vec::new();
    collect_rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hook"),
        &mut files,
    );
    for path in files {
        let lines = fs::read_to_string(&path).unwrap().lines().count();
        assert!(
            lines < 800,
            "hook source {} must stay under 800 lines, found {lines}",
            path.display()
        );
    }
}

fn edge_files(src: &Path, module: &str) -> Vec<PathBuf> {
    let mut files: Vec<_> = ["orch/evidence.rs", "orch/report.rs", "orch/validation.rs"]
        .iter()
        .map(|file| src.join(file))
        .collect();
    for dir in ["orch/evidence", "linux"] {
        collect_rust_files(&src.join(dir), &mut files);
    }
    files.retain(|path| {
        let source = fs::read_to_string(path).unwrap();
        let tokens = source
            .parse()
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        references_module(tokens, module)
    });
    files
}

fn assert_no_owned_edge(module: &str) {
    let paths = edge_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), module);
    assert!(paths.is_empty(), "owned source imports {module}: {paths:?}");
}

#[test]
fn removes_council_edge() {
    assert_no_owned_edge("council");
}
#[test]
fn removes_goal_edge() {
    assert_no_owned_edge("goal");
}
#[test]
fn removes_engine_edge() {
    assert_no_owned_edge("engine");
}
#[test]
fn removes_research_edge() {
    assert_no_owned_edge("research_program");
}

const OWNED_FIXTURE: &[&str] = &[
    "orch/evidence.rs",
    "orch/report.rs",
    "orch/validation.rs",
    "orch/evidence/mutation.rs",
    "orch/evidence/nested/item.rs",
    "linux/mod.rs",
];

fn edge_fixture(root: &Path, source: &str) {
    for file in OWNED_FIXTURE {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
}

#[test]
fn review_round_3_edge_guard_covers_every_owned_source() {
    let tmp = tempfile::tempdir().unwrap();
    for module in ["council", "goal", "engine", "research_program"] {
        edge_fixture(tmp.path(), &format!("use crate::{module}::Item;"));
        let found = edge_files(tmp.path(), module);
        assert!(
            OWNED_FIXTURE.iter().all(|f| found.contains(&tmp.path().join(f))),
            "the {module} edge guard must cover report, validation, Linux and nested evidence sources: {found:?}"
        );
    }
}

#[test]
fn review_round_3_edge_guard_detects_rust_paths() {
    let tmp = tempfile::tempdir().unwrap();
    edge_fixture(tmp.path(), "");
    let path = tmp.path().join("orch/evidence.rs");
    for (module, source) in [
        (
            "engine",
            "use crate::{base::Failure, engine::{self as policy, File}};",
        ),
        ("goal", "pub use crate::{goal as state};"),
        (
            "research_program",
            "use super::super::{research_program, base::Failure};",
        ),
        ("council", "fn run() { super::super::council::run() }"),
        ("goal", "fn run() { crate::goal::run() }"),
        (
            "engine",
            "macro_rules! run { () => { $crate::engine::run() } }",
        ),
    ] {
        fs::write(&path, source).unwrap();
        assert!(
            edge_files(tmp.path(), module).contains(&path),
            "the guard must detect the {module} edge in {source}"
        );
    }
    fs::write(
        &path,
        "use crate::base::{goal::Goal, Failure}; const TEXT: &str = \"crate::goal::open\";",
    )
    .unwrap();
    assert!(
        edge_files(tmp.path(), "goal").is_empty(),
        "a base data type and string literal must not create a top-level goal edge"
    );
}

#[test]
fn review_round_3_reporting_has_one_full_evidence_reader() {
    let readers = [
        include_str!("../src/orch/evidence.rs"),
        include_str!("../src/orch/report.rs"),
    ]
    .iter()
    .map(|src| {
        syn::parse_file(src)
            .unwrap()
            .items
            .into_iter()
            .filter(|i| matches!(i, syn::Item::Fn(f) if f.sig.ident == "full_evidence"))
            .count()
    })
    .sum::<usize>();
    assert_eq!(
        readers, 1,
        "the report and completion gate must share the FULL evidence reader"
    );
}

fn report_store(home: &Path) -> std::path::PathBuf {
    let store = orch::store_for(home, "project").unwrap();
    fs::create_dir_all(store.join("evidence")).unwrap();
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tverified\t\t\t\t\n",
    )
    .unwrap();
    store
}

#[test]
fn close_report_has_attention_items_with_row_pointers() {
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    fs::write(store.join("attention.json"), json!({"reviewed_by":"gpt-6-astra","core_model":"claude-opus","flags":[{"row":"d-17","why":"manual waiver"}]}).to_string()).unwrap();
    axiom::install_arena_records().unwrap();
    let text = orch::digest(&store, home.path(), None).unwrap();
    assert!(
        text.starts_with("## Attention") && text.contains("d-17") && text.contains("manual waiver"),
        "Attention leads with the audit's real row pointers"
    );
}

#[test]
fn close_report_lists_rollback_points() {
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    fs::write(store.join("merge-queue.jsonl"), "{\"module\":\"m\",\"state\":\"merged\",\"pre_ref\":\"exact-parent\"}\n{\"module\":\"n\",\"state\":\"red\",\"pre_ref\":\"failed-parent\"}\n").unwrap();
    axiom::install_arena_records().unwrap();
    let text = orch::digest(&store, home.path(), None).unwrap();
    assert!(
        text.contains("exact-parent") && !text.contains("failed-parent"),
        "only landed modules contribute rollback points"
    );
}

#[test]
fn report_preserves_receipt_limits_and_every_not_run() {
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    let r = json!({"v":1,"unit":"u","attempt_id":"1-a","tree":"tree:x","e01_revision":{"status":"PASS","commit":"rev"},"e02_repro":{"status":"NOT_RUN"},"e03_run":[{"status":"PASS","command":"verify","exit":0}],"e04_proof":{"status":"NOT_RUN","kind":"journey"},"e05_limits":{"status":"PASS","not_run":[{"check":"frame","reason":"not installed","missing_tool":"capture-x"},{"check":"heap","reason":"host unavailable","missing_tool":"heap-y"}]}});
    fs::write(store.join("evidence/proof.jsonl"), r.to_string()).unwrap();
    axiom::install_arena_records().unwrap();
    let text = orch::digest(&store, home.path(), None).unwrap();
    assert!(
        [
            "E01",
            "E02",
            "E03",
            "E04",
            "E05",
            "capture-x",
            "heap-y",
            "NOT_RUN"
        ]
        .iter()
        .all(|s| text.contains(s)),
        "digest keeps E01–E05 and both missing-tool explanations"
    );
}

fn mutant_fixture(test: &str, body: &str) -> Vec<Value> {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let repo_dir = work.path();
    repo(repo_dir);
    fs::create_dir(repo_dir.join("src")).unwrap();
    fs::write(
        repo_dir.join("Cargo.toml"),
        "[package]\nname='mcheck'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = \"mcheck\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let path = repo_dir.join("src/lib.rs");
    fs::write(
        &path,
        "fn helper()->i32 { 1 }\npub fn value()->i32 { helper() }\n",
    )
    .unwrap();
    let before = orch::snapshot(repo_dir, &["src".into()]);
    let source = format!("fn helper()->i32 {{ {body} }}\npub fn value()->i32 {{ helper() }}\n#[cfg(test)] mod tests {{ use super::*; #[test] fn behavior() {{ {test} }} }}\n");
    fs::write(&path, &source).unwrap();
    let after = orch::snapshot(repo_dir, &["src".into()]);
    let rows = [orch::MatrixRow {
        id: "B1".into(),
        kind: orch::parse::MatrixKind::New,
        file: "src/lib.rs".into(),
        case: "behavior".into(),
        assertion: "assert_eq!".into(),
        command: "cargo test --locked --offline --lib behavior".into(),
    }];
    let outcomes = orch::evidence::mutation::probe(
        &report_store(store.path()),
        "u",
        repo_dir,
        &before,
        &after,
        &rows,
    )
    .unwrap_or_default();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        source,
        "mutants never modify the candidate"
    );
    outcomes
}

#[test]
fn mutation_probe_fails_when_no_row_catches_reverted_implementation() {
    let rows = mutant_fixture("assert!(value()>0);", "2");
    assert!(
        rows.iter().any(|r| r["finding"] == "vacuous_check"),
        "green on reverted behavior is vacuous_check"
    );
}
#[test]
fn inlined_helper_in_module_test_flagged_implementation_pinned() {
    let rows = mutant_fixture("assert_eq!(helper(),2);", "2");
    for leg in ["inline", "rename"] {
        assert!(
            rows.iter().any(|r| r["rewrite"] == leg
                && r["finding"] == "implementation_pinned"
                && r["case"] == "behavior"),
            "{leg} preserves the library but identifies the pinned test"
        );
    }
}

#[test]
fn publishing_waiter_rechecks_after_ledger_contention() {
    use std::fs::OpenOptions;
    use std::sync::{atomic::AtomicBool, Arc};
    let tmp = tempfile::tempdir().unwrap();
    let store = tmp.path();
    let checked = Arc::new(AtomicBool::new(true));
    fs::create_dir_all(store.join("evidence")).unwrap();
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(store.join("evidence/accept.lock"))
        .unwrap();
    lock.lock().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let (done, received) = std::sync::mpsc::channel();
    std::thread::scope(|s| {
        let valid = checked.clone();
        s.spawn(move || {
            let r = validation::run_once_checked(
                store,
                &key(),
                &|_| Ok(valid.load(Ordering::SeqCst)),
                &mut || {
                    tx.send(()).unwrap();
                    Ok(result(0, false))
                },
            );
            done.send(r.is_err_and(|e| e.kind == "validation_key_stale"))
                .unwrap();
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            received.recv_timeout(Duration::from_millis(250)).is_err(),
            "publisher waits for exclusive access"
        );
        checked.store(false, Ordering::SeqCst);
        drop(lock);
        assert!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            "a key checked before a contended commit lock is insufficient"
        );
    });
}

#[test]
fn owner_map_lists_all_29_obligations_and_deviations() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("engine/pstack-map");
    let map = fs::read_to_string(root.join("accept-gate.toml")).unwrap();
    let followup = fs::read_to_string(root.join("worktrees-fu.toml")).unwrap();
    let deferred_accept = fs::read_to_string(root.join("accept-gate-3-1.toml")).unwrap();
    let gd56 = |entry: &&str| entry.lines().any(|line| line == "id = \"GD-56\"");
    let deferred: Vec<_> = followup.split("[[entry]]").filter(gd56).collect();
    assert_eq!(deferred.len(), 1, "GD-56 still needs an owner row");
    assert!(deferred[0].contains("state = \"planned\"")
        && deferred[0].contains("release = \"3.1\"")
        && deferred[0].contains("ruling = \"PB-51\""));
    assert!(!map.split("[[entry]]").any(|entry| gd56(&entry)));
    assert!(
        map.matches("[[entry]]").count()
            + deferred.len()
            + deferred_accept.matches("[[entry]]").count()
            == 29
            && ["PL-017", "PL-056", "PL-064"].iter().all(|id| map
                .split("[[entry]]")
                .chain(deferred_accept.split("[[entry]]"))
                .any(|e| e.contains(id) && e.contains("R13"))),
        "every owner row and all three R13 rulings are mapped"
    );
}

#[test]
fn report_rejects_a_same_family_close_audit() {
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    fs::write(
        store.join("attention.json"),
        json!({"reviewed_by":"gpt-6-astra","core_model":"gpt-6-sol","flags":[]}).to_string(),
    )
    .unwrap();
    axiom::install_arena_records().unwrap();
    assert!(
        orch::digest(&store, home.path(), None).is_err_and(|e| e.kind == "invalid_close_audit"),
        "an audit by the core family cannot stand in for independent review"
    );
}

#[test]
fn parallel_units_get_distinct_axiom_home() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path();
    let homes: Vec<_> = std::thread::scope(|scope| {
        ["a", "b"]
            .map(|u| {
                scope.spawn(move || {
                    let (env, _) =
                        validation::scratch_environment(&parent.join(u), parent, parent, None)
                            .unwrap();
                    env.into_iter().find(|p| p.0 == "AXIOM_HOME").unwrap().1
                })
            })
            .into_iter()
            .map(|j| j.join().unwrap())
            .collect()
    });
    assert_ne!(
        homes[0], homes[1],
        "parallel checks must start with different service homes"
    );
}

#[test]
fn scratch_home_keeps_real_ort_runtime() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path();
    let dir = axiom::base::laya_dir(parent);
    fs::create_dir_all(&dir).unwrap();
    let router = dir.join("selected.lib");
    let explicit = parent.join("override.lib");
    fs::write(&router, "router runtime").unwrap();
    fs::write(&explicit, "configured runtime").unwrap();
    fs::write(
        dir.join("router.json"),
        json!({"runtime_lib":router}).to_string(),
    )
    .unwrap();
    for (arg, expected) in [
        (None, &router),
        (Some(explicit.clone().into_os_string()), &explicit),
    ] {
        let (env, r) =
            validation::scratch_environment(&parent.join("unit"), parent, parent, arg).unwrap();
        assert_eq!(
            r["path"],
            json!(expected),
            "override takes precedence over the parent's router"
        );
        assert!(env
            .iter()
            .any(|(k, v)| k == "AXIOM_LAYA_ORT_LIB" && Path::new(v) == expected));
    }
}

#[test]
fn scratch_home_without_runtime_names_cause() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (_, r) = validation::scratch_environment(&root.join("unit"), root, root, None).unwrap();
    assert!(
        r["ort_runtime"] == "missing" && r["paths_tried"].as_array().is_some_and(|a| !a.is_empty()),
        "missing runtime names the failed E05 lookup paths"
    );
}

#[test]
fn orch_owned_files_respect_fan_out_target() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let orch = src.join("orch");
    for forbidden in ["linux", "playbook", "prose"] {
        let paths = edge_files(&src, forbidden);
        assert!(
            !paths.iter().any(|p| p.starts_with(&orch)),
            "owned orch files import {forbidden}: {paths:?}"
        );
    }
}

#[test]
fn scratch_home_runtime_order_matches_laya_lookup() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let dir = axiom::base::laya_dir(home);
    fs::create_dir_all(&dir).unwrap();
    let router_lib = dir.join("custom-ort.dll");
    fs::write(
        dir.join("router.json"),
        json!({"runtime_lib": router_lib}).to_string(),
    )
    .unwrap();
    let got = validation::runtime_lookup_paths(home, std::env::var_os("AXIOM_LAYA_ORT_LIB"));
    let laya = axiom::laya::ort::runtime_candidates(Some(home), None);
    assert!(
        !got.is_empty() && laya.starts_with(&got),
        "scratch home ORT lookup order must match laya::ort::runtime_candidates prefix: got={got:?}, laya={laya:?}"
    );
}

#[test]
fn requirements_name_real_bridge_calls_and_refuse_empty_tool() {
    use axiom::seams::contracts::{BridgeCall, Requirement, UnitId};
    let temp = tempfile::tempdir().unwrap();
    let store = report_store(temp.path());
    let brief = store.join("u.brief");
    fs::write(&brief, "GOAL g\nSCOPE a.rs\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tbuilt\t\t\t\t{}\n", brief.display()),
    )
    .unwrap();
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::write(
        store.join("reports/u.evidence.tsv"),
        "kind\tcommand\texit_code\tcommit\tts\nrun\tterra\t0\ttree:base\t1000\nverify\techo ok\t0\ttree:v1\t1001\nrequire\tchronos:reviewer\t0\ttree:v1\t1002\nrequire\tengine-astra:\t0\ttree:v1\t1003\n",
    )
    .unwrap();
    let reqs = validation::requirements(&store, &UnitId::new("u")).unwrap();
    assert!(
        reqs.len() >= 2 && reqs.iter().all(|r| !r.call.tool.is_empty() && !r.call.args.is_empty()),
        "every recorded requirement must name the bridge call that satisfies it: {reqs:?}"
    );
    let empty = Requirement {
        unit: UnitId::new("u"),
        id: "bad".into(),
        text: "no bridge tool".into(),
        call: BridgeCall {
            tool: String::new(),
            args: vec![],
        },
    };
    assert!(
        validation::record_requirement(&store, &empty)
            .is_err_and(|e| e.kind == "invalid_validation"),
        "requirements without a bridge tool must be refused"
    );
}

#[test]
fn required_review_calls_record_only_the_selected_role_and_tree() {
    use axiom::{bridge::{self, Bridge, Config}, engine::policy, seams::contracts::UnitId};
    if !common::in_isolated_member_home() {
        return;
    }
    proof_fixture::compose();
    let home = common::temp();
    let repo = home.path().join("repo");
    let store = orch::store_for(home.path(), "review-fixture").unwrap();
    fs::create_dir_all(store.join("reports")).unwrap();
    proof_fixture::init_completion_repo(&repo);
    fs::write(repo.join("a.txt"), "reviewed candidate\n").unwrap();
    let revision = proof_fixture::baseline(&repo);
    let brief = store.join("u.brief");
    fs::write(&brief, "GOAL review\nSCOPE a.txt\nVERIFY echo ok\n").unwrap();
    fs::write(store.join("units.tsv"), format!(
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tbuilt\t\t\t\t{}\n", brief.display()
    )).unwrap();
    let tree = orch::snapshot(&repo, &["a.txt".into()]);
    for (kind, command) in [
        ("run", "gpt-6.2-sol"), ("verify", "echo ok"),
        ("require", "chronos:reviewer"), ("require", "engine-astra:"),
        ("require", "chronos:pm-qa"),
    ] {
        orch::append_evidence(&store, "u", &orch::Evidence {
            kind: kind.into(), command: command.into(), exit_code: 0, commit: tree.clone(),
            ts: axiom::base::now_iso(),
        }).unwrap();
    }
    proof_fixture::quality_receipt(&store, "u", "1", &revision, &tree);
    policy::set(&store, "reviewer", "both").unwrap();
    policy::set(&store, "pm_qa", "on").unwrap();
    orch::hooks::reviewer_start(&store, &orch::hooks::UnitId::new("u"), &repo).unwrap();
    let script = home.path().join("fake-review.json");
    fs::write(&script, json!([{"match": "AXIOM-ENGINE reviewer review",
        "reply": {"verdict":"pass","findings":[]}}]).to_string()).unwrap();
    let bridge = Bridge::new(Config {
        data_home: Some(home.path().into()),
        codex: Ok(common::fake_codex(&[&format!("--fake-script={}", script.display())])),
        wsl: None, on_windows: cfg!(windows),
    });
    axiom::council::sandbox_guard::set_opt_out(home.path(), true).unwrap();
    bridge.note_project_cwd("review-fixture", repo.to_str().unwrap());
    let reqs = validation::requirements(&store, &UnitId::new("u")).unwrap();
    let call = |role: &str| {
        let req = reqs.iter().find(|req| req.call.args.last().unwrap() == role).unwrap();
        bridge::call(&bridge, &req.call.tool, &json!({"project":"review-fixture", "args":req.call.args}))["structuredContent"].clone()
    };
    let reviews = || orch::evidence(&store, "u").unwrap().into_iter()
        .filter(|row| row.kind == "review").collect::<Vec<_>>();
    let claude = orch::verdict_path(&store, "u");
    let pm_qa = orch::review_verdict_path(&store, "u", "chronos:pm-qa");
    let verdict = |tree: &str| json!({"unit":"u","tree":tree,"verdict":"pass","findings":[]}).to_string();
    fs::write(&claude, verdict(&tree)).unwrap();
    assert_ne!(call("chronos:pm-qa")["status"], "completed", "a reviewer verdict cannot satisfy PM-QA");
    fs::write(&pm_qa, verdict("tree:old")).unwrap();
    assert_ne!(call("chronos:pm-qa")["status"], "completed", "an old verdict cannot satisfy PM-QA");
    assert!(reviews().is_empty());
    fs::write(&pm_qa, verdict(&tree)).unwrap();
    let pm = call("chronos:pm-qa");
    assert_eq!(pm["status"], "completed", "the PM-QA requirement must import its own verdict: {pm}");
    assert_eq!(reviews()[0].command, "chronos:pm-qa");
    let reviewer = call("chronos:reviewer");
    assert_eq!(reviewer["status"], "completed", "{reviewer}");
    let engine = call("engine-astra:");
    assert_eq!(engine["status"], "completed", "the Astra requirement must run the reviewer: {engine}");
    let rows = reviews();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.commit == tree && row.exit_code == 0));
    assert_eq!(rows[1].command, "chronos:reviewer");
    assert!(rows[2].command.starts_with("engine-astra:"));
}

#[test]
fn perf_ceiling_claim_without_measurement_artifact_refused() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("missing-bench.json");
    let refused = validation::check_perf_ceiling_claim(
        "No further gain is possible; we hit the hardware ceiling.",
        Some(&missing),
    );
    assert!(
        refused.is_err_and(|e| e.kind == "ungrounded_perf_claim"),
        "a perf ceiling or no-further-gain claim without a measurement artifact must be refused"
    );
    let artifact = temp.path().join("bench.json");
    fs::write(&artifact, "{\"p95_ms\": 12.4}").unwrap();
    assert!(
        validation::check_perf_ceiling_claim(
            "No further gain is possible; measured ceiling reached.",
            Some(&artifact),
        )
        .is_ok(),
        "a perf ceiling claim backed by a real measurement artifact is allowed"
    );
}

#[test]
fn failure_outside_diff_is_stale_base() {
    let diff = vec!["src/orch/validation.rs".into()];
    let outside = "error[E0425]: cannot find value `x`\n --> src/desktop/shell.rs:12:5\n";
    let inside = "error[E0425]: cannot find value `x`\n --> src/orch/validation.rs:40:5\n";
    assert_eq!(
        validation::classify_failure(&diff, outside, false),
        "stale_base",
        "a failure outside the unit's diff paths must be classified as stale_base"
    );
    assert_eq!(
        validation::classify_failure(&diff, inside, false),
        "real",
        "a failure inside the unit's diff paths must be classified as real"
    );
}

#[test]
fn merge_refused_when_verdict_tree_differs_from_candidate() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_full_rows(
        store.path(),
        &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
    );
    fs::write(
        store.path().join("evidence/candidate-verdict.json"),
        json!({"tree": "tree:older-candidate", "verdict": "pass", "reviewer": "claude-opus"}).to_string(),
    )
    .unwrap();
    assert!(
        validation::integration_gate(store.path(), work.path(), &tree).is_err(),
        "merge must be refused when the recorded verdict tree differs from the candidate tree"
    );
}

#[test]
fn verdict_on_other_tree_does_not_authorize_merge() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_candidate_verdict(store.path(), &tree);
    record_full_rows(
        store.path(),
        &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
    );
    let brief = store.path().join("u.brief");
    fs::write(&brief, "GOAL g\nSCOPE candidate.txt\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.path().join("units.tsv"),
        format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tverified\t\t\t\t{}\n", brief.display()),
    )
    .unwrap();
    fs::create_dir_all(store.path().join("reports")).unwrap();
    fs::write(
        store.path().join("reports/u.evidence.tsv"),
        "kind\tcommand\texit_code\tcommit\tts\nrun\tterra\t0\ttree:base\t1000\nverify\techo ok\t0\ttree:stale\t1001\nreview\tclaude\t0\ttree:stale\t1002\n",
    )
    .unwrap();
    assert!(
        validation::integration_gate(store.path(), work.path(), &tree)
            .is_err_and(|error| error.message.contains("unit u needs a passing independent review")),
        "a unit review verdict on another tree must not authorize merge for the current candidate"
    );
}

#[test]
fn ci_failure_for_candidate_tree_blocks_integration() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_candidate_verdict(store.path(), &tree);
    record_full_rows(
        store.path(),
        &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
    );
    let recorded = validation::record_ci_observation(
        store.path(),
        &tree,
        "windows",
        "gh-run-101",
        1,
        "cargo test",
        "rustc 1; cargo 1",
        true,
    );
    assert!(
        recorded.is_ok(),
        "CI failure observation must be recorded with run provenance"
    );
    assert!(
        validation::integration_gate(store.path(), work.path(), &tree)
            .is_err_and(|error| error.message.contains("CI failure")),
        "a CI failure for the candidate tree must block integration"
    );
    let plan = validation::classify_babysit_blockers(
        &["src/a.rs conflict".into()],
        &["thread #1".into()],
        &["linux test failed".into()],
    );
    assert_eq!(
        plan.ordered_blockers.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
        vec!["conflict", "review_thread", "ci"],
        "babysit must order blockers: conflicts, then review threads, then CI"
    );
    assert!(!plan.auto_merge, "babysit must never auto-merge");
}

#[test]
fn am110_ci_red_is_terminal_even_without_full_evidence() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    let gate = || validation::integration_gate(store.path(), work.path(), &tree);
    validation::record_ci_observation(
        store.path(), "tree:old", "windows", "old-red", 1, "cargo test", "fixture", true,
    )
    .unwrap();
    assert!(
        gate().is_err_and(|e| e.kind == "integration_gate" && e.message.contains("passing windows")),
        "an older CI red must leave missing candidate evidence retryable"
    );
    validation::record_ci_observation(
        store.path(), &tree, "windows", "candidate-red", 1, "cargo test", "fixture", true,
    )
    .unwrap();
    let result = gate();
    assert!(
        result.as_ref().is_err_and(|e| e.kind == "gate_red" && e.message.contains("candidate-red")),
        "confirmed current CI red must be terminal before FULL TEST or a review is present: {result:?}"
    );
}

#[test]
fn am110_ci_unknown_exit_keeps_merge_retryable() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_candidate_verdict(store.path(), &tree);
    record_full_rows(store.path(), &[full_row(&tree, "windows", 0)]);
    for exit in [Value::Null, json!("1"), json!(1.5)] {
        let row = json!({"tree":tree, "platform":"windows", "exit":exit, "run_id":"unknown"});
        fs::write(store.path().join("evidence/ci.jsonl"), format!("{row}\n")).unwrap();
        let result = validation::integration_gate(store.path(), work.path(), &tree);
        assert!(
            result.as_ref().is_err_and(|e| e.kind == "integration_gate" && e.message.contains("invalid CI exit")),
            "invalid CI exit must refuse merge without marking the candidate terminally red: {result:?}"
        );
    }
}

#[test]
fn regression_lane_runs_base_and_head() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let base = repo(work.path());
    fs::write(work.path().join("candidate.txt"), "updated").unwrap();
    let head = orch::snapshot(work.path(), &[".".into()]);
    let outcome = validation::run_regression_lane(
        store.path(),
        work.path(),
        &base,
        &head,
        "git definitely-not-a-command",
    );
    assert!(
        outcome.is_ok_and(|v| v["base_tree"] == base
            && v["head_tree"] == head
            && v["classification"] == "base_failure"),
        "regression lane must run on both base and head and classify base failures against base"
    );
}

#[test]
fn base_failure_still_blocks_done() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::create_dir_all(work.path().join("engine/registry")).unwrap();
    fs::write(
        work.path().join("engine/registry/gates.json"),
        r#"{"version":1,"ci_suites":["cargo test"],"entries":[]}"#,
    )
    .unwrap();
    let tree = orch::snapshot(work.path(), &[".".into()]);
    record_full_rows(
        store.path(),
        &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
    );
    assert!(
        validation::done_gate(store.path(), work.path()).is_ok(),
        "positive control: green two-platform full test passes done_gate before regression failure"
    );
    fs::write(
        store.path().join("evidence/regression.jsonl"),
        json!({"base_tree": "tree:old", "head_tree": tree, "base_exit": 1, "head_exit": 1, "classification": "base_failure"}).to_string() + "\n",
    )
    .unwrap();
    assert!(
        validation::done_gate(store.path(), work.path())
            .is_err_and(|e| e.message.contains("base_failure")),
        "a recorded base failure must still block done under R13 deviation PL-064"
    );
}

#[test]
fn fulltest_accepts_platform_qualified_registry_rows() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::create_dir_all(work.path().join("engine/registry")).unwrap();
    fs::write(
        work.path().join("engine/registry/gates.json"),
        r#"{"version":1,"ci_suites":[{"command":"cargo test --test missing_win_only","platforms":["windows"]},{"command":"cargo test --test linux_only","platforms":["linux"]}],"entries":[]}"#,
    )
    .unwrap();
    fs::write(
        store.path().join("modules.md"),
        "FULL TEST cargo test\n",
    )
    .unwrap();
    let message = validation::fulltest(store.path(), work.path(), Some("windows"))
        .err()
        .map(|e| e.message)
        .unwrap_or_default();
    assert!(
        message.contains("missing_win_only"),
        "platform-qualified registry rows must filter by platform and name uncovered suites, got {message:?}"
    );
}

#[test]
fn verify_reuses_key_identical_module_accept_pass() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::write(
        store.path().join("modules.md"),
        "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `echo ok`\n",
    )
    .unwrap();
    let k = validation::key_for(store.path(), "m", work.path()).unwrap();
    validation::run_once(store.path(), &k, &mut || Ok(result(0, false))).unwrap();
    let reused = validation::verify_reuse_accept(store.path(), "m", work.path(), "echo ok").unwrap();
    assert!(
        reused.is_some_and(|v| v["exit_code"] == 0),
        "unit VERIFY must reuse a key-identical passing module ACCEPT"
    );
}

#[test]
fn infra_retry_once_then_reclassified() {
    let tmp = tempfile::tempdir().unwrap();
    let k = key();
    let mut attempt = 0;
    validation::run_once(tmp.path(), &k, &mut || {
        attempt += 1;
        Ok(json!({
            "exit_code": 124,
            "output": format!("infra attempt {attempt}"),
            "timed_out": true
        }))
    })
    .unwrap();
    let rows: Vec<Value> = fs::read_to_string(tmp.path().join("evidence/accept.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 2, "infra must retry exactly once");
    assert_eq!(
        (rows[0]["result"].as_str(), rows[1]["result"].as_str()),
        (Some("infra"), Some("fail")),
        "second infra failure must be reclassified as fail even if output text varies"
    );
}

#[test]
fn unavailable_linux_is_not_a_pass() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::create_dir_all(work.path().join("engine/registry")).unwrap();
    fs::write(
        work.path().join("engine/registry/gates.json"),
        r#"{"version":1,"ci_suites":["cargo test --locked --no-fail-fast"],"entries":[]}"#,
    )
    .unwrap();
    fs::write(
        store.path().join("modules.md"),
        "FULL TEST cargo test --locked --no-fail-fast\n",
    )
    .unwrap();
    let tree = orch::snapshot(work.path(), &[".".into()]);
    record_full_rows(store.path(), &[full_row(&tree, "windows", 0)]);
    let err = validation::fulltest_with_linux_runner(
        store.path(),
        work.path(),
        Some("linux"),
        &|_, _, _| Err(axiom::base::Failure::new("platform_unavailable", "wsl absent")),
    )
    .unwrap_err();
    assert_eq!(
        err.kind, "platform_unavailable",
        "unavailable Linux runner must fail with platform_unavailable, not pass"
    );
    assert!(
        validation::integration_gate(store.path(), work.path(), &tree).is_err(),
        "unavailable Linux platform must never authorize integration_gate"
    );
}

#[test]
fn report_opens_with_restated_goal() {
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    fs::create_dir_all(store.join("astra")).unwrap();
    fs::write(
        store.join("astra/plan.json"),
        json!({"restated_goal": "Harden accept-gate verification"}).to_string(),
    )
    .unwrap();
    axiom::install_arena_records().unwrap();
    let text = orch::digest(&store, home.path(), None).unwrap();
    let goal_pos = text.find("Goal: Harden accept-gate verification");
    let units_pos = text.find("units:");
    assert!(
        goal_pos.is_some() && units_pos.is_some() && goal_pos < units_pos,
        "report digest must open with the restated goal before unit summary: {text}"
    );
}

#[test]
fn migration_module_not_verified_while_legacy_symbol_defined() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::create_dir_all(work.path().join("src")).unwrap();
    fs::write(
        work.path().join("src/lib.rs"),
        "pub fn legacy_old_helper() -> i32 { 1 }\n",
    )
    .unwrap();
    fs::write(
        store.path().join("modules.md"),
        "## m\nPURPOSE migrate\nPATHS src/lib.rs\nDEPENDS none\nCONTRACT RISK migration. LEGACY legacy_old_helper\nACCEPT t `echo ok`\n",
    )
    .unwrap();
    let check = validation::check_legacy_symbols(store.path(), "m", work.path());
    assert!(
        check.is_err_and(|err| err.kind == "legacy_symbol_present"
            && err.message.contains("legacy_old_helper")),
        "migration module must refuse verification while a declared LEGACY symbol remains"
    );
}

#[test]
fn declared_break_tolerated_until_owner_verified_then_refused() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::write(
        store.path().join("modules.md"),
        "## owner_mod\nPURPOSE fix\nPATHS candidate.txt\nDEPENDS none\nCONTRACT BREAKS tests/broken_target.rs UNTIL owner_mod\nACCEPT t `echo ok`\n",
    )
    .unwrap();
    fs::write(
        store.path().join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\towner_mod\tbuilt\t\t\t\t\n",
    )
    .unwrap();
    assert!(
        validation::break_is_tolerated(store.path(), work.path(), "tests/broken_target.rs").unwrap(),
        "declared BREAKS must be tolerated while owner module is not yet verified"
    );
    fs::write(
        store.path().join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\towner_mod\tverified\t\t\t\t\n",
    )
    .unwrap();
    assert!(
        !validation::break_is_tolerated(store.path(), work.path(), "tests/broken_target.rs").unwrap(),
        "declared BREAKS must be refused once owner module is verified"
    );
}

#[test]
fn module_without_red_accept_on_base_tree_not_claimable() {
    let store = tempfile::tempdir().unwrap();
    let check = validation::check_module_red(store.path(), "m", "tree:base0");
    assert!(
        check.is_err_and(|err| err.kind == "missing_module_red"),
        "module without a recorded RED accept on the base tree must not be claimable"
    );
    validation::record_module_red(store.path(), "m", "tree:base0", 1, "expected assertion failure")
        .unwrap();
    assert!(
        validation::check_module_red(store.path(), "m", "tree:base0").is_ok(),
        "module with a recorded RED accept on the base tree becomes claimable"
    );
}

#[test]
fn migration_parity_diff_fails_on_changed_output() {
    let store = tempfile::tempdir().unwrap();
    let recorded = validation::record_parity_baseline(store.path(), "m", "fixture-a", b"exact-bytes");
    assert!(
        recorded.is_ok(),
        "parity baseline must be recorded for migration module fixtures"
    );
    assert!(
        validation::check_parity(store.path(), "m", "fixture-a", b"exact-bytes").is_ok(),
        "identical output passes parity gate"
    );
    let diff = validation::check_parity(store.path(), "m", "fixture-a", b"changed-bytes");
    assert!(
        diff.is_err_and(|err| err.kind == "parity_mismatch"),
        "changed migration output must fail byte-for-byte parity diff"
    );
}

#[test]
fn review_pack_lists_out_of_scope_dependents() {
    let work = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    repo(work.path());
    fs::create_dir_all(work.path().join("src")).unwrap();
    fs::write(work.path().join("src/a.rs"), "pub fn shared_calc() -> i32 { 1 }\n").unwrap();
    fs::write(work.path().join("src/caller.rs"), "pub fn use_it() -> i32 { shared_calc() }\n").unwrap();
    let base = orch::snapshot(work.path(), &["src/a.rs".into()]);
    fs::write(work.path().join("src/a.rs"), "pub fn shared_calc() -> i32 { 2 }\n").unwrap();
    let verified = orch::snapshot(work.path(), &["src/a.rs".into()]);
    let brief = store.join("u.brief");
    fs::write(&brief, "GOAL change calc\nSCOPE src/a.rs\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tbuilt\t\t\t\t{}\n", brief.display()),
    )
    .unwrap();
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::write(
        store.join("reports/u.evidence.tsv"),
        format!("kind\tcommand\texit_code\tcommit\tts\nrun\tterra\t0\t{base}\t1000\nverify\techo ok\t0\t{verified}\t1001\n"),
    )
    .unwrap();
    let info = orch::report::review_pack(&store, "u", work.path()).unwrap();
    let pack = fs::read_to_string(info.path).unwrap();
    assert!(
        pack.contains("src/caller.rs") && pack.contains("shared_calc"),
        "review_pack Blast radius section must list out-of-scope dependents of changed symbols: {pack}"
    );
}

#[test]
fn blast_radius_risk_without_resolving_file_line_refused() {
    let work = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    let verdict = json!({
        "blast_radius": {
            "what_it_does": "changes candidate",
            "risks": [{"breaks_how": "panic", "file_line": "src/missing.rs:42", "likelihood": "low", "severity": "major", "check": "run test"}],
            "cleared": [],
            "catching_test": "tests/accept_gate.rs::candidate"
        }
    });
    let check = orch::report::validate_blast_radius(work.path(), &tree, &verdict);
    assert!(
        check.is_err_and(|err| err.kind == "invalid_blast_radius"),
        "blast_radius risk without a resolving file:line must be refused"
    );
}

#[test]
fn blast_radius_cleared_item_without_why_refused() {
    let work = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    let verdict = json!({
        "blast_radius": {
            "what_it_does": "changes candidate",
            "risks": [],
            "cleared": [{"what": "candidate.txt", "why": ""}],
            "catching_test": "tests/accept_gate.rs::candidate"
        }
    });
    let check = orch::report::validate_blast_radius(work.path(), &tree, &verdict);
    assert!(
        check.is_err_and(|err| err.kind == "invalid_blast_radius"),
        "blast_radius cleared item with empty why must be refused"
    );
}

#[test]
fn catching_test_and_cleared_items_listed_in_report() {
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::write(
        store.join("reports/u.verdict.json"),
        json!({
            "unit": "u",
            "tree": "tree:x",
            "verdict": "pass",
            "findings": [],
            "safety_fact": {"claim": "bounds checked", "level": 3, "proof_command": ""},
            "blast_radius": {
                "what_it_does": "updates parser",
                "risks": [],
                "cleared": [{"what": "src/caller.rs", "why": "only reads immutable field"}],
                "catching_test": "tests/accept_gate.rs::parser_boundary"
            }
        })
        .to_string(),
    )
    .unwrap();
    axiom::install_arena_records().unwrap();
    let text = orch::digest(&store, home.path(), None).unwrap();
    assert!(
        text.contains("tests/accept_gate.rs::parser_boundary")
            && text.contains("src/caller.rs")
            && text.contains("unproven"),
        "report must list catching_test, cleared items, and label unproven safety_fact: {text}"
    );
}

#[test]
fn caller_tests_added_to_verify_for_shared_symbol_change() {
    let work = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::create_dir_all(work.path().join("src")).unwrap();
    fs::create_dir_all(work.path().join("tests")).unwrap();
    fs::write(work.path().join("src/a.rs"), "pub fn shared_calc() -> i32 { 1 }\n").unwrap();
    fs::write(
        work.path().join("tests/caller_check.rs"),
        "#[test] fn uses_shared() { let _ = shared_calc(); }\n",
    )
    .unwrap();
    let before = orch::snapshot(work.path(), &["src/a.rs".into()]);
    fs::write(work.path().join("src/a.rs"), "pub fn shared_calc() -> i32 { 2 }\n").unwrap();
    let after = orch::snapshot(work.path(), &["src/a.rs".into()]);
    let targets = validation::caller_verify_targets(
        work.path(),
        &before,
        &after,
        &["src/a.rs".into()],
    )
    .unwrap();
    assert!(
        targets.iter().any(|t| t == "caller_check"),
        "caller test target referencing a changed public symbol must be added to VERIFY: {targets:?}"
    );
}

#[test]
fn listed_dependent_neither_risk_nor_cleared_gets_major_finding() {
    let work = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::create_dir_all(work.path().join("src")).unwrap();
    fs::write(work.path().join("src/a.rs"), "pub fn shared_calc() -> i32 { 1 }\n").unwrap();
    fs::write(work.path().join("src/caller.rs"), "pub fn use_it() -> i32 { shared_calc() }\n").unwrap();
    let before = orch::snapshot(work.path(), &["src/a.rs".into()]);
    fs::write(work.path().join("src/a.rs"), "pub fn shared_calc() -> i32 { 2 }\n").unwrap();
    let after = orch::snapshot(work.path(), &["src/a.rs".into()]);
    let verdict = json!({
        "blast_radius": {
            "what_it_does": "changes shared_calc",
            "risks": [],
            "cleared": [],
            "catching_test": "tests/accept_gate.rs::shared"
        }
    });
    let check = orch::report::check_blast_radius_dependents(
        work.path(),
        &before,
        &after,
        &["src/a.rs".into()],
        &verdict,
    );
    assert!(
        check.is_err_and(|e| e.kind == "unchecked_dependent" && e.message.contains("src/caller.rs")),
        "an out-of-scope dependent neither listed as risk nor cleared must yield unchecked_dependent"
    );
}

#[test]
fn done_gate_refuses_ignored_release_gate() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::create_dir_all(work.path().join("engine/registry")).unwrap();
    fs::write(
        work.path().join("engine/registry/gates.json"),
        json!({
            "version": 1,
            "ci_suites": ["cargo test"],
            "entries": [{
                "id": "rel-1",
                "kind": "gate",
                "value": {"release": true, "ignored": true}
            }]
        })
        .to_string(),
    )
    .unwrap();
    let tree = orch::snapshot(work.path(), &[".".into()]);
    record_full_rows(
        store.path(),
        &[
            json!({"tree": tree, "platform": "windows", "toolchain": "r; c", "command": "full", "exit": 0, "provenance": "local", "release_gates": ["rel-1"]}),
            json!({"tree": tree, "platform": "linux", "toolchain": "r; c", "command": "full", "exit": 0, "provenance": "local", "release_gates": ["rel-1"]}),
        ],
    );
    assert!(
        validation::done_gate(store.path(), work.path())
            .is_err_and(|e| e.kind == "not_done" && e.message.contains("rel-1")),
        "done_gate must refuse an ignored release gate"
    );
}

#[test]
fn integration_gate_runs_per_candidate() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree_a = repo(work.path());
    record_candidate_verdict(store.path(), &tree_a);
    record_full_rows(
        store.path(),
        &[full_row(&tree_a, "windows", 0), full_row(&tree_a, "linux", 0)],
    );
    assert!(validation::integration_gate(store.path(), work.path(), &tree_a).is_ok());
    fs::write(work.path().join("candidate.txt"), "candidate-b").unwrap();
    let tree_b = orch::snapshot(work.path(), &[".".into()]);
    assert!(
        validation::integration_gate(store.path(), work.path(), &tree_b).is_err(),
        "a pass on candidate A must not authorize candidate B"
    );
}

#[test]
fn integration_gate_refuses_linux_only() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_candidate_verdict(store.path(), &tree);
    record_full_rows(store.path(), &[full_row(&tree, "linux", 0)]);
    assert!(
        validation::integration_gate(store.path(), work.path(), &tree)
            .is_err_and(|e| e.message.contains("passing windows full test")),
        "integration_gate must refuse when only Linux passed"
    );
}

#[test]
fn rebase_only_change_reuses_verdict_on_identical_key() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::write(work.path().join("unrelated.txt"), "v1").unwrap();
    fs::write(
        store.path().join("modules.md"),
        "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `echo ok`\n",
    )
    .unwrap();
    let k1 = validation::key_for(store.path(), "m", work.path()).unwrap();
    let mut runs = 0;
    validation::run_once(store.path(), &k1, &mut || {
        runs += 1;
        Ok(result(0, false))
    })
    .unwrap();
    fs::write(work.path().join("unrelated.txt"), "v2-rebased").unwrap();
    let k2 = validation::key_for(store.path(), "m", work.path()).unwrap();
    assert_eq!(k1, k2, "unrelated file change must preserve validation key");
    validation::run_once(store.path(), &k2, &mut || {
        runs += 1;
        Ok(result(0, false))
    })
    .unwrap();
    assert_eq!(runs, 1, "rebase-only change with identical key must reuse passing verdict");
}

#[test]
fn unrelated_tree_change_keeps_key() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::write(
        store.path().join("modules.md"),
        "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `echo ok`\n",
    )
    .unwrap();
    let k1 = validation::key_for(store.path(), "m", work.path()).unwrap();
    fs::write(work.path().join("other.txt"), "touched").unwrap();
    let k2 = validation::key_for(store.path(), "m", work.path()).unwrap();
    assert_eq!(k1, k2, "changes outside module PATHS keep ValidationKey unchanged");
}

#[test]
fn changed_contract_revision_reruns() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    repo(work.path());
    fs::write(
        store.path().join("modules.md"),
        "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT rev1\nACCEPT t `echo ok`\n",
    )
    .unwrap();
    let k1 = validation::key_for(store.path(), "m", work.path()).unwrap();
    let mut runs = 0;
    validation::run_once(store.path(), &k1, &mut || {
        runs += 1;
        Ok(result(0, false))
    })
    .unwrap();
    fs::write(
        store.path().join("modules.md"),
        "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT rev2\nACCEPT t `echo ok`\n",
    )
    .unwrap();
    let k2 = validation::key_for(store.path(), "m", work.path()).unwrap();
    assert_ne!(k1.contract_rev, k2.contract_rev);
    validation::run_once(store.path(), &k2, &mut || {
        runs += 1;
        Ok(result(0, false))
    })
    .unwrap();
    assert_eq!(runs, 2, "changed contract revision must rerun ACCEPT");
}

#[test]
fn internal_rename_failing_row_flagged_implementation_pinned() {
    let rows = mutant_fixture("assert_eq!(helper(),2);", "2");
    assert!(
        rows.iter().any(|r| r["rewrite"] == "rename"
            && r["finding"] == "implementation_pinned"
            && r["case"] == "behavior"),
        "internal rename failing a row must be flagged implementation_pinned"
    );
}

#[test]
fn internal_rewrite_lib_compile_failure_recorded_not_run() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let repo_dir = work.path();
    repo(repo_dir);
    fs::create_dir(repo_dir.join("src")).unwrap();
    fs::write(
        repo_dir.join("Cargo.toml"),
        "[package]\nname='mcheck_compile'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = \"mcheck_compile\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let path = repo_dir.join("src/lib.rs");
    fs::write(
        &path,
        "fn helper()->i32 { 1 }\npub fn value()->i32 { let f: fn()->i32 = helper; f() + helper() }\n",
    )
    .unwrap();
    let before = orch::snapshot(repo_dir, &["src".into()]);
    fs::write(
        &path,
        "fn helper()->i32 { 2 }\npub fn value()->i32 { let f: fn()->i32 = helper; f() + helper() }\n#[cfg(test)] mod tests { use super::*; #[test] fn behavior() { assert_eq!(value(), 4); } }\n",
    )
    .unwrap();
    let after = orch::snapshot(repo_dir, &["src".into()]);
    let rows = [orch::MatrixRow {
        id: "B1".into(),
        kind: orch::parse::MatrixKind::New,
        file: "src/lib.rs".into(),
        case: "behavior".into(),
        assertion: "assert_eq!".into(),
        command: "cargo test --locked --offline --lib behavior".into(),
    }];
    let outcomes = orch::evidence::mutation::probe(
        &report_store(store.path()),
        "u",
        repo_dir,
        &before,
        &after,
        &rows,
    )
    .unwrap();
    assert!(
        outcomes.iter().any(|r| r["rewrite"] == "rename"
            && r["status"] == "NOT_RUN"
            && r["reason"].as_str().is_some_and(|s| s.contains("library compile"))),
        "internal rewrite that fails library compilation must be recorded NOT_RUN, never a pass: {outcomes:?}"
    );
}

const FULL_CT: &str = "cargo test --locked --offline --no-fail-fast";
const DESKTOP_SMOKE: &str =
    "cargo test --locked --offline --no-fail-fast --manifest-path tests/desktop-smoke/Cargo.toml -j 1";

#[cfg(windows)]
fn am125_fulltest_fixture() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf, String, String) {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("repo");
    let store = report_store(root.path());
    fs::create_dir(&work).unwrap();
    repo(&work);
    fs::create_dir_all(work.join("engine/registry")).unwrap();
    let registry = work.join("engine/registry/gates.json");
    fs::copy(common::repo_root().join("engine/registry/gates.json"), &registry).unwrap();
    let registry: Value = serde_json::from_slice(&fs::read(registry).unwrap()).unwrap();
    let mut commands = Vec::new();
    let mut release = None;
    for suite in registry["ci_suites"].as_array().unwrap() {
        let command = suite["command"].as_str().unwrap();
        if let Some(path) = suite["when_path"].as_str() {
            fs::create_dir_all(work.join(path)).unwrap();
        }
        if suite["stage"] == "F8" {
            release = Some(command.to_owned());
        } else {
            commands.push(command.replace(" -p test_*.py", " -p \"test_*.py\""));
        }
    }
    fs::create_dir(work.join("tests")).unwrap();
    let registered = registry["ci_suites"].as_array().unwrap().iter()
        .flat_map(|suite| suite["command"].as_str().unwrap().split(" --test ").skip(1))
        .filter_map(|rest| rest.split_whitespace().next());
    for target in ["engine_integration"].into_iter().chain(registered) {
        fs::write(work.join(format!("tests/{target}.rs")), "").unwrap();
    }
    let fakes = root.path().join("bin");
    fs::create_dir(&fakes).unwrap();
    for name in ["python", "rustc", "cargo"] {
        fs::write(
            fakes.join(name),
            format!("#!/bin/sh\nprintf '%s %s\\n' {name} \"$*\" >> \"$FULLTEST_TEST_LOG\"\necho fixture toolchain\n"),
        ).unwrap();
    }
    (root, work, store, commands.join(" && "), release.unwrap())
}

#[cfg(windows)]
fn am125_run_fulltest_cli(
    root: &Path, work: &Path, store: &Path, declared: &str, stage: Option<&str>,
) -> (std::process::Output, String, Value) {
    fs::write(store.join("modules.md"), format!("FULL TEST {declared}\n")).unwrap();
    let log = root.join("calls");
    let path = std::env::join_paths(
        std::iter::once(root.join("bin"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    ).unwrap();
    let mut cmd = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
    common::set_home(&mut cmd, root);
    cmd.env("PATH", path).env("FULLTEST_TEST_LOG", &log)
        .env_remove("AXIOM_FULLTEST_STAGE")
        .args(["orch", "--store"]).arg(store)
        .args(["fulltest", "--platform", "windows", "--repo"]).arg(work);
    if let Some(stage) = stage {
        cmd.env("AXIOM_FULLTEST_STAGE", stage);
    }
    let outcome = cmd.output().unwrap();
    let rows = fs::read_to_string(store.join("evidence/full.jsonl")).unwrap_or_default();
    let row = serde_json::from_str(rows.lines().last().unwrap_or("null")).unwrap();
    (outcome, fs::read_to_string(log).unwrap_or_default(), row)
}

#[test]
#[cfg(windows)]
fn am125_merge_fulltest_excludes_f8_even_if_declared() {
    let (root, work, store, declared, release) = am125_fulltest_fixture();
    let (outcome, calls, row) = am125_run_fulltest_cli(
        root.path(), &work, &store, &format!("{declared} && {release}"), None,
    );
    assert!(
        outcome.status.success() && row["status"] == "pass" && row["platform"] == "windows"
            && calls.lines().any(|line| line.ends_with("--ignored real_tree_"))
            && !calls.lines().any(|line| line.ends_with("--ignored release_"))
            && !row["command"].as_str().unwrap().contains("release_"),
        "ordinary Windows FULL TEST must publish a pass without executing the registry F8 suite: {outcome:?} {row}"
    );
}

#[test]
#[cfg(windows)]
fn am125_f8_fulltest_runs_the_declared_release_suite() {
    let (root, work, store, declared, release) = am125_fulltest_fixture();
    let (outcome, calls, row) = am125_run_fulltest_cli(
        root.path(), &work, &store, &format!("{declared} && {release}"), Some("F8"),
    );
    assert!(
        outcome.status.success() && row["status"] == "pass"
            && calls.lines().filter(|&line| line == release).count() == 1
            && calls.lines().any(|line| line.ends_with("--ignored real_tree_"))
            && row["command"].as_str().unwrap().contains(&release),
        "F8 Windows FULL TEST must execute and record the release suite from the registry: {outcome:?} {row}"
    );
    let (root, work, store, declared, release) = am125_fulltest_fixture();
    let (outcome, calls, row) = am125_run_fulltest_cli(
        root.path(), &work, &store, &declared, Some("F8"),
    );
    assert!(
        !outcome.status.success() && calls.is_empty() && row["status"] == "missing"
            && String::from_utf8_lossy(&outcome.stderr).contains(&release),
        "F8 must fail coverage before child execution if its suite is undeclared: {outcome:?} {row}"
    );
}

#[test]
#[cfg(windows)]
fn am125_release_stage_changes_registry_coverage_and_execution() {
    for stage in [None, Some("F8")] {
        let (root, work, store, _, release) = am125_fulltest_fixture();
        fs::write(
            work.join("engine/registry/gates.json"),
            json!({"version": 1, "ci_suites": [
                FULL_CT, {"command": release, "platforms": ["windows"], "stage": "F8"}
            ]}).to_string(),
        ).unwrap();
        let (outcome, calls, row) = am125_run_fulltest_cli(
            root.path(), &work, &store, &format!("{FULL_CT} && {release}"), stage,
        );
        assert!(
            outcome.status.success() && row["status"] == "pass"
                && calls.lines().any(|line| line == release) == stage.is_some(),
            "FULL TEST must share the stage selection between coverage and execution for {stage:?}: {outcome:?} {row}"
        );
    }
}

fn fulltest_fixture(work: &Path, store: &Path) {
    repo(work);
    fs::create_dir_all(work.join("engine/registry")).unwrap();
    fs::write(
        work.join("engine/registry/gates.json"),
        json!({"version": 1, "ci_suites": [FULL_CT], "entries": []}).to_string(),
    )
    .unwrap();
    fs::write(store.join("modules.md"), format!("FULL TEST {FULL_CT}\n")).unwrap();
}

#[test]
fn review_round_fulltest_setup_failure_revokes_an_earlier_pass() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    fulltest_fixture(work.path(), store.path());
    let tree = orch::snapshot(work.path(), &[".".into()]);
    let platform = std::env::consts::OS;
    record_full_rows(store.path(), &[full_row(&tree, platform, 0)]);
    fs::write(store.path().join("scratch"), "cannot create a scratch home here").unwrap();
    let outcome = validation::fulltest(store.path(), work.path(), Some(platform));
    let log = fs::read_to_string(store.path().join("evidence/full.jsonl")).unwrap();
    let row: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert!(
        outcome.is_err_and(|error| error.kind == "io")
            && log.lines().count() == 2
            && row["tree"] == tree
            && row["platform"] == platform
            && row["status"] == "missing"
            && row["exit"].is_null()
            && row["cause"] == "io",
        "local setup failure must replace an earlier platform pass with missing evidence: {log}"
    );
}

#[test]
fn review_round_fulltest_retries_infra_once_on_the_same_tree() {
    assert_fulltest_infra_retry("internal compiler error", "real");
}

#[test]
fn am122_fulltest_keeps_different_infra_failures() {
    assert_fulltest_infra_retry("No space left on device", "infra");
}

fn assert_fulltest_infra_retry(second_output: &str, second_class: &str) {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    fulltest_fixture(work.path(), store.path());
    let tree = orch::snapshot(work.path(), &[".".into()]);
    let attempts = std::cell::Cell::new(0);
    let result = validation::fulltest_with_linux_runner(
        store.path(),
        work.path(),
        Some("linux"),
        &|_, command, _| {
            if command == "cargo build --locked --offline" {
                let attempt = attempts.get();
                attempts.set(attempt + 1);
                return Ok(axiom::base::proc::ShellRun {
                    exit_code: 1,
                    output: if attempt == 0 { "internal compiler error" } else { second_output }.into(),
                    timed_out: false,
                });
            }
            Ok(linux_output())
        },
    );
    let rows: Vec<Value> = fs::read_to_string(store.path().join("evidence/full.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        result.is_err() && attempts.get() == 2 && rows.len() == 2
            && rows.iter().all(|row| row["tree"] == tree && row["platform"] == "linux")
            && rows[0]["class"] == "infra"
            && rows[1]["class"] == second_class
            && rows[1]["status"] == if second_class == "real" { "fail" } else { "infra" },
        "FULL TEST must record one same-tree retry and preserve distinct infra causes: {rows:?}"
    );

    let git = |args: &[&str]| {
        let result = axiom::base::proc::cmd("git")
            .current_dir(work.path())
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "git fixture {args:?}: {result:?}");
    };
    git(&["add", "--", "."]);
    git(&[
        "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
        "commit", "-qm", "baseline",
    ]);
    fs::write(work.path().join("candidate.txt"), "updated").unwrap();
    let result = validation::fulltest_with_linux_runner(
        store.path(),
        work.path(),
        Some("linux"),
        &|_, command, _| {
            if command == "cargo build --locked --offline" {
                return Ok(axiom::base::proc::ShellRun {
                    exit_code: 1,
                    output: "  --> other/file.rs:8:1".into(),
                    timed_out: false,
                });
            }
            Ok(linux_output())
        },
    );
    let log = fs::read_to_string(store.path().join("evidence/full.jsonl")).unwrap();
    let latest: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert!(
        result.is_err_and(|error| error.kind == "stale_base")
            && log.lines().count() == 3
            && latest["class"] == "stale_base",
        "FULL TEST must record a failure outside the candidate diff without retrying: {latest:?}"
    );
}

fn linux_output() -> axiom::base::proc::ShellRun {
    axiom::base::proc::ShellRun {
        exit_code: 0,
        output: "fixture toolchain and test output\n".into(),
        timed_out: false,
    }
}

#[test]
fn linux_fulltest_runs_the_entire_desktop_smoke_manifest() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    fulltest_fixture(work.path(), store.path());
    let tests = work.path().join("tests/desktop-smoke/tests");
    fs::create_dir_all(&tests).unwrap();
    fs::write(tests.join("isolation.rs"), "#[test] fn geometry() {}").unwrap();
    fs::write(tests.join("png_gates.rs"), "#[test] fn evidence() {}").unwrap();
    let calls = std::cell::RefCell::new(Vec::new());
    let outcome = validation::fulltest_with_linux_runner(
        store.path(),
        work.path(),
        Some("linux"),
        &|_, command, _| {
            calls.borrow_mut().push(command.to_owned());
            Ok(linux_output())
        },
    );
    assert!(
        outcome.is_ok() && calls.borrow().iter()
            .flat_map(|call| call.split(" && ")).any(|step| step == DESKTOP_SMOKE),
        "Linux must run the complete desktop-smoke manifest so portable tests in Win32-related files execute"
    );
}

#[test]
fn fulltest_includes_the_app_formal_virtual_list_suite() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    fulltest_fixture(work.path(), store.path());
    fs::create_dir(work.path().join("tests")).unwrap();
    for name in [
        "formal_models",
        "formal_verify",
        "statechart",
        "formal_virtual_list",
    ] {
        fs::write(work.path().join(format!("tests/{name}.rs")), "").unwrap();
    }
    let calls = std::cell::RefCell::new(Vec::new());
    let outcome = validation::fulltest_with_linux_runner(
        store.path(),
        work.path(),
        Some("linux"),
        &|_, command, _| {
            calls.borrow_mut().push(command.to_owned());
            Ok(linux_output())
        },
    );
    let expected = format!("{FULL_CT} --features app --test formal_virtual_list");
    assert!(
        outcome.is_ok()
            && calls
                .borrow()
                .iter()
                .flat_map(|call| call.split(" && "))
                .any(|step| step == expected),
        "section 8 must run the app-feature virtual-list suite after formal verification lands"
    );
}

#[test]
fn fulltest_runs_rust_arch_and_bench_with_legacy_directories_present() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    fulltest_fixture(work.path(), store.path());
    for tool in ["arch", "bench"] {
        fs::create_dir_all(work.path().join("tools").join(tool)).unwrap();
    }
    fs::create_dir(work.path().join("tests")).unwrap();
    for target in ["arch_gates", "perf_claims"] {
        fs::write(work.path().join(format!("tests/{target}.rs")), "").unwrap();
    }
    let calls = std::cell::RefCell::new(Vec::new());
    let result = validation::fulltest_with_linux_runner(
        store.path(),
        work.path(),
        Some("linux"),
        &|_, command, _| {
            calls.borrow_mut().push(command.to_owned());
            Ok(linux_output())
        },
    );
    result.expect("FULL TEST must pass with the registered Rust commands");
    for target in ["arch_gates", "perf_claims"] {
        assert!(
            calls.borrow().contains(&format!("{FULL_CT} --test {target}")),
            "FULL TEST must run the Rust target {target}"
        );
    }
    for tool in ["arch", "bench"] {
        assert!(
            !calls.borrow().iter().any(|call| call.contains(&format!("discover -s tools/{tool}"))),
            "FULL TEST must omit the retired Python suite {tool}"
        );
    }
}

#[test]
fn fulltest_step_deadline_records_the_step_and_stops() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    fulltest_fixture(work.path(), store.path());
    let expired = "cargo build --locked --offline";
    let calls = std::cell::RefCell::new(Vec::new());
    let outcome = validation::fulltest_with_linux_runner(
        store.path(),
        work.path(),
        Some("linux"),
        &|_, command, _| {
            calls.borrow_mut().push(command.to_owned());
            Ok(axiom::base::proc::ShellRun {
                timed_out: command.split(" && ").any(|step| step == expired),
                ..linux_output()
            })
        },
    );
    let log = fs::read_to_string(store.path().join("evidence/full.jsonl")).unwrap_or_default();
    let row = log
        .lines()
        .last()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    assert!(
        outcome.is_err_and(|e| e.kind == "fulltest_failed" && e.message.contains("deadline"))
            && row.is_some_and(|r| r["failed_step"] == expired
                && r["cause"] == "deadline"
                && r["exit"].as_i64().is_some_and(|n| n != 0))
            && calls.borrow().last().is_some_and(|cmd| cmd == expired),
        "a section 8 deadline must stop at the expired step and publish its name and cause"
    );
}

#[test]
fn unavailable_linux_replaces_its_prior_pass_without_blocking_windows() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    fulltest_fixture(work.path(), store.path());
    let tree = orch::snapshot(work.path(), &[".".into()]);
    record_candidate_verdict(store.path(), &tree);
    record_full_rows(
        store.path(),
        &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
    );
    let runner = |_: &Path, _: &str, _: Duration| {
        Err(axiom::base::Failure::new(
            "platform_unavailable",
            "Linux fixture offline",
        ))
    };
    let outcome =
        validation::fulltest_with_linux_runner(store.path(), work.path(), Some("linux"), &runner);
    let log = store.path().join("evidence/full.jsonl");
    let latest = || -> Value {
        let contents = fs::read_to_string(&log).unwrap();
        serde_json::from_str(contents.lines().last().unwrap()).unwrap()
    };
    assert!(
        outcome.is_err_and(|e| e.kind == "platform_unavailable")
            && latest()["status"] == "missing"
            && latest()["platform"] == "linux"
            && latest()["tree"] == tree
            && validation::integration_gate(store.path(), work.path(), &tree).is_ok(),
        "an unavailable Linux rerun must supersede its pass and leave Windows eligibility intact"
    );
    validation::fulltest_with_linux_runner(store.path(), work.path(), Some("linux"), &|_, _, _| {
        Ok(linux_output())
    })
    .unwrap();
    assert!(
        latest()["status"] == "pass" && latest()["platform"] == "linux" && latest()["tree"] == tree,
        "a subsequent completed Linux run must record the passing result"
    );
}

fn unit_with_run(store: &Path, scope: &str, command: &str, base: &str) {
    let brief = store.join("u.brief");
    fs::write(
        &brief,
        format!("GOAL fixture\nSCOPE {scope}\nVERIFY {command}\n"),
    )
    .unwrap();
    fs::write(
        store.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tbuilt\t\t\t\t{}\n",
            brief.display()
        ),
    )
    .unwrap();
    orch::append_evidence(
        store,
        "u",
        &orch::Evidence {
            kind: "run".into(),
            command: "gpt-worker".into(),
            exit_code: 0,
            commit: base.into(),
            ts: "1000".into(),
        },
    )
    .unwrap();
}

#[test]
fn review_round_verify_refuses_an_unavailable_git_tree() {
    for remove_during_verify in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let store = report_store(root.path());
        let work = root.path().join("repo");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("candidate.txt"), "fixture").unwrap();
        let base = if remove_during_verify { repo(&work) } else { "tree:base".into() };
        fs::write(
            work.join("verify.py"),
            "from pathlib import Path\nif Path('.git').exists():\n    Path('.git').rename('stashed-git')\nPath('verify-ran').touch()\n",
        )
        .unwrap();
        let python = common::python();
        unit_with_run(&store, "candidate.txt", &format!("\"{python}\" verify.py"), &base);
        let outcome = orch::record_verify(&store, "u", &work);
        assert!(
            outcome.as_ref().is_err_and(|error| error.message.contains("snapshot candidate tree"))
                && work.join("verify-ran").is_file() == remove_during_verify
                && !store.join("reports/u.verify.txt").exists()
                && orch::evidence(&store, "u").unwrap().iter().all(|row| row.kind != "verify"),
            "VERIFY must refuse Git snapshot failure before writing evidence: {:?}",
            outcome.as_ref().map(|run| (run.exit_code, &run.output))
        );
    }
}

fn wait_for_accept_marker(path: &Path) {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !path.is_file() {
        assert!(std::time::Instant::now() < deadline, "ACCEPT fixture did not reach {path:?}");
        std::thread::sleep(Duration::from_millis(15));
    }
}

const IDENTITY_CLEAN_FILTER: &str = "import sys\nsys.stdout.buffer.write(sys.stdin.buffer.read())\n";

fn install_accept_clean_filter(work: &Path, path: &str, script: &str) {
    let python = common::python().replace('\\', "/");
    fs::write(work.join(".gitattributes"), format!("{path} filter=accept-fence\n")).unwrap();
    let config = axiom::base::proc::cmd("git")
        .current_dir(work)
        .args(["config", "filter.accept-fence.clean", &format!("\"{python}\" filter.py")])
        .output()
        .unwrap();
    assert!(config.status.success(), "fixture config: {config:?}");
    fs::write(work.join("filter.py"), script).unwrap();
}

fn assert_accept_candidate_at_publication(with_review: bool, change_filter: bool) {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("repo");
    fs::create_dir(&work).unwrap();
    let tree = repo(&work);
    let store = report_store(root.path());
    let scope = if change_filter { "candidate.txt" } else { "candidate.txt, scoped.txt" };
    unit_with_run(&store, scope, "echo ok", &tree);
    if with_review {
        orch::append_evidence(
            &store,
            "u",
            &orch::Evidence {
                kind: "review".into(),
                command: "claude-review".into(),
                exit_code: 0,
                commit: tree,
                ts: "1001".into(),
            },
        )
        .unwrap();
        fs::write(work.join("candidate.txt"), "candidate after earlier review").unwrap();
    }
    let python = common::python().replace('\\', "/");
    let attribute = if change_filter { "candidate.txt" } else { "unrelated.txt" };
    install_accept_clean_filter(
        &work,
        attribute,
        "from pathlib import Path\nimport sys\ncontent = sys.stdin.buffer.read()\nif Path('release').exists():\n    Path('snapshotted').touch()\nsys.stdout.buffer.write(content)\n",
    );
    let initial_tree = orch::snapshot(&work, &["candidate.txt".into()]);
    assert!(!initial_tree.is_empty());
    fs::write(work.join("scoped.txt"), "new Git blob for the post-command unit snapshot").unwrap();
    let blob = axiom::base::proc::cmd("git")
        .current_dir(&work)
        .args(["hash-object", "scoped.txt"])
        .output()
        .unwrap();
    assert!(blob.status.success(), "fixture hash-object: {blob:?}");
    let blob = String::from_utf8(blob.stdout).unwrap();
    let (folder, name) = blob.trim().split_at(2);
    let staged = work.join(".git/objects").join(folder).join(name);
    assert!(!staged.exists());
    fs::write(
        work.join("accept.py"),
        "from pathlib import Path\nimport time\nPath('running').touch()\nend = time.monotonic() + 15\nwhile not Path('release').exists():\n    assert time.monotonic() < end\n    time.sleep(.015)\n",
    )
    .unwrap();
    fs::write(
        store.join("modules.md"),
        format!("## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `\x22{python}\x22 accept.py`\n"),
    )
    .unwrap();
    std::thread::scope(|scope| {
        let publisher = scope.spawn(|| orch::record_accept(&store, "m", &work));
        wait_for_accept_marker(&work.join("running"));
        let lock = orch::lock_store(&store).unwrap();
        fs::write(work.join("release"), "").unwrap();
        if change_filter {
            wait_for_accept_marker(&work.join("snapshotted"));
            fs::write(
                work.join("filter.py"),
                "import sys\nsys.stdout.buffer.write(sys.stdin.buffer.read() + b'new tree')\n",
            )
            .unwrap();
        } else {
            wait_for_accept_marker(&staged);
            fs::write(work.join("scoped.txt"), "edited during publication wait").unwrap();
        }
        drop(lock);
        let result = publisher.join().unwrap();
        if change_filter {
            assert_ne!(orch::snapshot(&work, &["candidate.txt".into()]), initial_tree);
        }
        assert!(
            result.as_ref().is_err_and(|error| error.kind == "validation_key_stale"
                && error.message.contains("ACCEPT candidate changed before evidence publication"))
                && !store.join("reports/m.accept.txt").exists()
                && orch::evidence(&store, "u").unwrap().iter().all(|row| row.kind != "accept"),
            "ACCEPT must refuse a changed candidate after the publication wait without writing evidence: {:?}",
            result.as_ref().map(|run| (run.exit_code, &run.output))
        );
    });
}

#[test]
fn review_round_accept_checks_the_tree_after_waiting_for_publication() {
    assert_accept_candidate_at_publication(false, false);
    assert_accept_candidate_at_publication(true, false);
}

#[test]
fn am122_accept_refuses_changed_clean_filter_outside_paths() {
    assert_accept_candidate_at_publication(false, true);
}

#[test]
fn am125_accept_publishes_with_unchanged_clean_filter() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("repo");
    fs::create_dir(&work).unwrap();
    repo(&work);
    install_accept_clean_filter(&work, "candidate.txt", IDENTITY_CLEAN_FILTER);
    let tree = orch::snapshot(&work, &["candidate.txt".into()]);
    assert!(!tree.is_empty());
    let store = report_store(root.path());
    unit_with_run(&store, "candidate.txt", "echo ok", &tree);
    fs::write(work.join("replacement.py"), format!("{IDENTITY_CLEAN_FILTER}\n")).unwrap();
    fs::write(
        work.join("accept.py"),
        "from shutil import copyfile\ncopyfile('replacement.py', 'filter.py')\n",
    )
    .unwrap();
    let python = common::python().replace('\\', "/");
    fs::write(
        store.join("modules.md"),
        format!("## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `\"{python}\" accept.py`\n"),
    )
    .unwrap();
    let result = orch::record_accept(&store, "m", &work);
    assert!(
        result.as_ref().is_ok_and(|run| run.exit_code == 0)
            && fs::read_to_string(work.join("filter.py")).unwrap() == format!("{IDENTITY_CLEAN_FILTER}\n")
            && store.join("reports/m.accept.txt").is_file()
            && orch::evidence(&store, "u").unwrap().iter().any(|row| row.kind == "accept" && row.commit == tree),
        "ACCEPT must publish evidence when Git clean output is unchanged: {:?}",
        result.as_ref().map(|run| (run.exit_code, &run.output))
    );
}

#[test]
fn am131_accept_waits_for_events_during_clean_filter_publication() {
    use axiom::base::locks::{self, Rank};
    use std::time::Instant;

    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("repo");
    fs::create_dir(&work).unwrap();
    repo(&work);
    install_accept_clean_filter(&work, "candidate.txt", IDENTITY_CLEAN_FILTER);
    let scoped_tree = || orch::snapshot(&work, &["candidate.txt".into()]);
    let old_tree = scoped_tree();
    let store = report_store(root.path());
    unit_with_run(&store, "candidate.txt", "echo ok", &old_tree);
    let units = store.join("units.tsv");
    let mut text = fs::read_to_string(&units).unwrap();
    text.push_str(&format!("peer\tm\tbuilt\t\t\t\t{}\n", store.join("u.brief").display()));
    fs::write(units, text).unwrap();
    let append = |unit, kind: &str, command: &str, tree: &str, ts: &str| {
        orch::append_evidence(&store, unit, &orch::Evidence {
            kind: kind.into(), command: command.into(), exit_code: 0,
            commit: tree.into(), ts: ts.into(),
        }).unwrap();
    };
    append("u", "verify", "echo ok", &old_tree, "1001");
    append("u", "review", "claude-review", &old_tree, "1002");
    append("peer", "run", "gpt-worker", &old_tree, "1003");
    fs::write(work.join("candidate.txt"), "updated by peer").unwrap();
    let tree = scoped_tree();
    assert!(!tree.is_empty() && tree != old_tree);
    append("peer", "verify", "echo ok", &tree, "1004");
    fs::write(
        store.join("modules.md"),
        "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `echo ok`\n",
    ).unwrap();

    let carried = || orch::evidence(&store, "u").unwrap().iter().any(|row| {
        row.commit == tree && orch::carried_by(row) == Some(vec!["peer".into()])
    });
    let (result, published_under_contention) = std::thread::scope(|scope| {
        let events = locks::file(&store.join("events.lock"), Rank::Events, "ACCEPT fixture", Rank::Events.deadline()).unwrap();
        let publisher = scope.spawn(|| orch::record_accept(&store, "m", &work));
        let deadline = Instant::now() + Duration::from_secs(60);
        while !carried() && !publisher.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let published_under_contention = carried();
        if published_under_contention {
            std::thread::sleep(Duration::from_millis(500));
        }
        drop(events);
        (publisher.join().unwrap(), published_under_contention)
    });
    let events = orch::events::read_events(&store, 0).unwrap();
    let units = orch::read_units(&store).unwrap();
    let unit = units.iter().find(|unit| unit.id == "u").unwrap();
    let outcome = result.as_ref().map(|run| (run.exit_code, &run.output));
    assert!(published_under_contention, "fixture must hold Events while ACCEPT writes the carried review: {outcome:?}");
    assert!(
        result.as_ref().is_ok_and(|run| run.exit_code == 0)
            && store.join("reports/m.accept.txt").is_file()
            && orch::evidence(&store, "u").unwrap().iter().any(|row| row.kind == "accept" && row.commit == tree)
            && events.iter().any(|event| event.kind == "review_recorded"
                && event.unit.as_deref() == Some("u") && event.data["tree"] == tree)
            && unit.state == "verified",
        "ACCEPT must finish publishing a carried review and verified state after brief Events contention: {outcome:?}, state={}",
        unit.state,
    );
}

#[test]
fn am122_accept_refuses_verify_during_its_command() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("repo");
    fs::create_dir(&work).unwrap();
    let tree = repo(&work);
    let store = report_store(root.path());
    unit_with_run(&store, "candidate.txt", "echo verified", &tree);
    let python = common::python().replace('\\', "/");
    fs::write(
        work.join("accept.py"),
        "from pathlib import Path\nimport time\nPath('running').touch()\nend = time.monotonic() + 15\nwhile not Path('release').exists():\n    assert time.monotonic() < end\n    time.sleep(.015)\n",
    )
    .unwrap();
    fs::write(
        store.join("modules.md"),
        format!("## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `\x22{python}\x22 accept.py`\n"),
    )
    .unwrap();
    let output = store.join("reports/m.accept.txt");
    assert!(!output.exists());
    std::thread::scope(|scope| {
        let publisher = scope.spawn(|| orch::record_accept(&store, "m", &work));
        wait_for_accept_marker(&work.join("running"));
        let verify = orch::record_verify(&store, "u", &work).unwrap();
        assert_eq!(verify.exit_code, 0, "fixture must publish VERIFY");
        let rows = orch::evidence(&store, "u").unwrap();
        assert!(rows.iter().any(|row| row.kind == "verify"));
        let units = fs::read(store.join("units.tsv")).unwrap();
        fs::write(work.join("release"), "").unwrap();
        let result = publisher.join().unwrap();
        assert!(
            result.as_ref().is_err_and(|error| error.kind == "conflict")
                && !output.exists()
                && orch::evidence(&store, "u").unwrap() == rows
                && fs::read(store.join("units.tsv")).unwrap() == units,
            "a VERIFY during ACCEPT must preserve the new history and unit state without publishing ACCEPT"
        );
    });
}

fn cli_accept_failure(stale: bool, change_cause: bool) -> (String, i32, Vec<Value>, Option<String>) {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("repo");
    fs::create_dir(&work).unwrap();
    repo(&work);
    let store = report_store(root.path());
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();
    let python = common::python().replace('\\', "/");
    fs::write(
        work.join("accept.py"),
        "from pathlib import Path\nimport sys\nif Path('stale').exists():\n    print('  --> other/file.rs:8:1')\nelif Path('second-cause').exists():\n    print('No space left on device')\nelse:\n    print('internal compiler error')\n    if Path('change-cause').exists():\n        Path('second-cause').touch()\nsys.exit(1)\n",
    )
    .unwrap();
    fs::write(
        store.join("modules.md"),
        format!("## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `\x22{python}\x22 accept.py`\n"),
    )
    .unwrap();
    if stale {
        fs::write(work.join("stale"), "").unwrap();
    }
    if change_cause {
        fs::write(work.join("change-cause"), "").unwrap();
    }
    let result = orch::run(
        &store,
        &["accept".into(), "m".into(), "--repo".into(), work.to_string_lossy().into_owned()],
        false,
        false,
    );
    let rows: Vec<Value> = fs::read_to_string(store.join("evidence/accept.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let class = stale.then(|| orch::record_accept(&store, "m", &work).err()).flatten();
    (format!("{} {}", result.stderr, result.stdout), result.exit_code, rows, class.map(|error| error.kind))
}

#[test]
fn review_round_cli_accept_records_infra_retry() {
    let (output, exit, rows, _) = cli_accept_failure(false, false);
    assert!(
        exit != 0 && rows.len() == 2
            && rows[0]["key"] == rows[1]["key"]
            && rows[0]["result"] == "infra" && rows[1]["result"] == "fail",
        "CLI ACCEPT must record exactly one same-key retry for a non-timeout infra failure: {rows:?}, {output}",
    );
}

#[test]
fn am122_cli_accept_keeps_different_infra_failures() {
    let (output, exit, rows, _) = cli_accept_failure(false, true);
    assert!(
        exit != 0 && rows.len() == 2
            && rows[0]["key"] == rows[1]["key"]
            && rows.iter().all(|row| row["result"] == "infra" && row["class"] == "infra")
            && rows[0]["log_sha256"] != rows[1]["log_sha256"],
        "CLI ACCEPT must retain both distinct infra failures after exactly one retry: {rows:?}, {output}"
    );
}

#[test]
fn review_round_cli_accept_reports_stale_base() {
    let (output, exit, _, class) = cli_accept_failure(true, false);
    assert!(
        exit != 0 && output.contains("rebase before fixing") && class.as_deref() == Some("stale_base"),
        "CLI ACCEPT outside module PATHS must request a rebase: {output}",
    );
}

#[test]
fn accept_refuses_a_unit_whose_scope_cannot_be_snapshotted() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("repo");
    fs::create_dir(&work).unwrap();
    let tree = repo(&work);
    let store = report_store(root.path());
    fs::write(root.path().join("outside.txt"), "outside the candidate").unwrap();
    unit_with_run(&store, "../outside.txt", "echo ok", &tree);
    fs::write(
        store.join("modules.md"),
        "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `echo ok`\n",
    )
    .unwrap();

    let result = orch::record_accept(&store, "m", &work);
    let rows = orch::evidence(&store, "u").unwrap();
    assert!(
        result.as_ref().is_err_and(|err| err.message.contains("snapshot"))
            && rows.iter().all(|r| r.kind != "accept"),
        "ACCEPT must refuse an unsnapshotable unit scope before publishing evidence"
    );
}

fn assert_accept_rejects_changed_scope(with_review: bool) {
    for (file, old, new) in [
        ("u.brief", "SCOPE candidate.txt", "SCOPE changed.txt"),
        ("units.tsv", "m\tbuilt", "m\tsuperseded:replacement"),
        ("modules.md", "CONTRACT original", "CONTRACT changed"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("repo");
        fs::create_dir(&work).unwrap();
        let reviewed = repo(&work);
        let store = report_store(root.path());
        unit_with_run(&store, "candidate.txt", "echo ok", &reviewed);
        if with_review {
            orch::append_evidence(
                &store,
                "u",
                &orch::Evidence {
                    kind: "review".into(),
                    command: "claude-review".into(),
                    exit_code: 0,
                    commit: reviewed.clone(),
                    ts: "1001".into(),
                },
            )
            .unwrap();
        }
        fs::write(work.join("candidate.txt"), "new candidate").unwrap();
        fs::write(work.join("changed.txt"), "different scope").unwrap();
        let candidate = orch::snapshot(&work, &["candidate.txt".into()]);
        assert_ne!(reviewed, candidate, "passing review is for an older tree");
        fs::write(
            work.join("edit.py"),
            format!(
                "from pathlib import Path\nimport sys\np = Path(sys.argv[1])\ns = p.read_text()\nassert {old:?} in s\np.write_text(s.replace({old:?}, {new:?}))\n"
            ),
        )
        .unwrap();
        let target = store.join(file);
        let python = common::python().replace('\\', "/");
        let target_arg = target.to_string_lossy().replace('\\', "/");
        let command = format!("\"{python}\" edit.py \"{target_arg}\"");
        fs::write(
            store.join("modules.md"),
            format!("## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT original\nACCEPT t `{command}`\n"),
        )
        .unwrap();

        let result = orch::record_accept(&store, "m", &work);
        let rows = orch::evidence(&store, "u").unwrap();
        assert!(
            fs::read_to_string(&target).unwrap().contains(new),
            "the ACCEPT command must actually change {file}"
        );
        assert!(
            result.as_ref().is_err_and(|error| error.kind == "conflict")
                && rows.iter().all(|row| row.kind != "accept")
                && !store.join("reports/m.accept.txt").exists(),
            "ACCEPT must refuse a changed {file} before publishing (older passing review: {with_review}): {:?}",
            result.as_ref().map(|run| (run.exit_code, &run.output))
        );
    }
}

#[test]
fn accept_rejects_changed_scope_without_review() {
    assert_accept_rejects_changed_scope(false);
}

#[test]
fn accept_rejects_changed_scope_with_carryable_review() {
    assert_accept_rejects_changed_scope(true);
}

#[test]
fn core_ruling_verify_and_accept_use_two_reusable_numbered_targets() {
    use axiom::storage::{
        ledger::normalize,
        retention::{self, Mode},
        Class, EntryState, Ledger, Policy,
    };
    use std::{
        sync::atomic::AtomicBool,
        time::{Instant, UNIX_EPOCH},
    };

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let work = root.join("repo");
    let data = root.join("data");
    let lanes = data.join("build-lanes");
    for number in ["0", "1"] {
        let lane = lanes.join(number);
        fs::create_dir_all(&lane).unwrap();
        fs::write(lane.join("existing-artifact"), "legacy cache").unwrap();
    }
    fs::create_dir(&work).unwrap();
    repo(&work);
    let revision = proof_fixture::baseline(&work);
    fs::write(
        work.join("Cargo.toml"),
        "[package]\nname='lane'\nversion='0.1.0'\n",
    )
    .unwrap();
    fs::write(
        work.join("lane.py"),
        r#"import json, os, sys, time
from pathlib import Path
root = Path(os.environ["LANE_TEST_DIR"])
target = Path(os.environ["CARGO_TARGET_DIR"])
assert target.is_relative_to(root), target
marker = target / "warm"
label, peer = sys.argv[1:]
(root / label).write_text(json.dumps([str(target), marker.exists()]))
marker.touch()
end = time.monotonic() + 30
while not ((root / peer).exists() and (root / "retention-checked").exists()):
    if time.monotonic() > end:
        sys.exit("concurrent validation never entered its lane")
    time.sleep(0.02)
"#,
    )
    .unwrap();
    let invoke = |action: &str, label: &str, peer: &str| {
        let home = root.join(format!("{label}-home"));
        let store = report_store(&home);
        let command = format!("\"{}\" lane.py {label} {peer}", common::python());
        let tree = orch::snapshot(&work, &["candidate.txt".into()]);
        unit_with_run(&store, "candidate.txt", &command, &tree);
        proof_fixture::quality_receipt(&store, "u", "1-fixture", &revision, &tree);
        fs::write(
            store.join("modules.md"),
            format!(
            "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `{command}`\n"
        ),
        )
        .unwrap();
        let mut cli = Command::new(env!("CARGO_BIN_EXE_axiom"));
        cli.env("AXIOM_HOME", &home)
            .env("CLAUDE_PLUGIN_DATA", &data).env_remove("AXIOM_DATA_HOME")
            .env("LANE_TEST_DIR", root)
            .arg("orch")
            .arg("--store")
            .arg(&store)
            .args([action, if action == "verify" { "u" } else { "m" }, "--repo"])
            .arg(&work);
        (cli, store)
    };
    let run = |cli: &mut Command| {
        let output = cli.output().unwrap();
        assert!(
            output.status.success(),
            "validation command failed: {output:?}"
        );
    };
    let run_pair = |first: &mut Command, second: &mut Command| {
        std::thread::scope(|scope| {
            scope.spawn(|| run(first));
            run(second);
        });
    };
    let (mut verify, _) = invoke("verify", "verify", "accept");
    let (mut accept, _) = invoke("accept", "accept", "verify");
    let now_ms = || i64::try_from(UNIX_EPOCH.elapsed().unwrap().as_millis()).unwrap();
    let pressure_plan = || retention::plan(&data, &Policy::default(), Mode::Pressure, now_ms(), &axiom::engine::build_id());
    let plan_after_child_enters_lane = |label: &str| {
        let marker = root.join(label);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !marker.is_file() {
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Some(pressure_plan())
    };
    let (one_running, two_running) = std::thread::scope(|scope| {
        scope.spawn(|| run(&mut verify));
        let one_running = plan_after_child_enters_lane("verify");
        scope.spawn(|| run(&mut accept));
        let two_running = plan_after_child_enters_lane("accept");
        fs::write(root.join("retention-checked"), "").unwrap();
        (one_running, two_running)
    });
    let one_running = one_running.expect("VERIFY must reach its lane").unwrap();
    let two_running = two_running.expect("ACCEPT must reach its lane").unwrap();
    let observed = |label: &str| -> (PathBuf, bool) {
        serde_json::from_slice(&fs::read(root.join(label)).unwrap()).unwrap()
    };
    let (first, _) = observed("verify");
    let (second, _) = observed("accept");
    let legacy_idle = normalize(&second);
    assert!(
        one_running
            .items
            .iter()
            .any(|item| item.path == legacy_idle && item.reason == "idle_lane"),
        "pressure retention must find a pre-existing idle numbered lane before it is leased: {legacy_idle:?}"
    );
    let mut targets = [first, second];
    targets.sort();
    assert_eq!(targets, [lanes.join("0"), lanes.join("1")],
        "overlapping VERIFY and ACCEPT children must receive distinct numbered lane targets under the data home");
    for target in &targets {
        let target = normalize(target);
        assert!(
            two_running
                .kept
                .iter()
                .any(|(path, reason)| path == &target && reason == "in_use"),
            "storage pressure must keep each running numbered build lane as in_use: {target:?}"
        );
    }
    run(&mut verify);
    let (reused, warm) = observed("verify");
    assert!(
        warm && targets.contains(&reused),
        "a later validation must reuse an existing warm target"
    );

    let (mut left, left_store) = invoke("accept", "left", "right");
    let (mut right, right_store) = invoke("accept", "right", "left");
    run_pair(&mut left, &mut right);
    let (left_target, _) = observed("left");
    let (right_target, _) = observed("right");
    assert!(
        left_target != right_target
            && targets.contains(&left_target)
            && targets.contains(&right_target),
        "concurrent ACCEPTs of the same module must use both numbered targets"
    );
    for (store, target) in [(left_store, left_target), (right_store, right_target)] {
        let receipt = fs::read_to_string(store.join("evidence/accept.jsonl")).unwrap();
        let row: Value = serde_json::from_str(&receipt).unwrap();
        let expected = if target == lanes.join("0") { 0 } else { 1 };
        assert_eq!(
            row["lane"].as_u64(),
            Some(expected),
            "ACCEPT receipt must record the numbered target used by the child: {target:?}"
        );
    }

    let ledger = Ledger::open(&data).unwrap();
    let idle = pressure_plan().unwrap();
    for target in &targets {
        let entry = ledger
            .get(target)
            .unwrap()
            .expect("numbered lane must be registered");
        assert_eq!(entry.class, Class::BuildCache);
        assert_eq!(entry.meta["lane"], true);
        assert!(
            !ledger.in_use(target).unwrap(),
            "numbered lane lease must end with its child"
        );
        assert!(
            idle.items
                .iter()
                .any(|item| item.path == entry.path && item.reason == "idle_lane"),
            "released numbered lane must be eligible for pressure reclamation: {target:?}"
        );
    }
    let reclaimed = retention::execute(&data, &idle, now_ms(), &AtomicBool::new(false)).unwrap();
    assert_eq!(reclaimed.records.len(), targets.len());
    for target in &targets {
        assert!(
            !target.exists(),
            "retention must remove the idle numbered lane: {target:?}"
        );
        assert_eq!(
            ledger.get(target).unwrap().unwrap().state,
            EntryState::Deleted
        );
    }
}

#[test]
fn verify_command_reuses_accept_only_for_the_same_scope_and_command() {
    let work = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    repo(work.path());
    fs::write(work.path().join("count.py"),
        "from pathlib import Path\np = Path('runs')\nn = int(p.read_text()) + 1 if p.exists() else 1\np.write_text(str(n))\nprint(n)\n"
    ).unwrap();
    let command = format!("\"{}\" count.py", common::python());
    fs::write(store.join("modules.md"),
        format!("## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `{command}`\n")
    ).unwrap();
    let base = orch::snapshot(work.path(), &["candidate.txt".into()]);
    unit_with_run(&store, "candidate.txt", &command, &base);
    let revision = proof_fixture::baseline(work.path());
    proof_fixture::quality_receipt(&store, "u", "1-fixture", &revision, &base);
    let invoke = |action: &str, id: &str| {
        orch::run(
            &store,
            &[
                action.into(),
                id.into(),
                "--repo".into(),
                work.path().display().to_string(),
            ],
            false,
            false,
        )
    };
    let accepted = invoke("accept", "m");
    assert_eq!(
        accepted.exit_code, 0,
        "module ACCEPT fixture: {}",
        accepted.stderr
    );
    let verified = invoke("verify", "u");
    assert_eq!(
        verified.exit_code, 0,
        "unit VERIFY fixture: {}",
        verified.stderr
    );
    let count = || fs::read_to_string(work.path().join("runs")).unwrap();
    assert_eq!(
        count(),
        "1",
        "public VERIFY must reuse the matching module ACCEPT without a second launch"
    );
    assert_eq!(
        fs::read_to_string(store.join("reports/u.verify.txt"))
            .unwrap()
            .trim(),
        "1"
    );
    fs::write(work.path().join("outside.txt"), "new input").unwrap();
    fs::write(
        store.join("u.brief"),
        format!("GOAL fixture\nSCOPE candidate.txt, outside.txt\nVERIFY {command}\n"),
    )
    .unwrap();
    let wider = invoke("verify", "u");
    assert_eq!(wider.exit_code, 0, "wider VERIFY fixture: {}", wider.stderr);
    assert_eq!(
        count(),
        "2",
        "a unit with another scope tree must execute its own VERIFY"
    );
}

#[test]
fn verify_command_runs_the_regression_test_of_a_changed_public_function() {
    let work = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    let path = work.path();
    repo(path);
    fs::create_dir(path.join("src")).unwrap();
    fs::create_dir(path.join("tests")).unwrap();
    fs::write(
        path.join("Cargo.toml"),
        "[package]\nname='caller_fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        path.join("Cargo.lock"),
        "version = 4\n[[package]]\nname='caller_fixture'\nversion='0.1.0'\n",
    )
    .unwrap();
    fs::write(
        path.join("src/lib.rs"),
        "pub fn shared_value() -> i32 { 1 }\n",
    )
    .unwrap();
    fs::write(
        path.join("tests/consumer.rs"),
        "#[test] fn downstream_value() { assert_eq!(caller_fixture::shared_value(), 1); }\n",
    )
    .unwrap();
    let base = orch::snapshot(path, &["src/lib.rs".into()]);
    unit_with_run(&store, "src/lib.rs", "echo local-check-passed", &base);
    fs::write(
        path.join("src/lib.rs"),
        "pub fn shared_value() -> i32 { 2 }\n",
    )
    .unwrap();
    let checked = orch::record_verify(&store, "u", path).unwrap();
    assert!(
        checked.exit_code != 0
            && checked.output.contains("downstream_value")
            && orch::evidence(&store, "u")
                .unwrap()
                .iter()
                .any(|r| r.kind == "verify" && r.exit_code != 0),
        "a failing out-of-scope caller test must turn the actual unit VERIFY red"
    );
}

#[test]
fn a_caller_verified_flag_cannot_clear_a_candidate_ci_failure() {
    use std::io::Write;
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let tree = repo(work.path());
    record_candidate_verdict(store.path(), &tree);
    record_full_rows(
        store.path(),
        &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
    );
    let ci = |id, exit| {
        validation::record_ci_observation(
            store.path(),
            &tree,
            "windows",
            id,
            exit,
            "cargo test",
            "fixture toolchain",
            true,
        )
    };
    ci("failed-run", 1).unwrap();
    let offered = ci("unverified-run", 0);
    let old_pass = json!({"tree": tree, "platform": "windows", "exit": 0, "run_id": "old-pass", "verified": true});
    writeln!(
        fs::OpenOptions::new()
            .append(true)
            .open(store.path().join("evidence/ci.jsonl"))
            .unwrap(),
        "{old_pass}"
    )
    .unwrap();
    assert!(
        offered.is_err() && validation::integration_gate(store.path(), work.path(), &tree)
            .is_err_and(|e| e.message.contains("failed-run")),
        "a caller-supplied verified flag or historical unattested CI pass cannot clear a recorded red"
    );
}

#[test]
fn verified_unit_needs_a_current_independent_review_to_integrate() {
    let work = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    let tree = repo(work.path());
    record_candidate_verdict(&store, &tree);
    let scope = orch::snapshot(work.path(), &["candidate.txt".into()]);
    unit_with_run(&store, "candidate.txt", "echo ok", &scope);
    let units = store.join("units.tsv");
    fs::write(
        &units,
        fs::read_to_string(&units)
            .unwrap()
            .replace("\tbuilt\t", "\tverified\t"),
    )
    .unwrap();
    record_full_rows(
        &store,
        &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
    );
    let add = |kind: &str, command: &str| {
        orch::append_evidence(
            &store,
            "u",
            &orch::Evidence {
                kind: kind.into(),
                command: command.into(),
                exit_code: 0,
                commit: scope.clone(),
                ts: "2000".into(),
            },
        )
        .unwrap()
    };
    add("verify", "echo ok");
    let missing = validation::integration_gate(&store, work.path(), &tree);
    add("review", "gpt-worker");
    let same_family = validation::integration_gate(&store, work.path(), &tree);
    assert!(
        missing.is_err() && same_family.is_err(),
        "a verified state label cannot substitute for an independent review of the current scope"
    );
    add("run", "gpt-worker");
    add("verify", "echo ok");
    add("review", "claude-review");
    assert!(
        validation::integration_gate(&store, work.path(), &tree).is_ok(),
        "a current verified run with an independent review and both platform passes can integrate"
    );
}

#[test]
fn release_gate_with_an_unknown_platform_is_not_verified() {
    let work = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    fulltest_fixture(work.path(), store.path());
    fs::write(work.path().join("engine/registry/gates.json"), json!({
        "version": 1, "ci_suites": [FULL_CT], "entries": [
            {"id": "release-ui", "kind": "gate", "value": {"release": true, "platform": "windwos"}}
        ]
    }).to_string()).unwrap();
    let tree = orch::snapshot(work.path(), &[".".into()]);
    record_full_rows(
        store.path(),
        &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
    );
    assert!(
        validation::done_gate(store.path(), work.path())
            .is_err_and(|e| e.message.contains("release-ui")),
        "a release gate without any matching platform evidence must block done"
    );
}

#[test]
fn cached_accept_requires_current_measurement_for_a_worker_ceiling_claim() {
    let work = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    repo(work.path());
    let scope = orch::snapshot(work.path(), &["candidate.txt".into()]);
    unit_with_run(&store, "candidate.txt", "echo ok", &scope);
    let revision = proof_fixture::baseline(work.path());
    proof_fixture::quality_receipt(&store, "u", "1-fixture", &revision, &scope);
    fs::write(
        store.join("modules.md"),
        "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `echo ok`\n",
    )
    .unwrap();
    let accept = || {
        orch::run(
            &store,
            &[
                "accept".into(),
                "m".into(),
                "--repo".into(),
                work.path().display().to_string(),
            ],
            false,
            false,
        )
    };
    assert_eq!(accept().exit_code, 0, "ordinary module output can pass");
    fs::write(
        store.join("reports/u.md"),
        "No further gain is possible. The hardware ceiling has been reached.",
    )
    .unwrap();
    let missing = accept();
    let measurement = store.join("bench.json");
    fs::write(&measurement, r#"{"p95_ms":12.4}"#).unwrap();
    let record = |tree: &str| {
        let mut proof = proof_fixture::quality_proof(&store, "u", "1-fixture", &revision, tree);
        proof["e04_proof"] = json!({"status": "PASS", "kind": "profile_pair", "artifact": measurement,
            "base": "base-profile", "change": "change-profile", "method_sha256": "a".repeat(64)
        });
        orch::proof::record(&store, "u", &proof).unwrap();
    };
    record("tree:other-revision");
    let stale = accept();
    record(&scope);
    let measured = accept();
    assert!(
        missing.exit_code != 0 && missing.stderr.contains("measurement artifact")
            && stale.exit_code != 0 && measured.exit_code == 0,
        "even a cached ACCEPT must refuse a worker ceiling claim until this unit has a current measurement artifact"
    );
}

#[test]
fn accept_and_fulltest_produce_the_same_portable_quoted_words() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let store = report_store(home.path());
    repo(work.path());
    let command = r#"echo "first & second" && echo "third word""#;
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    )
    .unwrap();
    fs::write(
        store.join("modules.md"),
        format!("## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `{command}`\nFULL TEST {command}\n"),
    ).unwrap();
    let accepted = orch::record_accept(&store, "m", work.path()).unwrap();
    let full = orch::record_full(&store, work.path(), None).unwrap();
    let portable =
        |output: &str| output.lines().collect::<Vec<_>>() == ["first & second", "third word"];
    assert!(
        accepted.exit_code == 0
            && full.exit_code == 0
            && portable(&accepted.output)
            && portable(&full.output),
        "ACCEPT and FULL TEST must pass parsed words literally and identically on every host"
    );
}

mod installed_evidence {
    use super::*;

    mod skills {
        pub use axiom::engine::pstack::{Selected, UnitAttrs};

        pub fn select(attrs: &UnitAttrs) -> Vec<Selected> {
            if attrs.role == "reviewer" && attrs.risk.iter().any(|risk| risk == "parser") {
                return vec![Selected {
                    skill: "boundary-discipline".into(),
                    lanes: vec![],
                    text: "Check input at the boundary.".into(),
                }];
            }
            vec![]
        }

        pub fn skill(name: &str) -> axiom::base::Res<String> {
            if name == "typescript-best-practices/references/patterns.md" {
                Ok("Parse input as unknown.".into())
            } else {
                Err(axiom::base::Failure::new("unknown_skill", name))
            }
        }
    }

    mod playbook {
        pub use axiom::playbook::{id, parse, Playbook};
        pub fn reply_fields(_: Playbook) -> Vec<&'static str> {
            vec!["proof", "unverified"]
        }
    }

    mod prose {
        pub fn against_digest(text: &str, digest: &str) -> Vec<axiom::prose::Hit> {
            if digest.contains(text) {
                return vec![];
            }
            vec![axiom::prose::Hit {
                rule: "ungrounded".into(),
                line: 1,
                excerpt: text.into(),
            }]
        }
    }

    fn isolated(test: &str, check: impl FnOnce(&Path)) {
        const ROOT: &str = "ACCEPT_GATE_COMPOSITION_TEST_ROOT";
        if let Some(root) = std::env::var_os(ROOT) {
            check(Path::new(&root));
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(ROOT, root)
            .env("AXIOM_HOME", root.join("home"))
            .env("CLAUDE_PLUGIN_DATA", root.join("data")).env_remove("AXIOM_DATA_HOME")
            .env_remove("AXIOM_CI_FULL_PROVENANCE_CMD")
            .status()
            .unwrap();
        assert!(status.success(), "{test} failed in the isolated process");
    }

    fn missing() -> Vec<&'static str> {
        [
            (
                "CI_FULL_PROVENANCE",
                validation::CI_FULL_PROVENANCE.get().is_some(),
            ),
            ("LINUX_RUNNER", validation::LINUX_RUNNER.get().is_some()),
            (
                "REQUIRED_REVIEWS",
                orch::evidence::REQUIRED_REVIEWS.get().is_some(),
            ),
            (
                "PLAYBOOK_REPLY_FIELDS",
                orch::report::PLAYBOOK_REPLY_FIELDS.get().is_some(),
            ),
            ("PROSE_CHECK", orch::report::PROSE_CHECK.get().is_some()),
            (
                "REVIEW_MATERIAL",
                orch::report::REVIEW_MATERIAL.get().is_some(),
            ),
        ]
        .into_iter()
        .filter_map(|(name, installed)| (!installed).then_some(name))
        .collect()
    }

    fn ci_and_linux(root: &Path, work: &Path) {
        assert!(validation::LINUX_RUNNER.get().is_some());
        #[cfg(target_os = "linux")]
        {
            let run = validation::LINUX_RUNNER.get().unwrap()(
                work,
                "test -f candidate.txt && test -d \"$AXIOM_HOME\" && printf linux-gate",
                Duration::from_secs(30),
            )
            .unwrap();
            assert!(run.exit_code == 0 && run.output == "linux-gate" && !run.timed_out,
                "the installed Linux runner must execute in the requested repository with a scratch home: {}", run.output);
        }

        let tree = orch::snapshot(work, &[".".into()]);
        let mut ci = full_row(&tree, "windows", 0);
        ci["provenance"] = json!("ci");
        ci["run_id"] = json!("job-17");
        let store = root.join("ci-store");
        record_candidate_verdict(&store, &tree);
        let gate = |row: &Value| {
            record_full_rows(&store, &[row.clone()]);
            validation::integration_gate(&store, work, &tree)
        };
        assert!(
            gate(&ci).is_err(),
            "a candidate cannot attest its own CI run"
        );
        fs::write(
            root.join("authority.json"),
            json!({"repo":work,"row":ci}).to_string(),
        )
        .unwrap();
        let verifier = root.join("verifier.py");
        fs::write(&verifier, r#"import json, os, sys
from pathlib import Path
authority = json.loads(Path(__file__).with_name("authority.json").read_text())
row = authority["row"]
if not os.path.samefile(sys.argv[1], authority["repo"]) or sys.argv[2:] != [row["run_id"], row["platform"]]:
    sys.exit(1)
print(json.dumps(row))
"#).unwrap();
        let python = std::env::var("AXIOM_TEST_PYTHON")
            .ok()
            .or_else(|| axiom::base::on_path("python3"))
            .or_else(|| axiom::base::on_path("python"))
            .expect("fixture Python");
        std::env::set_var(
            "AXIOM_CI_FULL_PROVENANCE_CMD",
            json!([python, "-I", verifier]).to_string(),
        );
        assert!(
            gate(&ci).is_ok(),
            "the installed CI verifier must accept the independently attested record"
        );
        ci["release_gates"] = json!(["unsubstantiated"]);
        assert!(
            gate(&ci).is_err(),
            "an attested run ID cannot authorize different release results"
        );
    }

    fn verify_and_pack(home: &Path, store: &Path, work: &Path, patterns: &str) -> String {
        let cmd = "echo verified";
        fs::write(work.join("parser.ts"), "export const count = 1;\n").unwrap();
        let tree = orch::snapshot(work, &["parser.ts".into()]);
        unit_with_run(store, "parser.ts", cmd, &tree);
        fs::write(
            store.join("u.brief"),
            "GOAL parse\nRISK parser\nSCOPE parser.ts\nVERIFY echo verified\n",
        )
        .unwrap();
        fs::write(
            store.join("policy.json"),
            r#"{"reviewer":"both","pm_qa":true}"#,
        )
        .unwrap();
        let run = orch::record_verify(store, "u", work).unwrap();
        assert_eq!(run.exit_code, 0, "{}", run.output);
        let required: Vec<_> = orch::evidence(store, "u")
            .unwrap()
            .into_iter()
            .filter(|row| row.kind == "require" && row.commit == tree)
            .map(|row| row.command)
            .collect();
        assert_eq!(
            required,
            ["chronos:reviewer", "engine-astra:", "chronos:pm-qa"],
            "VERIFY must record all three reviewers from the effective policy"
        );
        let pack = fs::read_to_string(orch::review_pack(store, "u", work).unwrap().path).unwrap();
        assert!(
            pack.contains("boundary-discipline")
                && pack.contains("patterns.md")
                && !patterns.trim().is_empty()
                && pack.contains(patterns.trim()),
            "a parser and TypeScript review pack must carry both selected sources: {pack}"
        );
        let goal_path = home.join("goals/session.json");
        let mut goal: Value = serde_json::from_slice(&fs::read(&goal_path).unwrap()).unwrap();
        goal["playbook"] = json!("bug-fix");
        goal["reply"] = json!({"proof":"Fix the parser","unverified":"unseen unit is verified"});
        fs::write(goal_path, goal.to_string()).unwrap();
        axiom::install_arena_records().unwrap();
        orch::digest(store, work, None).unwrap()
    }

    fn fixture(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let work = root.join("repo");
        fs::create_dir(&work).unwrap();
        repo(&work);
        let home = root.join("home");
        let goal = axiom::goal::open(
            &home,
            "session",
            "Fix the parser",
            Some(work.to_str().unwrap()),
        )
        .unwrap();
        let store = orch::store_for_goal(&home, &goal).unwrap();
        fs::create_dir_all(&store).unwrap();
        (home, store, work)
    }

    #[test]
    #[cfg(windows)]
    fn cross_host_fulltest_without_composition_records_unavailable() {
        isolated(
            "installed_evidence::cross_host_fulltest_without_composition_records_unavailable",
            |root| {
                let work = root.join("work");
                let store = root.join("store");
                fs::create_dir(&work).unwrap();
                fs::create_dir(&store).unwrap();
                fulltest_fixture(&work, &store);
                let tree = orch::snapshot(&work, &[".".into()]);
                record_candidate_verdict(&store, &tree);
                record_full_rows(
                    &store,
                    &[full_row(&tree, "windows", 0), full_row(&tree, "linux", 0)],
                );
                assert!(validation::integration_gate(&store, &work, &tree).is_ok());

                let result = validation::fulltest(&store, &work, Some("linux"));
                let log = fs::read_to_string(store.join("evidence/full.jsonl")).unwrap();
                let record: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
                assert!(
                    result.is_err_and(|error| error.kind == "platform_unavailable"
                        && error.message.contains("Linux validation runner is not installed"))
                        && record["cause"] == "platform_unavailable"
                        && record["status"] == "missing"
                        && record["exit"].is_null()
                        && validation::integration_gate(&store, &work, &tree).is_ok(),
                    "missing Linux composition must refuse FULL TEST and invalidate an earlier pass: {record}"
                );
            },
        );
    }

    #[test]
    fn accept_refuses_forbidden_data_home_before_spawning() {
        const ROOT: &str = "ACCEPT_GATE_FORBIDDEN_DATA_OVERRIDE";
        if let Some(root) = std::env::var_os(ROOT) {
            let root = PathBuf::from(root);
            let work = root.join("repo");
            fs::create_dir(&work).unwrap();
            let tree = repo(&work);
            let store = report_store(&root.join("config"));
            fs::write(work.join("Cargo.toml"), "[package]\nname='fixture'\nversion='0.1.0'\n").unwrap();
            fs::write(work.join("marker.py"), "from pathlib import Path\nPath('started').touch()\n").unwrap();
            let python = common::python().replace('\\', "/");
            let command = format!("\"{python}\" marker.py");
            unit_with_run(&store, "candidate.txt", &command, &tree);
            fs::write(
                store.join("modules.md"),
                format!("## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `{command}`\n"),
            )
            .unwrap();

            let result = orch::record_accept(&store, "m", &work);
            let rows = orch::evidence(&store, "u").unwrap();
            assert!(
                store.join("evidence/environment.jsonl").is_file(),
                "ACCEPT must reach the scratch build setup before resolving the build lane"
            );
            assert!(
                result.as_ref().is_err_and(|error| error.kind == "default_home_forbidden")
                    && !work.join("started").exists()
                    && rows.iter().all(|row| row.kind != "accept"),
                "forbidden data home must abort ACCEPT before spawning or writing an accept row: {:?}",
                result.as_ref().map(|run| (run.exit_code, &run.output))
            );
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let status = axiom::base::proc::cmd(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "installed_evidence::accept_refuses_forbidden_data_home_before_spawning",
                "--nocapture",
            ])
            .env(ROOT, root.path())
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .env("AXIOM_HOME", root.path().join("config"))
            .env("AXIOM_DATA_HOME", root.path().join("data"))
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn linux_validation_uses_a_scratch_home_on_its_host() {
        let work = tempfile::tempdir().unwrap();
        fs::write(work.path().join("candidate.txt"), "candidate").unwrap();
        let result = axiom::linux::run_validation(
            work.path(),
            r#"test -f candidate.txt && test -d "$AXIOM_HOME" &&
            if [ "$AXIOM_TEST_FORBID_DEFAULT_HOME" = 1 ]; then
                test "${AXIOM_DATA_HOME+x}" != x
            else
                test "$AXIOM_HOME" = "$AXIOM_DATA_HOME"
            fi && printf isolated"#,
            Duration::from_secs(30),
        );
        assert!(result.as_ref().is_ok_and(|run| run.exit_code == 0 && run.output == "isolated"),
            "the Linux validation command must run in the supplied repo with an isolated config and data home: {:?}",
            result.map(|run| (run.exit_code, run.output)));
    }

    #[test]
    #[cfg(windows)]
    fn cross_host_fulltest_dispatches_the_composed_linux_runner() {
        isolated(
            "installed_evidence::cross_host_fulltest_dispatches_the_composed_linux_runner",
            |root| {
                fn runner(
                    repo: &Path,
                    command: &str,
                    _: Duration,
                ) -> axiom::base::Res<axiom::base::proc::ShellRun> {
                    assert!(repo.join("candidate.txt").is_file());
                    assert_eq!(command, "rustc -V && cargo -V");
                    Err(axiom::base::Failure::new(
                        "runner_probe",
                        "composed Linux runner reached",
                    ))
                }
                axiom::install_accept_gates!(
                    axiom::engine::policy,
                    self::skills,
                    self::playbook,
                    self::prose,
                    runner
                )
                .unwrap();
                let work = root.join("work");
                let store = root.join("store");
                fs::create_dir(&work).unwrap();
                fs::create_dir(&store).unwrap();
                fulltest_fixture(&work, &store);
                let out = orch::run(
                    &store,
                    &[
                        "fulltest".into(),
                        "--platform".into(),
                        "linux".into(),
                        "--repo".into(),
                        work.to_str().unwrap().into(),
                    ],
                    false,
                    false,
                );
                let record: Value =
                    serde_json::from_slice(&fs::read(store.join("evidence/full.jsonl")).unwrap())
                        .unwrap();
                assert!(out.exit_code != 0 && record["cause"] == "runner_probe",
                "the public cross-host FULL TEST must record the outcome of the runner supplied by composition: {record}");
            },
        );
    }

    #[test]
    fn production_installer_connects_all_six_consumers() {
        isolated(
            "installed_evidence::production_installer_connects_all_six_consumers",
            |root| {
                let result = axiom::install_accept_gates!(
                    axiom::engine::policy,
                    self::skills,
                    self::playbook,
                    self::prose,
                    axiom::linux::run_validation
                );
                assert!(result.is_ok() && missing().is_empty(),
                "one production installation must connect all six evidence gates: {:?}, {result:?}", missing());
                let (home, store, work) = fixture(root);
                ci_and_linux(root, &work);
                let digest = verify_and_pack(&home, &store, &work, "Parse input as unknown.");
                assert!(digest.contains("- proof: Fix the parser") && digest.contains("- unverified: inconclusive: no grounded reply record"),
                "the report must render the playbook fields and withhold the reply rejected by the prose checker: {digest}");
            },
        );
    }

    #[test]
    fn int3_real_cli_composes_the_six_evidence_gates() {
        isolated(
            "installed_evidence::int3_real_cli_composes_the_six_evidence_gates",
            |root| {
                assert_eq!(
                    axiom::cli::main(vec!["axiom".into(), "--version".into()]),
                    0
                );
                assert!(
                    missing().is_empty(),
                    "real CLI startup must install all six evidence gates; missing {:?}",
                    missing()
                );
                let (home, store, work) = fixture(root);
                ci_and_linux(root, &work);
                let patterns = axiom::engine::pstack::skill(
                    "typescript-best-practices/references/patterns.md",
                )
                .unwrap();
                let digest = verify_and_pack(&home, &store, &work, &patterns);
                let fields = axiom::playbook::reply_fields(axiom::playbook::Playbook::BugFix);
                assert!(
                    !fields.is_empty()
                        && fields
                            .iter()
                            .all(|field| digest.contains(&format!("- {field}:"))),
                    "the composed report must render the shipped bug-fix reply fields"
                );
                let check = orch::report::PROSE_CHECK.get().unwrap();
                let text = "Unit phantom is verified in src/unreported.rs.";
                let contrary = "phantom: pending";
                let rules: Vec<_> = axiom::prose::against_digest(text, contrary)
                    .into_iter()
                    .map(|hit| hit.rule)
                    .collect();
                assert!(
                    !rules.is_empty() && check(text, contrary) == rules,
                    "the composed prose gate must reject an ungrounded status"
                );
            },
        );
    }
}

#[test]
fn report_states_skipped_judge_and_excludes_other_scope() {
    axiom::install_arena_records().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path();
    let repo = tempfile::tempdir().unwrap();
    fs::write(store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nfirst\ta\tpending\t\t\t\t\nother\tb\tpending\t\t\t\t\n").unwrap();
    let seats = [("opus", "First design"), ("claude-fable-5-2", "Second design")];
    let no_pool = arena_fixture::closed_arena(store, "first", "first", "design", &seats, &["opus"]);
    assert!(no_pool.status.success(), "{}", String::from_utf8_lossy(&no_pool.stderr));
    let refusal = arena_fixture::closed_arena(store, "other", "other", "design", &seats, &["gemini-4-neon-high"]);
    assert!(refusal.status.success(), "{}", String::from_utf8_lossy(&refusal.stderr));

    let whole = orch::digest(store, repo.path(), None).unwrap();
    assert!(whole.contains("skipped: no eligible cross-vendor judge"), "{whole}");
    assert!(whole.contains("skipped after provider failures: gemini-4-neon-high:"), "{whole}");
    let filtered = orch::digest(store, repo.path(), Some("a")).unwrap();
    assert!(filtered.contains("Arena first") && !filtered.contains("Arena other"), "{filtered}");
}

#[test]
fn prototype_decision_reported_with_artifact_hash() {
    axiom::install_arena_records().unwrap();
    let store = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let brief = store.path().join("trial.brief");
    fs::write(&brief, "GOAL prototype fixture\nKIND prototype\nSCOPE prototype.txt\nVERIFY echo ok\n").unwrap();
    fs::write(store.path().join("units.tsv"), format!(
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\ntrial\tm\tpending\t\t\t\t{}\n", brief.display()
    )).unwrap();
    let parked = orch::digest(store.path(), repo.path(), Some("m")).unwrap();
    assert!(parked.contains("parked: prototype trial has no closed current decision"), "{parked}");
    let captured = arena_fixture::closed_arena(store.path(), "trial", "trial", "prototype",
        &[("opus", "first"), ("claude-fable-5-2", "second")], &[]);
    assert!(captured.status.success(), "{}", String::from_utf8_lossy(&captured.stderr));
    let digest = orch::digest(store.path(), repo.path(), Some("m")).unwrap();
    let hash = axiom::base::sha256_hex(b"fixture observation");
    assert!(digest.contains(&format!("keep the observed interaction (observation.txt sha256 {hash})")), "{digest}");
    fs::write(&brief, "GOAL revised prototype\nKIND prototype\nSCOPE prototype.txt\nVERIFY echo ok\n").unwrap();
    let digest = orch::digest(store.path(), repo.path(), Some("m")).unwrap();
    assert!(digest.contains("parked: prototype trial has no closed current decision"), "{digest}");
}
