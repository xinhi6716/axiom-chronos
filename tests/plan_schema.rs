use axiom::{base::schema, research_program::plan_schema::{validate_audit, PacketContext}, seams::{contracts::{PacketLeaf, PacketManifest}, sha256_hex}};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn plan() -> Value {
    json!({
        "schema_version":2, "summary":"Boundary regression", "coverage":{"read":[],"not_read":[]}, "out_of_scope":[],
        "restated_goal":"Reject malformed boundaries", "problem":"Unchecked input", "restated_problem":"Unvalidated input passes the parser",
        "done_predicate":"cargo test parser", "rigor":{"level":"high","reason":"Input boundary"},
        "changes":[{
            "id":"C1", "area":"correctness", "location":"src/parser.rs", "evidence":"commit:abcdef1", "problem":"Bad input",
            "change":"Check shape", "verify":"Run parser test", "tier":"sol", "effort":"high", "risk":"standard", "reason":"Regression",
            "user":"CLI callers", "justification":"Avoid partial output", "baseline":"cargo test parser before change",
            "raw_material":[], "outside_check":"Existing parser integration test"
        }]
    })
}

fn assert_refused(plan: &Value, field: &str) {
    let dir = tempfile::tempdir().unwrap();
    let result = validate_audit(plan, dir.path(), None);
    assert!(result.is_err_and(|e| e.message.contains(field)), "audit must name invalid field {field}");
}

fn missing(path: &str, key: &str) {
    let mut plan = plan();
    plan.pointer_mut(path).unwrap().as_object_mut().unwrap().remove(key);
    assert_refused(&plan, key);
}

#[test]
fn plan_without_done_predicate_rejected() { missing("", "done_predicate"); }

#[test]
fn change_without_baseline_rejected() { missing("/changes/0", "baseline"); }

#[test]
fn change_without_user_or_justification_refused() {
    missing("/changes/0", "user");
    missing("/changes/0", "justification");
}

#[test]
fn plan_without_restated_goal_rejected() { missing("", "restated_goal"); }

#[test]
fn plan_without_restated_problem_refused() { missing("", "restated_problem"); }

#[test]
fn change_without_outside_check_rejected() { missing("/changes/0", "outside_check"); }

#[test]
fn raw_material_path_must_exist() {
    let mut plan = plan();
    plan["changes"][0]["raw_material"] = json!(["receipts/run.log"]);
    assert_refused(&plan, "raw_material");
}

#[test]
fn experiment_choice_without_prototype_and_recommendation_rejected() {
    let mut plan = plan();
    plan["open_choices"] = json!([{"question":"Which parser?","settle_by":"experiment"}]);
    assert_refused(&plan, "prototype");
    plan["open_choices"][0]["prototype"] = json!("Run both against the fixture");
    assert_refused(&plan, "recommendation");
}

#[test]
fn change_evidence_must_cite_commit_pr_memory_or_no_record() {
    let mut plan = plan();
    plan["changes"][0]["evidence"] = json!("probably true");
    assert_refused(&plan, "evidence");
}

#[test]
fn perf_items_out_of_mantra_order_flagged() {
    let mut plan = plan();
    let mut copy = plan["changes"][0].clone();
    copy["mantra"] = json!(1);
    plan["changes"][0]["mantra"] = json!(7);
    plan["playbook"] = json!("perf-issue");
    plan["changes"].as_array_mut().unwrap().push(copy);
    assert_refused(&plan, "mantra order");
}

#[test]
fn refactoring_plan_without_target_shape_refused() {
    let mut plan = plan();
    plan["playbook"] = json!("refactoring");
    assert_refused(&plan, "target_shape");
}

#[test]
fn principle_citation_without_decision_refused() {
    let mut plan = plan();
    plan["changes"][0]["principles"] = json!([{"id":"boundary-discipline","decision_changed":"  "}]);
    assert_refused(&plan, "decision_changed");
}

#[test]
fn principle_cited_without_leaf_in_packet_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "skills/principle-boundary-discipline/SKILL.md";
    let vendor = root.join("third_party/pstack");
    let leaf = vendor.join(path);
    fs::create_dir_all(leaf.parent().unwrap()).unwrap();
    fs::write(&leaf, b"A vendored principle.").unwrap();
    fs::create_dir(root.join("packets")).unwrap();
    let manifest_path = root.join("packets/session-a.json");
    let mut manifest = PacketManifest { version: 1, session: "session-a".into(), leaves: vec![PacketLeaf { path: "principle-index.md".into(), sha256: sha256_hex(b"index") }] };
    let mut plan = plan();
    plan["changes"][0]["principles"] = json!([{"id":"boundary-discipline","decision_changed":"Validate before dispatch"}]);
    let validate = |plan: &Value, root: &Path| validate_audit(plan, root, Some(PacketContext { store: root, session: "session-a", vendored_root: &vendor }));
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(validate(&plan, root).is_err_and(|e| e.message.contains("not in session packet")), "the index alone must not satisfy a principle citation");
    manifest.leaves.push(PacketLeaf { path: path.into(), sha256: sha256_hex(b"wrong text") });
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(validate(&plan, root).is_err_and(|e| e.message.contains("hash")), "a stale leaf hash must not satisfy a principle citation");
    manifest.leaves.last_mut().unwrap().sha256 = sha256_hex(b"A vendored principle.");
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(validate(&plan, root).is_ok(), "the session's matching leaf must satisfy a principle citation");
}

