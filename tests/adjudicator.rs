mod common;
use axiom::{
    codex::AppServer,
    engine::{
        adjudicator::{self, Case, Evidence, Outcome, Ruling},
        budgets::{self, Role},
        policy,
    },
    orch::{self, events},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

struct Fixture {
    _temp: tempfile::TempDir,
    store: PathBuf,
    repo: PathBuf,
    log: PathBuf,
    server: AppServer,
}
impl Fixture {
    fn new(reply: Value) -> Self {
        Self::with_script(json!([{"match":"AXIOM-ENGINE adjudicator", "reply":reply}]))
    }
    fn with_script(responses: Value) -> Self {
        axiom::cli::compose::compose();
        let temp = common::temp();
        let store = temp.path().join("store");
        let repo = temp.path().join("repo");
        fs::create_dir_all(store.join("reports")).unwrap();
        fs::create_dir_all(&repo).unwrap();
        let script = temp.path().join("script.json");
        let log = temp.path().join("log.jsonl");
        fs::write(&script, responses.to_string()).unwrap();
        let mut cmd = common::fake("fake_codex");
        cmd.push(format!("--fake-script={}", script.display()));
        cmd.push(format!("--fake-log={}", log.display()));
        let server = AppServer::new(cmd).with_slots_home(temp.path().join("slots"));
        Self {
            _temp: temp,
            store,
            repo,
            log,
            server,
        }
    }
    fn enable(&self) {
        policy::set(&self.store, "adjudicator", "on").unwrap();
    }
    fn git(&self, args: &[&str]) {
        let output = axiom::base::proc::cmd("git").current_dir(&self.repo).args(args).output().unwrap();
        assert!(output.status.success(), "git fixture: {}", String::from_utf8_lossy(&output.stderr));
    }
    fn commit(&self, title: &str) {
        self.git(&["add", "."]);
        self.git(&["-c", "user.email=fixture@example.invalid", "-c", "user.name=Fixture",
            "-c", "commit.gpgsign=false", "commit", "-qm", title]);
    }
    fn prepare_fix_rounds(&self) -> String {
        self.git(&["init", "-q"]);
        let path = "premise.txt";
        let scope = [path.to_owned()];
        let base = orch::snapshot(&self.repo, &scope);
        fs::write(self.repo.join(path), "the verified premise\n").unwrap();
        let tree = orch::snapshot(&self.repo, &scope);
        let brief = self.store.join("u.brief");
        fs::write(&brief, format!("GOAL fixture\nSCOPE {path}\nVERIFY git hash-object {path}\n")).unwrap();
        fs::write(self.store.join("units.tsv"), format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\t{}\n", brief.display(),
        )).unwrap();
        for (kind, commit) in [("run", base), ("verify", tree.clone())] {
            orch::append_evidence(&self.store, "u", &orch::Evidence {
                kind: kind.into(), command: "git".into(), exit_code: 0, commit, ts: "now".into(),
            }).unwrap();
        }
        orch::brief_gate::pre_review_lint(&self.store, "u", &self.repo).unwrap();
        orch::premise::record(&self.store, "u", "The premise is in premise.txt.", "git hash-object premise.txt").unwrap();
        tree
    }
    fn run(&self, case: &Case, evidence: Vec<Evidence>, reserved: bool) -> Outcome {
        adjudicator::adjudicate(
            &self.server,
            &self.store,
            &self.repo,
            case,
            evidence,
            reserved,
        )
        .unwrap()
    }
    fn events(&self) -> Vec<events::Event> {
        events::read_events(&self.store, 0).unwrap()
    }
    fn log(&self) -> Vec<Value> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}
fn item() -> Vec<Evidence> {
    vec![Evidence {
        id: "E1".into(),
        path: None,
        text: "capture confirms check".into(),
    }]
}
fn needs() -> Case {
    Case::NeedsCheck {
        unit: "u".into(),
        finding: 1,
        needs: "manual".into(),
    }
}
fn assert_person(out: Outcome, expected: &str) {
    match out {
        Outcome::Person { reason } => assert_eq!(reason, expected),
        _ => panic!("expected person"),
    }
}
fn ruling(out: Outcome) -> Ruling {
    match out {
        Outcome::Ruled(r) => r,
        _ => panic!("expected ruling"),
    }
}
fn verdict(store: &Path, findings: Value) {
    fs::write(
        store.join("reports/u.verdict.json"),
        json!({"unit":"u","tree":"abc","verdict":"fail","findings":findings}).to_string(),
    )
    .unwrap();
}

