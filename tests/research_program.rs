mod common;
use axiom::{
    base::Res,
    council::{Status, DIGEST_MAX_CHARS},
    research_program::{
        self,
        adjudication::{Adjudication, Adjudicator, Finding, Ruling, RulingDecision},
        investigation::{MemberCall, MemberReply, ResearchMember},
        runner::{run, CouncilStage, Members, ProgramConfig},
        state::{self, StageStatus},
        Stage,
    },
};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
};

struct Fake {
    name: &'static str,
    calls: AtomicUsize,
    mode: &'static str,
    paths: Mutex<Vec<Vec<std::path::PathBuf>>>,
    prompts: Mutex<Vec<(String, Value)>>,
    cost: f64,
    stop_on_call: bool,
    /// What the member reports besides its answer, such as reads it was refused.
    detail: Option<&'static str>,
}
impl Fake {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            calls: AtomicUsize::new(0),
            mode: "ok",
            paths: Mutex::new(vec![]),
            prompts: Mutex::new(vec![]),
            cost: 0.01,
            stop_on_call: false,
            detail: None,
        }
    }
}
impl ResearchMember for Fake {
    fn name(&self) -> &str {
        self.name
    }
    fn call(&self, call: &MemberCall, stop: &AtomicBool) -> MemberReply {
        if self.stop_on_call {
            stop.store(true, Ordering::SeqCst);
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.paths.lock().unwrap().push(call.readable.clone());
        self.prompts
            .lock()
            .unwrap()
            .push((call.prompt.clone(), call.schema.clone()));
        let status = match self.mode {
            "missing" => Status::Missing,
            "malformed" => Status::Malformed,
            _ => Status::Ok,
        };
        let mut output = match call.stage.as_str() {
            "investigate" if self.mode == "empty" => json!({"items":[]}),
            "investigate" => {
                json!({"items":[{"claim":"claim", "source":"src/a", "confidence":"high", "evidence":"proof"}]})
            }
            "red_team" => {
                json!({"verdict":"revise", "findings":[{"check":"complexity", "item":"C1", "reason":"risk"}]})
            }
            "pre_mortem" => {
                json!({"failures":[{"scenario":"fails", "item":"C1", "likelihood":"medium", "mitigation":"test"}]})
            }
            "synthesis" => {
                json!({"summary":"s", "conclusions":[{"id":"E1", "claim":"claim", "confidence":"high", "evidence":["E1"]}],
                    "open_questions":[], "priority_checks":[], "plan":{
                        "schema_version":2, "summary":"s", "restated_goal":"cover src/a", "problem":"risk",
                        "restated_problem":"a regression could escape", "done_predicate":"run the regression test",
                        "rigor":{"level":"high","reason":"regression"}, "coverage":{"read":["src/a"],"not_read":[]},
                        "changes":[{"id":"C1", "area":"tests", "location":"src/a", "evidence":"no record",
                            "problem":"risk", "change":"add test", "verify":"run test", "tier":"sol", "effort":"high",
                            "risk":"standard", "reason":"Bounded test change", "user":"caller", "justification":"catch regressions",
                            "baseline":"run legacy suite", "raw_material":[], "outside_check":"existing integration suite"}],
                        "out_of_scope":[]}})
            }
            _ => panic!("unknown stage"),
        };
        if self.mode == "missing-tier" && call.stage == "synthesis" {
            output["plan"]["changes"][0].as_object_mut().unwrap().remove("tier");
        }
        MemberReply {
            status,
            output: Some(if self.mode == "invalid" {
                json!({})
            } else {
                output
            }),
            raw: None,
            model: Some(self.name.into()),
            provider: self.name.into(),
            usd: Some(self.cost),
            tokens: 5,
            detail: self.detail.map(str::to_owned),
        }
    }
}
struct Debate(AtomicUsize);
impl CouncilStage for Debate {
    fn debate(&self, plan: &Path, schema: &Path, _: &str, _: f64, _: &AtomicBool) -> Res<Value> {
        assert!(plan.is_file() && schema.is_file());
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(json!({"cost":{"usd":0.01}}))
    }
}
struct Judge {
    missing: bool,
    calls: AtomicUsize,
}
impl Adjudicator for Judge {
    fn adjudicate(&self, _: &Value, findings: &[Finding], _: &AtomicBool) -> Res<Adjudication> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(Adjudication {
            model: "gpt-6-astra".into(),
            rulings: findings
                .iter()
                .take(if self.missing { 1 } else { findings.len() })
                .map(|f| Ruling {
                    finding: f.id.clone(),
                    decision: if f.check.as_deref() == Some("complexity") {
                        RulingDecision::Overruled
                    } else {
                        RulingDecision::Upheld
                    },
                    reason: "yes".into(),
                })
                .collect(),
            dropped_changes: vec![],
        })
    }
}
struct Case {
    dir: tempfile::TempDir,
    a: Fake,
    b: Fake,
    c: Fake,
    red: Fake,
    pre: Fake,
    synth: Fake,
    debate: Debate,
    judge: Judge,
}
impl Case {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap(),
            a: Fake::new("a"),
            b: Fake::new("b"),
            c: Fake::new("c"),
            red: Fake::new("red"),
            pre: Fake::new("pre"),
            synth: Fake::new("synth"),
            debate: Debate(AtomicUsize::new(0)),
            judge: Judge {
                missing: false,
                calls: AtomicUsize::new(0),
            },
        }
    }
    fn cfg(&self, cap: f64) -> ProgramConfig {
        ProgramConfig {
            store: self.dir.path().join("store"),
            cwd: self.dir.path().join("project"),
            question: "question".into(),
            sources: vec!["src/a".into()],
            home: self.dir.path().join("home"),
            initial_cap_usd: cap,
        }
    }
    fn run(&self, cap: f64, stop: &AtomicBool) -> Res<Value> {
        let cfg = self.cfg(cap);
        fs::create_dir_all(&cfg.cwd).unwrap();
        run(
            &cfg,
            &Members {
                investigators: vec![&self.a, &self.b, &self.c],
                red_team: &self.red,
                pre_mortem: &self.pre,
                synthesizer: &self.synth,
            },
            &self.debate,
            &self.judge,
            stop,
        )
    }
}
#[test]
fn synthesis_rejects_a_plan_change_without_tier() {
    if crate::isolated_home(concat!(module_path!(), "::", "synthesis_rejects_a_plan_change_without_tier")) { return; }
    let mut c = Case::new();
    c.synth.mode = "missing-tier";
    let error = c.run(10., &AtomicBool::new(false)).unwrap_err();
    assert_eq!(error.kind, "malformed");
    assert_eq!(error.message, "$.plan.changes[0].tier: required");
    assert_eq!(c.debate.0.load(Ordering::SeqCst), 1);
    assert_eq!(c.judge.calls.load(Ordering::SeqCst), 0);
    assert!(!c.cfg(10.).store.join("astra/plan.json").exists());
}

