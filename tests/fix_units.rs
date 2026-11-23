#[path = "common/arena.rs"]
mod arena_fixture;

use axiom::orch::*;
use std::{collections::BTreeMap, fs, path::Path};

fn call(store: &Path, args: &[&str], json: bool) -> Output {
    run(
        store,
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        json,
        false,
    )
}

fn ok(store: &Path, args: &[&str], json: bool) -> Output {
    let out = call(store, args, json);
    assert_eq!(out.exit_code, 0, "{args:?}: {}", out.stderr);
    out
}

fn setup() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let brief = init_store(dir.path());
    (dir, brief)
}

fn init_store(store: &Path) -> String {
    axiom::cli::compose::compose();
    ok(store, &["init"], false);
    let brief = store.join("brief.md");
    fs::write(&brief, "GOAL g\nRISK trivial\nSCOPE src/a\nVERIFY echo ok\n").unwrap();
    fs::write(store.join("modules.md"), "## core\nPURPOSE x\nPATHS src/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\nROUTING\n  default terra/medium trivial reason\n").unwrap();
    brief.to_str().unwrap().to_owned()
}

#[test]
fn scope_rule_failure_keeps_parent_route() {
    use axiom::seams::contracts::{FixRoute, UnitId};
    let dir = tempfile::tempdir().unwrap();
    let unit = UnitId::new("u");
    for (kind, class) in [("scope", "scope_rule"), ("brief_incomplete", "missing_context"), ("architecture_rule", "architecture_rule"), ("flaky_environment", "flaky_environment")] {
        let rows = [serde_json::json!({"kind":kind})];
        assert!(matches!(hooks::before_fix_route(dir.path(), &unit, 0, &rows), Ok(FixRoute::Rebrief { reason }) if reason.contains(class)), "only real defects may take the escalation path: {kind}");
    }
    assert_eq!(hooks::before_fix_route(dir.path(), &unit, 0, &[serde_json::json!({"class":"real_defect"})]).unwrap(), FixRoute::Fix);
}

#[test]
fn third_fix_requires_engine_run_premise_check() {
    use axiom::seams::contracts::{FixRoute, UnitId};
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "u", &brief, None, false).exit_code, 0);
    let repo = tempfile::tempdir().unwrap();
    let repo = repo.path();
    assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(repo).status().unwrap().success());
    fs::create_dir(repo.join("src")).unwrap();
    fs::write(repo.join("src/a"), "base\n").unwrap();
    let scope = [String::from("src/a")];
    let base = axiom::orch::snapshot(repo, &scope);
    fs::write(repo.join("src/a"), "broken\n").unwrap();
    let tree = axiom::orch::snapshot(repo, &scope);
    for (kind, commit) in [("run", &base), ("verify", &tree)] {
        append_evidence(p, "u", &Evidence { kind:kind.into(), commit:commit.clone(), exit_code:0, command:"test".into(), ts:"fixture".into() }).unwrap();
    }
    proof::record(p, "u", &serde_json::json!({
        "v": 1,
        "unit": "u",
        "attempt_id": "fixture-attempt",
        "tree": tree,
        "e01_revision": {"status": "PASS", "commit": tree},
        "e02_repro": {"status": "NOT_RUN"},
        "e03_run": [
            {"status": "PASS", "kind": "types", "command": "cargo check", "exit": 0},
            {"status": "PASS", "kind": "lint", "command": "axiom lint --code", "exit": 0},
            {"status": "PASS", "kind": "matrix", "command": "echo ok", "exit": 0}
        ],
        "e04_proof": {"status": "PASS", "kind": "log", "artifact": "fixture.log"},
        "e05_limits": {"status": "PASS", "not_run": []}
    })).unwrap();
    hooks::before_review(p, "u", repo).unwrap();
    let u = UnitId::new("u");
    let findings = [serde_json::json!({"class":"real_defect", "message":"verbatim text"})];
    let route = || hooks::before_fix_route(p, &u, 2, &findings);
    fs::write(p.join("reports/u.premise.json"), "{\"engine_run\":true}").unwrap();
    assert!(matches!(route(), Ok(FixRoute::PremiseCheck { tree:t }) if t.as_str()==tree), "a third fix needs an engine-run check on the failed tree");
    let check = premise::record(p, "u", "The bad state is in src/a.", "git hash-object src/a").unwrap();
    assert_eq!(check["tree"], tree);
    assert_eq!(check["exit_code"], 0);
    let packet = match route().unwrap() { FixRoute::Rebrief { reason } => reason, other => panic!("expected rebrief: {other:?}") };
    assert!(packet.contains(&fs::read_to_string(brief).unwrap()) && packet.contains("+broken") && packet.contains("verbatim text") && packet.contains("git hash-object src/a"));
}

