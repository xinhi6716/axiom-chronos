#[path = "common/arena.rs"]
mod arena_fixture;
mod common;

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
    record_implementation(p, "fix1");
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
            Self::with_ruling(choice, edit, None)
        }

        fn with_ruling(choice: &str, edit: bool, ruling: Option<Value>) -> Self {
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
            record_implementation(&store, "fix1");
            policy::set(&store, "dual_core", "on").unwrap();
            let script = home.path().join("fake-script.json");
            let mut replies = vec![json!({
                "match": "AXIOM-ENGINE co_core fix_rounds",
                "reply":{"choice":choice,"reason":"fixture"}
            })];
            if let Some(ruling) = ruling {
                replies.push(json!({"match":"AXIOM-ENGINE adjudicator fix_rounds","reply":ruling}));
            }
            fs::write(&script, json!(replies).to_string()).unwrap();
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

        fn owner_session(&self) -> axiom::session::Config {
            let config = axiom::session::Config::with_home(self._home.path().to_owned());
            fs::create_dir_all(config.home.join("goals")).unwrap();
            fs::write(config.home.join("goals/fix-rounds-owner.json"), json!({
                "wish":"Repair the candidate", "cwd":self.repo.path(), "project":"demo", "status":"active",
            }).to_string()).unwrap();
            config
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

    #[test]
    fn exhausted_fix_round_records_actionable_person_request() {
        let f = Fixture::with_ruling("adjudicate", false, Some(json!({
            "decision":"block","reason":"The owner must authorize one more repair.","evidence":["E1"]
        })));
        fs::write(f.store.join("reports/fix2.verify.txt"), "Repro and new repair evidence").unwrap();
        f.record_premise();
        let result = f.call(&["unit", "add", "fix3", "--track", "core", "--brief", &f.brief, "--fixes", "fix2"]);
        assert_eq!(result["adjudication"]["decision"], "block", "{result}");
        let log = axiom::orch::events::read_events(&f.store, 0).unwrap();
        let request = log.iter().find(|e| e.kind == "person_request" && e.unit.as_deref() == Some("fix2"));
        assert!(request.is_some(), "a blocked FixRounds ruling must persist a person_request: {result}");
        let request = request.unwrap();
        assert_eq!(request.data["case"], "fix_rounds");
        assert_eq!(request.data["decisions"], json!(["grant_fix", "block", "waive"]));
        assert_eq!(request.data["reason"], "The owner must authorize one more repair.");
        assert_eq!(result["person_request_seq"], request.seq);
        let request_id = request.seq.to_string();
        let pending = || {
            let path = axiom::orch::watch::write_status(&f.store).unwrap();
            let status: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            status["waiting_on_owner"].as_array().unwrap().iter()
                .find(|row| row["id"] == request_id).cloned()
        };
        let waiting = pending().unwrap();
        assert_eq!(waiting["unit"], "fix2");
        assert_eq!(waiting["decisions"], request.data["decisions"]);

        let config = f.owner_session();
        let session = "fix-rounds-owner";
        let note = format!("Reason: person_request:{}\nTried: register fix3\nEvidence: reports/fix2.verify.txt", request.seq);
        let closed = axiom::goal::set_status(&config.home, session, "blocked", Some(&note)).unwrap();
        assert_eq!(closed["goal"]["status"], "blocked");

        let resume = |decision, reason| axiom::session::resume_target(&config, session, Some(&format!(
            "person_request:{} {}", request.seq, json!({"decision":decision,"reason":reason}),
        )));
        assert!(resume("waive", "Without runtime evidence").is_err_and(|e| e.kind == "missing_runtime_artifact"));
        fs::write(f.repo.path().join("src/a"), "unverified candidate\n").unwrap();
        assert!(resume("grant_fix", "Authorize the repair").is_err_and(|e| e.kind == "premise_check"));
        fs::write(f.repo.path().join("src/a"), "candidate\n").unwrap();
        assert!(resume("grant_fix", "Authorize the repair").unwrap().0.contains("grant_fix"));
        resume("grant_fix", "Authorize the repair").unwrap();
        assert!(resume("block", "Change the answer").is_err_and(|e| e.kind == "conflict"));
        let log = axiom::orch::events::read_events(&f.store, 0).unwrap();
        let replies: Vec<_> = log.iter().filter(|event| event.kind == "person_request_resolved").collect();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].data["request_seq"], request.seq);
        assert_eq!(replies[0].data["on_behalf_of_person"], false);
        assert!(pending().is_none());

        let added = add(&f.store, "fix3", &f.brief, Some("fix2"), false);
        assert_eq!(added.exit_code, 0, "{added:?}");
        let next = add(&f.store, "fix4", &f.brief, Some("fix3"), false);
        assert!(next.stderr.contains("fix_rounds:"), "{next:?}");
    }

    #[test]
    fn owner_waive_requires_a_matching_why_and_applies_the_existing_waiver() {
        let f = Fixture::with_ruling("adjudicate", false, Some(json!({
            "decision":"block","reason":"The owner must decide.","evidence":["E1"]
        })));
        let git = |args: &[&str]| {
            let out = axiom::base::proc::cmd("git").args(args).current_dir(f.repo.path()).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["add", "src/a"]);
        git(&["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-m", "Record candidate", "-m", "Keep the checked behavior."]);
        let commit = git(&["rev-parse", "HEAD"]);
        fs::write(f.store.join("reports/fix2.verify.txt"), "Runtime evidence for the candidate").unwrap();
        f.record_premise();
        let result = f.call(&["unit", "add", "fix3", "--track", "core", "--brief", &f.brief, "--fixes", "fix2"]);
        let seq = result["person_request_seq"].as_u64().unwrap();
        f.failed_review();
        let config = f.owner_session();
        let waive = |quote: &str| axiom::session::resume_target(&config, "fix-rounds-owner", Some(&format!(
            "person_request:{seq} {}", json!({"decision":"waive","reason":"Remaining finding is safe to waive",
                "evidence":["E1"],"why_answer":{"cited":[{"source":commit,"quote":quote}],"inferred":[],"unanswered":[]}})
        )));
        assert!(waive("Unrecorded explanation").is_err_and(|e| e.kind == "invalid_why_answer"));
        assert_eq!(f.waive_count(), 0);
        waive("Keep the checked behavior.").unwrap();
        waive("Keep the checked behavior.").unwrap();
        assert_eq!(f.waive_count(), 1);
        let refused = add(&f.store, "fix3", &f.brief, Some("fix2"), false);
        assert_eq!(refused.exit_code, 1, "{refused:?}");
        assert!(fixed_unit(&f.store, "fix3").unwrap().is_none());
    }

    #[test]
    fn granted_fix_round_requires_its_standing_premise_and_admits_one_successor() {
        let f = Fixture::with_ruling("adjudicate", false, Some(json!({
            "decision":"grant_fix","reason":"The successor can repair the recorded defect.","evidence":["E1"]
        })));
        fs::write(f.store.join("reports/fix2.verify.txt"), "Repro and new repair evidence").unwrap();
        f.record_premise();
        let args = ["unit", "add", "fix3", "--track", "core", "--brief", &f.brief, "--fixes", "fix2"];
        let ruled = f.call(&args);
        assert_eq!(ruled["adjudication"]["decision"], "grant_fix", "{ruled}");
        assert!(fixed_unit(&f.store, "fix3").unwrap().is_none());
        assert_eq!(f.waive_count(), 0);

        fs::write(f.repo.path().join("src/a"), "changed after the ruling\n").unwrap();
        let stale = call(&f.store, &args, true);
        assert!(stale.stderr.contains("prerequisite must match the current standing tree"), "{stale:?}");
        assert!(fixed_unit(&f.store, "fix3").unwrap().is_none());
        fs::write(f.repo.path().join("src/a"), "candidate\n").unwrap();
        axiom::engine::adjudicator::overturn(&f.store, ruled["adjudication"]["id"].as_str().unwrap(),
            "Withdraw the grant").unwrap();
        let revoked = call(&f.store, &args, true);
        assert!(revoked.stderr.starts_with("error: fix_rounds:"), "{revoked:?}");
        let ruled = f.call(&args);
        assert_eq!(ruled["adjudication"]["decision"], "grant_fix", "{ruled}");
        let added = f.call(&args);
        assert_eq!(added["exit_code"], 0, "{added}");
        assert_eq!(fixed_unit(&f.store, "fix3").unwrap().as_deref(), Some("fix2"));
        assert_eq!(f.waive_count(), 0);
        let next = add(&f.store, "fix4", &f.brief, Some("fix3"), false);
        assert!(next.stderr.contains("fix_rounds:"), "{next:?}");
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

include!("fix_units/transactions.rs");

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
    for unit in ["fix1", "fix2"] {
        record_implementation(p, unit);
    }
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
    for unit in ["fix1", "fix2"] {
        record_implementation(p, unit);
    }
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
        record_implementation(p, id);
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

include!("fix_units/routing.rs");