#[test]
fn complete_gate_resume_and_tamper() {
    if crate::isolated_home(concat!(module_path!(), "::", "complete_gate_resume_and_tamper")) { return; }
    let c = Case::new();
    let cfg = c.cfg(10.);
    let stop = AtomicBool::new(false);
    assert!(research_program::gate(&cfg.store).is_ok());
    let digest = c.run(10., &stop).unwrap();
    assert_eq!(digest["complete"], true);
    assert!(digest.to_string().chars().count() < DIGEST_MAX_CHARS);
    let state = state::load(&cfg.store).unwrap().unwrap();
    assert!(state.complete);
    assert_eq!(
        state.stages.iter().map(|e| e.stage).collect::<Vec<_>>(),
        Stage::ALL
    );
    assert!(research_program::gate(&cfg.store).is_ok());
    for stage in Stage::ALL {
        let p = research_program::program_dir(&cfg.store).join(stage.artifact());
        assert!(p.exists());
        let mut s = state.clone();
        s.stages.retain(|e| e.stage != stage);
        state::save(&cfg.store, &s).unwrap();
        assert_eq!(
            research_program::gate(&cfg.store).unwrap_err().kind,
            "research_program_gate"
        );
    }
    state::save(&cfg.store, &state).unwrap();
    for name in ["plan.json", "review.json", "ruling.md", "plan-final.md"] {
        assert!(cfg.store.join("astra").join(name).is_file());
    }
    assert!(fs::read_to_string(cfg.store.join("astra/plan-final.md"))
        .unwrap()
        .contains("### C1 add test"));
    c.run(10., &stop).unwrap();
    assert_eq!(c.red.calls.load(Ordering::SeqCst), 1);
    assert_eq!(c.debate.0.load(Ordering::SeqCst), 1);
    fs::write(
        research_program::program_dir(&cfg.store).join(Stage::RedTeam.artifact()),
        "tampered",
    )
    .unwrap();
    c.run(10., &stop).unwrap();
    assert_eq!(c.red.calls.load(Ordering::SeqCst), 2);
    assert_eq!(c.pre.calls.load(Ordering::SeqCst), 1);
    assert!(research_program::gate(&cfg.store).is_ok());
    for fake in [&c.a, &c.b, &c.c] {
        for paths in fake.paths.lock().unwrap().iter() {
            assert_eq!(paths, &vec![cfg.cwd.clone(), cfg.cwd.join("src/a")]);
            assert!(!paths.iter().any(|p| reads_plan_below(c.dir.path(), p)));
        }
    }
}