#[test]
fn critic_goal_mismatch_check_accepted() {
    let shape = serde_json::from_str(include_str!("../engine/research/review.schema.json")).unwrap();
    for check in ["goal_mismatch", "misread", "target_shape"] {
        assert!(schema::validate(&shape, &json!({"verdict":"revise","findings":[{"check":check,"item":"C1","reason":"Scope mismatch"}]})).is_ok(), "critic schema must accept {check}");
    }
}

#[test]
fn critic_schema_excludes_bug_classes() {
    let shape = serde_json::from_str(include_str!("../engine/research/review.schema.json")).unwrap();
    for check in ["bug", "regression"] {
        assert!(schema::validate(&shape, &json!({"verdict":"revise","findings":[{"check":check,"item":"C1","reason":"Scope mismatch"}]})).is_err(), "critic must not run bug or regression review on abstract plans");
    }
}

#[test]
fn current_and_legacy_audits_are_readable() {
    let dir = tempfile::tempdir().unwrap();
    assert!(validate_audit(&plan(), dir.path(), None).is_ok(), "a complete versioned audit must validate");
    let legacy = json!({"summary":"Legacy","coverage":{"read":[],"not_read":[]},"changes":[],"out_of_scope":[]});
    assert!(validate_audit(&legacy, dir.path(), None).is_ok(), "a beta plan remains readable");
}

mod production {
    use super::*;
    use axiom::{
        base::Res,
        council::Status,
        research_program::{
            adjudication::{Adjudication, Adjudicator, Finding, Ruling, RulingDecision},
            investigation::{MemberCall, MemberReply, ResearchMember},
            runner::{self, CouncilStage, Members, ProgramConfig},
            state::{self, StageStatus},
            Stage,
        },
    };
    use std::sync::{atomic::{AtomicBool, AtomicUsize, Ordering}, Mutex};

    struct Run {
        temp: tempfile::TempDir,
        audit: Value,
        revision: Option<(String, Value)>,
        planning_prompt: Mutex<String>,
        judgments: AtomicUsize,
        complexity: bool,
        drop_change: AtomicBool,
    }

