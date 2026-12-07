#[test]
fn orch_selfcheck_refuses_a_matrix_row_that_ran_no_test() {
    use axiom::bridge::call;
    // RED fails a named test; once implemented, the row skips its only test and exits 0.
    let vacuous = "import pathlib, unittest\nclass Matrix(unittest.TestCase):\n    def test_case(self):\n        if pathlib.Path('src/implemented').exists():\n            self.skipTest('implemented')\n        self.assertTrue(False)\nunittest.main(verbosity=2)\n";
    let f = Fixture::new(pass_answer(), "");
    let (bridge, first) = built_through_bridge_with(&f, vacuous);
    assert_eq!(first["error"]["kind"], "matrix_not_run", "{first}");
    let rows = || orch::evidence(&f.store, "one").unwrap();
    assert_eq!(orch::derive_state(&rows(), false), "built");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Missing);
    let tree = orch::snapshot(&f.repo, &["src/".into()]);
    assert!(rows().iter().any(|r| r.kind == "matrix-not-run" && r.exit_code == 0 && r.commit == tree), "the vacuous row exited 0 on the current files");
    // The recovery runs the matrix gate again, which refuses the vacuous row: no self-check.
    fs::write(&f.log, "").unwrap();
    let refused = call(&bridge, "orch", &json!({"project":"demo","args":["selfcheck","one","--repo",f.repo]}))["structuredContent"].clone();
    assert_eq!(refused["status"], "failed", "{refused}");
    assert_eq!(refused["error"]["kind"], "matrix_not_run", "{refused}");
    assert!(logged_turns(&f).is_empty(), "no self-check turn");
    assert!(!rows().iter().any(|r| r.kind == "selfcheck"), "no selfcheck row");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Missing);
}
#[test]
fn orch_selfcheck_refuses_units_it_cannot_judge() {
    use axiom::bridge::call;
    let f = Fixture::new(answer("untested"), "");
    let (bridge, first) = built_through_bridge(&f);
    assert_eq!(first["error"]["kind"], "selfcheck_required", "{first}");
    let call_orch = |args: Value| call(&bridge, "orch", &json!({"project":"demo","args":args}))["structuredContent"].clone();
    assert_eq!(call_orch(json!(["selfcheck","one"]))["error"]["kind"], "invalid_argument");
    assert_eq!(call_orch(json!(["selfcheck","ghost","--repo",f.repo]))["error"]["kind"], "not_found");
    // Files in SCOPE changed after VERIFY: the check would judge unverified files.
    fs::write(f.repo.join("src/extra.py"), "x = 1\n").unwrap();
    fs::write(&f.log, "").unwrap();
    let stale = call_orch(json!(["selfcheck","one","--repo",f.repo]));
    assert_eq!(stale["error"]["kind"], "verify_required", "{stale}");
    assert!(stale["error"]["message"].as_str().unwrap().contains(r#"orch ["verify", "one", "--repo", <dir>]"#), "{stale}");
    assert!(logged_turns(&f).is_empty());
    // The CLI has no Codex app server and points at the bridge instead.
    let mut command = Command::new(env!("CARGO_BIN_EXE_axiom"));
    let out = common::set_home(&mut command, f._temp.path())
        .args(["orch", "--store"]).arg(&f.store)
        .args(["selfcheck", "one", "--repo"]).arg(&f.repo)
        .env_remove("ORCH_STORE").output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("bridge orch tool"), "{}", String::from_utf8_lossy(&out.stderr));
}
#[test]
fn rerun_after_a_missing_selfcheck_report_finds_the_base_in_the_run_row() {
    let f = Fixture::new(answer("untested"), "");
    let (_bridge, first) = built_through_bridge(&f);
    assert_eq!(first["error"]["kind"], "selfcheck_required", "{first}");
    let attempt = orch::current_attempt(&f.store, "one").unwrap().expect("routed attempt");
    let _ = fs::remove_file(f.store.join("checkpoints/one.json"));
    for entry in fs::read_dir(f.store.join("reports")).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_string_lossy().contains("selfcheck") {
            fs::remove_file(path).unwrap();
        }
    }
    set_answer(&f, &answer("untested"), &pass_answer());
    let rerun = self_check::rerun(&f.server, Some(f._temp.path()), &f.store, "one", &f.repo);
    let rerun = rerun.unwrap_or_else(|e| panic!("a rerun with no report and no checkpoint must recover the base from the run row: {}", e.message));
    assert_eq!(rerun.attempt_id, attempt, "the rerun judges the same attempt");
    assert_eq!(f.report()["status"], "pass");
}