fn reads_plan_below(root: &Path, path: &Path) -> bool {
    let root = root.to_string_lossy().replace('\\', "/");
    let path = path.to_string_lossy().replace('\\', "/");
    let below = path.strip_prefix(root.trim_end_matches('/')).expect("readable path must be under the Case temp dir");
    assert!(below.is_empty() || below.starts_with('/'), "readable path must be below the Case temp dir");
    below.contains("plan")
}

#[test]
fn plan_check_reads_only_below_the_temp_dir() {
    if crate::isolated_home(concat!(module_path!(), "::plan_check_reads_only_below_the_temp_dir")) { return; }
    for root in ["/home/u/planb/council/.tmpX", r"C:\Users\u\planb\council\.tmpX"] {
        assert!(!reads_plan_below(Path::new(root), Path::new(&format!("{root}/src/a"))),
            "plan_check_reads_only_below_the_temp_dir: ancestor plan must pass: {root}");
        assert!(reads_plan_below(Path::new(root), Path::new(&format!("{root}/plan/x"))),
            "plan_check_reads_only_below_the_temp_dir: descendant plan must be caught: {root}");
    }
}
#[test]
fn cancel_then_resume() {
    if crate::isolated_home(concat!(module_path!(), "::", "cancel_then_resume")) { return; }
    let mut c = Case::new();
    c.red.stop_on_call = true;
    let cfg = c.cfg(10.);
    let stop = AtomicBool::new(false);
    assert_eq!(c.run(10., &stop).unwrap_err().kind, "interrupted");
    let state = state::load(&cfg.store).unwrap().unwrap();
    assert_eq!(state.stages.last().unwrap().status, StageStatus::Cancelled);
    assert_eq!(state.stages.last().unwrap().stage, Stage::RedTeam);
    assert!(!state.complete);
    c.red.stop_on_call = false;
    stop.store(false, Ordering::SeqCst);
    assert_eq!(c.run(10., &stop).unwrap()["complete"], true);
    assert_eq!(c.a.calls.load(Ordering::SeqCst), 1);
    assert_eq!(c.debate.0.load(Ordering::SeqCst), 1);
    assert_eq!(c.red.calls.load(Ordering::SeqCst), 2);
}
#[test]
fn degraded_members_are_recorded_and_two_valid_are_required() {
    if crate::isolated_home(concat!(module_path!(), "::", "degraded_members_are_recorded_and_two_valid_are_required")) { return; }
    let mut c = Case::new();
    c.c.mode = "missing";
    let stop = AtomicBool::new(false);
    c.run(10., &stop).unwrap();
    let s = state::load(&c.cfg(10.).store).unwrap().unwrap();
    assert_eq!(s.stages[0].members["c"], "Missing");
    assert_eq!(s.stages[0].detail.as_deref(), Some("c: missing"));
    let mut c = Case::new();
    c.b.mode = "invalid";
    c.c.mode = "missing";
    let error = c.run(10., &stop).unwrap_err();
    assert_eq!(error.kind, "too_few_members");
    assert!(
        error.message.contains("b: $.items: required") && error.message.contains("c: missing"),
        "{}",
        error.message
    );
    assert!(!c.cfg(10.).store.join("astra/plan.json").exists());
}
#[test]
fn refused_reads_and_empty_answers_are_on_record_not_silent() {
    if crate::isolated_home(concat!(module_path!(), "::", "refused_reads_and_empty_answers_are_on_record_not_silent")) { return; }
    const AGY: &str = "agy refused read_file (ReadFile)";
    const FABLE: &str = "refused: Read E:/refs/brief.md";
    let mut c = Case::new();
    c.b.detail = Some(FABLE);
    c.c.mode = "empty";
    c.c.detail = Some(AGY);
    for later in [&mut c.red, &mut c.pre, &mut c.synth] {
        later.detail = Some(FABLE);
    }
    let stop = AtomicBool::new(false);
    assert_eq!(c.run(10., &stop).unwrap()["complete"], true);
    let s = state::load(&c.cfg(10.).store).unwrap().unwrap();
    let investigation = &s.stages[0];
    assert_eq!(investigation.stage, Stage::Investigation);
    assert_eq!(
        investigation.detail.as_deref(),
        Some(format!("b: ok; {FABLE}; c: no findings; {AGY}").as_str())
    );
    assert_eq!(investigation.members["b"], "Ok");
    assert_eq!(investigation.members["c"], "NoFindings");
    let program = research_program::program_dir(&c.cfg(10.).store);
    assert!(!program.join("01-investigation/c/findings.json").exists());
    assert!(program.join("01-investigation/b/findings.json").is_file());
    for (stage, member) in [
        (Stage::RedTeam, "red"),
        (Stage::PreMortem, "pre"),
        (Stage::Synthesis, "synth"),
    ] {
        let entry = s.stages.iter().find(|e| e.stage == stage).unwrap();
        assert_eq!(
            entry.detail.as_deref(),
            Some(format!("{member}: ok; {FABLE}").as_str()),
            "{stage:?}"
        );
    }
    let mut c = Case::new();
    c.b.mode = "empty";
    c.c.mode = "empty";
    c.c.detail = Some(AGY);
    let error = c.run(10., &stop).unwrap_err();
    assert_eq!(error.kind, "too_few_members");
    assert_eq!(
        error.message,
        format!("fewer than two members delivered valid findings (b: no findings; c: no findings; {AGY})")
    );
    let s = state::load(&c.cfg(10.).store).unwrap().unwrap();
    assert_eq!(s.stages[0].status, StageStatus::Failed);
    assert_eq!(s.stages[0].detail.as_deref(), Some(error.message.as_str()));
    assert_eq!(c.debate.0.load(Ordering::SeqCst), 0);
}
#[test]
fn stage_prompts_ask_for_exactly_the_json_their_schema_checks() {
    if crate::isolated_home(concat!(module_path!(), "::", "stage_prompts_ask_for_exactly_the_json_their_schema_checks")) { return; }
    let c = Case::new();
    c.run(10., &AtomicBool::new(false)).unwrap();
    for fake in [&c.red, &c.pre, &c.synth] {
        let seen = fake.prompts.lock().unwrap();
        let (prompt, schema) = &seen[0];
        assert!(
            prompt.contains(&format!("matching this schema exactly:\n{schema}")),
            "{prompt}"
        );
    }
    let (prompt, schema) = c.pre.prompts.lock().unwrap()[0].clone();
    assert_eq!(schema["required"], json!(["failures"]));
    let keys = ["scenario", "item", "likelihood", "mitigation"];
    assert_eq!(
        schema["properties"]["failures"]["items"]["required"],
        json!(keys)
    );
    let shown = r#"{"failures":[{"scenario":"...","item":"...","likelihood":"low|medium|high","mitigation":"..."}]}"#;
    assert!(prompt.contains(shown), "{prompt}");
    let shown: Value = serde_json::from_str(shown).unwrap();
    let mut named: Vec<&str> = shown["failures"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut required = keys.to_vec();
    named.sort();
    required.sort();
    assert_eq!(
        named, required,
        "the prompt names exactly the required fields"
    );
    assert!(
        !prompt.contains("Pre-mortem: null") && !prompt.contains("Red team: null"),
        "{prompt}"
    );
    let synth = &c.synth.prompts.lock().unwrap()[0].0;
    assert!(
        synth.contains("Red team: {") && synth.contains("Pre-mortem: {"),
        "{synth}"
    );
}
#[test]
fn program_members_read_evidence_outside_cwd_and_say_when_they_could_not() {
    if crate::isolated_home(concat!(module_path!(), "::", "program_members_read_evidence_outside_cwd_and_say_when_they_could_not")) { return; }
    let temp = tempfile::tempdir().unwrap();
    let (cwd, home) = (temp.path().join("project"), temp.path().join("home"));
    let refs = home.join("refs");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&refs).unwrap();
    let file = refs.join("brief.md");
    fs::write(&file, "P1 is confirmed by units.tsv").unwrap();
    let readable = axiom::council::evidence_dirs(
        &cwd,
        &home,
        None,
        &format!("the binding brief is {}", file.display()),
    );
    assert_eq!(readable, vec![cwd.clone(), home.clone(), refs.clone()]);
    let member = Ok(common::fake("fake_member"));
    let setup = axiom::council::Setup::new(member.clone(), member.clone());
    let shape =
        json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    let schema_path = temp.path().join("schema.json");
    fs::write(&schema_path, shape.to_string()).unwrap();
    let prompt = format!("Confirm P1.\nREAD-EVIDENCE {}\n", file.display());
    let stop = AtomicBool::new(false);
    let timeout = std::time::Duration::from_secs(30);
    let fable = |dirs: &[std::path::PathBuf]| {
        axiom::council::ask_fable_once(&setup, &prompt, &cwd, dirs, &shape, timeout, &stop)
    };
    let argon = |dirs: &[std::path::PathBuf]| {
        axiom::council::ask_agy_reading(
            &member,
            &prompt,
            &cwd,
            dirs,
            &shape,
            &schema_path,
            timeout,
            &stop,
        )
    };
    for reply in [fable(&readable), argon(&readable)] {
        assert_eq!(reply.status, Status::Ok, "{:?}", reply.detail);
        assert_eq!(
            reply.output,
            Some(json!({"answer": "P1 is confirmed by units.tsv"}))
        );
    }
    let refused = fable(&[]);
    assert_eq!(refused.status, Status::Malformed);
    let detail = refused.detail.unwrap();
    assert!(detail.contains("refused: Read "), "{detail}");
    assert!(detail.contains("it replied: I could not read"), "{detail}");
    let refused = argon(&[]);
    assert_eq!(refused.status, Status::Malformed);
    assert_eq!(
        refused.detail.as_deref(),
        Some("argon: empty response; agy refused read_file (ReadFile)")
    );
}
#[test]
fn budget_never_cuts_and_missing_ruling() {
    if crate::isolated_home(concat!(module_path!(), "::", "budget_never_cuts_and_missing_ruling")) { return; }
    let stop = AtomicBool::new(false);
    for cap in [0.0, 0.015] {
        let c = Case::new();
        let result = c.run(cap, &stop);
        assert!(result.is_ok(), "research budget must never cut a member or stage: {result:?}");
        assert_eq!(result.unwrap()["complete"], true, "uncapped research program completes");
        assert!(c.a.calls.load(Ordering::SeqCst) > 0);
        assert!(c.b.calls.load(Ordering::SeqCst) > 0);
        assert!(c.c.calls.load(Ordering::SeqCst) > 0);
    }
    let mut c = Case::new();
    c.judge.missing = true;
    assert_eq!(c.run(10., &stop).unwrap_err().kind, "malformed");
    let cfg = c.cfg(10.);
    assert!(!state::load(&cfg.store).unwrap().unwrap().complete);
    assert!(!cfg.store.join("astra").exists());
}