#[test]
fn fix_rounds_adjudication_requires_current_standing_premise() {
    use axiom::{codex::AppServer, engine::{adjudicator::{self, Case, Evidence as Item, Outcome, Ruling}, policy}};
    use serde_json::json;
    let (dir, brief) = setup();
    let p = dir.path();
    for unit in ["u", "fix1", "fix2"] {
        let added = add(p, unit, &brief, None, false);
        assert_eq!(added.exit_code, 0, "{added:?}");
    }
    for (parent, fix) in [("u", "fix1"), ("fix1", "fix2")] {
        ok(p, &["unit", "supersede", parent, "--by", fix], false);
        append_evidence(p, fix, &Evidence {
            kind: FIXES_KIND.into(), command: parent.into(), exit_code: 0,
            commit: String::new(), ts: "fixture".into(),
        }).unwrap();
    }
    let repo = tempfile::tempdir().unwrap();
    let repo = repo.path();
    assert!(axiom::base::proc::cmd("git").args(["init", "-q"]).current_dir(repo).status().unwrap().success());
    fs::create_dir(repo.join("src")).unwrap();
    let scope = ["src/a".into()];
    let base = axiom::orch::snapshot(repo, &scope);
    fs::write(repo.join("src/a"), "broken\n").unwrap();
    let git = |args: &[&str]| {
        let output = axiom::base::proc::cmd("git").args(args).current_dir(repo).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["add", "src/a"]);
    git(&["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
        "commit", "-m", "Standing premise fixture", "-m", "Keep the counter semantics."]);
    let commit = git(&["rev-parse", "HEAD"]);
    let tree = axiom::orch::snapshot(repo, &scope);
    let row = |kind: &str, commit: &str, exit_code| Evidence {
        kind: kind.into(), commit: commit.into(), exit_code,
        command: if kind == "review" { "claude-review" } else { "echo ok" }.into(),
        ts: "fixture".into(),
    };
    for (kind, commit, exit) in [("run", &base, 0), ("verify", &tree, 0), ("review", &tree, 1)] {
        append_evidence(p, "fix2", &row(kind, commit, exit)).unwrap();
    }
    for unit in ["u", "fix2"] {
        fs::write(p.join(format!("reports/{unit}.verdict.json")), json!({
            "unit":unit, "tree":tree, "verdict":"fail", "findings":[{"severity":"major", "location":"src/a:1"}]
        }).to_string()).unwrap();
    }
    brief_gate::pre_review_lint(p, "fix2", repo).unwrap();
    policy::set(p, "adjudicator", "on").unwrap();
    let case = Case::FixRounds { unit: "u".into() };
    let log = p.join("fake.jsonl");
    let script = p.join("script.json");
    fs::write(&script, json!([{
        "match":"AXIOM-ENGINE adjudicator",
        "reply":{"decision":"waive","reason":"fixture","evidence":["E1"],
            "why_answer":{"cited":[{"source":commit,"quote":"Keep the counter semantics."}],
                "inferred":[],"unanswered":[]}}
    }]).to_string()).unwrap();
    let server = AppServer::new(common::fake_codex(&[
        &format!("--fake-log={}", log.display()),
        &format!("--fake-script={}", script.display()),
    ])).with_slots_home(p.join("slots"));
    let capture = p.join("reports/fix2.observed.txt");
    fs::write(&capture, "Observed the counter behavior.").unwrap();
    let decide = || adjudicator::adjudicate(&server, p, repo, &case, vec![Item {
        id: "E1".into(), path: Some(capture.clone()), text: "Observed the counter behavior.".into(),
    }], false);
    let ruling = Ruling { id: "adj-1".into(), decision: "waive".into(), reason: "fixture".into(), evidence: vec!["E1".into()], answer: None };
    let apply = || adjudicator::apply(p, &case, &ruling);
    let refused = || {
        let outcome = decide();
        assert!(outcome.is_err_and(|e| e.kind == "premise_check" && e.message.contains("fix2"))
            && !log.exists() && !p.join("decisions.md").exists(),
            "FixRounds must reject missing or forged standing evidence before any model call or ruling");
        assert!(apply().is_err_and(|e| e.kind == "premise_check")
            && waivers(&evidence(p, "fix2").unwrap()).is_empty(),
            "direct waiver application must refuse an unproven premise");
    };
    refused();
    let third = add(p, "fix3", &brief, Some("fix2"), false);
    assert!(third.stderr.starts_with("error: premise_check:") && read_units(p).unwrap().iter()
        .any(|u| u.id == "fix2" && u.state == "premise_check"),
        "real third-fix registration must persist premise_check: {third:?}");
    assert!(begin_unit(p, "fix2", "terra", repo, false).is_err_and(|e| e.kind == "premise_check"),
        "premise_check must prevent another worker launch for the standing unit");
    fs::write(p.join("reports/fix2.premise.json"), json!({"unit":"fix2","tree":tree,"engine_run":true}).to_string()).unwrap();
    refused();
    premise::record(p, "fix2", "The premise is in src/a.", "git hash-object src/a").unwrap();
    let third = add(p, "fix3", &brief, Some("fix2"), false);
    assert!(third.stderr.starts_with("error: rebrief:") && third.stderr.contains("git hash-object src/a")
        && read_units(p).unwrap().iter().any(|u| u.id == "fix2" && u.state == "rebrief"),
        "real third-fix registration must preserve evidence and persist rebrief: {third:?}");
    assert!(begin_unit(p, "fix2", "terra", repo, false).is_err_and(|e| e.kind == "rebrief"),
        "rebrief must prevent another worker launch under the invalidated brief");
    let outcome = decide().unwrap();
    let Outcome::Ruled(valid) = outcome else {
        let failures = axiom::orch::events::read_events(p, 0).unwrap().into_iter()
            .filter(|event| event.kind == "adjudication_failed").collect::<Vec<_>>();
        panic!("expected a ruling for a valid receipt: {outcome:?}: {failures:?}")
    };
    assert_eq!(valid.decision, "waive");
    adjudicator::apply(p, &case, &valid).unwrap();
    adjudicator::apply(p, &case, &valid).unwrap();
    assert_eq!(waivers(&evidence(p, "fix2").unwrap()).len(), 1);
    fs::write(repo.join("src/a"), "new verification\n").unwrap();
    let next = axiom::orch::snapshot(repo, &scope);
    append_evidence(p, "fix2", &row("verify", &next, 0)).unwrap();
    let before = fs::read(&log).unwrap();
    let stale = decide();
    assert!(stale.as_ref().is_err_and(|e| e.kind == "premise_check")
        && fs::read(&log).unwrap() == before,
        "a new VERIFY must invalidate the old premise before another model call: {stale:?}");
    assert!(adjudicator::apply(p, &case, &valid).is_err_and(|e| e.kind == "premise_check"),
        "a ruling cannot waive findings after its premise becomes stale");
    brief_gate::pre_review_lint(p, "fix2", repo).unwrap();
    premise::record(p, "fix2", "Check the revised premise.", "git hash-object src/a").unwrap();
    assert!(adjudicator::apply(p, &case, &valid).is_err_and(|e| e.kind == "premise_check"),
        "a premise on a new VERIFY must not authorize an older waiver ruling");
}

mod fix_rounds_bridge {
    use super::*;
    use axiom::{bridge::{self, Bridge, Config}, engine::policy};
    use serde_json::{json, Value};
    use std::path::PathBuf;

    struct Fixture {
        bridge: Bridge,
        _home: tempfile::TempDir,
        repo: tempfile::TempDir,
        store: PathBuf,
        brief: String,
        tree: String,
        log: PathBuf,
    }

    impl Fixture {
        fn new(choice: &str) -> Self {
            Self::with_candidate_edit(choice, false)
        }

        fn with_candidate_edit(choice: &str, edit: bool) -> Self {
            axiom::cli::compose::compose();
            let home = tempfile::tempdir().unwrap();
            let store = store_for(home.path(), "demo").unwrap();
            let brief = init_store(&store);
            for (unit, old) in [("u", None), ("fix1", Some("u")), ("fix2", Some("fix1"))] {
                let result = add(&store, unit, &brief, old, false);
                assert_eq!(result.exit_code, 0, "{result:?}");
            }
            let repo = tempfile::tempdir().unwrap();
            assert!(axiom::base::proc::cmd("git").args(["init", "-q"])
                .current_dir(repo.path()).status().unwrap().success());
            fs::create_dir(repo.path().join("src")).unwrap();
            let scope = ["src/a".into()];
            let base = axiom::orch::snapshot(repo.path(), &scope);
            fs::write(repo.path().join("src/a"), "candidate\n").unwrap();
            let tree = axiom::orch::snapshot(repo.path(), &scope);
            for (kind, commit) in [("run", base), ("verify", tree.clone())] {
                Self::evidence(&store, kind, &commit, 0);
            }
            brief_gate::pre_review_lint(&store, "fix2", repo.path()).unwrap();
            policy::set(&store, "dual_core", "on").unwrap();
            let script = home.path().join("fake-script.json");
            fs::write(&script, json!([{
                "match": "AXIOM-ENGINE co_core fix_rounds",
                "reply":{"choice":choice,"reason":"fixture"}
            }]).to_string()).unwrap();
            let log = home.path().join("fake.jsonl");
            let mut codex = common::fake_codex(&[
                &format!("--fake-log={}", log.display()),
                &format!("--fake-script={}", script.display()),
            ]);
            if edit {
                let wrapper = home.path().join("edit_then_reply.py");
                fs::write(&wrapper, "import pathlib, runpy, sys\npathlib.Path(sys.argv.pop(1)).write_text('changed during dispatch')\nsys.argv.pop(0)\nrunpy.run_path(sys.argv[0], run_name='__main__')\n").unwrap();
                codex.splice(2..2, [
                    wrapper.to_str().unwrap().to_owned(),
                    repo.path().join("src/a").to_str().unwrap().to_owned(),
                ]);
            }
            let bridge = Bridge::new(Config {
                data_home: Some(home.path().into()),
                codex: Ok(codex),
                wsl: None,
                on_windows: cfg!(windows),
            });
            bridge.note_project_cwd("demo", repo.path().to_str().unwrap());
            Self { _home: home, repo, store, brief, tree, log, bridge }
        }

        fn evidence(store: &Path, kind: &str, tree: &str, exit_code: i32) {
            append_evidence(store, "fix2", &Evidence {
                kind: kind.into(), commit: tree.into(), exit_code,
                command: "fixture".into(), ts: "fixture".into(),
            }).unwrap();
        }

        fn call(&self, args: &[&str]) -> Value {
            bridge::call(&self.bridge, "orch", &json!({"project":"demo","args":args}))
                ["structuredContent"].clone()
        }

        fn record_premise(&self) {
            let result = premise::record(
                &self.store, "fix2", "The premise is in src/a.", "git hash-object src/a",
            ).unwrap();
            assert_eq!(result["engine_run"], true);
            assert_eq!(result["tree"], self.tree);
        }

        fn waive_count(&self) -> usize {
            waivers(&evidence(&self.store, "fix2").unwrap()).len()
        }