#[test]
fn recheck_records_new_coverage_on_unchanged_files_without_blocking() {
    let original = answer("untested");
    let f = Fixture::new(original.clone(), "");
    assert_eq!(f.run().status, "fail");
    let response = json!({"status":"fail","changed":false,"fixed":0,"findings":[
        {"kind":"untested","reference":"previous:1","detail":"the existing test exercises the missing branch","fixed":true},
        {"kind":"untested","reference":"src/test.py::other_case","detail":"unrelated mutation idea","fixed":false}
    ]});
    set_answer(&f, &original, &response);
    assert_eq!(f.run().status, "pass", "{}", f.report());
    assert_eq!(f.report()["follow_ups"][0]["reference"], "src/test.py::other_case");
}

#[test]
fn a_previous_contract_mismatch_remains_until_explicitly_answered() {
    let original = answer("contract_mismatch");
    let f = Fixture::new(original.clone(), "");
    assert_eq!(f.run().status, "fail");
    set_answer(&f, &original, &pass_answer());
    let rerun = f.run();
    assert_eq!(rerun.status, "fail");
    assert_eq!(rerun.findings[0].kind, "contract_mismatch");
}

#[test]
fn a_new_coverage_hole_in_changed_behavior_still_blocks() {
    let original = answer("untested");
    let f = Fixture::new(original.clone(), "");
    assert_eq!(f.run().status, "fail");
    fs::write(f.repo.join("src/test.py"), "# edited after the first self-check\n").unwrap();
    let response = json!({"status":"fail","changed":false,"fixed":0,"findings":[
        {"kind":"untested","reference":"previous:1","detail":"existing test exercises it","fixed":true},
        {"kind":"untested","reference":"src/test.py::new_branch","detail":"new behavior lacks a test","fixed":false}
    ]});
    set_answer(&f, &original, &response);
    let rerun = f.run();
    assert_eq!(rerun.status, "fail");
    assert_eq!(rerun.findings.len(), 1);
    assert_eq!(rerun.findings[0].reference, "src/test.py::new_branch");
    assert_eq!(f.report()["follow_ups"], json!([]));
}

fn twice_failed_coverage() -> (Fixture, axiom::bridge::Bridge) {
    use axiom::bridge::call;
    let f = Fixture::new(answer("untested"), "");
    let (worker, initial) = built_through_bridge(&f);
    assert_eq!(initial["error"]["kind"], "selfcheck_required", "{initial}");
    let args = json!({"project":"demo","args":["selfcheck","one","--repo",f.repo]});
    let unchanged = json!({"status":"fail","changed":false,"fixed":0,"findings":[
        {"kind":"untested","reference":"previous:1","detail":"supplemental case could still be added","fixed":false}
    ]});
    set_answer(&f, &answer("untested"), &unchanged);
    let rerun = call(&worker, "orch", &args)["structuredContent"].clone();
    assert_eq!(rerun["error"]["kind"], "selfcheck_failed", "{rerun}");
    (f, worker)
}

