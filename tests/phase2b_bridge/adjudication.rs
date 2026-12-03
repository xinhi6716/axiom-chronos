#[test]
fn tool_fix_rounds_failure_is_adjudicated_and_applied() {
    let f = ToolFixture::new(
        json!({"severity":"major","check":"contract","evidence":"evidence.txt"}),
        "built",
    );
    let brief = f.store.join("u1.brief");
    fs::write(f.store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu0\tm\tsuperseded:u1\t\t\t\t{0}\nu1\tm\tsuperseded:u2\t\t\t\t{0}\nu2\tm\tbuilt\t\t\t\t{0}\n", brief.display())).unwrap();
    for (unit, old) in [("u1", "u0"), ("u2", "u1")] {
        orch::append_evidence(
            &f.store,
            unit,
            &orch::Evidence {
                kind: "fixes".into(),
                command: old.into(),
                exit_code: 0,
                commit: String::new(),
                ts: "2025-01-01".into(),
            },
        )
        .unwrap();
    }
    let repo = f._temp.path().join("repo");
    fs::write(repo.join("expected-fixture.txt"), "required outcome\n").unwrap();
    fs::write(repo.join(".git/info/exclude"), "/fixture-proof-python/\n").unwrap();
    let proof_python = common::compact_python(&repo.join("fixture-proof-python"));
    let staged = axiom::base::proc::cmd("git")
        .args(["add", "--", "expected-fixture.txt"])
        .current_dir(&repo)
        .output()
        .unwrap();
    success(&staged);
    let history = axiom::base::proc::cmd("git")
        .args([
            "-c", "user.name=Test", "-c", "user.email=test@example.com",
            "commit", "--amend", "-qm", "Keep the evidence fixture",
            "-m", "This records how the original reproducer was selected.",
        ])
        .current_dir(&repo)
        .output()
        .unwrap();
    success(&history);
    let tree = orch::snapshot(&repo, &["evidence.txt".into()]);
    orch::append_evidence(&f.store, "u1", &orch::Evidence {
        kind: "run".into(), command: "fixture".into(), exit_code: 0,
        commit: tree.clone(), ts: "2025-01-01".into(),
    }).unwrap();
    for (kind, command) in [("run", "gpt-6-sol"), ("verify", "test")] {
        orch::append_evidence(&f.store, "u2", &orch::Evidence {
            kind: kind.into(), command: command.into(), exit_code: 0,
            commit: tree.clone(), ts: "2025-01-01".into(),
        }).unwrap();
    }
    proof_fixture::proof_for_verify(&f.store, "u2", &proof_fixture::git_head(&repo));
    orch::append_evidence(
        &f.store,
        "u2",
        &orch::Evidence {
            kind: "review".into(),
            command: "chronos:reviewer".into(),
            exit_code: 1,
            commit: tree.clone(),
            ts: "2025-01-01".into(),
        },
    )
    .unwrap();
    fs::write(f.store.join("reports/u2.verdict.json"), json!({
        "unit":"u2", "tree":tree, "verdict":"fail", "findings":[{
            "severity":"major", "check":"contract", "evidence":"evidence.txt", "location":"evidence.txt:1",
            "command":[proof_python,"-I","-B","-c",r#"
from pathlib import Path
import sys
if Path("evidence.txt").read_bytes() != Path("expected-fixture.txt").read_bytes():
    print("fixture evidence differs from the expected outcome")
    sys.exit(1)
"#],
            "output":"fixture evidence differs from the expected outcome",
            "expected":"evidence matches the required outcome"
        }]
    }).to_string()).unwrap();
    fs::write(f._temp.path().join("codex.json"), json!([
        {"match":"AXIOM-ENGINE verifier","reply":{"findings":[{"finding":1,"status":"confirmed","reason":"still present"}]}},
        {"match":"AXIOM-ENGINE co_core fix_rounds","reply":{"choice":"adjudicate","reason":"the verified premise supports a ruling"}},
        {"match":"AXIOM-ENGINE adjudicator fix_rounds","reply":{
            "decision":"waive","reason":"bounded risk","evidence":["E1"],
            "why_answer":{"cited":[],"inferred":[],"unanswered":[{"question":"Was there an earlier record?","searched":["git"]}]}
        }}
    ]).to_string()).unwrap();
    axiom::engine::policy::set(&f.store, "adjudicator", "on").unwrap();
    let request = || f.invoke("orch", json!({"project":"demo","args":["unit","add","u3","--track","m","--brief",brief,"--fixes","u2"]}));
    let pending = request();
    assert!(pending["stderr"].as_str().is_some_and(|error| error.starts_with("error: premise_check:")), "{pending}");
    assert!(orch::waivers(&orch::evidence(&f.store, "u2").unwrap()).is_empty());
    orch::brief_gate::pre_review_lint(&f.store, "u2", &repo).unwrap();
    let receipt = orch::premise::record(&f.store, "u2", "The candidate contains the recorded evidence.", "git hash-object evidence.txt").unwrap();
    assert_eq!(receipt["engine_run"], true);
    let result = request();
    assert_eq!(result["status"], "failed", "{result}");
    assert!(result["stderr"].as_str().unwrap().starts_with("error: rebrief:"), "{result}");
    assert_eq!(result["adjudication"]["decision"], "waive", "{result}");
    assert!(orch::waivers(&orch::evidence(&f.store, "u2").unwrap())
        .iter()
        .any(|w| w.number == 1));
}

#[test]
fn tool_fix_gate_unavailable_codex_returns_findings_rejected() {
    let f = ToolFixture::new(
        json!({"severity":"major","check":"contract","evidence":"evidence.txt"}),
        "built",
    );
    let before = fs::read(f.store.join("units.tsv")).unwrap();
    let mut config = axiom::bridge::server::Config::from_home(Some(f._temp.path().into()));
    config.codex = Err(axiom::base::Failure::new(
        "unavailable",
        "codex unavailable",
    ));
    let bridge = axiom::bridge::server::Bridge::new(config);
    let result = axiom::bridge::server::call(&bridge, "orch", &json!({"project":"demo","args":["unit","add","u2","--track","m","--brief",f.store.join("u1.brief"),"--fixes","u1"]}))["structuredContent"].clone();
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["error"]["kind"], "findings_rejected", "{result}");
    assert_eq!(fs::read(f.store.join("units.tsv")).unwrap(), before);
}

#[test]
fn tool_fix_gate_does_not_override_active_goal_repository() {
    let f = ToolFixture::new(
        json!({"severity":"major","check":"contract","evidence":"evidence.txt"}),
        "built",
    );
    let before = fs::read(f.store.join("units.tsv")).unwrap();
    let goal_file = f._temp.path().join("goals/s.json");
    let mut goal: Value = serde_json::from_slice(&fs::read(&goal_file).unwrap()).unwrap();
    goal["cwd"] = Value::Null;
    fs::write(goal_file, serde_json::to_vec(&goal).unwrap()).unwrap();
    f.bridge
        .note_project_cwd("demo", f._temp.path().join("repo").to_str().unwrap());
    let result = f.invoke("orch", json!({"project":"demo","args":["unit","add","u2","--track","m","--brief",f.store.join("u1.brief"),"--fixes","u1"]}));
    assert_eq!(result["error"]["kind"], "findings_rejected", "{result}");
    assert!(
        result["error"]["message"]
            .as_str()
            .unwrap()
            .contains("repository is unavailable"),
        "{result}"
    );
    assert_eq!(fs::read(f.store.join("units.tsv")).unwrap(), before);
}

struct WireFixture {
    temp: tempfile::TempDir,
    store: PathBuf,
    repo: PathBuf,
    log: PathBuf,
    bridge: axiom::bridge::server::Bridge,
}
impl WireFixture {
    fn new(script: Value) -> Self {
        common::enable_sandbox_fixtures();
        use axiom::{
            bridge::server::{Bridge, Config},
            council,
        };
        let temp = common::temp();
        let repo = temp.path().join("repo");
        let store = orch::store_for(temp.path(), "demo").unwrap();
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::create_dir_all(store.join("reports")).unwrap();
        let script_path = temp.path().join("script.json");
        let log = temp.path().join("fake.jsonl");
        fs::write(&script_path, script.to_string()).unwrap();
        let mut cmd = common::fake("fake_codex");
        cmd.push(format!("--fake-script={}", script_path.display()));
        cmd.push(format!("--fake-log={}", log.display()));
        let mut config = Config::from_home(Some(temp.path().into()));
        config.codex = Ok(cmd);
        config.wsl = None;
        config.on_windows = false;
        let mut member = common::fake("fake_member");
        let member_script = temp.path().join("member-script.json");
        fs::write(&member_script, "[]").unwrap();
        member.push(format!("--fake-script={}", member_script.display()));
        member.push(format!(
            "--fake-log={}",
            temp.path().join("member.jsonl").display()
        ));
        let bridge =
            Bridge::new(config).with_council(council::Setup::new(Ok(member.clone()), Ok(member)));
        bridge.note_project_cwd("demo", repo.to_str().unwrap());
        Self {
            temp,
            store,
            repo,
            log,
            bridge,
        }
    }
    fn call(&self, tool: &str, args: Value) -> Value {
        axiom::bridge::server::call(&self.bridge, tool, &args)["structuredContent"].clone()
    }
    fn turns(&self) -> Vec<Value> {
        let text = fs::read_to_string(&self.log).unwrap_or_default();
        let complete = &text[..text.rfind('\n').map_or(0, |end| end + 1)];
        complete.lines().map(|s| serde_json::from_str(s).unwrap()).collect()
    }
    fn cycle_setup(&self) {
        fs::create_dir_all(self.repo.join("src")).unwrap();
        fs::write(self.repo.join("src/mod.py"), "fixture\n").unwrap();
        proof_fixture::compose();
        proof_fixture::init_repo(&self.repo);
        proof_fixture::baseline(&self.repo);
        fs::write(
            self.store.join("modules.md"),
            "## m\nPURPOSE x\nPATHS src/mod.py\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n",
        )
        .unwrap();
        let brief = self.store.join("u1.brief");
        let verify = proof_fixture::verify_with_quality(&self.store, "u1", "echo ok");
        fs::write(&brief, format!("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY {verify}\n")).unwrap();
        fs::write(
            self.store.join("units.tsv"),
            format!(
                "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tm\tpending\t\t\t\t{}\n",
                brief.display()
            ),
        )
        .unwrap();
    }
}

#[test]
fn zero_codex_budget_allows_call_and_records_spend() {
    use axiom::engine::{
        budgets::{self, Role},
        policy,
    };
    let f = WireFixture::new(json!([]));
    policy::set(&f.store, "budget.core", "0").unwrap();
    let args =
        json!({"project":"demo","role":"astra","brief":"test","cwd":f.repo,"sandbox":"read-only"});
    let result = f.call("codex_run", args);
    assert_eq!(result["status"], "completed", "{result}");
    assert_eq!(f.turns().iter().filter(|row| row["method"] == "turn/start").count(), 1);
    assert!(events::read_events(&f.store, 0)
        .unwrap()
        .iter()
        .any(|e| e.kind == kinds::ROLE_SPEND && e.data["role"] == "core"));
    assert!(!budgets::spent(&f.store, Role::Core).unwrap().unknown);
}

#[test]
fn codex_cycle_review_modes_route_and_name_reviewers() {
    use axiom::engine::policy;
    for mode in ["claude", "astra-max", "both"] {
        let f = WireFixture::new(
            json!([{"match":"AXIOM-ENGINE reviewer review","reply":{"verdict":"pass","findings":[]}}]),
        );
        f.cycle_setup();
        policy::set(&f.store, "reviewer", mode).unwrap();
        let result = f.call(
            "codex_run",
            json!({"project":"demo","unit":"u1","role":"terra","cwd":f.repo,"cycle":true}),
        );
        assert_eq!(result["status"], "completed", "{mode}: {result}");
        let review = result["review"].as_array().unwrap();
        if mode == "astra-max" {
            assert!(review.is_empty(), "{result}");
            assert_eq!(result["next"], "done", "{result}");
            assert_eq!(result["state"], "verified", "{result}");
        } else {
            assert_eq!(review[0]["reviewer"], "chronos:reviewer", "{result}");
            assert_eq!(result["next"], "review", "{result}");
            if mode == "both" {
                assert_eq!(result["state"], "built", "{result}");
                assert_eq!(
                    orch::derive_state(&orch::evidence(&f.store, "u1").unwrap(), true),
                    "built"
                );
            }
        }
        let calls = f
            .turns()
            .iter()
            .filter(|v| {
                v["method"] == "turn/start"
                    && v["params"]["input"]
                        .to_string()
                        .contains("AXIOM-ENGINE reviewer review")
            })
            .count();
        assert_eq!(calls, usize::from(mode != "claude"), "{mode}: {result}");
    }
}

#[test]
fn zero_council_budget_calls_members_and_records_spend() {
    if !common::in_isolated_member_home() { return; }
    axiom::cli::compose::compose();
    let f = WireFixture::new(json!([]));
    axiom::engine::policy::set(&f.store, "budget.council_member", "0").unwrap();
    fs::write(f.temp.path().join("schema.json"), r#"{"type":"object","properties":{"changes":{"type":"array"}}}"#).unwrap();
    fs::write(f.store.join("plan.json"), r#"{"changes":[]}"#).unwrap();
    let result = f.call("council", json!({"project":"demo","plan_path":f.store.join("plan.json"),"schema_path":f.temp.path().join("schema.json"),"cwd":f.repo,"brief":"test"}));
    assert_eq!(result["status"], "completed", "{result}");
    assert!(fs::read_to_string(f.temp.path().join("member.jsonl")).is_ok_and(|calls| !calls.is_empty()),
        "the zero-budget council must actually call its fake members");
    assert!(events::read_events(&f.store, 0).unwrap().iter().any(|e|
        e.kind == kinds::ROLE_SPEND && e.data["role"] == "council_member"));
}

#[test]
fn council_open_dispute_is_adjudicated_and_dual_core_judges_ruling() {
    proof_fixture::compose();
    let f = WireFixture::new(json!([
        {"match":"AXIOM-ENGINE adjudicator council_dispute","reply":{"decision":"answer","reason":"evidence supports it","evidence":["E1"],"answer":"keep it"}},
        {"match":"AXIOM-ENGINE co_core council_ruling","reply":{"choice":"upheld","reason":"agreed"}}
    ]));
    axiom::engine::policy::set(&f.store, "adjudicator", "on").unwrap();
    axiom::engine::policy::set(&f.store, "dual_core", "on").unwrap();
    fs::write(f.store.join("council.json"), json!({"key":"k","question":"test","members":[],"rounds":[],"claims":[
        {"id":"C1","text":"first claim","evidence":"first evidence","stances":{},"status":"disputed","ruling":null},
        {"id":"C2","text":"second claim","evidence":"second evidence","stances":{},"status":"disputed","ruling":null}],
        "cost":{"usd":0.0,"cap_usd":5.0,"cut":[]},"degraded":false}).to_string()).unwrap();
    let result = f.call("council", json!({"project":"demo","plan_path":f.store.join("plan.json"),"action":"rule","rulings":[{"id":"C1","decision":"upheld","reason":"supported"}]}));
    assert_eq!(result["status"], "completed", "{result}");
    let ev = events::read_events(&f.store, 0).unwrap();
    assert!(
        ev.iter().any(|e| e.kind == kinds::ADJUDICATION
            && e.data["case"] == "council_dispute"
            && e.data["subject"] == "second claim"),
        "{result}"
    );
    assert!(
        ev.iter()
            .any(|e| e.kind == kinds::DUAL_CORE && e.data["kind"] == "council_ruling"),
        "{result}"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let co_core = loop {
        let found = f.turns().into_iter().find(|v| {
            v["method"] == "turn/start"
                && v["params"]["input"]
                    .to_string()
                    .contains("AXIOM-ENGINE co_core council_ruling")
        });
        if found.is_some() || Instant::now() >= deadline {
            break found;
        }
        thread::sleep(Duration::from_millis(20));
    }
    .expect("the co_core council_ruling turn must reach the confined fake's transcript within 10 s");
    let prompt = co_core["params"]["input"].to_string();
    assert!(
        prompt.contains("first claim") && prompt.contains("supported"),
        "{prompt}"
    );
    assert!(fs::read_to_string(f.store.join("decisions.md"))
        .unwrap()
        .contains("council_dispute"));
}