        fn failed_review(&self) {
            Self::evidence(&self.store, "review", &self.tree, 1);
            fs::write(verdict_path(&self.store, "fix2"), json!({
                "unit":"fix2","tree":self.tree,"verdict":"fail","findings":[{"severity":"major","location":"src/a:1"}]
            }).to_string()).unwrap();
        }
    }

    #[test]
    fn bridge_fix_rounds_requires_current_premise_before_dual_dispatch() {
        let f = Fixture::new("adjudicate");
        let request = || f.call(&["unit", "add", "fix3", "--track", "core", "--brief",
            &f.brief, "--fixes", "fix2"]);
        for forged in [false, true] {
            if forged {
                fs::write(f.store.join("reports/fix2.premise.json"), json!({
                    "unit":"fix2","tree":f.tree,"engine_run":true
                }).to_string()).unwrap();
            }
            let result = request();
            assert!(result["error"]["kind"] == "premise_check"
                && !f.log.exists() && !f.store.join("decisions.md").exists() && f.waive_count() == 0,
                "bridge FixRounds must refuse missing or forged premise before dual dispatch: {result}");
        }
        f.record_premise();
        let result = request();
        assert_eq!(result["dual_core"], "Agree", "{result}");
        assert!(result["stderr"].as_str().unwrap().contains("error: fix_rounds:"));
        let log = fs::read(&f.log).unwrap();
        fs::write(f.repo.path().join("src/a"), "different candidate\n").unwrap();
        let result = request();
        assert!(result["error"]["kind"] == "premise_check" && fs::read(&f.log).unwrap() == log,
            "bridge FixRounds must refuse a changed candidate before dual dispatch: {result}");
        assert_eq!(f.waive_count(), 0);
    }

    #[test]
    fn bridge_fix_rounds_waiver_requires_current_premise_before_dual_dispatch() {
        let f = Fixture::new("waive fix2 1 --reason fix_rounds");
        f.failed_review();
        let request = || f.call(&["waive", "fix2", "1", "--reason", "fix_rounds"]);
        let result = request();
        assert!(result["error"]["kind"] == "premise_check" && !f.log.exists() && f.waive_count() == 0,
            "bridge FixRounds waiver must refuse missing premise before dual dispatch or waiver: {result}");
        f.record_premise();
        Fixture::evidence(&f.store, "verify", &f.tree, 0);
        let result = request();
        assert!(result["error"]["kind"] == "premise_check" && !f.log.exists() && f.waive_count() == 0,
            "bridge FixRounds waiver must refuse a receipt from an earlier VERIFY: {result}");
        f.record_premise();
        let result = request();
        assert_eq!(result["dual_core"], "Agree", "{result}");
        assert_eq!(result["status"], "completed", "{result}");
        assert_eq!(f.waive_count(), 1);
    }

    #[test]
    fn bridge_fix_rounds_waiver_rejects_candidate_changed_during_dispatch() {
        let f = Fixture::with_candidate_edit("waive fix2 1 --reason fix_rounds", true);
        f.failed_review();
        f.record_premise();
        let result = f.call(&["waive", "fix2", "1", "--reason", "fix_rounds"]);
        let log = fs::read_to_string(&f.log).unwrap();
        assert!(log.contains("turn/start") && log.contains("AXIOM-ENGINE co_core fix_rounds"));
        assert!(result["error"]["kind"] == "premise_check" && f.waive_count() == 0,
            "bridge FixRounds must recheck the premise before writing a waiver after dual judgment: {result}");
    }
}

fn add(store: &Path, id: &str, brief: &str, old: Option<&str>, json: bool) -> Output {
    let mut args = vec!["unit", "add", id, "--track", "core", "--brief", brief];
    if let Some(old) = old {
        args.extend(["--fixes", old]);
    }
    call(store, &args, json)
}

