use axiom::orch;
use std::{fs, path::Path, sync::Barrier};

#[path = "../src/orch/lifecycle/core/command_cost_fixture.rs"]
mod command_cost_fixture;

#[test]
fn p95_on_150_units() {
    use command_cost_fixture::{commands, generate, label, UNITS};
    use std::{collections::BTreeMap, io::Write, process::Command, time::{Duration, Instant}};
    const SAMPLES: usize = 30;
    let mut timings = BTreeMap::<String, Vec<Duration>>::new();
    let mut failures = Vec::new();
    for sample in 1..=SAMPLES {
        let temp = tempfile::tempdir().unwrap();
        let fixture = generate(temp.path());
        assert_eq!(orch::read_units(&fixture.store).unwrap().len(), UNITS);
        let home = temp.path().join("home");
        for args in commands(&fixture) {
            let mut cli = Command::new(env!("CARGO_BIN_EXE_axiom"));
            cli.current_dir(&fixture.repo).env("AXIOM_HOME", &home).env("AXIOM_DATA_HOME", &home)
                .env_remove("ORCH_STORE").args(["orch", "--store"]).arg(&fixture.store).arg("--json").args(&args);
            let start = Instant::now();
            let out = cli.output().unwrap();
            let elapsed = start.elapsed();
            let name = label(&args);
            if !out.status.success() {
                failures.push(format!("{name} sample {sample}: {} {} ({elapsed:?})", out.status, String::from_utf8_lossy(&out.stderr)));
            }
            timings.entry(name).or_default().push(elapsed);
        }
    }
    for (command, mut samples) in timings {
        let raw: Vec<_> = samples.iter().map(Duration::as_micros).collect();
        samples.sort_unstable();
        assert_eq!(samples.len(), SAMPLES, "{command} must retain every sample");
        let percentile = |p: usize| samples[(p * SAMPLES).div_ceil(100) - 1];
        let max = *samples.last().unwrap();
        writeln!(std::io::stderr().lock(), "A11 {command} n={SAMPLES} p50={:?} p95={:?} p99={:?} max={max:?} samples_us={raw:?}",
            percentile(50), percentile(95), percentile(99)).unwrap();
        if percentile(95) >= Duration::from_secs(2) || max > Duration::from_secs(60) {
            failures.push(format!("{command}: p95 {:?}, maximum {max:?}", percentile(95)));
        }
    }
    assert!(failures.is_empty(), "150-unit commands must succeed with p95 < 2 seconds and maximum <= 60 seconds:\n{}", failures.join("\n"));
}

fn call(store: &Path, args: &[&str]) -> orch::Output {
    orch::run(store, &args.iter().map(|arg| (*arg).into()).collect::<Vec<_>>(), false, true)
}

const MAP: &str = "## first\nPURPOSE x\nPATHS src/a\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n\n## second\nPURPOSE y\nPATHS src/b\nDEPENDS first\nCONTRACT y\nACCEPT test `echo ok`\n";