#[test]
fn fable_once_reports_missing_command() {
    if crate::isolated_home(concat!(module_path!(), "::", "fable_once_reports_missing_command")) { return; }
    let missing = || Err(axiom::base::Failure::new("not_installed", "not available"));
    let setup = axiom::council::Setup::new(missing(), missing());
    let temp = tempfile::tempdir().unwrap();
    let shape = json!({"type":"object"});
    let reply = axiom::council::ask_fable_once(
        &setup,
        "prompt",
        temp.path(),
        &[],
        &shape,
        std::time::Duration::from_secs(1),
        &AtomicBool::new(false),
    );
    assert_eq!(reply.status, Status::Missing);
    assert!(reply.detail.unwrap().contains("not available"));
}


mod council_stage_integration {
    use super::common;
    use axiom::council::{CrossReply, CrossRequest, Setup, Status};
    use axiom::research_program::runner::CouncilStage;
    use regex::Regex;
    use serde_json::{json, Value};
    use std::{fs, path::PathBuf, sync::{atomic::{AtomicBool, AtomicUsize, Ordering}, Mutex}};
    const BRIEF: &str = "GOAL the changes that carry out the wish\nWISH make it faster";
    struct Case {
        temp: tempfile::TempDir,
        plan: PathBuf,
        schema: PathBuf,
        log: PathBuf,
    }
    impl Case {
        fn new() -> Self {
            let temp = common::temp();
            let dir = temp.path().join("orchestrate/project/astra");
            fs::create_dir_all(&dir).unwrap();
            fs::create_dir_all(temp.path().join("orchestrate/project/reports")).unwrap();
            fs::create_dir_all(temp.path().join("storage")).unwrap();
            fs::write(
                temp.path().join("storage/policy.json"),
                r#"{"reserve_bytes":0}"#,
            )
            .unwrap();
            let plan = dir.join("plan.json");
            fs::write(
            &plan,
            serde_json::to_vec(&json!({
                "summary":"astra", "coverage":{"read":[],"not_read":[]}, "out_of_scope":[],
                "changes":[
                    {"id":"a1","area":"design","location":"src/a.py","evidence":"astra evidence one","problem":"slow","change":"cache it","verify":"time it","tier":"sol","effort":"high","risk":"standard","reason":"Bounded cache change"},
                    {"id":"a2","area":"tests","location":"src/b.py","evidence":"astra evidence two","problem":"flaky","change":"pin it","verify":"run it","tier":"sol","effort":"high","risk":"standard","reason":"Bounded test change"}
                ]
            }))
            .unwrap(),
        )
        .unwrap();
            let schema = common::repo_root().join("engine/research/audit.schema.json");
            let log = temp.path().join("calls.jsonl");
            Self {
                temp,
                plan,
                schema,
                log,
            }
        }
        fn member(&self, scenario: &str) -> axiom::base::Res<Vec<String>> {
            let mut argv = common::fake("fake_member");
            argv.push(format!("--fake-scenario={scenario}"));
            argv.push(format!("--fake-log={}", self.log.display()));
            Ok(argv)
        }
        fn setup(&self, fable: &str, argon: &str) -> Setup {
            let mut setup = Setup::new(self.member(fable), self.member(argon));
            setup.argon_every_round = false;
            setup
        }
        fn calls(&self) -> Vec<Value> {
            fs::read_to_string(&self.log)
                .unwrap_or_default()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }
        fn run(&self, setup: &Setup, astra: &Astra) -> axiom::base::Res<Value> {
            let cross = |r: &CrossRequest| astra.answer(r);
            axiom::research_program::runner::CouncilRunner { setup, astra: &cross, cwd: self.plan.parent().unwrap() }.debate(&self.plan, &self.schema, BRIEF, setup.fable_cap_usd, &AtomicBool::new(false))
        }
    }