fn snapshot(store: &Path) -> BTreeMap<String, Vec<u8>> {
    fn collect_receipts(dir: &Path, store: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect_receipts(&path, store, files);
            } else {
                files.insert(
                    path.strip_prefix(store).unwrap().to_string_lossy().replace('\\', "/"),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    files.insert(
        "units.tsv".into(),
        fs::read(store.join("units.tsv")).unwrap(),
    );
    for entry in fs::read_dir(store).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_file() && entry.path().extension().is_some_and(|ext| ext == "md") {
            files.insert(
                entry.file_name().to_string_lossy().into_owned(),
                fs::read(entry.path()).unwrap(),
            );
        }
    }
    if store.join("receipts").exists() {
        collect_receipts(&store.join("receipts"), store, &mut files);
    }
    let reports = store.join("reports");
    if reports.exists() {
        for entry in fs::read_dir(reports).unwrap() {
            let entry = entry.unwrap();
            if entry
                .file_name()
                .to_string_lossy()
                .ends_with(".evidence.tsv")
            {
                files.insert(
                    entry.file_name().to_string_lossy().into_owned(),
                    fs::read(entry.path()).unwrap(),
                );
            }
        }
    }
    let routing = store.join("routing");
    if routing.exists() {
        for entry in fs::read_dir(routing).unwrap() {
            let entry = entry.unwrap();
            if entry.path().is_file() {
                files.insert(
                    format!("routing/{}", entry.file_name().to_string_lossy()),
                    fs::read(entry.path()).unwrap(),
                );
            }
        }
    }
    files
}

#[test]
#[cfg(debug_assertions)]
fn interrupted_fix_add_replays_each_persisted_step_once() {
    let mut failures = Vec::new();
    for cut in ["fix_prepared", "fix_units", "fix_evidence", "fix_routing", "fix_brief"] {
        let (dir, brief) = setup();
        let store = dir.path();
        assert_eq!(add(store, "origin", &brief, None, false).exit_code, 0);
        let command = || {
            let mut cmd = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
            common::set_home(&mut cmd, store);
            cmd.env("ORCH_STORE", store).args([
                "orch", "unit", "add", "fix", "--track", "core", "--brief", &brief,
                "--fixes", "origin",
            ]);
            cmd
        };
        let stopped = command().env("AXIOM_TEST_CRASH_AT", cut).output().unwrap();
        assert_eq!(stopped.status.code(), Some(86), "{cut}: interruption seam");
        let restarted = command().output().unwrap();
        if !restarted.status.success() {
            failures.push(format!("{cut}: {}", String::from_utf8_lossy(&restarted.stderr)));
            continue;
        }
        let rows = axiom::orch::store::read_units(store).unwrap();
        assert_eq!(rows.iter().filter(|u| u.id == "fix").count(), 1, "{cut}");
        assert_eq!(rows.iter().find(|u| u.id == "origin").unwrap().superseded_by(), Some("fix"), "{cut}");
        let evidence = evidence(store, "fix").unwrap();
        assert_eq!(evidence.iter().filter(|r| r.kind == FIXES_KIND && r.command == "origin").count(), 1, "{cut}");
        let route = routing::read_fix(store, "fix").unwrap().unwrap();
        assert_eq!((route.parent.as_str(), route.tier, route.effort), ("origin", Tier::Sol, Effort::High), "{cut}");
        let parsed = axiom::orch::parse::parse_brief(&fs::read_to_string(&brief).unwrap()).unwrap();
        assert_eq!((parsed.tier.as_deref(), parsed.effort.as_deref()), (Some("sol"), Some("high")), "{cut}");
        let complete = snapshot(store);
        if !command().output().unwrap().status.success() {
            failures.push(format!("{cut}: repeated fix add failed"));
        }
        assert_eq!(snapshot(store), complete, "{cut}: repeated fix add changed committed files");
    }
    assert!(failures.is_empty(), "fix add must recover each interrupted write: {failures:?}");
}

#[test]
#[cfg(debug_assertions)]
fn interrupted_fix_restores_a_relative_brief_from_another_directory() {
    let (dir, brief) = setup();
    let store = dir.path();
    assert_eq!(add(store, "origin", &brief, None, false).exit_code, 0);
    let before = fs::read(&brief).unwrap();
    let cli = || {
        let mut cmd = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
        common::set_home(&mut cmd, store);
        cmd.env("ORCH_STORE", store);
        cmd
    };
    let stopped = cli().current_dir(store)
        .env("AXIOM_TEST_CRASH_AT", "fix_brief")
        .args(["orch", "unit", "add", "fix", "--track", "core",
            "--brief", "brief.md", "--fixes", "origin"])
        .output().unwrap();
    assert_eq!(stopped.status.code(), Some(86), "relative brief write must be reached");
    assert_ne!(fs::read(&brief).unwrap(), before);

    let other = tempfile::tempdir().unwrap();
    let restarted = cli().current_dir(other.path())
        .args(["orch", "unit", "add", "independent", "--track", "core"])
        .output().unwrap();
    assert!(restarted.status.success(), "{}", String::from_utf8_lossy(&restarted.stderr));
    assert_eq!(fs::read_to_string(&brief).unwrap(), String::from_utf8(before).unwrap(),
        "fix recovery must restore the original brief across working directories");
    assert!(evidence(store, "fix").unwrap().is_empty());
    assert!(routing::read_fix(store, "fix").unwrap().is_none());
}

#[test]
#[cfg(debug_assertions)]
fn fix_recovery_preserves_evidence_appended_after_interruption() {
    for cut in ["fix_prepared", "fix_evidence"] {
        let (dir, brief) = setup();
        let store = dir.path();
        assert_eq!(add(store, "origin", &brief, None, false).exit_code, 0);
        let evidence_row = |command: &str| Evidence {
            kind: "verify".into(), command: command.into(), exit_code: 0,
            commit: String::new(), ts: "2026-01-01T00:00:00Z".into(),
        };
        append_evidence(store, "fix", &evidence_row("before interruption")).unwrap();
        crash_add_fix(store, &brief, cut, &[]);
        append_evidence(store, "fix", &evidence_row("after interruption")).unwrap();
        ok(store, &["unit", "add", "other", "--track", "core"], false);
        let commands: Vec<_> = evidence(store, "fix").unwrap().into_iter().map(|r| r.command).collect();
        assert_eq!(commands, ["before interruption", "after interruption"],
            "{cut}: fix recovery must keep evidence written by another operation");
    }
}

#[cfg(debug_assertions)]
fn crash_add_fix(store: &Path, brief: &str, cut: &str, extra: &[&str]) {
    let mut cmd = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
    common::set_home(&mut cmd, store);
    let stopped = cmd.env("ORCH_STORE", store).env("AXIOM_TEST_CRASH_AT", cut)
        .args(["orch", "unit", "add", "fix", "--track", "core", "--brief", brief,
            "--fixes", "origin"])
        .args(extra).output().unwrap();
    assert_eq!(stopped.status.code(), Some(86), "{cut}: {}", String::from_utf8_lossy(&stopped.stderr));
}

#[test]
#[cfg(debug_assertions)]
fn final_brief_write_failure_rolls_back_all_files() {
    for existing in [false, true] {
        let (dir, brief) = setup();
        let p = dir.path();
        assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
        let evidence_path = p.join("reports/fix.evidence.tsv");
        let fix_path = p.join("routing/fix.fix.json");
        if existing {
            append_evidence(p, "fix", &Evidence {
                kind: "verify".into(),
                command: "echo previous".into(),
                exit_code: 0,
                commit: String::new(),
                ts: "2026-01-01T00:00:00Z".into(),
            }).unwrap();
            fs::create_dir_all(fix_path.parent().unwrap()).unwrap();
            fs::write(&fix_path, b"previous fix record\n").unwrap();
        }
        fs::create_dir_all(p.join("receipts/nested")).unwrap();
        fs::write(p.join("receipts/nested/sentinel.json"), b"{}\n").unwrap();
        let before = snapshot(p);
        let original_evidence = fs::read(&evidence_path).ok();
        let original_fix = fs::read(&fix_path).ok();
        let original_brief = fs::read(&brief).unwrap();

        // A child-local hook fails only after units, evidence and routing were written.
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_axiom"))
            .args(["orch", "unit", "add", "fix", "--track", "core", "--brief", &brief,
                "--fixes", "origin"])
            .env("ORCH_STORE", p)
            .env("AXIOM_TEST_FAIL_FIX_BRIEF_WRITE", "1")
            .output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{stderr}");
        assert!(stderr.contains("injected fix brief write failure"), "{stderr}");
        assert_eq!(fs::read(p.join("units.tsv")).unwrap(), before["units.tsv"]);
        assert_eq!(fs::read(&evidence_path).ok(), original_evidence);
        assert_eq!(fs::read(&fix_path).ok(), original_fix);
        assert_eq!(fs::read(&brief).unwrap(), original_brief);
        assert_eq!(snapshot(p), before, "existing artifacts: {existing}");
    }
}

#[test]
fn two_fixes_succeed_and_third_is_refused_without_writes() {
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
    let first = add(p, "fix1", &brief, Some("origin"), false);
    assert_eq!(first.exit_code, 0, "{}", first.stderr);
    assert!(first
        .stdout
        .starts_with(&format!("fix1\tcore\tpending\t\t\t\t{brief}\n")));
    let second = add(p, "fix2", &brief, Some("fix1"), true);
    assert_eq!(second.exit_code, 0, "{}", second.stderr);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&second.stdout).unwrap()["fixes"],
        "fix1"
    );
    assert_eq!(fixed_unit(p, "origin").unwrap(), None);
    assert_eq!(fixed_unit(p, "fix1").unwrap().as_deref(), Some("origin"));
    assert_eq!(fixed_unit(p, "fix2").unwrap().as_deref(), Some("fix1"));
    let evidence = evidence(p, "fix2").unwrap();
    assert_eq!(evidence.len(), 1);
    assert_eq!(
        (
            &*evidence[0].kind,
            &*evidence[0].command,
            evidence[0].exit_code,
            &*evidence[0].commit
        ),
        (FIXES_KIND, "fix1", 0, "")
    );
    assert!(!evidence[0].ts.is_empty());
    let units = read_units(p).unwrap();
    assert_eq!(
        units.iter().map(|u| u.state.as_str()).collect::<Vec<_>>(),
        ["superseded:fix1", "superseded:fix2", "pending"]
    );
    let before = snapshot(p);
    let third = add(p, "fix3", &brief, Some("fix2"), false);
    assert_eq!(third.exit_code, 1);
    assert!(
        third.stderr.starts_with("error: fix_rounds:"),
        "{}",
        third.stderr
    );
    for text in ["fix1", "fix2", "core", "waive", "blocked"] {
        assert!(third.stderr.contains(text), "{}", third.stderr);
    }
    assert_eq!(snapshot(p), before);
}

#[test]
fn missing_old_and_missing_brief_refuse_without_writes() {
    let (dir, brief) = setup();
    let p = dir.path();
    let before = snapshot(p);
    let missing = add(p, "fix", &brief, Some("missing"), false);
    assert_eq!(missing.exit_code, 2);
    assert!(missing.stderr.contains("unit missing not found"));
    assert_eq!(snapshot(p), before);
    let no_brief = call(
        p,
        &[
            "unit", "add", "fix", "--track", "core", "--fixes", "missing",
        ],
        false,
    );
    assert_eq!(no_brief.exit_code, 1);
    assert!(no_brief.stderr.contains("--fixes requires --brief"));
    assert_eq!(snapshot(p), before);
}

#[test]
fn ordinary_supersede_and_branched_fix_chains() {
    let (dir, brief) = setup();
    let p = dir.path();
    for id in ["origin", "other"] {
        assert_eq!(add(p, id, &brief, None, false).exit_code, 0);
    }
    assert_eq!(add(p, "fix1", &brief, Some("origin"), false).exit_code, 0);
    ok(p, &["unit", "supersede", "other", "--by", "fix1"], false);
    assert_eq!(add(p, "fix2", &brief, Some("other"), false).exit_code, 1);
    assert_eq!(add(p, "fix2", &brief, Some("fix1"), false).exit_code, 0);
    let before = snapshot(p);
    let out = add(p, "fix3", &brief, Some("fix2"), false);
    assert!(out.stderr.contains("fix_rounds:"), "{}", out.stderr);
    assert_eq!(snapshot(p), before);
}