    struct SecondInvestigator<'a>(&'a Run);

    impl ResearchMember for SecondInvestigator<'_> {
        fn name(&self) -> &str { "second" }
        fn call(&self, call: &MemberCall, stop: &AtomicBool) -> MemberReply {
            self.0.call(call, stop)
        }
    }

    impl Run {
        fn new(audit: Value) -> Self {
            Self {
                temp: tempfile::tempdir().unwrap(), audit, revision: None,
                planning_prompt: Mutex::default(), judgments: AtomicUsize::new(0),
                complexity: false, drop_change: AtomicBool::new(false),
            }
        }

        fn run(&self) -> Res<Value> {
            let cfg = ProgramConfig {
                store: self.temp.path().join("store"), cwd: self.temp.path().into(),
                question: "Check boundary discipline at the parser".into(),
                sources: vec![], home: self.temp.path().join("home"), initial_cap_usd: 0.0,
            };
            runner::run(&cfg, &Members {
                investigators: vec![self, &SecondInvestigator(self)], red_team: self, pre_mortem: self, synthesizer: self,
            }, self, self, &AtomicBool::new(false))
        }
    }

    impl ResearchMember for Run {
        fn name(&self) -> &str { "fixture" }
        fn call(&self, call: &MemberCall, _: &AtomicBool) -> MemberReply {
            let output = match call.stage.as_str() {
                "investigate" => json!({"items":[{"claim":"c","source":"src/a:2","confidence":"high","evidence":"e"}]}),
                "red_team" if self.complexity => json!({"verdict":"revise","findings":[{"check":"complexity","item":"C1","reason":"too broad"}]}),
                "red_team" => json!({"verdict":"pass","findings":[]}),
                "pre_mortem" => json!({"failures":[]}),
                "synthesis" => {
                    self.planning_prompt.lock().unwrap().clone_from(&call.prompt);
                    let plan = self.revision.as_ref().filter(|(commit, _)| call.prompt.contains(commit))
                        .map_or(&self.audit, |(_, plan)| plan);
                    json!({"summary":"s","conclusions":[],"open_questions":[],"priority_checks":[],"plan":plan})
                }
                other => panic!("unexpected fixture stage {other}"),
            };
            MemberReply { status: Status::Ok, output: Some(output), raw: None, model: Some("fixture".into()),
                provider: self.name().into(), usd: Some(0.01), tokens: 1, detail: None }
        }
    }

    impl CouncilStage for Run {
        fn debate(&self, _: &Path, _: &Path, _: &str, _: f64, _: &AtomicBool) -> Res<Value> {
            Ok(json!({"cost":{"usd":0.01}}))
        }
    }

    impl Adjudicator for Run {
        fn adjudicate(&self, _: &Value, findings: &[Finding], _: &AtomicBool) -> Res<Adjudication> {
            self.judgments.fetch_add(1, Ordering::Relaxed);
            Ok(Adjudication {
                model: "judge".into(),
                rulings: findings.iter().map(|finding| Ruling {
                    finding: finding.id.clone(), decision: RulingDecision::Upheld, reason: "too broad".into(),
                }).collect(),
                dropped_changes: if self.drop_change.load(Ordering::Relaxed) { vec!["C1".into()] } else { vec![] },
            })
        }
    }

    #[test]
    fn new_synthesis_cannot_select_the_legacy_contract() {
        let case = Run::new(json!({"summary":"old","coverage":{"read":[],"not_read":[]},"changes":[],"out_of_scope":[]}));
        assert!(case.run().is_err_and(|e| e.kind == "malformed" && e.message.contains("schema_version")),
            "a newly produced plan must fail on a missing schema_version");
        assert_eq!(case.judgments.load(Ordering::Relaxed), 0);
        assert!(!case.temp.path().join("store/astra/plan.json").exists());
    }

    #[test]
    fn invalid_material_fails_synthesis_before_the_judge_and_can_be_retried() {
        let mut audit = plan();
        audit["changes"][0]["raw_material"] = json!(["receipt.log"]);
        let case = Run::new(audit);
        assert!(case.run().is_err_and(|e| e.message.contains("raw_material")));
        assert_eq!(case.judgments.load(Ordering::Relaxed), 0,
            "the judge must never receive an audit with missing raw material");
        let state = state::load(&case.temp.path().join("store")).unwrap().unwrap();
        assert!(state.stages.iter().any(|s| s.stage == Stage::Synthesis && s.status == StageStatus::Failed));
        fs::write(case.temp.path().join("receipt.log"), "observed").unwrap();
        assert_eq!(case.run().unwrap()["complete"], true);
        assert_eq!(case.judgments.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn published_plan_opens_with_intent_and_only_asks_owner_choices() {
        let mut audit = plan();
        audit["open_choices"] = json!([
            {"question":"Which release window?","settle_by":"owner"},
            {"question":"Which parser is faster?","settle_by":"experiment","prototype":"Time both","recommendation":"Keep A"}
        ]);
        let case = Run::new(audit);
        assert_eq!(case.run().unwrap()["complete"], true);
        let dir = case.temp.path().join("store/astra");
        let report = fs::read_to_string(dir.join("plan-final.md")).unwrap();
        assert!(report.lines().find(|line| !line.trim().is_empty() && !line.starts_with('#'))
            .is_some_and(|line| line.contains("Reject malformed boundaries")),
            "the published plan must open with the restated goal");
        assert!(report.contains("Unvalidated input passes the parser") && report.contains("cargo test parser"));
        assert!(report.contains("Which release window?"));
        assert!(!report.contains("Which parser is faster?"));
        let saved: Value = serde_json::from_slice(&fs::read(dir.join("plan.json")).unwrap()).unwrap();
        assert_eq!(saved["open_choices"], case.audit["open_choices"]);
    }

    #[test]
    fn synthesis_receives_the_vendored_principle_index_with_triggers() {
        let case = Run::new(plan());
        assert_eq!(case.run().unwrap()["complete"], true);
        let prompt = case.planning_prompt.lock().unwrap();
        for id in axiom::engine::pstack::principle_ids() {
            let leaf = axiom::engine::pstack::skill(&format!("principle-{id}")).unwrap();
            let trigger = leaf.lines().find_map(|s| s.strip_prefix("description: "))
                .unwrap().trim_matches('"');
            assert!(prompt.contains(&id) && prompt.contains(trigger),
                "Astra's planning packet must carry the vendored trigger for {id}");
        }
    }

    #[test]
    fn upheld_complexity_requires_a_changed_plan_before_publication() {
        let mut case = Run::new(plan());
        case.complexity = true;
        let result = case.run();
        assert!(result.is_err_and(|e| e.kind == "malformed" && e.message.contains("C1")),
            "an upheld complexity finding must prevent publication of its unchanged item");
        let dir = case.temp.path().join("store/astra");
        assert!(!dir.join("plan.json").exists());
        case.drop_change.store(true, Ordering::Relaxed);
        assert_eq!(case.run().unwrap()["complete"], true);
        assert!(!fs::read_to_string(dir.join("plan-final.md")).unwrap().contains("Check shape"));
        let delivered: Value = serde_json::from_slice(&fs::read(dir.join("plan.json")).unwrap()).unwrap();
        assert_eq!(delivered["changes"], json!([]), "the dispatchable plan must omit the dropped item");
        let draft = axiom::research_program::program_dir(&case.temp.path().join("store"))
            .join(Stage::Synthesis.artifact());
        let original: Value = serde_json::from_slice(&fs::read(draft).unwrap()).unwrap();
        assert_eq!(original["plan"], case.audit);
        assert!(fs::read_to_string(dir.join("ruling.md")).unwrap().contains("too broad"));
    }

    fn git(root: &Path, args: &[&str]) -> String {
        let result = axiom::base::proc::cmd("git").current_dir(root)
            .args(["-c","user.name=Fixture","-c","user.email=fixture@example.invalid",
                "-c","commit.gpgsign=false","-c","core.hooksPath=disabled-hooks"])
            .args(args).output().unwrap();
        assert!(result.status.success(), "fixture git failed: {}", String::from_utf8_lossy(&result.stderr));
        String::from_utf8(result.stdout).unwrap().trim().into()
    }

    #[test]
    fn planning_receives_commit_evidence_for_the_named_lines() {
        let case = Run::new(plan());
        let root = case.temp.path();
        git(root, &["init","-q"]);
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/a"), "first\nsecond\n").unwrap();
        git(root, &["add","--","src/a"]);
        git(root, &["commit","-qm","Introduce parser","-m","Keep parity with v1 records."]);
        let origin = git(root, &["rev-parse","HEAD"]);
        fs::write(root.join("src/a"), "different\nsecond\n").unwrap();
        git(root, &["commit","-qam","Unrelated header edit"]);
        assert_eq!(case.run().unwrap()["complete"], true);
        let prompt = case.planning_prompt.lock().unwrap();
        assert!(prompt.contains(&origin) && prompt.contains("Keep parity with v1 records."),
            "the planning packet must cite the commit and rationale for src/a:2");
        assert!(!prompt.contains("Unrelated header edit"));
    }

    #[test]
    fn synthesis_revisits_locations_first_named_in_its_draft() {
        let mut audit = plan();
        audit["changes"][0]["location"] = json!("src/later:2");
        audit["changes"][0]["evidence"] = json!("no record");
        let mut case = Run::new(audit);
        let root = case.temp.path();
        git(root, &["init", "-q"]);
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/later"), "header\nfirst implementation\n").unwrap();
        git(root, &["add", "src/later"]);
        git(root, &["commit", "-qm", "Reason for the later change"]);
        let commit = git(root, &["rev-parse", "HEAD"]);
        let mut revised = case.audit.clone();
        revised["changes"][0]["evidence"] = json!(format!("commit:{commit}"));
        case.revision = Some((commit, revised.clone()));
        case.run().unwrap();
        let published: Value = serde_json::from_slice(&fs::read(root.join("store/astra/plan.json")).unwrap()).unwrap();
        assert_eq!(published["changes"][0]["evidence"], revised["changes"][0]["evidence"],
            "the published plan must use the history returned for a location first named by its synthesizer");
    }

    #[test]
    fn broken_history_is_distinct_from_no_record() {
        let case = Run::new(plan());
        let root = case.temp.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/a"), "first\nsecond\n").unwrap();
        fs::write(root.join(".git"), "gitdir: missing-fixture-repo\n").unwrap();
        assert!(case.run().is_err_and(|e| e.kind == "history_unavailable"),
            "failed git history must be reported before asking for a plan");
        assert!(case.planning_prompt.lock().unwrap().is_empty());
    }

    #[test]
    fn an_unrepresentable_digest_total_leaves_the_research_complete() {
        use axiom::research_program::{budget::Budget, program_dir};
        let case = Run::new(plan());
        let store = case.temp.path().join("store");
        let mut budget = Budget::open(&program_dir(&store).join("budget.json"), "store", 0.0).unwrap();
        budget.charge("prior-a", None, u64::MAX).unwrap();
        budget.charge("prior-b", None, 1).unwrap();
        let result = std::panic::catch_unwind(|| case.run());
        assert!(result.is_ok_and(|value| value.is_ok_and(|digest|
            digest["complete"] == true && digest["budget"]["unpriced_tokens"].is_null())),
            "unrepresentable aggregate usage must not prevent delivery of the completed research");
    }
}