#[test]
fn pass_records_ruling_and_uses_fresh_threads() {
    let f = Fixture::new(json!({"decision":"pass","reason":"confirmed","evidence":["E1"]}));
    f.enable();
    let r = ruling(f.run(&needs(), item(), false));
    assert_eq!(r.id, "adj-1");
    assert_eq!(
        fs::read_to_string(f.store.join("decisions.md")).unwrap(),
        "- [adjudicator adj-1] needs_check u#1: pass: confirmed (evidence: E1)\n"
    );
    let event = f
        .events()
        .into_iter()
        .find(|e| e.kind == "adjudication")
        .unwrap();
    assert_eq!(event.unit.as_deref(), Some("u"));
    assert_eq!(event.data["on_behalf_of_person"], true);
    ruling(f.run(&needs(), item(), false));
    let log = f.log();
    let turns: Vec<_> = log.iter().filter(|v| v["method"] == "turn/start").collect();
    assert_eq!(turns.len(), 2);
    assert_ne!(
        turns[0]["params"]["threadId"],
        turns[1]["params"]["threadId"]
    );
    for turn in turns {
        assert_eq!(turn["params"]["effort"], "max");
        let input = turn["params"]["input"][0]["text"].as_str().unwrap();
        assert!(input.contains("[E1] capture confirms check"));
        assert!(!input.contains("SECRET BRIEF"));
        assert!(!input.contains("SECRET HANDOFF"));
    }
}

#[test]
fn fix_rounds_invokes_adjudicator_by_default() {
    let f = Fixture::new(json!({"decision":"block","reason":"failing check","evidence":["E1"]}));
    let case = Case::FixRounds { unit: "u".into() };
    assert!(adjudicator::adjudicate(&f.server, &f.store, &f.repo, &case, item(), false).is_err());
    assert!(f.log().is_empty(), "a missing premise must prevent a provider call");
    f.prepare_fix_rounds();
    assert!(
        matches!(f.run(&case, item(), false), Outcome::Ruled(_)),
        "fix rounds must reach the adjudicator without enabling it"
    );
}

#[test]
fn fix_rounds_decodes_strict_refusal_and_grant() {
    for (decision, reason, ids) in [
        ("block", "The evidence does not support another round.", Vec::<&str>::new()),
        ("grant_fix", "Repair the verified defect with a bounded successor.", vec!["E1"]),
    ] {
        let reply = json!({
            "decision":decision, "reason":reason, "evidence":ids,
            "answer":null, "why_answer":null, "confidence":null, "quote":null, "searched":null
        });
        let f = Fixture::new(reply.clone());
        f.prepare_fix_rounds();
        let case = Case::FixRounds { unit: "u".into() };
        let result = f.run(&case, item(), false);
        assert!(matches!(&result, Outcome::Ruled(r) if r.decision == decision && r.reason == reason),
            "strict {decision} reply must decode as a ruling: {result:?}");
        let log = f.log();
        let turn = log.iter().find(|v| v["method"] == "turn/start").unwrap();
        let schema = &turn["params"]["outputSchema"];
        let choices = &schema["properties"]["decision"]["enum"];
        assert_eq!(choices, &json!(["grant_fix", "block", "waive"]),
            "FixRounds must constrain the provider to the decisions this case can apply");
        axiom::base::schema::validate(schema, &reply).unwrap();
        assert!(ruling(result).answer.is_none());
    }
}

#[test]
fn unpriced_spend_and_legacy_limits_do_not_cut_off_adjudication() {
    let f = Fixture::new(json!({"decision":"pass","reason":"confirmed","evidence":["E1"]}));
    f.enable();
    budgets::record(&f.store, Role::Adjudicator, "unknown", None, 3, 2, "test").unwrap();
    fs::write(
        f.store.join("policy.json"),
        r#"{"adjudicator":{"enabled":true,"max_adjudications":0,"max_usd":0}}"#,
    )
    .unwrap();
    assert!(
        matches!(f.run(&needs(), item(), false), Outcome::Ruled(_)),
        "legacy caps and unknown spend must not suppress adjudication"
    );
    assert!(budgets::spent(&f.store, Role::Adjudicator).unwrap().unknown);
}