    struct Astra {
        status: Status,
        calls: AtomicUsize,
        prompt: Mutex<String>,
    }
    impl Astra {
        fn with(status: Status) -> Self {
            Self {
                status,
                calls: AtomicUsize::new(0),
                prompt: Mutex::new(String::new()),
            }
        }
        fn ok() -> Self {
            Self::with(Status::Ok)
        }
        fn answer(&self, request: &CrossRequest) -> CrossReply {
            self.calls.fetch_add(1, Ordering::SeqCst);
            *self.prompt.lock().unwrap() = request.prompt.clone();
            let ids = Regex::new(r"(?m)^(C\d+) \[Position").unwrap();
            let stances: Vec<Value> = ids
                .captures_iter(&request.prompt)
                .map(|c| json!({"claim":c[1].to_string(),"stance":"agree","evidence":""}))
                .collect();
            CrossReply {
                status: self.status,
                raw: None,
                output: (self.status == Status::Ok).then(|| json!({ "stances": stances })),
                tokens: 321,
                model: Some("gpt-6-astra".into()),
                detail: (self.status != Status::Ok).then(|| "not this time".to_string()),
            }
        }
    }


    #[test]
    fn program_council_argon_every_round_and_pool() {
    if crate::isolated_home(concat!(module_path!(), "::", "program_council_argon_every_round_and_pool")) { return; }
        use axiom::usage::pools::{self, Pool};
        let case = Case::new();
        let mut setup = case.setup("disagree,resolve-a", "disagree");
        setup.argon_every_round = true;
        let reply = case.run(&setup, &Astra::ok()).unwrap();
        let rounds = reply["rounds"].as_array().unwrap();
        for phase in ["A", "B", "C"] {
            assert!(rounds.iter().any(|r| r["phase"] == phase), "phase {phase} ran");
        }
        let calls = case.calls();
        for round in rounds {
            assert!(calls.iter().any(|c| c["role"] == "argon" && c["phase"] == round["phase"] && c["round"] == round["n"]), "Argon called in every round: {round}");
        }
        let statuses = pools::status(case.temp.path(), 0).unwrap();
        let used = |pool| statuses.iter().find(|s| s.pool == pool).unwrap().used_tokens.unwrap();
        assert!(used(Pool::Argon) > 1234);
        assert_eq!(used(Pool::HydrogenFlash), 0);
    }
    #[test]
    fn program_council_off_calls_argon_once() {
    if crate::isolated_home(concat!(module_path!(), "::", "program_council_off_calls_argon_once")) { return; }
        let case = Case::new();
        let setup = case.setup("disagree,resolve-a", "disagree");
        case.run(&setup, &Astra::ok()).unwrap();
        assert_eq!(case.calls().iter().filter(|c| c["role"] == "argon").count(), 1);
    }
}