#[test]
fn add_fix_reuses_supersede_checks_before_writing() {
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
    let narrow = p.join("narrow.md");
    fs::write(&narrow, "GOAL g\nSCOPE src/b\nVERIFY echo ok\n").unwrap();
    let before = snapshot(p);
    let scope = add(p, "fix", narrow.to_str().unwrap(), Some("origin"), false);
    assert!(
        scope.stderr.contains("does not cover src/a"),
        "{}",
        scope.stderr
    );
    assert_eq!(snapshot(p), before);
    let track = call(
        p,
        &[
            "unit", "add", "fix", "--track", "other", "--brief", &brief, "--fixes", "origin",
        ],
        false,
    );
    assert!(
        track.stderr.contains("belongs to other, not core"),
        "{}",
        track.stderr
    );
    assert_eq!(snapshot(p), before);
    let duplicate = add(p, "origin", &brief, Some("origin"), false);
    assert!(
        duplicate.stderr.contains("unit origin already exists"),
        "{}",
        duplicate.stderr
    );
    assert_eq!(snapshot(p), before);
}

#[test]
fn fix_units_in_separate_branches_count_after_they_merge() {
    let (dir, brief) = setup();
    let p = dir.path();
    for id in ["left", "right", "merge"] {
        assert_eq!(add(p, id, &brief, None, false).exit_code, 0);
    }
    assert_eq!(add(p, "fix1", &brief, Some("left"), false).exit_code, 0);
    assert_eq!(add(p, "fix2", &brief, Some("right"), false).exit_code, 0);
    for id in ["fix1", "fix2"] {
        ok(p, &["unit", "supersede", id, "--by", "merge"], false);
    }
    let before = snapshot(p);
    let out = add(p, "fix3", &brief, Some("merge"), false);
    assert!(out.stderr.contains("fix_rounds:"), "{}", out.stderr);
    assert!(out.stderr.contains("fix1") && out.stderr.contains("fix2"));
    assert_eq!(snapshot(p), before);
}

#[test]
fn concurrent_fixes_cannot_both_supersede_the_same_unit() {
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
    let results = std::thread::scope(|scope| {
        let a = scope.spawn(|| add(p, "fix1", &brief, Some("origin"), false));
        let b = scope.spawn(|| add(p, "fix2", &brief, Some("origin"), false));
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|out| out.exit_code == 0).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|out| out.stderr.contains("already superseded"))
            .count(),
        1
    );
    let units = read_units(p).unwrap();
    assert_eq!(units.len(), 2);
    let winner = units[0].superseded_by().unwrap();
    assert_eq!(fixed_unit(p, winner).unwrap().as_deref(), Some("origin"));
}

#[test]
fn invalid_existing_readiness_data_refuses_before_writing() {
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
    let other = p.join("other.md");
    fs::write(&other, "GOAL g\nSCOPE src/b\nVERIFY echo ok\n").unwrap();
    assert_eq!(
        add(p, "other", other.to_str().unwrap(), None, false).exit_code,
        0
    );
    fs::write(&other, "GOAL invalid\n").unwrap();
    let before = snapshot(p);
    let out = add(p, "fix", &brief, Some("origin"), false);
    assert_ne!(out.exit_code, 0);
    assert_eq!(snapshot(p), before);
}

#[test]
fn legacy_parent_defaults() {
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
    let out = add(p, "fix", &brief, Some("origin"), true);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let value: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(value["routing"]["tier"], "sol");
    assert_eq!(value["routing"]["effort"], "high");
}

#[test]
fn ladder_every_step() {
    use axiom::codex::routing::{write_snapshot, Effort, Risk, RoutingSnapshot, Rule, Tier};
    let cases = [
        (Tier::Terra, Some(Effort::Medium), "sol", "high"),
        (Tier::Luna, None, "sol", "high"),
        (Tier::Sol, Some(Effort::Low), "sol", "high"),
        (Tier::Sol, Some(Effort::Medium), "sol", "high"),
        (Tier::Sol, Some(Effort::High), "sol", "xhigh"),
        (Tier::Sol, Some(Effort::Xhigh), "sol", "xhigh"),
        (Tier::Sol, Some(Effort::Max), "sol", "max"),
        (Tier::Astra, Some(Effort::High), "sol", "xhigh"),
        (Tier::Astra, Some(Effort::Xhigh), "sol", "xhigh"),
    ];
    for (tier, effort, expected_tier, expected_effort) in cases {
        let (dir, brief) = setup();
        let p = dir.path();
        assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
        write_snapshot(
            p,
            &RoutingSnapshot {
                unit: "origin".into(),
                attempt_id: "a".into(),
                role: "worker".into(),
                tier: Some(tier),
                effort,
                risk: Some(Risk::Standard),
                model: String::new(),
                rule: Rule::Brief,
                reason: String::new(),
                settings_version: None,
            },
        )
        .unwrap();
        let out = add(p, "fix", &brief, Some("origin"), true);
        assert_eq!(out.exit_code, 0, "{}", out.stderr);
        let value: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
        assert_eq!(
            value["routing"]["tier"], expected_tier,
            "{tier:?}/{effort:?}"
        );
        assert_eq!(
            value["routing"]["effort"], expected_effort,
            "{tier:?}/{effort:?}"
        );
    }
}

#[test]
fn escalates_sol_high_to_xhigh() {
    use axiom::codex::routing::{
        read_fix, write_snapshot, Effort, Risk, RoutingSnapshot, Rule, Tier,
    };
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
    write_snapshot(
        p,
        &RoutingSnapshot {
            unit: "origin".into(),
            attempt_id: "a".into(),
            role: "worker".into(),
            tier: Some(Tier::Sol),
            effort: Some(Effort::High),
            risk: Some(Risk::Standard),
            model: String::new(),
            rule: Rule::Brief,
            reason: String::new(),
            settings_version: None,
        },
    )
    .unwrap();
    let out = add(p, "fix", &brief, Some("origin"), true);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let v: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(v["routing"]["tier"], "sol");
    assert_eq!(v["routing"]["effort"], "xhigh");
    assert_eq!(v["routing"]["rule"], "fix_escalation");
    let record = read_fix(p, "fix").unwrap().unwrap();
    assert_eq!(record.parent_tier, Some(Tier::Sol));
    assert_eq!(record.parent_effort, Some(Effort::High));
    assert!(fs::read_to_string(&brief)
        .unwrap()
        .starts_with("GOAL g\nTIER sol\nEFFORT xhigh\n"));
}

#[test]
fn exception_needs_both_flags() {
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
    let before = snapshot(p);
    for extra in [
        vec!["--routing", "sol/high"],
        vec!["--reason", "x"],
        vec!["--routing", "sol/high", "--reason", " "],
        vec!["--routing", "sol/ultra", "--reason", "x"],
    ] {
        let mut args = vec![
            "unit", "add", "fix", "--track", "core", "--brief", &brief, "--fixes", "origin",
        ];
        args.extend(extra);
        let out = call(p, &args, false);
        assert!(out.stderr.contains("invalid_argument"), "{}", out.stderr);
        assert_eq!(snapshot(p), before);
        assert!(!p.join("routing/fix.fix.json").exists());
    }
    let out = call(
        p,
        &[
            "unit",
            "add",
            "other",
            "--track",
            "core",
            "--brief",
            &brief,
            "--routing",
            "sol/high",
            "--reason",
            "x",
        ],
        false,
    );
    assert!(out.stderr.contains("invalid_argument"), "{}", out.stderr);
    assert_eq!(snapshot(p), before);
}