#[test]
fn root_cause_ruling_without_an_artifact_is_refused() {
    let f = Fixture::new(json!({"decision":"waive","reason":"root cause identified","evidence":["E1"]}));
    f.prepare_fix_rounds();
    assert_person(f.run(&Case::FixRounds { unit: "u".into() }, item(), false), "missing_runtime_artifact");
}

#[test]
fn direct_claim_without_resolving_quote_refused() {
    let f = Fixture::new(json!({
        "decision":"pass","reason":"authors said so","evidence":["E1"],
        "confidence":"direct","quote":"> \"never written\" - capture.log"
    }));
    fs::write(f.repo.join("capture.log"), "observed behavior").unwrap();
    let result = f.run(&needs(), item(), false);
    assert!(matches!(result, Outcome::Person { .. }),
        "a direct claim needs a quote that resolves in the reviewed record");
    assert!(f.events().iter().any(|event| event.kind == "adjudication_failed"
        && event.data["error"] == "direct claim requires a resolving quote"));
}

#[test]
fn unknown_claim_without_searched_refused() {
    let f = Fixture::new(json!({
        "decision":"pass","reason":"unknown","evidence":["E1"],"confidence":"unknown"
    }));
    let result = f.run(&needs(), item(), false);
    assert!(matches!(result, Outcome::Person { .. }),
        "an unknown claim must identify the sources searched");
    assert!(f.events().iter().any(|event| event.kind == "adjudication_failed"
        && event.data["error"] == "unknown claim requires searched sources"));
}

#[test]
fn why_ruling_without_record_trail_refused() {
    let f = Fixture::new(json!({
        "decision":"waive","reason":"changed for performance","evidence":["E1"]
    }));
    f.prepare_fix_rounds();
    let artifact = f.repo.join("capture.log");
    fs::write(&artifact, "evidence of current behavior").unwrap();
    let mut evidence = item();
    evidence[0].path = Some(artifact);
    assert_person(f.run(&Case::FixRounds { unit: "u".into() }, evidence, false), "missing_why_trail");
}

fn run_waive_missing_why(retry_answer: Option<Value>) -> (Outcome, usize) {
    let first = json!({"decision":"waive","reason":"covered","evidence":["E1","E2"]});
    let mut retry = first.clone();
    if let Some(answer) = retry_answer {
        retry["why_answer"] = answer;
    }
    let f = Fixture::with_script(json!([
        {"match":"quote the trail verbatim", "reply":retry},
        {"match":"AXIOM-ENGINE adjudicator", "reply":first}
    ]));
    f.prepare_fix_rounds();
    let report = br#"{"findings":[{"kind":"untested"}]}"#;
    fs::write(f.store.join("reports/u.selfcheck.json"), report).unwrap();
    fs::write(f.store.join("reports/u.verify.txt"), "verified behavior").unwrap();
    let case = Case::SelfCheckCoverage { unit: "u".into(), report_sha256: axiom::base::sha256_hex(report) };
    let evidence = adjudicator::evidence_for(&f.store, &f.repo, &case).unwrap();
    let outcome = f.run(&case, evidence, false);
    let turns = f.log().iter().filter(|event| event["method"] == "turn/start").count();
    (outcome, turns)
}

#[test]
fn waive_missing_why_accepts_a_cited_retry() {
    let (outcome, turns) = run_waive_missing_why(Some(json!({
        "cited":[{"source":"premise:u","quote":"The premise is in premise.txt."}],
        "inferred":[], "unanswered":[]
    })));
    assert!(matches!(&outcome, Outcome::Ruled(r) if r.decision == "waive"),
        "expected a waive ruling after the cited retry, got {outcome:?}");
    assert_eq!(turns, 2);
}