#[test]
fn coverage_waiver_uses_dual_judgment_and_keeps_the_original_report() {
    use axiom::bridge::{call, Bridge, Config};
    let (f, worker) = twice_failed_coverage();
    let prior = f.report();
    let git = |args: &[&str]| {
        let output = axiom::base::proc::cmd("git").args(args).current_dir(&f.repo).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["add", "src"]);
    git(&["-c","user.name=T","-c","user.email=t@t","commit","-qm","fixture","-m","Keep the named matrix check."]);
    let commit = git(&["rev-parse", "HEAD"]);
    let premise = orch::premise::record(&f.store, "one", "The named check tests the behavior.", "git hash-object src/matrix.py").unwrap();
    assert_eq!(premise["exit_code"], 0, "{premise}");
    let original = git(&["rev-parse", "HEAD~1"]);
    let check = format!("git diff --exit-code {original} {commit} -- src");
    let failed = orch::premise::record(&f.store, "one", "The superseding premise fails.", &check).unwrap();
    assert_eq!(failed["exit_code"], 1, "{failed}");
    let denied = call(&worker, "orch", &json!({"project":"demo",
        "args":["selfcheck","one","--repo",f.repo,"--waive-coverage"]}))["structuredContent"].clone();
    assert_eq!(denied["error"]["kind"], "premise_check", "{denied}");
    assert_eq!(orch::premise::record(&f.store, "one", "The named check tests the behavior.", "git hash-object src/matrix.py").unwrap()["exit_code"], 0);

    let script = f._temp.path().join("waiver-script.json");
    fs::write(&script, json!([
        {"match":"AXIOM-ENGINE co_core fix_rounds","reply":{"choice":"adjudicate","reason":"the matrix passed"}},
        {"match":"AXIOM-ENGINE adjudicator fix_rounds","reply":{
            "decision":"waive","reason":"the matrix exercises the required behavior","evidence":["E1","E2"],
            "why_answer":{"cited":[{"source":"premise:one","quote":"The named check tests the behavior."}],"inferred":[],"unanswered":[]}
        }}
    ]).to_string()).unwrap();
    let bridge = Bridge::new(Config {
        data_home: Some(f._temp.path().into()),
        codex: Ok(common::fake_codex(&[&format!("--fake-script={}", script.display())])),
        wsl: None,
        on_windows: cfg!(windows),
    });
    let waiver = call(&bridge, "orch", &json!({"project":"demo",
        "args":["selfcheck","one","--repo",f.repo,"--waive-coverage"]}))["structuredContent"].clone();
    assert_eq!(waiver["status"], "completed", "{waiver}");
    assert_eq!(waiver["dual_core"], "Agree", "{waiver}");
    assert_eq!(waiver["next"], "review", "{waiver}");
    assert_eq!(f.report()["findings"], json!([]));
    assert_eq!(f.report()["waiver"]["findings"], prior["findings"]);
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Passed);
}

fn coverage_owner_request() -> (Fixture, u64) {
    use axiom::engine::adjudicator::{adjudicate, Case, Outcome};
    let (f, _) = twice_failed_coverage();
    let premise = orch::premise::record(&f.store, "one", "The matrix checks the behavior.", "git hash-object src/matrix.py").unwrap();
    assert_eq!(premise["exit_code"], 0, "{premise}");
    let bytes = fs::read(f.store.join("reports/one.selfcheck.json")).unwrap();
    let case = Case::SelfCheckCoverage { unit: "one".into(), report_sha256: axiom::seams::sha256_hex(&bytes) };
    assert!(matches!(adjudicate(&f.server, &f.store, &f.repo, &case, vec![], true).unwrap(), Outcome::Person { .. }));
    let request = orch::events::read_events(&f.store, 0).unwrap().into_iter().rfind(|e| e.kind == "person_request").unwrap();
    let goals = f._temp.path().join("goals");
    fs::create_dir_all(&goals).unwrap();
    fs::write(goals.join("owner.json"), json!({"wish":"Check coverage","project":"demo","cwd":f.repo,"status":"active"}).to_string()).unwrap();
    (f, request.seq)
}

fn owner_reply(f: &Fixture, seq: u64, reply: &Value) -> axiom::base::Res<()> {
    let config = axiom::session::Config::with_home(f._temp.path().to_owned());
    axiom::session::resume_target(&config, "owner", Some(&format!("person_request:{seq} {reply}"))).map(|_| ())
}

fn coverage_waive() -> Value {
    json!({"decision":"waive","reason":"The matrix covers the required behavior.",
        "why_answer":{"cited":[{"source":"premise:one","quote":"The matrix checks the behavior."}],"inferred":[],"unanswered":[]}})
}

#[test]
fn coverage_owner_waive_applies_once() {
    let (f, seq) = coverage_owner_request();
    let reply = coverage_waive();
    owner_reply(&f, seq, &reply).unwrap();
    owner_reply(&f, seq, &reply).unwrap();
    let report = f.report();
    assert_eq!(report["status"], "pass");
    assert_eq!(report["waiver"]["ruling"], seq.to_string());
    let log = orch::events::read_events(&f.store, 0).unwrap();
    let request = log.iter().find(|e| e.seq == seq).unwrap();
    let resolved: Vec<_> = log.iter().filter(|e| e.kind == "person_request_resolved").collect();
    assert_eq!(resolved.len(), 1);
    let data = &resolved[0].data;
    assert_eq!(data["request_seq"], seq);
    assert_eq!(data["on_behalf_of_person"], false);
    assert_eq!(data["why_answer"], reply["why_answer"]);
    assert_eq!(data["selfcheck_sha256"], report["waiver"]["report_sha256"]);
    assert_eq!(data["selfcheck_sha256"], request.data["selfcheck_sha256"]);
    assert!(request.data["premise"].is_object());
    assert_eq!(data["premise"], request.data["premise"]);
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Passed);
    assert_eq!(orch::evidence(&f.store, "one").unwrap().iter().filter(|r| r.kind == "selfcheck" && r.exit_code == 0).count(), 1);
}