use axiom::codex::routing::{self, Effort, Risk, RoutingSnapshot, Rule, Tier};
fn parent(p: &Path, tier: Tier, effort: Effort, risk: Risk) {
    routing::write_snapshot(
        p,
        &RoutingSnapshot {
            unit: "origin".into(),
            attempt_id: "a".into(),
            role: "worker".into(),
            tier: Some(tier),
            effort: Some(effort),
            risk: Some(risk),
            model: String::new(),
            rule: Rule::Brief,
            reason: String::new(),
            settings_version: None,
        },
    )
    .unwrap();
}
fn exception(p: &Path, brief: &str, route: &str, reason: &str) -> Output {
    call(
        p,
        &[
            "unit",
            "add",
            "fix",
            "--track",
            "core",
            "--brief",
            brief,
            "--fixes",
            "origin",
            "--routing",
            route,
            "--reason",
            reason,
        ],
        true,
    )
}
#[test]
fn sol_xhigh_without_failed_rounds_stays_on_sol() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Sol, Effort::Xhigh, Risk::Standard);
    let o = add(p, "fix", &b, Some("origin"), true);
    assert_eq!(o.exit_code, 0, "{}", o.stderr);
    let v: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["routing"]["tier"], "sol");
    assert_eq!(v["routing"]["effort"], "xhigh");
    assert!(fs::read_to_string(b)
        .unwrap()
        .starts_with("GOAL g\nTIER sol\nEFFORT xhigh\n"));
}
#[test]
fn parent_from_map_when_no_snapshot() {
    for (lines, snap, expected) in [
        (
            "  default sol/high standard reason\n  origin terra/medium trivial reason",
            false,
            "high",
        ),
        ("  default sol/high standard reason", false, "xhigh"),
        ("  default sol/high standard reason", true, "high"),
    ] {
        let (d, b) = setup();
        let p = d.path();
        assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
        fs::write(p.join("modules.md"),format!("## core\nPURPOSE x\nPATHS src/a\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\nROUTING\n{lines}\n")).unwrap();
        if snap {
            parent(p, Tier::Terra, Effort::Medium, Risk::Trivial);
        }
        let o = add(p, "fix", &b, Some("origin"), true);
        assert_eq!(o.exit_code, 0, "{}", o.stderr);
        let v: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
        assert_eq!(v["routing"]["tier"], "sol");
        assert_eq!(v["routing"]["effort"], expected);
    }
}
#[test]
fn explicit_exception() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Sol, Effort::Xhigh, Risk::Standard);
    let o = exception(p, &b, "astra/high", "needs astra");
    assert_eq!(o.exit_code, 0, "{}", o.stderr);
    let v: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["routing"]["rule"], "plan_exception");
    assert_eq!(v["routing"]["reason"], "needs astra");
    assert_eq!(v["routing"]["tier"], "astra");
    assert_eq!(v["routing"]["effort"], "high");
    let r = routing::read_fix(p, "fix").unwrap().unwrap();
    assert_eq!(
        (r.tier, r.effort, r.rule, r.reason.as_str()),
        (
            Tier::Astra,
            Effort::High,
            Rule::PlanException,
            "needs astra"
        )
    );
    assert!(fs::read_to_string(b)
        .unwrap()
        .starts_with("GOAL g\nTIER astra\nEFFORT high\n"));
}
#[test]
fn exception_rubric_violation() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Sol, Effort::Xhigh, Risk::Parser);
    let before = snapshot(p);
    let o = exception(p, &b, "terra/medium", "x");
    assert!(o.stderr.contains("routing_rubric"), "{}", o.stderr);
    assert_eq!(snapshot(p), before);
}
#[test]
fn saturated_parent() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Astra, Effort::Max, Risk::Standard);
    let before = snapshot(p);
    let o = add(p, "fix", &b, Some("origin"), false);
    assert!(o.stderr.contains("escalation_saturated"), "{}", o.stderr);
    assert_eq!(snapshot(p), before);
    assert!(routing::read_fix(p, "fix").unwrap().is_none());
    let o = exception(p, &b, "astra/max", "x");
    assert_eq!(o.exit_code, 0, "{}", o.stderr);
}
#[test]
fn brief_line_mismatch() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Sol, Effort::Xhigh, Risk::Standard);
    fs::write(&b, "GOAL g\nTIER astra\nSCOPE src/a\nVERIFY echo ok\n").unwrap();
    let before = snapshot(p);
    let o = add(p, "fix", &b, Some("origin"), false);
    assert!(o.stderr.contains("routing_mismatch"), "{}", o.stderr);
    assert_eq!(snapshot(p), before);
    fs::write(
        &b,
        "GOAL g\nTIER sol\nEFFORT xhigh\nSCOPE src/a\nVERIFY echo ok\n",
    )
    .unwrap();
    let o = add(p, "fix", &b, Some("origin"), false);
    assert_eq!(o.exit_code, 0, "{}", o.stderr);
    let t = fs::read_to_string(b).unwrap();
    assert_eq!(t.matches("TIER ").count(), 1);
    assert_eq!(t.matches("EFFORT ").count(), 1);
}
#[test]
fn duplicate_add_writes_no_record() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    let before = snapshot(p);
    assert_ne!(add(p, "origin", &b, Some("origin"), false).exit_code, 0);
    assert_eq!(snapshot(p), before);
    assert!(routing::read_fix(p, "origin").unwrap().is_none());
}
#[test]
fn concurrent_adds_one_record() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    let r = std::thread::scope(|s| {
        let a = s.spawn(|| add(p, "one", &b, Some("origin"), false));
        let c = s.spawn(|| add(p, "two", &b, Some("origin"), false));
        [a.join().unwrap(), c.join().unwrap()]
    });
    assert_eq!(r.iter().filter(|o| o.exit_code == 0).count(), 1);
    assert_eq!(
        ["one", "two"]
            .iter()
            .filter(|id| routing::read_fix(p, id).unwrap().is_some())
            .count(),
        1
    );
}
#[test]
fn third_round_unchanged() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    assert_eq!(add(p, "one", &b, Some("origin"), false).exit_code, 0);
    assert_eq!(add(p, "two", &b, Some("one"), false).exit_code, 0);
    let before = snapshot(p);
    let o = add(p, "three", &b, Some("two"), false);
    assert!(o.stderr.contains("fix_rounds"), "{}", o.stderr);
    assert_eq!(snapshot(p), before);
    assert!(routing::read_fix(p, "three").unwrap().is_none());
    assert_eq!(fixed_unit(p, "two").unwrap().as_deref(), Some("one"));
}

mod common;
fn dispatch_fixture() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf, axiom::bridge::Bridge) {
    dispatch_fixture_with_fake_flags(&[])
}

fn dispatch_fixture_with_fake_flags(flags: &[&str]) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf, axiom::bridge::Bridge) {
    let d = tempfile::tempdir().unwrap();
    let repo = d.path().join("repo");
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::write(repo.join("src/mod.py"), "fixture").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "src/mod.py"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "fixture",
        ],
    ] {
        assert!(axiom::base::proc::cmd("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap()
            .success());
    }
    let p = axiom::orch::store_for(d.path(), "demo").unwrap();
    fs::create_dir_all(&p).unwrap();
    ok(&p, &["init"], false);
    fs::write(
        p.join("modules.md"),
        "## core\nPURPOSE x\nPATHS src/mod.py\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n",
    )
    .unwrap();
    let log = d.path().join("codex.log");
    let wrapper = d.path().join("fake.py");
    fs::write(&wrapper,"import os,runpy,sys\nos.environ['FAKE_CODEX_LOG']=sys.argv[1]\nos.environ['FAKE_CODEX_MODELS']='gpt-6.2-sol,gpt-6.2-astra'\nsys.argv=sys.argv[2:]\nrunpy.run_path(sys.argv[0],run_name='__main__')\n").unwrap();
    let mut cfg = axiom::bridge::Config::from_home(Some(d.path().into()));
    let mut cmd = vec![
        common::python(),
        wrapper.to_string_lossy().into_owned(),
        log.to_string_lossy().into_owned(),
        common::repo_root()
            .join("tests/fakes/fake_codex.py")
            .to_string_lossy()
            .into_owned(),
    ];
    cmd.extend(flags.iter().map(|flag| flag.to_string()));
    cfg.codex = Ok(cmd);
    cfg.wsl = None;
    cfg.on_windows = false;
    (d, repo, p, axiom::bridge::Bridge::new(cfg))
}