#[test]
fn waive_missing_why_twice_requests_a_person() {
    let (outcome, turns) = run_waive_missing_why(None);
    assert_person(outcome, "missing_why_trail");
    assert_eq!(turns, 2);
}

#[test]
fn failed_why_history_is_reported_before_adjudication() {
    let f = Fixture::new(json!({"decision":"pass","reason":"evidence","evidence":["E1"]}));
    f.prepare_fix_rounds();
    verdict(&f.store, json!([{
        "severity":"major", "location":"deleted.rs:1", "check":"contract", "evidence":"failed", "fix":"fix"
    }]));
    let result = adjudicator::adjudicate(&f.server, &f.store, &f.repo,
        &Case::FixRounds { unit: "u".into() }, item(), false);
    assert!(matches!(result, Ok(Outcome::Person { .. })),
        "a failed git history lookup must report the decision for human review");
    assert!(f.events().iter().any(|e| e.kind == "adjudication_failed" && e.data["error"].as_str()
        .is_some_and(|message| message.contains("deleted.rs:1"))));
    assert!(f.log().is_empty());
}

fn why_fixture(test: &str, reply: Value, title: &str, run: impl FnOnce(&Fixture, &Path)) {
    if std::env::var_os("AXIOM_TEST_WHY").is_some() {
        let f = Fixture::new(reply);
        f.git(&["init", "-q"]);
        fs::write(f.repo.join("lib.rs"), "fn a() {}\n").unwrap();
        f.commit(title);
        f.prepare_fix_rounds();
        verdict(&f.store, json!([{
            "severity":"major","location":"lib.rs:1","check":"contract","evidence":"failure","fix":"fix"
        }]));
        run(&f, Path::new(&std::env::var_os("AXIOM_TEST_WHY").unwrap()));
        return;
    }
    let home = common::temp();
    let invocations = home.path().join("github.jsonl");
    let python = r#"import json,sys
path, *argv = sys.argv[1:]
with open(path, 'a', encoding='utf-8') as f: print(json.dumps(argv), file=f)
if argv[:2]==['pr','view']: print(json.dumps({'number':17,'body':'why from the author','comments':[],'reviews':[]}))
elif argv[:2]==['pr','list']: print('[]')
elif argv[:2]!=['auth','status']: sys.exit(2)
"#;
    let github = json!([common::python(), "-I", "-c", python, invocations]);
    let mut command = axiom::base::proc::cmd(std::env::current_exe().unwrap());
    common::set_home(&mut command, home.path()).args(["--exact", test, "--nocapture"])
        .env("AXIOM_TEST_WHY", &invocations)
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env("AXIOM_GH_CMD", github.to_string());
    if test == "home_guard_does_not_disable_path_github_probe" {
        #[cfg(windows)]
        fs::write(home.path().join("gh.cmd"), "@echo fixture 403 forbidden 1>&2\r\n@exit /b 1\r\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fixture = home.path().join("gh");
            fs::write(&fixture, "#!/bin/sh\n echo 'fixture 403 forbidden' >&2\n exit 1\n").unwrap();
            fs::set_permissions(fixture, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let path = std::env::var_os("PATH").unwrap();
        command.env("PATH", std::env::join_paths(
            std::iter::once(home.path().to_owned()).chain(std::env::split_paths(&path))).unwrap())
            .env_remove("AXIOM_GH_CMD");
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{test}: {}\n{}",
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
}

#[test]
fn home_guard_does_not_disable_path_github_probe() {
    why_fixture("home_guard_does_not_disable_path_github_probe",
        json!({"decision":"block","reason":"evidence","evidence":["E1"]}),
        "Introduce the fixture (#17)", |f, _| {
            let outcome = f.run(&Case::FixRounds { unit:"u".into() }, item(), false);
            assert!(matches!(outcome, Outcome::Person { .. }) && f.events().iter().any(|event| {
                event.kind == "adjudication_failed" && event.data["error"].as_str()
                    .is_some_and(|error| error.contains("fixture 403 forbidden"))
            }), "the home guard must let normal PATH discovery surface a fake GitHub 403: {outcome:?}");
            assert!(f.log().is_empty(), "a 403 must stop before any provider call");
        });
}

#[test]
fn trail_includes_pr_discussion_for_each_pr_commit() {
    why_fixture("trail_includes_pr_discussion_for_each_pr_commit", json!({
        "decision":"block","reason":"evidence","evidence":["E1"],
        "why_answer":{"cited":[{"source":"pr:17","quote":"why from the author"}],"inferred":[],"unanswered":[]}
    }), "Introduce the fixture (#17)", |f, _| {
        let outcome = f.run(&Case::FixRounds { unit:"u".into() }, item(), false);
        assert!(matches!(outcome, Outcome::Ruled(_)),
            "a cited PR body must resolve in the commit's recorded PR discussion: {outcome:?}");
        assert!(f.events().iter().any(|event| event.kind == "why_trail"
            && event.data["pr_discussions"]["pr:17"].as_str().unwrap().contains("why from the author")));
    });
}

#[test]
fn thin_trail_starts_one_investigator_per_available_source() {
    why_fixture("thin_trail_starts_one_investigator_per_available_source", json!({
        "decision":"block","reason":"evidence","evidence":["E1"]
    }), "A title without a body", |f, log| {
        f.run(&Case::FixRounds { unit:"u".into() }, item(), false);
        let sources: Vec<_> = f.events().into_iter().filter(|e| e.kind == "why_source").map(|e| e.data).collect();
        assert!(sources.iter().any(|row| row["source"] == "git" && row["status"] == "completed")
            && sources.iter().any(|row| row["source"] == "github" && row["status"] == "completed" && row["result"].is_null()),
            "git and configured GitHub must each run once and preserve empty evidence: {sources:?}");
        let calls = fs::read_to_string(log).unwrap();
        assert_eq!(calls.lines().filter(|line| line.contains(r#""pr", "list""#)).count(), 1);
        assert!(sources.iter().any(|row| row["source"] == "slack"
            && row["status"] == "skipped" && row["reason"] == "no connector"));
    });
}

#[test]
fn why_answer_quote_not_in_trail_refused() {
    why_fixture("why_answer_quote_not_in_trail_refused", json!({
        "decision":"block","reason":"evidence","evidence":["E1"],
        "why_answer":{"cited":[{"source":"pr:17","quote":"invented quote"}],"inferred":[],"unanswered":[]}
    }), "Introduce the fixture (#17)", |f, _| {
        let outcome = f.run(&Case::FixRounds { unit:"u".into() }, item(), false);
        assert!(matches!(outcome, Outcome::Person { .. })
            && f.events().iter().any(|event| event.kind == "why_unanswered"
                && event.data["reason"] == "why citation does not match the record trail"
                && event.data["searched"].as_array().is_some_and(|items| items.contains(&json!("pr:17")))),
            "a retried unsupported citation must remain unanswered with its searched sources");
    });
}
#[test]
fn missing_or_unknown_evidence_falls_back() {
    let f = Fixture::new(json!({"decision":"pass","reason":"x","evidence":["E99"]}));
    f.enable();
    assert_person(f.run(&needs(), vec![], false), "missing_evidence");
    assert!(f.log().is_empty());
    assert_person(f.run(&needs(), item(), false), "missing_evidence");
    assert_eq!(
        f.events()
            .iter()
            .filter(|e| e.kind == "person_request" && e.data["reason"] == "missing_evidence")
            .count(),
        2
    );
}
#[test]
fn disabled_policy_and_reserved_cases_do_not_call() {
    let f = Fixture::new(json!({}));
    assert_person(f.run(&needs(), item(), true), "reserved");
    for question in [
        "please PUSH",
        "merge to main",
        "change the scope",
        "password",
    ] {
        assert_person(
            f.run(
                &Case::CloseAsk {
                    question: question.into(),
                },
                item(),
                false,
            ),
            "reserved",
        );
    }
    assert_person(
        f.run(
            &Case::CouncilDispute {
                claim: "Purchase now".into(),
                positions: vec![],
            },
            item(),
            false,
        ),
        "reserved",
    );
    assert!(!adjudicator::is_reserved("reorder the payload"));
    policy::set(&f.store, "adjudicator", "off").unwrap();
    assert_person(f.run(&needs(), item(), false), "disabled");
    assert!(f.log().is_empty());
    assert_eq!(
        f.events()
            .iter()
            .filter(|e| e.kind == "person_request")
            .count(),
        7
    );
}
#[test]
fn budget_failure_and_invalid_decision() {
    let f = Fixture::new(json!({"decision":"waive","reason":"x","evidence":["E1"]}));
    f.enable();
    policy::set(&f.store, "budget.adjudicator", "0").unwrap();
    assert_person(f.run(&needs(), item(), false), "failed");
    assert_eq!(f.log().iter().filter(|row| row["method"] == "turn/start").count(), 1);
    assert!(f.events().iter().any(|e| e.kind == "role_spend" && e.data["role"] == "adjudicator"));
    policy::set(&f.store, "budget.adjudicator", "none").unwrap();
    assert_person(f.run(&needs(), item(), false), "failed");
}
#[test]
fn council_answer_and_overturn() {
    let f = Fixture::new(
        json!({"decision":"answer","reason":"resolved","evidence":["E1"],"answer":"yes"}),
    );
    f.enable();
    let r = ruling(f.run(
        &Case::CouncilDispute {
            claim: "which design".into(),
            positions: vec!["A".into(), "B".into()],
        },
        item(),
        false,
    ));
    assert_eq!(r.answer.as_deref(), Some("yes"));
    let e = adjudicator::overturn(&f.store, &r.id, "changed facts").unwrap();
    assert_eq!(e.kind, "adjudication_overturned");
    assert_eq!(e.data["on_behalf_of_person"], false);
    assert!(fs::read_to_string(f.store.join("decisions.md"))
        .unwrap()
        .contains("- [person] overturned adj-1: changed facts\n"));
    assert_eq!(
        adjudicator::overturn(&f.store, "adj-9", "x")
            .unwrap_err()
            .kind,
        "not_found"
    );
}
#[test]
fn fix_rounds_apply_only_waives_remaining_failures() {
    let f = Fixture::new(json!({"decision":"waive","reason":"ok","evidence":["E1"],
        "why_answer":{"cited":[],"inferred":[],"unanswered":[{"question":"Any earlier record?","searched":["git"]}]}}));
    f.git(&["init", "-q"]);
    let artifact = f.repo.join("capture.log");
    fs::write(&artifact, "capture confirms check\n").unwrap();
    f.commit("Record the capture\n\nMeasured by the fixture.");
    let tree = f.prepare_fix_rounds();
    fs::write(f.store.join("reports/u.verdict.json"), json!({
        "unit":"u", "tree":tree, "verdict":"fail",
        "findings":[{"severity":"major","location":"capture.log:1"},{"severity":"blocker"},{"severity":"minor"}]
    }).to_string()).unwrap();
    orch::append_evidence(&f.store, "u", &orch::Evidence {
        kind: "review".into(), command: "claude-review".into(), exit_code: 1,
        commit: tree.clone(), ts: "now".into(),
    }).unwrap();
    orch::append_evidence(&f.store, "u", &orch::waive_row(1, "already", &tree, false)).unwrap();
    let case = Case::FixRounds { unit: "u".into() };
    let block = Ruling {
        id: "adj-1".into(),
        decision: "block".into(),
        reason: "ok".into(),
        evidence: vec![],
        answer: None,
    };
    let before = orch::evidence(&f.store, "u").unwrap().len();
    adjudicator::apply(&f.store, &case, &block).unwrap();
    assert_eq!(orch::evidence(&f.store, "u").unwrap().len(), before);
    let mut evidence = item();
    evidence[0].path = Some(artifact);
    let r = ruling(f.run(&case, evidence, false));
    adjudicator::apply(&f.store, &case, &r).unwrap();
    let rows = orch::evidence(&f.store, "u").unwrap();
    let ws = orch::waivers(&rows);
    assert_eq!(ws.len(), 2);
    assert_eq!(ws[1].number, 2);
    assert_eq!(ws[1].reason, "adjudicator adj-1: ok");
    assert!(ws[1].closes);
    assert_eq!(orch::read_units(&f.store).unwrap()[0].state, "verified");
}
#[test]
fn evidence_pack_limits_and_excludes_other_material() {
    let f = Fixture::new(json!({}));
    fs::write(f.repo.join("capture.log"), "CAPTURE").unwrap();
    fs::write(f.store.join("reports/u.verify.txt"), "VERIFY").unwrap();
    fs::write(f.repo.join("brief.md"), "SECRET BRIEF").unwrap();
    fs::write(f.repo.join("core.md"), "SECRET CORE").unwrap();
    fs::write(f.store.join("handoff.md"), "SECRET HANDOFF").unwrap();
    verdict(
        &f.store,
        json!([{ "severity":"major", "check":"untested", "needs":"manual", "evidence":"capture.log brief.md handoff.md core.md" }]),
    );
    events::append_event(
        &f.store,
        "test",
        None,
        Some("u"),
        json!({"message":"event"}),
    )
    .unwrap();
    events::append_event(
        &f.store,
        "test",
        None,
        Some("other"),
        json!({"message":"other"}),
    )
    .unwrap();
    let pack = adjudicator::evidence_for(&f.store, &f.repo, &needs()).unwrap();
    assert_eq!(
        pack.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        vec!["E1", "E2", "E3"]
    );
    assert_eq!(pack[0].text, "CAPTURE");
    assert_eq!(pack[1].text, "VERIFY");
    assert!(pack[2].text.contains("event"));
    assert!(pack
        .iter()
        .all(|e| !e.text.contains("SECRET") && e.text.len() <= 8192));
}

#[test]
fn fix_rounds_evidence_keeps_decisions_without_codex_progress() {
    let f = Fixture::new(json!({}));
    fs::write(f.store.join("reports/u.verify.txt"), "passing VERIFY").unwrap();
    events::append_event(&f.store, "codex_turn", None, Some("u"),
        json!({"method":"item/reasoning/textDelta"})).unwrap();
    events::append_event(&f.store, "adjudication_pending", None, Some("u"),
        json!({"id":"decision-1"})).unwrap();
    let pack = adjudicator::evidence_for(&f.store, &f.repo, &Case::FixRounds { unit: "u".into() }).unwrap();
    assert!(pack.iter().any(|e| e.text.contains("passing VERIFY")));
    assert!(pack.iter().any(|e| e.text.contains("decision-1")));
    assert!(pack.iter().all(|e| !e.text.contains("codex_turn")), "{pack:?}");
}

#[test]
fn existing_rulings_and_metered_spend_do_not_cut_off_adjudication() {
    let f = Fixture::new(json!({"decision":"pass","reason":"confirmed","evidence":["E1"]}));
    f.enable();
    for _ in 0..5 {
        ruling(f.run(&needs(), item(), false));
    }
    budgets::record(
        &f.store,
        Role::Adjudicator,
        "known",
        Some(5.0),
        0,
        0,
        "test",
    )
    .unwrap();
    assert_eq!(ruling(f.run(&needs(), item(), false)).id, "adj-6");
}

#[test]
fn evidence_content_is_capped_and_passed_without_other_files() {
    let f = Fixture::new(json!({"decision":"pass", "reason":"confirmed", "evidence":["E1"]}));
    f.enable();
    fs::write(f.repo.join("capture.log"), "é".repeat(5000)).unwrap();
    fs::write(f.repo.join("brief.md"), "SECRET BRIEF").unwrap();
    fs::write(f.repo.join("core.md"), "SECRET CORE").unwrap();
    fs::write(f.repo.join("handoff.md"), "SECRET HANDOFF").unwrap();
    verdict(
        &f.store,
        json!([{"severity":"major", "check":"untested", "needs":"manual", "evidence":"capture.log brief.md handoff.md core.md"}]),
    );
    let pack = adjudicator::evidence_for(&f.store, &f.repo, &needs()).unwrap();
    assert_eq!(pack.len(), 1);
    assert_eq!(pack[0].text.len(), 8192);
    ruling(f.run(&needs(), pack, false));
    let log = f.log();
    let input = log.iter().find(|e| e["method"] == "turn/start").unwrap()["params"]["input"][0]
        ["text"]
        .as_str()
        .unwrap();
    assert!(!input.contains("SECRET BRIEF"));
    assert!(!input.contains("SECRET HANDOFF"));
}