/// The bridge's own research members (`council` action `program`), end to end with fake agy and
/// claude: each gets the program's evidence directories, and a valid but empty answer after
/// refused reads ends up on record in state.json instead of counting as findings.
mod bridge_program {
    use super::common;
    use axiom::{
        base::{Failure, Res},
        bridge::{call, Bridge, Config},
        council::Setup,
        orch,
        research_program::{
            self,
            state::{self, StageEntry, StageStatus},
            Stage,
        },
    };
    use serde_json::{json, Value};
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    const EVIDENCE: &str = "P1 is confirmed by units.tsv line 12";

    struct Program {
        _temp: tempfile::TempDir,
        cwd: PathBuf,
        home: PathBuf,
        store: PathBuf,
        refs: PathBuf,
        brief: PathBuf,
        outside: PathBuf,
        log: PathBuf,
    }
    impl Program {
        fn new() -> Self {
            let temp = common::temp();
            let (cwd, home) = (temp.path().join("project"), temp.path().join("home"));
            let refs = home.join("refs");
            let outside = temp.path().join("elsewhere").join("notes.md");
            for dir in [&cwd, &refs, &outside.parent().unwrap().to_path_buf()] {
                fs::create_dir_all(dir).unwrap();
            }
            let brief = refs.join("brief.md");
            fs::write(&brief, EVIDENCE).unwrap();
            fs::write(&outside, "not under any readable directory").unwrap();
            Self {
                store: orch::store_for(&home, "demo").unwrap(),
                log: temp.path().join("calls.jsonl"),
                _temp: temp,
                cwd,
                home,
                refs,
                brief,
                outside,
            }
        }
        fn member(&self, scenario: &str) -> Res<Vec<String>> {
            let mut argv = common::fake("fake_member");
            argv.push(format!("--fake-scenario={scenario}"));
            argv.push(format!("--fake-log={}", self.log.display()));
            Ok(argv)
        }
        /// Runs the program through the bridge; the brief names the binding brief under the data
        /// home, and every member tries to read `read`. Astra has no Codex here, so it fails.
        fn run(&self, scenario: &str, read: &Path) -> Value {
            let bridge = Bridge::new(Config {
                data_home: Some(self.home.clone()),
                codex: Err(Failure::new("not_installed", "no Codex in this test")),
                wsl: None,
                on_windows: false,
            })
            .with_council(Setup::new(self.member(scenario), self.member(scenario)));
            let brief = format!(
                "Confirm P1; the binding brief is {}.\nREAD-EVIDENCE {}\n",
                self.brief.display(),
                read.display()
            );
            call(
                &bridge,
                "council",
                &json!({"action":"program", "project":"demo", "cwd":self.cwd, "brief":brief}),
            )
        }
        /// The investigation turn of `role`, as the fake logged it.
        fn investigation_call(&self, role: &str) -> Value {
            fs::read_to_string(&self.log)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|c| {
                    c["role"] == role && c["prompt"].as_str().unwrap().contains("Findings schema:")
                })
                .unwrap_or_else(|| panic!("no {role} investigation call"))
        }
        fn investigation(&self) -> StageEntry {
            let s = state::load(&self.store).unwrap().unwrap();
            s.stages
                .into_iter()
                .find(|e| e.stage == Stage::Investigation)
                .unwrap()
        }
    }
    fn argv(call: &Value) -> Vec<String> {
        serde_json::from_value(call["argv"].clone()).unwrap()
    }
    fn added(argv: &[String]) -> Vec<PathBuf> {
        argv.windows(2)
            .filter(|w| w[0] == "--add-dir")
            .map(|w| PathBuf::from(&w[1]))
            .collect()
    }
    fn value_of<'a>(argv: &'a [String], flag: &str) -> &'a str {
        let at = argv
            .iter()
            .position(|a| a == flag)
            .unwrap_or_else(|| panic!("{flag} in {argv:?}"));
        &argv[at + 1]
    }

    #[test]
    fn program_members_get_the_project_home_store_and_named_refs_and_read_outside_cwd() {
    if crate::isolated_home(concat!(module_path!(), "::", "program_members_get_the_project_home_store_and_named_refs_and_read_outside_cwd")) { return; }
        let p = Program::new();
        p.run("", &p.brief);
        let expected = vec![
            p.cwd.clone(),
            p.home.clone(),
            p.store.clone(),
            p.refs.clone(),
        ];
        let agy = p.investigation_call("argon");
        let agy_argv = argv(&agy);
        let roots = added(&agy_argv);
        assert_eq!(roots.len(), expected.len());
        assert_eq!(roots[0], PathBuf::from(agy["cwd"].as_str().unwrap()));
        assert_eq!(roots[2], roots[1].join("orchestrate/demo"));
        assert_eq!(roots[3], roots[1].join("refs"));
        assert!(roots[1] != p.home, "Argon must receive a separate evidence view without sibling work directories");
        assert!(!p.home.starts_with(&roots[1]), "Argon must receive a separate evidence view without sibling work directories");
        assert!(roots[1].components().any(|c| c.as_os_str().to_string_lossy().starts_with(".argon-evidence-")), "Argon must receive a separate evidence view without sibling work directories");
        assert!(agy_argv.iter().any(|a| a == "--sandbox"));
        assert_eq!(value_of(&agy_argv, "--mode"), "plan");
        let fable = p.investigation_call("fable");
        let fable_argv = argv(&fable);
        assert_eq!(added(&fable_argv), expected);
        assert_eq!(value_of(&fable_argv, "--tools"), "Read,Glob,Grep");
        assert_eq!(value_of(&fable_argv, "--allowedTools"), "Read,Glob,Grep");
        assert!(fable_argv.iter().any(|a| a == "--restricted"));
        assert_eq!(PathBuf::from(fable["cwd"].as_str().unwrap()), p.cwd);
        let program = research_program::program_dir(&p.store);
        for member in ["argon", "fable"] {
            let findings = program
                .join("01-investigation")
                .join(member)
                .join("findings.json");
            let findings: Value = serde_json::from_slice(&fs::read(findings).unwrap()).unwrap();
            assert_eq!(findings["items"][0]["claim"], EVIDENCE, "{member}");
        }
        let entry = p.investigation();
        assert_eq!(entry.status, StageStatus::Done);
        assert_eq!(entry.members["argon"], "Ok");
        assert_eq!(entry.members["fable"], "Ok");
        assert_eq!(
            entry.detail.as_deref(),
            Some("astra: no Codex in this test")
        );
    }

    #[test]
    fn an_empty_answer_after_refused_reads_is_on_record_and_not_a_finding() {
    if crate::isolated_home(concat!(module_path!(), "::", "an_empty_answer_after_refused_reads_is_on_record_and_not_a_finding")) { return; }
        let p = Program::new();
        let reply = p.run("empty-items", &p.outside);
        assert_eq!(
            reply["structuredContent"]["error"]["kind"], "too_few_members",
            "{reply}"
        );
        let entry = p.investigation();
        assert_eq!(entry.status, StageStatus::Failed);
        let detail = entry.detail.unwrap();
        assert!(
            detail.contains("argon: no findings; agy refused read_file (ReadFile)"),
            "{detail}"
        );
        assert!(
            detail.contains(&format!(
                "fable: no findings; refused: Read {}",
                p.outside.display()
            )),
            "{detail}"
        );
        assert!(detail.contains("astra: no Codex in this test"), "{detail}");
        let program = research_program::program_dir(&p.store);
        for member in ["argon", "fable"] {
            let dir = program.join("01-investigation").join(member);
            let raw = fs::read_to_string(dir.join("raw.txt")).unwrap();
            assert!(raw.contains(r#"{\"items\":[]}"#), "{member}: {raw}");
            assert!(!dir.join("findings.json").exists(), "{member}");
        }
    }
}


fn isolated_home(full_name: &str) -> bool {
    let name = full_name.split_once("::").unwrap().1;
    if std::env::var("AXIOM_RED_HOME_CHILD").as_deref() == Ok(name) {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("AXIOM_RED_HOME_CHILD", name)
        .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&crate::common::fake("fake_claude")).unwrap())
        .env("AXIOM_AGY_CMD", serde_json::to_string(&crate::common::fake("fake_member")).unwrap())
        .env("AXIOM_CODEX_CMD", serde_json::to_string(&crate::common::fake("fake_codex")).unwrap())
        .env("FAKE_CLAUDE_RECORD", home.path().join("fake-session.json"))
        .env("AXIOM_HOME", home.path())
        .env("AXIOM_DATA_HOME", home.path())
        .output().unwrap();
    assert!(output.status.success(), "isolated test {name} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    true
}