fn dispatch_brief(store: &Path, unit: &str, verify: &str) -> String {
    let path = store.join(format!("{unit}.brief"));
    let risk = if unit == "origin" { "RISK novel\n" } else { "" };
    fs::write(&path, format!("GOAL g\n{risk}SCOPE src/mod.py\nVERIFY {verify}\n")).unwrap();
    path.to_string_lossy().into_owned()
}

fn ensure_dispatch_arena(store: &Path, unit: &str) {
    if unit_brief(store, unit).unwrap().risk.as_deref() == Some("novel")
        && axiom::engine::arena::active(store, unit).unwrap().is_none()
    {
        arena_fixture::close_design(store, unit);
    }
}

fn dispatch(bridge: &axiom::bridge::Bridge, repo: &Path, unit: &str) -> serde_json::Value {
    let store = axiom::orch::store_for(repo.parent().unwrap(), "demo").unwrap();
    ensure_dispatch_arena(&store, unit);
    let result = axiom::bridge::call(
        bridge,
        "codex_run",
        &serde_json::json!({"project":"demo","unit":unit,"role":"terra","cwd":repo}),
    )["structuredContent"]
        .clone();
    if result["state"] == "failed" {
        let tree = axiom::orch::snapshot(repo, &["src/mod.py".into()]);
        fs::write(
            store.join(format!("reports/{unit}.verdict.json")),
            serde_json::json!({
                "unit": unit, "tree": tree, "verdict":"fail",
                "findings":[{"class":"real_defect","severity":"major","text":"fixture VERIFY regression"}]
            }).to_string(),
        ).unwrap();
    }
    result
}

fn gate_worker(brief: &str, gate: &Path) {
    let text = fs::read_to_string(brief).unwrap();
    fs::write(brief, format!("{text}CONTEXT\nFAKE_GATE {}\n", gate.display())).unwrap();
}

fn wait_for_turn(log: &Path, run: &std::thread::ScopedJoinHandle<'_, serde_json::Value>) {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if fs::read_to_string(log).is_ok_and(|raw| raw.contains("\"turn/start\"")) {
            return;
        }
        assert!(!run.is_finished() && Instant::now() < deadline, "worker did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn assert_dispatch(log: &Path, model: &str, effort: &str) {
    let raw = fs::read_to_string(log).unwrap();
    let last = |method: &str, field: &str| {
        raw.lines().rev()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .find(|entry| entry["method"] == method)
            .unwrap()["params"][field].clone()
    };
    assert_eq!(last("thread/start", "model"), model, "launched model");
    assert_eq!(last("turn/start", "effort"), effort, "launched effort");
}

#[test]
#[cfg(debug_assertions)]
fn parent_dispatch_after_interruption_uses_original_shared_brief() {
    let (dir, repo, store, bridge) = dispatch_fixture();
    let brief = dispatch_brief(&store, "origin", "echo ok");
    let before = fs::read(&brief).unwrap();
    assert_eq!(add(&store, "origin", &brief, None, false).exit_code, 0);
    parent(&store, Tier::Sol, Effort::Xhigh, Risk::Novel);
    ensure_dispatch_arena(&store, "origin");
    crash_add_fix(&store, &brief, "fix_brief", &["--routing", "astra/xhigh", "--reason", "recorded judgement"]);
    assert_ne!(fs::read(&brief).unwrap(), before, "shared brief rewrite must be reached");
    let result = dispatch(&bridge, &repo, "origin");
    assert_eq!(result["model"], "gpt-6.2-sol", "parent dispatch must keep its original route: {result}");
    assert_dispatch(&dir.path().join("codex.log"), "gpt-6.2-sol", "xhigh");
    assert_eq!(fs::read(&brief).unwrap(), before);
    assert!(evidence(&store, "fix").unwrap().is_empty());
}