#[test]
fn coverage_owner_block_resolves_without_waiving() {
    let (f, seq) = coverage_owner_request();
    let before = f.report();
    let block = json!({"decision":"block","reason":"Keep the finding open."});
    for invalid in [json!({"decision":"grant_fix","reason":"Try again."}), json!({"decision":"block","reason":" "})] {
        assert_eq!(owner_reply(&f, seq, &invalid).unwrap_err().kind, "invalid_argument");
    }
    owner_reply(&f, seq, &block).unwrap();
    let log = orch::events::read_events(&f.store, 0).unwrap();
    let resolution = log.iter().find(|e| e.kind == "person_request_resolved" && e.data["request_seq"] == seq).unwrap();
    assert_eq!(resolution.data["decision"], "block");
    assert_eq!(resolution.data["on_behalf_of_person"], false);
    assert_eq!(owner_reply(&f, seq, &coverage_waive()).unwrap_err().kind, "conflict");
    axiom::engine::adjudicator::overturn(&f.store, &seq.to_string(), "Revisit this decision").unwrap();
    assert_eq!(owner_reply(&f, seq, &block).unwrap_err().kind, "conflict");
    assert_eq!(f.report(), before);
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Failed);
}

#[test]
fn coverage_owner_waive_requires_a_matching_why_answer() {
    let (f, seq) = coverage_owner_request();
    let mut reply = coverage_waive();
    reply.as_object_mut().unwrap().remove("why_answer");
    assert_eq!(owner_reply(&f, seq, &reply).unwrap_err().kind, "missing_why_trail");
    let mut forged = coverage_waive();
    forged["why_answer"]["cited"][0]["quote"] = json!("absent from premise");
    assert_eq!(owner_reply(&f, seq, &forged).unwrap_err().kind, "invalid_why_answer");
    assert!(orch::events::read_events(&f.store, 0).unwrap().iter().all(|e| e.kind != "person_request_resolved"));
    assert_eq!(f.report()["status"], "fail");
}

#[test]
fn coverage_owner_waive_refuses_a_changed_report_or_premise() {
    let (f, seq) = coverage_owner_request();
    let reply = coverage_waive();
    let path = f.store.join("reports/one.selfcheck.json");
    let bytes = fs::read(&path).unwrap();
    let mut changed = f.report();
    changed["findings"][0]["detail"] = json!("Another supplemental case.");
    fs::write(&path, changed.to_string()).unwrap();
    assert_eq!(owner_reply(&f, seq, &reply).unwrap_err().kind, "conflict");
    assert_eq!(f.report(), changed);
    fs::write(&path, &bytes).unwrap();
    let premise = orch::premise::record(&f.store, "one", "A different premise.", "git hash-object src/matrix.py").unwrap();
    assert_eq!(premise["exit_code"], 0);
    assert_eq!(owner_reply(&f, seq, &reply).unwrap_err().kind, "premise_check");
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert!(orch::events::read_events(&f.store, 0).unwrap().iter().all(|e| e.kind != "person_request_resolved"));
}

#[test]
fn recheck_accepts_a_coverage_follow_up_outside_the_edited_lines() {
    let original = answer("untested");
    let f = Fixture::new(original.clone(), "");
    fs::write(f.repo.join("src/test.py"), "# stable behavior\n# previous behavior\n").unwrap();
    assert_eq!(f.run().status, "fail");
    fs::write(f.repo.join("src/test.py"), "# stable behavior\n# updated behavior\n").unwrap();
    let response = json!({"status":"fail","changed":false,"fixed":0,"findings":[
        {"kind":"untested","reference":"previous:1","detail":"existing test exercises it","fixed":true},
        {"kind":"untested","reference":"src/test.py:1::stable_case","detail":"new mutant suggestion for stable behavior","fixed":false}
    ]});
    set_answer(&f, &original, &response);
    assert_eq!(f.run().status, "pass", "{}", f.report());
    assert_eq!(f.report()["follow_ups"][0]["reference"], "src/test.py:1::stable_case");
}