fn unit_fixture(root: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let store = root.join("orchestrate/demo");
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let init = std::process::Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap();
    assert!(init.success());
    assert_eq!(call(&store, &["init"]).exit_code, 0);
    let brief = store.join("a.brief");
    fs::write(&brief, "GOAL test\nSCOPE a.txt\nVERIFY echo verified\n").unwrap();
    fs::write(store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tm\tpending\t\t\t\t{}\n", brief.display())).unwrap();
    (store, repo)
}

#[test]
fn fresh_begin_refuses_failed_git_status() {
    let root = tempfile::tempdir().unwrap();
    let (store, repo) = unit_fixture(root.path());
    fs::write(repo.join(".git/index"), b"corrupt index").unwrap();
    let begun = orch::begin_unit(&store, "a", "sol", &repo, false);
    assert_eq!(begun.err().map(|err| err.kind).as_deref(), Some("dirty_baseline"),
        "fresh begin must reject a failed git status before publishing a worker claim");
    assert!(!store.join("checkpoints/a.json").exists());
    assert!(!store.join("receipts/attempts.jsonl").exists());
    assert_eq!(fs::read_to_string(store.join("claims.tsv")).unwrap().lines().count(), 1);
}

#[test]
fn finish_refuses_failed_git_status_and_can_retry_scope_check() {
    let root = tempfile::tempdir().unwrap();
    let (store, repo) = unit_fixture(root.path());
    let orch::Begin::Run { attempt_id, .. } = orch::begin_unit(&store, "a", "sol", &repo, false).unwrap()
        else { panic!("fixture needs a live attempt") };
    let index = repo.join(".git/index");
    let original_index = fs::read(&index).ok();
    let claim = fs::read(store.join("claims.tsv")).unwrap();
    let checkpoint = fs::read(store.join("checkpoints/a.json")).unwrap();
    fs::write(repo.join("outside.txt"), "worker edit").unwrap();
    fs::write(&index, b"corrupt index").unwrap();
    let finish = || orch::finish_unit(&store, "a", &attempt_id, &repo, "sol", "fake", &serde_json::json!({"status":"completed"}));
    assert_eq!(finish().err().map(|err| err.kind).as_deref(), Some("dirty_baseline"),
        "finish must refuse a failed git status before recording scope or verification");
    assert_eq!(fs::read(store.join("claims.tsv")).unwrap(), claim);
    assert_eq!(fs::read(store.join("checkpoints/a.json")).unwrap(), checkpoint);
    assert!(orch::evidence(&store, "a").unwrap().is_empty());
    if let Some(bytes) = original_index { fs::write(&index, bytes).unwrap(); } else { fs::remove_file(&index).unwrap(); }
    let finished = finish().unwrap();
    assert_eq!(finished.outside_scope, ["outside.txt"]);
    assert_eq!(finished.verify_exit, None);
}

#[test]
fn map_amend_inserts_into_target_module() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    fs::write(store.join("modules.md"), MAP).unwrap();
    let amendment = store.join("amendment");
    fs::write(&amendment, "Refine the contract.\n  Preserve the prior clause.").unwrap();
    let out = call(store, &["map", "amend", "first", "--text", amendment.to_str().unwrap()]);
    assert_eq!(out.exit_code, 0, "map amendment must succeed: {}", out.stderr);
    let actual = fs::read_to_string(store.join("modules.md")).unwrap();
    assert!(actual.contains("\nAMENDMENT Refine the contract.\n  Preserve the prior clause.\n\n## second\n"), "amendment must be in the first module: {actual}");
}

#[test]
fn map_amend_refuses_invalid_map_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    let broken = MAP.replace("DEPENDS first", "DEPENDS nonexistent");
    fs::write(store.join("modules.md"), &broken).unwrap();
    let amendment = store.join("amendment");
    fs::write(&amendment, "Clarify the check.").unwrap();
    let out = call(store, &["map", "amend", "first", "--text", amendment.to_str().unwrap()]);
    assert!(out.exit_code != 0 && format!("{}{}", out.stdout, out.stderr).contains("nonexistent"), "map lint must name the missing dependency: {out:?}");
    assert_eq!(fs::read_to_string(store.join("modules.md")).unwrap(), broken);
}

#[test]
fn shared_store_sources_fit_the_size_limit() {
    for (file, text) in [("store.rs", include_str!("../src/orch/store.rs")), ("lifecycle.rs", include_str!("../src/orch/lifecycle.rs"))] {
        assert!(text.lines().count() <= 1000, "{file} must have at most 1,000 lines");
    }
}

#[test]
fn sixteen_thread_appends_lose_no_event() {
    let dir = tempfile::tempdir().unwrap();
    let barrier = Barrier::new(16);
    std::thread::scope(|s| {
        for n in 0..16 {
            let dir = &dir;
            let barrier = &barrier;
            s.spawn(move || {
                barrier.wait();
                axiom::base::events::append_event(dir.path(), "test", None, None, serde_json::json!(n)).unwrap();
            });
        }
    });
    let rows = axiom::base::events::read_events(dir.path(), 0).unwrap();
    assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), (1..=16).collect::<Vec<_>>());
    let mut payloads = rows.iter().map(|r| r.data.as_u64().unwrap()).collect::<Vec<_>>();
    payloads.sort_unstable();
    assert_eq!(payloads, (0..16).collect::<Vec<_>>());
}

#[test]
fn orch_does_not_import_bridge_or_goal() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/orch");
    let errors = upper_edges(&root);
    assert!(errors.is_empty(), "orch contains upward edges: {errors:?}");
}