#[test]
fn astra_escalation_requires_recorded_judgement_or_two_failed_sol_rounds() {
    let (d, repo, store, bridge) = dispatch_fixture();
    let log = d.path().join("codex.log");
    let origin = dispatch_brief(&store, "origin", "exit 1");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    let first = dispatch(&bridge, &repo, "origin");
    assert_eq!(first["state"], "failed", "origin must fail VERIFY: {first}");
    assert_dispatch(&log, "gpt-6.2-sol", "xhigh");

    let fix = dispatch_brief(&store, "fix1", "exit 1");
    let out = add(&store, "fix1", &fix, Some("origin"), false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let record = routing::read_fix(&store, "fix1").unwrap().unwrap();
    assert_eq!((record.tier, record.effort), (Tier::Sol, Effort::Xhigh),
        "one failed Sol round must stay on Sol");
    let second = dispatch(&bridge, &repo, "fix1");
    assert_eq!(second["state"], "failed", "first fix must fail VERIFY: {second}");
    assert_dispatch(&log, "gpt-6.2-sol", "xhigh");

    let fix = dispatch_brief(&store, "fix2", "echo ok");
    let out = add(&store, "fix2", &fix, Some("fix1"), false);
    assert_eq!(out.exit_code, 0, "a generated fix must carry the parent risk: {}", out.stderr);
    let record = routing::read_fix(&store, "fix2").unwrap().unwrap();
    assert_eq!((record.tier, record.effort, record.rule), (Tier::Astra, Effort::Xhigh, Rule::FixEscalation),
        "two failed Sol rounds on the fix chain permit Astra");
    let last = dispatch(&bridge, &repo, "fix2");
    assert_eq!(last["state"], "built", "{last}");
    assert_dispatch(&log, "gpt-6.2-astra", "xhigh");
}

#[test]
fn successful_round_does_not_count_as_a_sol_failure() {
    let (d, repo, store, bridge) = dispatch_fixture();
    let origin = dispatch_brief(&store, "origin", "echo ok");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    let result = dispatch(&bridge, &repo, "origin");
    assert_eq!(result["state"], "built", "{result}");
    let fix = dispatch_brief(&store, "fix", "exit 1");
    let out = add(&store, "fix", &fix, Some("origin"), false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let failed = dispatch(&bridge, &repo, "fix");
    assert_eq!(failed["state"], "failed", "{failed}");
    let routes = axiom::orch::receipts::read_routing(&store).unwrap();
    for (unit, report) in [("origin", result), ("fix", failed)] {
        assert!(routes.iter().any(|route| route.unit == unit
            && report["attempt_id"] == route.attempt && route.tier.as_deref() == Some("sol")),
            "{unit} must have matching Sol routing evidence");
    }
    let next = dispatch_brief(&store, "next", "echo ok");
    let out = add(&store, "next", &next, Some("fix"), false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let record = routing::read_fix(&store, "next").unwrap().unwrap();
    assert_eq!((record.tier, record.effort), (Tier::Sol, Effort::Xhigh),
        "one success and one failure on an evidenced chain must stay on Sol");
    let next = dispatch(&bridge, &repo, "next");
    assert_eq!(next["state"], "built", "{next}");
    assert_dispatch(&d.path().join("codex.log"), "gpt-6.2-sol", "xhigh");
}

#[test]
fn routing_receipt_io_failure_resumes_the_same_sol_round() {
    for name in ["routing.jsonl", "routing.lock"] {
        let (d, repo, store, bridge) = dispatch_fixture();
        let origin = dispatch_brief(&store, "origin", "exit 1");
        let gate = d.path().join("finish-turn");
        gate_worker(&origin, &gate);
        assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
        ensure_dispatch_arena(&store, "origin");
        let blocked = store.join("receipts").join(name);
        let stopped = std::thread::scope(|scope| {
            let run = scope.spawn(|| dispatch(&bridge, &repo, "origin"));
            wait_for_turn(&d.path().join("codex.log"), &run);
            fs::create_dir(&blocked).unwrap();
            fs::write(&gate, "go").unwrap();
            run.join().unwrap()
        });
        assert_eq!(stopped["error"]["kind"], "io",
            "{name}: routing receipt IO must stop before settling: {stopped}");
        let attempt = routing::read_snapshot(&store, "origin").unwrap().unwrap().attempt_id;
        let receipts = fs::read_to_string(store.join("receipts/attempts.jsonl")).unwrap();
        assert!(receipts.lines().all(|line| {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            row["attempt_id"] != attempt || row["kind"] != "settle"
        }), "{name}: attempt was settled before the routing receipt");
        fs::remove_dir(&blocked).unwrap();
        let resumed = dispatch(&bridge, &repo, "origin");
        assert_eq!(resumed["state"], "failed", "{name}: {resumed}");
        assert_eq!(resumed["attempt_id"], attempt, "{name}: resume the same attempt");
        let routes = axiom::orch::receipts::read_routing(&store).unwrap();
        assert_eq!(routes.iter().filter(|r| r.unit == "origin" && r.attempt == attempt).count(), 1, "{name}");
        let calls = fs::read_to_string(d.path().join("codex.log")).unwrap();
        assert_eq!(calls.lines().filter(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["method"] == "turn/start"
        }).count(), 1, "{name}: recovery must not run the worker again");

        if name == "routing.lock" {
            let fix = dispatch_brief(&store, "fix", "exit 1");
            let out = add(&store, "fix", &fix, Some("origin"), false);
            assert_eq!(out.exit_code, 0, "{}", out.stderr);
            let failed = dispatch(&bridge, &repo, "fix");
            assert_eq!(failed["state"], "failed", "{failed}");
            let next = dispatch_brief(&store, "next", "echo ok");
            let out = add(&store, "next", &next, Some("fix"), false);
            assert_eq!(out.exit_code, 0, "{}", out.stderr);
            let record = routing::read_fix(&store, "next").unwrap().unwrap();
            assert_eq!(record.tier, Tier::Astra, "the recovered Sol failure must count once for escalation");
        }
    }
}

#[test]
#[cfg(windows)]
fn routing_receipt_failure_with_blocked_claim_write_resumes_the_checkpoint() {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, repo, store, bridge) = dispatch_fixture();
    let gate = dir.path().join("finish-turn");
    let brief = dispatch_brief(&store, "origin", "exit 1");
    gate_worker(&brief, &gate);
    assert_eq!(add(&store, "origin", &brief, None, false).exit_code, 0);
    ensure_dispatch_arena(&store, "origin");
    let blocked = store.join("receipts/routing.jsonl");
    let log = dir.path().join("codex.log");
    let (stopped, claims) = std::thread::scope(|scope| {
        let run = scope.spawn(|| dispatch(&bridge, &repo, "origin"));
        wait_for_turn(&log, &run);
        fs::create_dir(&blocked).unwrap();
        let claims = fs::OpenOptions::new().read(true).share_mode(3).open(store.join("claims.tsv"));
        fs::write(&gate, "go").unwrap();
        (run.join().unwrap(), claims.unwrap())
    });
    assert_eq!(stopped["error"]["kind"], "io", "both writes must fail before settlement: {stopped}");
    let checkpoint: serde_json::Value = serde_json::from_slice(&fs::read(store.join("checkpoints/origin.json")).unwrap()).unwrap();
    assert_eq!(checkpoint["pid"], 0, "suspension must reach its checkpoint write");
    assert_eq!(checkpoint["stage"], "worker_done");
    drop(claims);
    fs::remove_dir(&blocked).unwrap();
    let recovered = dispatch(&bridge, &repo, "origin");
    assert_eq!(recovered["attempt_id"], checkpoint["attempt_id"],
        "a failed claims.tsv write must allow the same checkpoint to resume: {recovered}");
    assert_eq!(recovered["state"], "failed", "{recovered}");
    assert_eq!(fs::read_to_string(log).unwrap().matches("\"turn/start\"").count(), 1);
    assert_eq!(axiom::orch::receipts::read_routing(&store).unwrap().len(), 1);
}

#[test]
fn bridge_role_spend_preserves_unknown_codex_tokens() {
    let (_d, repo, store, bridge) = dispatch_fixture_with_fake_flags(&["--fake-usage=none"]);
    let origin = dispatch_brief(&store, "origin", "exit 1");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    let report = dispatch(&bridge, &repo, "origin");
    assert_eq!(report["state"], "failed", "{report}");
    let events = axiom::orch::events::read_events(&store, 0).unwrap();
    let rows: Vec<_> = events.iter().filter(|e| e.kind == "role_spend"
        && e.data["call"] == "codex_run" && e.data["attempt_id"] == report["attempt_id"]).collect();
    assert_eq!(rows.len(), 1);
    for field in ["input_tokens", "output_tokens", "usd"] {
        assert_eq!(rows[0].data.get(field), Some(&serde_json::Value::Null),
            "missing Bridge Codex {field} must be recorded as null");
    }
}

fn two_failed_rounds() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf, axiom::bridge::Bridge, String) {
    let (d, repo, store, bridge) = dispatch_fixture();
    let origin = dispatch_brief(&store, "origin", "exit 1");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    let result = dispatch(&bridge, &repo, "origin");
    assert_eq!(result["state"], "failed", "{result}");
    let first = dispatch_brief(&store, "fix", "exit 1");
    let out = exception(&store, &first, "sol/max", "reproduce with Sol");
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let result = dispatch(&bridge, &repo, "fix");
    assert_eq!(result["state"], "failed", "{result}");
    let attempt = result["attempt_id"].as_str().unwrap().to_owned();
    (d, repo, store, bridge, attempt)
}

#[test]
fn unreadable_attempt_evidence_refuses_before_fix_persistence() {
    let (_d, _, store, _, _) = two_failed_rounds();
    let attempt_log = store.join("receipts/attempts.jsonl");
    fs::write(attempt_log, "invalid attempt evidence\n").unwrap();
    let next = dispatch_brief(&store, "next", "echo ok");
    let before = snapshot(&store);
    let out = add(&store, "next", &next, Some("fix"), false);
    assert!(out.exit_code != 0 && out.stderr.contains("attempts.jsonl"),
        "invalid attempt evidence must refuse the fix: {out:?}");
    assert_eq!(snapshot(&store), before);
}

#[test]
fn stale_attempt_on_fix_chain_does_not_count_as_a_failure() {
    let (d, repo, store, bridge, second_attempt) = two_failed_rounds();
    let mut origin = routing::read_snapshot(&store, "origin").unwrap().unwrap();
    origin.attempt_id = second_attempt;
    routing::write_snapshot(&store, &origin).unwrap();
    let next = dispatch_brief(&store, "next", "echo ok");
    let out = add(&store, "next", &next, Some("fix"), false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let record = routing::read_fix(&store, "next").unwrap().unwrap();
    assert_eq!(record.tier, Tier::Sol, "another unit's attempt must not count");
    let result = dispatch(&bridge, &repo, "next");
    assert_eq!(result["state"], "built", "{result}");
    assert_dispatch(&d.path().join("codex.log"), "gpt-6.2-sol", "max");
}

#[test]
fn recorded_judgement_can_launch_astra_without_failed_rounds() {
    let (d, repo, store, bridge) = dispatch_fixture();
    let origin = dispatch_brief(&store, "origin", "echo ok");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    parent(&store, Tier::Sol, Effort::Xhigh, Risk::Novel);
    let fix = dispatch_brief(&store, "fix", "echo ok");
    let result = exception(&store, &fix, "astra/high", "owner authorised Astra");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let record = routing::read_fix(&store, "fix").unwrap().unwrap();
    assert_eq!((record.tier, record.rule, record.reason.as_str()),
        (Tier::Astra, Rule::PlanException, "owner authorised Astra"));
    let result = dispatch(&bridge, &repo, "fix");
    assert_eq!(result["state"], "built", "{result}");
    assert_dispatch(&d.path().join("codex.log"), "gpt-6.2-astra", "high");
}