fn upper_edges(root: &Path) -> Vec<String> {
    use proc_macro2::{Delimiter, TokenStream, TokenTree};
    use std::collections::BTreeSet;

    fn after_separator(tokens: &[TokenTree]) -> Option<&[TokenTree]> {
        match tokens {
            [TokenTree::Punct(a), TokenTree::Punct(b), rest @ ..] if a.as_char() == ':' && b.as_char() == ':' => Some(rest),
            _ => None,
        }
    }
    fn path(tokens: &[TokenTree], prefix: &str, edges: &mut BTreeSet<String>) {
        match tokens {
            [TokenTree::Group(group), ..] if group.delimiter() == Delimiter::Brace => {
                let branches: Vec<_> = group.stream().into_iter().collect();
                for branch in branches.split(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ',')) {
                    path(branch, prefix, edges);
                }
            }
            [TokenTree::Ident(id), rest @ ..] => {
                let name = format!("{prefix}::{id}");
                match name.as_str() {
                    "crate::goal" | "crate::bridge" | "crate::laya" | "crate::setup" | "crate::engine::policy" => { edges.insert(name); }
                    "crate::engine" => {
                        if let Some(next) = after_separator(rest) { path(next, &name, edges); }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    fn scan(stream: TokenStream, edges: &mut BTreeSet<String>) {
        let tokens: Vec<_> = stream.into_iter().collect();
        for (i, token) in tokens.iter().enumerate() {
            match token {
                TokenTree::Group(group) => scan(group.stream(), edges),
                TokenTree::Ident(id) if id == "crate" => {
                    if let Some(rest) = after_separator(&tokens[i + 1..]) { path(rest, "crate", edges); }
                }
                _ => {}
            }
        }
    }
    fn visit(root: &Path, dir: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() { visit(root, &p, found); }
            else if p.extension().is_some_and(|ext| ext == "rs") && p != root.join("evidence.rs") {
                let mut edges = BTreeSet::new();
                let source = fs::read_to_string(&p).unwrap();
                scan(source.parse().unwrap_or_else(|e| panic!("{}: {e}", p.display())), &mut edges);
                let name = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                found.extend(edges.into_iter().map(|edge| format!("{name} {edge}")));
            }
        }
    }
    let mut found = Vec::new();
    visit(root, root, &mut found);
    found.sort();
    found
}

#[test]
fn layer_scan_detects_nested_references_and_grouped_imports() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for file in ["summary.rs", "store.rs", "commands.rs"] {
        fs::write(root.join(file), "").unwrap();
    }
    fs::create_dir_all(root.join("lifecycle/core")).unwrap();
    fs::create_dir(root.join("store")).unwrap();
    fs::write(root.join("lifecycle/core/nested.rs"), "use crate::{goal as g, engine::{policy, other}};").unwrap();
    fs::write(root.join("store/reader.rs"), "fn f() { crate::bridge::call(); } use crate::{laya, setup};").unwrap();
    fs::write(root.join("literal.rs"), r#"const S: &str = "crate::goal"; // crate::bridge"#).unwrap();
    let found = upper_edges(root);
    assert_eq!(found, ["lifecycle/core/nested.rs crate::engine::policy", "lifecycle/core/nested.rs crate::goal",
        "store/reader.rs crate::bridge", "store/reader.rs crate::laya", "store/reader.rs crate::setup"],
        "the whole-tree gate must find nested direct and grouped imports without matching text");
}

#[test]
fn adoption_map_names_mechanisms_tests_and_pending_owners() {
    let map = include_str!("../engine/pstack-map/orch-core.toml");
    let roots = Path::new(env!("CARGO_MANIFEST_DIR"));
    let test_ref = regex::Regex::new(r#"fn\s*=\s*"([^"]+)::(\w+)""#).unwrap();
    let code_ref = regex::Regex::new(r#""(src/[^"]+\.rs)::(\w+)""#).unwrap();
    let mut sections = map.split("[[entry]]");
    let related = sections.next().unwrap().lines().map(str::trim).filter(|l| l.starts_with("{ id = "));
    let records: Vec<_> = related.chain(sections).collect();
    for (id, owners) in [("PR-14", &["supervise", "receipts", "accept-gate"][..]),
        ("PL-107", &["playbook-router", "investigate"][..])] {
        let key = format!("id = \"{id}\"");
        let row = records.iter().find(|row| row.contains(&key)).expect("shared adoption row");
        assert!(owners.iter().all(|owner| row.contains(owner)) && row.contains("scope = "),
            "{id} must name its adoption-matrix owners and identify the mechanism exercised by orch-core");
    }
    for id in ["SK-22", "GD-51"] {
        let key = format!("id = \"{id}\"");
        let row = records.iter().find(|row| row.contains(&key)).expect("primary adoption row");
        assert!(row.contains("scope = ") && row.contains("remaining = "),
            "{id} must distinguish the tested mechanism from the rest of its shared adoption row");
    }
    let landed = ["SK-15", "SK-16", "SK-22", "GD-40", "GD-51", "GD-62", "PL-031",
        "PL-101", "PL-104", "principle-separate-before-serializing-shared-state",
        "principle-make-operations-idempotent", "runtime-forensics", "PR-10", "PR-22",
        "PO-71", "PO-87", "PO-109", "PO-112"];
    let mut errors = Vec::new();
    for id in landed.into_iter().chain(["PL-168"]) {
        let wanted = format!("id = \"{id}\"");
        let source = format!("source = \"{id}\"");
        let entries: Vec<_> = records.iter().copied().filter(|s| s.contains(&wanted) || s.contains(&source)).collect();
        if entries.len() != 1 {
            errors.push(format!("{id}: expected one row, found {}", entries.len()));
            continue;
        }
        let row = entries[0];
        if id == "PL-168" && row.contains("state = \"planned\"") {
            if !row.contains("owner = \"playbook-router + orch-core\"") || !row.contains("remaining = ") {
                errors.push(format!("{id}: planned work needs an owner"));
            }
            continue;
        }
        if !row.contains("state = \"mechanism\"") {
            errors.push(format!("{id}: landed work must be a mechanism"));
        }
        let code = row.split_once("code = [").and_then(|(_, s)| s.split(']').next()).unwrap_or("");
        for (pattern, label, field) in [(&test_ref, "test", row), (&code_ref, "code", code)] {
            if !pattern.is_match(field) { errors.push(format!("{id}: missing {label} link")); }
            for found in pattern.captures_iter(field) {
                let (path, name) = (&found[1], &found[2]);
                let source = fs::read_to_string(roots.join(path)).unwrap_or_default();
                if !source.contains(&format!("fn {name}(")) && !source.contains(&format!("fn {name}<")) {
                    errors.push(format!("{id}: unresolved {label} {path}::{name}"));
                }
            }
        }
    }
    assert!(errors.is_empty(), "adoption rows must identify their real mechanisms or outstanding owners:\n{}", errors.join("\n"));
}

#[test]
fn pb46_engine_commands_are_installed_by_cli_composition() {
    let ext = include_str!("../src/orch/ext.rs");
    let compose = include_str!("../src/cli/compose.rs");
    for handler in ["arena::command", "pstack::help_command", "pstack::sharpen_command"] {
        assert!(!ext.contains(handler) && compose.contains(handler),
            "PB-46 requires CLI composition to supply {handler} to orch");
    }
}

#[test]
fn progress_is_a_replayable_attempt_event() {
    use axiom::base::events::*;
    let t = tempfile::tempdir().unwrap();
    let p = Progress { kind: ProgressKind::MatrixEnd, unit:"a".into(), attempt:Some("a-1".into()), detail:serde_json::json!({"case":"finished"}) };
    append_progress(t.path(), &p).unwrap();
    let rows = read_events(t.path(), 0).unwrap();
    assert_eq!(rows.len(), 1, "progress must append an event readable by watch");
    let row = &rows[0];
    assert_eq!(row.unit.as_deref(), Some("a"));
    assert_eq!(row.kind, MATRIX_END);
    assert_eq!(row.data["attempt"], "a-1");
    assert_eq!(row.data["detail"], p.detail);
}

#[test]
#[cfg(debug_assertions)]
fn recursive_store_rank_panics_before_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let first = orch::lock_store(dir.path()).unwrap();
    assert!(std::panic::catch_unwind(|| orch::lock_store(dir.path()).is_err()).is_err(), "a recursive store acquisition must trip the debug rank guard");
    drop(first);
    assert!(orch::lock_store(dir.path()).is_ok());
}

#[test]
fn child_refusal_has_the_rank_error_kind() {
    let dir = tempfile::tempdir().unwrap();
    let err = orch::with_lock(dir.path(),false,|| axiom::base::proc::run_shell("echo should-not-run", dir.path(), std::time::Duration::from_secs(1))).err();
    assert_eq!(err.map(|e| e.kind),Some("child_under_lock".into()));
}

#[test]
fn production_review_packs_pass_through_proof_gate() {
    for file in [include_str!("../src/orch/commands.rs"),include_str!("../src/orch/lifecycle.rs"),include_str!("../src/orch/lifecycle/core/matrix.rs")] {
        assert!(!file.contains("review_pack("), "owned review-pack paths must use the gated reviewer_start hook");
    }
}

#[test]
fn default_fulltest_uses_platform_runner() {
    let dir = tempfile::tempdir().unwrap();
    let (store, repo) = unit_fixture(dir.path());
    let host = std::env::consts::OS;
    fs::write(store.join("modules.md"), format!("FULL TEST `echo legacy-runner`\n{MAP}")).unwrap();
    fs::create_dir_all(repo.join("engine/registry")).unwrap();
    fs::write(repo.join("engine/registry/gates.json"), r#"{"version":1,"ci_suites":[]}"#).unwrap();
    let log = store.join("evidence/full.jsonl");
    let reached_validation = |args: &[&str], platform: &str| {
        let previous = fs::read_to_string(&log).unwrap_or_default().lines().count();
        let result = call(&store, args);
        if result.stderr.trim() == "error: not_implemented: fulltest" {
            return result.exit_code != 0;
        }
        let text = fs::read_to_string(&log).unwrap_or_default();
        let rows: Vec<serde_json::Value> = text.lines().skip(previous).map(|l| serde_json::from_str(l).unwrap()).collect();
        result.exit_code != 0 && rows.len() == 1 && rows[0]["platform"] == platform && rows[0]["provenance"] == "local"
    };
    assert!(!reached_validation(&["fulltest"], host) && !reached_validation(&["fulltest", "--platform", host], host),
        "two identical argument errors must not count as reaching the platform validation runner");
    let path = repo.to_str().unwrap();
    assert!(reached_validation(&["fulltest", "--repo", path], host), "default fulltest must reach host validation");
    assert!(reached_validation(&["fulltest", "--repo", path, "--platform", host], host), "explicit platform must reach validation");
    let legacy_log = store.join("reports/_full.evidence.tsv");
    assert!(!legacy_log.exists(), "platform validation must bypass the legacy command");
    let legacy = call(&store, &["fulltest", "--repo", path, "--command", "echo legacy-runner"]);
    assert_eq!(legacy.exit_code, 0, "{}", legacy.stderr);
    let records = fs::read_to_string(legacy_log).unwrap();
    assert!(records.lines().any(|line| line.starts_with("full\techo legacy-runner\t0\t")));
}

#[test]
#[cfg(debug_assertions)]
fn rank_guard_catches_reversed_orders_and_spawn_guard_blocks_children() {
    use axiom::base::locks::{child_allowed, Held, Rank};
    use std::time::{Duration, Instant};

    let pairs = [
        (Rank::Events, Rank::Store),
        (Rank::Runs, Rank::Events),
        (Rank::Routing, Rank::Runs),
        (Rank::Claims, Rank::Store),
        (Rank::Claims, Rank::Events),
        (Rank::Claims, Rank::Runs),
        (Rank::Claims, Rank::Routing),
        (Rank::Events, Rank::Events),
        (Rank::Claims, Rank::Claims),
    ];
    for (outer, inner) in pairs {
        let deadline = Instant::now() + Duration::from_secs(1);
        let guard = Held::enter(outer, deadline).unwrap();
        let reversed = std::panic::catch_unwind(|| Held::enter(inner, deadline).is_ok());
        assert!(
            reversed.is_err(),
            "acquiring {inner:?} while holding {outer:?} must trip the debug rank guard"
        );
        drop(guard);
        assert!(
            child_allowed().is_ok(),
            "rank stack must be clean after dropping {outer:?}"
        );
    }

    let dir = tempfile::tempdir().unwrap();
    for rank in [Rank::Store, Rank::Events, Rank::Runs, Rank::Routing, Rank::Claims] {
        let guard = Held::enter(rank, Instant::now() + Duration::from_secs(1)).unwrap();
        let checked = axiom::base::proc::checked_cmd("git").err();
        assert_eq!(
            checked.as_ref().map(|e| e.kind.as_str()),
            Some("child_under_lock"),
            "checked_cmd under {rank:?} must return child_under_lock: {checked:?}"
        );
        let shell = axiom::base::proc::run_shell("echo blocked", dir.path(), Duration::from_secs(1)).err();
        assert_eq!(
            shell.as_ref().map(|e| e.kind.as_str()),
            Some("child_under_lock"),
            "run_shell under {rank:?} must return child_under_lock: {shell:?}"
        );
        drop(guard);
    }
    let allowed = axiom::base::proc::checked_cmd("git");
    assert!(
        allowed.is_ok(),
        "checked_cmd with no rank held must succeed: {:?}",
        allowed.err()
    );
    assert!(
        !include_str!("../src/orch/lifecycle.rs").contains("base::proc::cmd(\"git\")"),
        "lifecycle git calls must go through checked_cmd so moving dirty under store fails T9"
    );
    let store = dir.path().join("home/orchestrate/ranks");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&store).unwrap();
    fs::create_dir(&repo).unwrap();
    assert!(std::process::Command::new("git").current_dir(&repo).args(["init", "-q"]).status().unwrap().success());
    let brief = store.join("u0.brief");
    fs::write(&brief, "GOAL g\nSCOPE file\nVERIFY echo ok\n").unwrap();
    fs::write(repo.join("file"), "already dirty").unwrap();
    fs::write(store.join("units.tsv"), format!(
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu0\tm\tpending\t\t\t\t{}\n", brief.display())).unwrap();
    let result = orch::begin_unit(&store, "u0", "sol", &repo, false);
    assert!(matches!(&result, Ok(orch::Begin::Run { .. })),
        "T9 begin must acquire its dirty baseline outside the store guard: {:?}", result.as_ref().err());
    if let Ok(orch::Begin::Run { attempt_id, .. }) = result {
        orch::release_claim(&store, "u0", &attempt_id).unwrap();
    }
}


#[test]
fn departure8_store_single_writer_pins_cross_unit_scope_disjointness() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let repo = dir.path().join("repo");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    fs::create_dir_all(&repo).unwrap();
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    let b1 = store.join("u1.brief");
    let b2 = store.join("u2.brief");
    fs::write(&b1, "GOAL g\nSCOPE shared.rs\nVERIFY echo ok\n").unwrap();
    fs::write(&b2, "GOAL g\nSCOPE shared.rs\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tm\tpending\t\t\t\t{}\nu2\tm\tpending\t\t\t\t{}\n",
            b1.display(),
            b2.display()
        ),
    )
    .unwrap();
    let barrier = Barrier::new(8);
    let results: Vec<_> = std::thread::scope(|s| {
        (0..8)
            .map(|i| {
                let unit = if i % 2 == 0 { "u1" } else { "u2" };
                let store = &store;
                let repo = &repo;
                let barrier = &barrier;
                s.spawn(move || {
                    barrier.wait();
                    (unit, orch::begin_unit(store, unit, "sol", repo, false))
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });
    let winners: Vec<_> = results
        .into_iter()
        .filter_map(|(u, r)| match r {
            Ok(orch::Begin::Run { attempt_id, .. }) => Some((u, attempt_id)),
            _ => None,
        })
        .collect();
    assert_eq!(
        winners.len(),
        1,
        "store single writer must allow at most one overlapping scope claim: {winners:?}"
    );
    let claim_lines: Vec<_> = fs::read_to_string(store.join("claims.tsv"))
        .unwrap()
        .lines()
        .skip(1)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    assert_eq!(claim_lines.len(), 1, "claims.tsv must hold one overlapping owner");
    orch::release_claim(&store, winners[0].0, &winners[0].1).unwrap();
}

#[test]
fn departure8_events_single_writer_pins_total_seq_order_and_dedup() {
    use axiom::base::events::{append_event, append_if, read_events, MODULE_VERIFIED};
    let dir = tempfile::tempdir().unwrap();
    let barrier = Barrier::new(16);
    std::thread::scope(|s| {
        for n in 0..16 {
            let store = dir.path();
            let barrier = &barrier;
            s.spawn(move || {
                barrier.wait();
                if n < 12 {
                    append_event(store, "note", Some("m"), None, serde_json::json!({"n": n}))
                        .unwrap();
                } else {
                    let _ = append_if(
                        store,
                        MODULE_VERIFIED,
                        Some("m"),
                        None,
                        serde_json::json!({"attempt": "a-1"}),
                        |rows| {
                            if rows.iter().any(|e| {
                                e.kind == MODULE_VERIFIED
                                    && e.module.as_deref() == Some("m")
                                    && e.data["attempt"] == "a-1"
                            }) {
                                Err(axiom::base::Failure::new("duplicate", "already emitted"))
                            } else {
                                Ok(())
                            }
                        },
                    );
                }
            });
        }
    });
    let rows = read_events(dir.path(), 0).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.seq).collect::<Vec<_>>(),
        (1..=13).collect::<Vec<_>>(),
        "events.jsonl must maintain gap-free total seq order"
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r.kind == MODULE_VERIFIED && r.data["attempt"] == "a-1")
            .count(),
        1,
        "compare-and-append deduplication must emit MODULE_VERIFIED exactly once"
    );
    for cursor in 0..=13u64 {
        let tail = read_events(dir.path(), cursor).unwrap();
        assert_eq!(
            tail.iter().map(|r| r.seq).collect::<Vec<_>>(),
            ((cursor + 1)..=13).collect::<Vec<_>>(),
            "cursor replay from seq {cursor} must yield the exact monotonic suffix"
        );
    }
}

#[test]
fn departure8_claims_single_writer_pins_accept_single_flight() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let repo = dir.path().join("repo");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    fs::create_dir_all(&repo).unwrap();
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    let python = std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| "python".into());
    let python = python.replace('\\', "/");
    let script = dir.path().join("slow_accept.py");
    fs::write(&script, "import time\ntime.sleep(0.25)\nprint('ok')\n").unwrap();
    fs::write(
        store.join("modules.md"),
        format!(
            "## m\nPURPOSE p\nPATHS a.txt\nDEPENDS none\nCONTRACT c\nACCEPT test `\"{python}\" \"{}\"`\n",
            script.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();
    let brief = store.join("a.brief");
    fs::write(&brief, "GOAL g\nSCOPE a.txt\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tm\tpending\t\t\t\t{}\n", brief.display()),
    )
    .unwrap();
    let orch::Begin::Run { attempt_id, .. } =
        orch::begin_unit(&store, "a", "sol", &repo, false).unwrap()
    else {
        panic!()
    };
    orch::finish_unit(
        &store,
        "a",
        &attempt_id,
        &repo,
        "sol",
        "fake",
        &serde_json::json!({"status": "completed"}),
    )
    .unwrap();
    let barrier = Barrier::new(6);
    let outcomes: Vec<_> = std::thread::scope(|s| {
        (0..6)
            .map(|_| {
                let store = &store;
                let repo = &repo;
                let barrier = &barrier;
                s.spawn(move || {
                    barrier.wait();
                    orch::accept_if_ready(store, "a", repo).unwrap()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });
    let ran = outcomes
        .iter()
        .filter(|r| matches!(r, orch::AutoAccept::Ran { exit_code: 0, .. }))
        .count();
    let skipped = outcomes
        .iter()
        .filter(|r| {
            matches!(
                r,
                orch::AutoAccept::Skipped { reason, .. }
                    if matches!(reason.as_str(), "accept_running" | "already_accepted")
            )
        })
        .count();
    assert_eq!(ran, 1, "claims single-flight must admit exactly one ACCEPT runner: {outcomes:?}");
    assert_eq!(skipped, 5, "all concurrent callers must receive immediate Skipped: {outcomes:?}");
}

#[test]
fn departure8_runs_and_routing_locks_pin_shared_jsonl_framing() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    fs::create_dir_all(store.join("receipts")).unwrap();
    let runs_path = store.join("receipts/runs.jsonl");
    let routing_path = store.join("receipts/routing.jsonl");
    // Seed a torn partial trailing line to verify serialized repair + append under runs.lock.
    fs::write(&runs_path, "{\"unit\":\"torn\"").unwrap();
    let barrier = Barrier::new(12);
    std::thread::scope(|s| {
        for i in 0..12usize {
            let barrier = &barrier;
            let runs_path = &runs_path;
            let routing_path = &routing_path;
            s.spawn(move || {
                barrier.wait();
                {
                    let _g = axiom::base::locks::lock_runs(store, "append_run").unwrap();
                    let raw = fs::read(runs_path).unwrap_or_default();
                    let valid_end = raw
                        .split_inclusive(|b| *b == b'\n')
                        .take_while(|line| serde_json::from_slice::<serde_json::Value>(line).is_ok())
                        .map(|line| line.len())
                        .sum::<usize>();
                    let mut f = fs::OpenOptions::new()
                        .write(true)
                        .create(true)
                        .open(runs_path)
                        .unwrap();
                    f.set_len(valid_end as u64).unwrap();
                    let mut line = serde_json::to_vec(&serde_json::json!({"unit": format!("u{i}"), "pad": "x".repeat(512)})).unwrap();
                    line.push(b'\n');
                    std::io::Seek::seek(&mut f, std::io::SeekFrom::End(0)).unwrap();
                    f.write_all(&line).unwrap();
                }
                {
                    let _g = axiom::base::locks::lock_routing(store, "append_routing").unwrap();
                    let mut f = fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(routing_path)
                        .unwrap();
                    let mut line = serde_json::to_vec(&serde_json::json!({"unit": format!("u{i}"), "pad": "y".repeat(512)})).unwrap();
                    line.push(b'\n');
                    f.write_all(&line).unwrap();
                }
            });
        }
    });
    for (label, path) in [("runs", &runs_path), ("routing", &routing_path)] {
        let text = fs::read_to_string(path).unwrap();
        let rows: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{label} corrupt line {l:?}: {e}")))
            .collect();
        assert_eq!(rows.len(), 12, "{label}.jsonl must contain all 12 uncorrupted rows");
    }
}


#[test]
fn pb40_open_before_dispatch_and_settle_before_remove_order() {
    let root = tempfile::tempdir().unwrap();
    let (store, repo) = unit_fixture(root.path());
    let lock = store.join("receipts/attempts.lock");
    fs::create_dir(&lock).unwrap();
    let begin = || orch::begin_unit(&store, "a", "sol", &repo, false);
    assert!(begin().is_err(), "a refused receipt open must prevent dispatch");
    let claims = store.join("claims.tsv");
    let checkpoint = store.join("checkpoints/a.json");
    let journal = store.join("receipts/attempts.jsonl");
    assert_eq!(fs::read_to_string(&claims).unwrap().lines().count(), 1);
    assert!(!checkpoint.exists() && !journal.exists());
    fs::remove_dir(lock).unwrap();

    for finish in [false, true] {
        let orch::Begin::Run { attempt_id, .. } = begin().unwrap() else { panic!("fixture needs a claim") };
        let receipt = fs::read(&journal).unwrap();
        let rows = |bytes: &[u8]| -> Vec<serde_json::Value> {
            String::from_utf8_lossy(bytes).lines().map(|s| serde_json::from_str(s).unwrap())
                .filter(|r: &serde_json::Value| r["attempt_id"] == attempt_id).collect()
        };
        let open = rows(&receipt);
        assert_eq!(open.len(), 1);
        assert_eq!(open[0]["kind"], "open");
        let original = (fs::read(&claims).unwrap(), fs::read(&checkpoint).unwrap());
        fs::write(&journal, []).unwrap();
        let end = || {
            if finish {
                orch::finish_unit(&store, "a", &attempt_id, &repo, "sol", "fake", &serde_json::json!({"status":"failed"})).map(|_| ())
            } else {
                orch::release_claim(&store, "a", &attempt_id)
            }
        };
        assert_eq!(end().unwrap_err().kind, "attempt_not_open");
        assert_eq!((fs::read(&claims).unwrap(), fs::read(&checkpoint).unwrap()), original,
            "settlement failure must preserve the committed claim and unfinished checkpoint");
        fs::write(&journal, receipt).unwrap();
        end().unwrap();
        let settled = rows(&fs::read(&journal).unwrap());
        assert_eq!(settled.len(), 2);
        assert_eq!(settled[1]["kind"], "settle");
        assert!(!checkpoint.exists());
        assert_eq!(fs::read_to_string(&claims).unwrap().lines().count(), 1);
    }
}
