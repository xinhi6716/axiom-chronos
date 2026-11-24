#[path = "common/arena.rs"]
mod arena_fixture;

use axiom::base::Res;
use axiom::playbook::{self, Playbook};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn put(store: &Path, file: &str, data: Value) {
    let path = store.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data.to_string()).unwrap();
}

fn store(p: &str) -> tempfile::TempDir {
    let s = tempfile::tempdir().unwrap();
    put(
        s.path(),
        "goal.json",
        json!({"playbook":p,"wish":p,"status":"active"}),
    );
    s
}

fn denies(result: Res<()>, kind: &str, assertion: &str) {
    assert_eq!(
        result.as_ref().err().map(|e| e.kind.as_str()),
        Some(kind),
        "{assertion}: {result:?}"
    );
}

#[test]
fn playbooks_toml_equals_vendored_dir() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("third_party/pstack/skills/poteto-mode/playbooks");
    let mut expected: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(expected.len(), 22, "Pstack 0.15.48 vendors 22 playbooks");
    expected.push("figure-it-out".into());
    expected.sort();
    let result = playbook::catalog();
    assert!(result.is_ok(), "23 real-source catalog entries: {result:?}");
    let entries = result.unwrap();
    let mut actual: Vec<_> = entries.iter().map(|e| playbook::id(e.playbook)).collect();
    actual.sort();
    assert_eq!(actual, expected, "catalog IDs diverged from vendor");
    for entry in entries {
        let id = playbook::id(entry.playbook);
        let source = if id == "figure-it-out" {
            "third_party/pstack/skills/figure-it-out/SKILL.md".to_owned()
        } else {
            format!("third_party/pstack/skills/poteto-mode/playbooks/{id}.md")
        };
        assert_eq!(entry.source, source);
        let text = fs::read_to_string(root.join(source)).unwrap();
        let mut lines = text.lines();
        assert!(!entry.steps.is_empty(), "{id} has no todos");
        for step in &entry.steps {
            assert!(
                lines.any(|line| line == step.text),
                "{id}: non-verbatim or out-of-order todo {}",
                step.id
            );
            assert!(!step.gate.is_empty(), "{id}: no gate for {}", step.id);
        }
    }
}

#[test]
fn investigation_playbook_forces_answer_mode() {
    assert_eq!(
        playbook::classify("How does the counter work?", "change"),
        Some(Playbook::Investigation),
        "route a how question to investigation"
    );
    assert_eq!(
        playbook::effective_mode(Playbook::Investigation, "change", "").unwrap(),
        "answer"
    );
    assert_eq!(
        playbook::classify("Reorganize the workspace over several weeks", "change"),
        Some(Playbook::FigureItOut)
    );
    let s = store("investigation");
    put(
        s.path(),
        "goal.json",
        json!({"playbook":"investigation","mode":"change","wish":"Why does the counter start at one?"}),
    );
    let mut answer = json!({"sections":[{"heading":"Overview","text":"The base starts at one."}],"entries":[{"location":"src/a.rs:1","proof":"initial counter fixture"}],"hypotheses":[{"claim":"one-based indexing","confidence":"moderate"}]});
    put(s.path(), "answer.json", answer.clone());
    fs::create_dir(s.path().join("grounding")).unwrap();
    fs::write(s.path().join("grounding/how.md"), "Counter initializer").unwrap();
    denies(
        playbook::done_gate(s.path()),
        "why_required",
        "motivation question requires a why trail",
    );
    fs::write(
        s.path().join("grounding/why.md"),
        "One-based labels date to the first version",
    )
    .unwrap();
    denies(
        playbook::done_gate(s.path()),
        "answer_shape",
        "how-shaped answer needs all ordered sections",
    );
    answer["sections"] = json!([
        "Overview",
        "Key Concepts",
        "How It Works",
        "Where Things Live",
        "Gotchas"
    ]
    .map(|heading| json!({"heading":heading,"text":"No further detail"})));
    put(s.path(), "answer.json", answer.clone());
    denies(
        playbook::done_gate(s.path()),
        "verdict_required",
        "a shaped answer still needs a verdict",
    );
    answer["verdict"] = json!("supported");
    answer["reasons"] = json!("initializer returns one");
    answer["premise_check"] = json!("the premise holds on the tested surface");
    put(s.path(), "answer.json", answer);
    denies(
        playbook::done_gate(s.path()),
        "unresolved_step",
        "valid answer still needs the journal",
    );
}

#[test]
fn answer_playbooks_never_enter_tdd_pipeline() {
    for p in ["investigation", "runtime-forensics", "trace-forensics"] {
        let s = store(p);
        for step in [
            "RED",
            "GREEN",
            "VERIFY",
            "SELF-CHECK",
            "REVIEW",
            "dispatch",
            "write",
        ] {
            denies(
                playbook::check_step(s.path(), step),
                "answer_read_only",
                "answer route cannot enter TDD or dispatch",
            );
        }
        assert!(playbook::check_step(s.path(), "ground").is_ok());
    }
}

#[test]
fn bug_fix_unit_without_red_refused_in_unrouted_store() {
    let s = store("bug-fix");
    fs::write(s.path().join("evidence.jsonl"), json!({"kind":"red","command":"test fixture","exit_code":1,"commit":"old","ts":"1","unit":"other","surface":"fixture"}).to_string()).unwrap();
    put(
        s.path(),
        "unit.json",
        json!({"id":"counter","surface":"fixture","base":"old"}),
    );
    denies(
        playbook::check_step(s.path(), "GREEN"),
        "red_required",
        "another unit's RED cannot authorize a fix",
    );
    denies(
        playbook::done_gate(s.path()),
        "red_required",
        "bug fix refuses done without RED repro",
    );
    fs::write(s.path().join("evidence.jsonl"), json!({"kind":"red","command":"test fixture","exit_code":1,"commit":"old","ts":"1","unit":"counter","surface":"fixture"}).to_string()).unwrap();
    denies(
        playbook::check_step(s.path(), "GREEN"),
        "grounding_required",
        "bug fix needs how and why after repro",
    );
    fs::create_dir(s.path().join("grounding")).unwrap();
    fs::write(
        s.path().join("grounding/how.md"),
        "How the counter advances",
    )
    .unwrap();
    denies(
        playbook::check_step(s.path(), "GREEN"),
        "why_required",
        "how alone does not establish why",
    );
    fs::write(
        s.path().join("grounding/why.md"),
        "Counter regression history",
    )
    .unwrap();
    assert!(playbook::check_step(s.path(), "GREEN").is_ok());
}

macro_rules! requires {
    ($name:ident, $book:literal, $step:literal, $kind:literal) => {
        #[test]
        fn $name() {
            let s = store($book);
            denies(
                playbook::check_step(s.path(), $step),
                $kind,
                stringify!($name),
            );
        }
    };
}

requires!(
    perf_goal_requires_baseline,
    "perf-issue",
    "dispatch",
    "baseline_required"
);

#[test]
fn unlisted_change_steps_require_a_vetted_baseline() {
    let s = store("perf-issue");
    let p = s.path();
    assert!(playbook::check_step(p, "how").is_ok());
    for step in ["commit", "apply", "patch", "refactor", "deploy"] {
        denies(
            playbook::check_step(p, step),
            "baseline_required",
            "unlisted change step still requires a vetted benchmark",
        );
    }
    put(p, "bench/results.json", good_bench());
    assert!(
        playbook::check_step(p, "baseline").is_ok(),
        "the catalog's prerequisite step can run before grounding"
    );
    denies(
        playbook::check_step(p, "apply"),
        "grounding_required",
        "an unlisted change also needs grounding",
    );
    grounded(p);
    assert!(playbook::check_step(p, "apply").is_ok());
}

#[test]
fn unlisted_change_steps_cannot_bypass_a_design_checkpoint() {
    let s = store("figure-it-out");
    put(
        s.path(),
        "goal.json",
        json!({"playbook":"figure-it-out","wish":"Build a counter\nDESIGN_CHECKPOINT: requested"}),
    );
    denies(
        playbook::check_step(s.path(), " Apply "),
        "checkpoint_required",
        "an unlisted change step still requires design approval",
    );
}
#[test]
fn refactoring_goal_requires_baseline_capture() {
    let s = store("refactoring");
    let p = s.path();
    denies(
        playbook::check_step(p, "GREEN"),
        "baseline_required",
        "refactoring_goal_requires_baseline_capture",
    );
    denies(
        playbook::check_step(p, "plan"),
        "target_shape_required",
        "refactoring needs an explicit target shape",
    );
    put(
        p,
        "plan.json",
        json!({"target_shape":{"module_layout":"one module","types":"Counter","call_graph":"increment -> Counter"}}),
    );
    put(
        p,
        "unit.json",
        json!({"id":"counter","base":"old","surface":"cli"}),
    );
    fs::write(p.join("baseline.txt"), "counter: 1").unwrap();
    put(
        p,
        "refactor-baseline.json",
        json!({"base":"old","capture":"baseline.txt","pin":"counter fixture"}),
    );
    let pin = json!({"kind":"pin","command":"counter fixture","exit_code":0,"commit":"old","ts":"1","unit":"counter","surface":"cli"});
    let mut parity = json!({"kind":"unchanged","command":"counter fixture","exit_code":1,"commit":"new","ts":"2","unit":"counter","surface":"cli"});
    fs::write(p.join("evidence.jsonl"), format!("{pin}\n{parity}\n")).unwrap();
    fs::create_dir(p.join("grounding")).unwrap();
    fs::write(
        p.join("grounding/how.md"),
        "Counter initializer and increment",
    )
    .unwrap();
    assert!(playbook::check_step(p, "GREEN").is_ok());
    let failure = playbook::check_step(p, "ship").unwrap_err();
    assert_eq!(failure.kind, "pin_broken");
    assert!(failure
        .message
        .contains("split into a bug-fix or feature unit"));
    parity["exit_code"] = json!(0);
    fs::write(p.join("evidence.jsonl"), format!("{pin}\n{parity}\n")).unwrap();
    denies(
        playbook::check_step(p, "ship"),
        "reader_load_required",
        "refactor needs reader-load delta",
    );
    put(
        p,
        "reply-evidence.json",
        json!({"structure":"one module","shipped":"counter","reverted":"none",
            "pin":"prefilled pin","equivalence":"prefilled proof",
            "no_new_behavior":"prefilled verdict","reader_load_delta":"prefilled delta"}),
    );
    let failure = playbook::check_reply(p).unwrap_err();
    assert_eq!(failure.kind, "missing_reply_field");
    assert_eq!(failure.message, "refactoring: missing reader_load_delta");
    put(
        p,
        "reader-load.json",
        json!({"branches":-2,"wrappers":0,"loc":-5}),
    );
    assert!(playbook::check_step(p, "ship").is_ok());
    let reply = playbook::resolved_reply(p).unwrap();
    for (key, value) in [
        ("pin", "counter fixture"),
        ("equivalence", "counter fixture passed on new"),
        ("no_new_behavior", "The characterization pin held."),
        ("reader_load_delta", "branches: -2, wrappers: +0, LOC: -5"),
    ] {
        assert!(reply.contains(&(key, value.to_owned())), "{key}: {reply:?}");
    }
}
requires!(
    visual_parity_requires_baseline_capture,
    "visual-parity",
    "GREEN",
    "capture_required"
);
requires!(
    prototype_only_in_scratch,
    "prototype",
    "GREEN",
    "scratch_required"
);

#[test]
fn feature_goal_requires_grounding_before_map() {
    let s = store("feature");
    denies(
        playbook::check_step(s.path(), "map"),
        "grounding_required",
        "feature_goal_requires_grounding_before_map",
    );
    put(
        s.path(),
        "plan.json",
        json!({"modules":["a","b"],"locations":["src/a.rs"],"contested":true}),
    );
    fs::create_dir(s.path().join("grounding")).unwrap();
    fs::write(
        s.path().join("grounding/how.md"),
        "The counter lives in src/a.rs",
    )
    .unwrap();
    assert!(playbook::check_step(s.path(), "architect").is_ok());
    axiom::install_arena_records().unwrap();
    denies(
        playbook::check_step(s.path(), "map"),
        "arena_required",
        "accepting a multi-module map requires an arena",
    );
    fs::create_dir_all(s.path().join("astra")).unwrap();
    fs::write(s.path().join("astra/plan-final.md"), "# Candidate plan\n").unwrap();
    let merged = "## a\nPURPOSE A\nPATHS src/a.rs\nDEPENDS none\nCONTRACT A\nACCEPT tests/a.rs `cargo test --test a`\n";
    let split = format!("{merged}## b\nPURPOSE B\nPATHS src/b.rs\nDEPENDS a\nCONTRACT B\nACCEPT tests/b.rs `cargo test --test b`\n");
    let closed = arena_fixture::closed_arena(s.path(), "map", "map", "map",
        &[("claude-fable-5-2", merged), ("opus", &split)], &[]);
    assert!(closed.status.success(), "{}", String::from_utf8_lossy(&closed.stderr));
    assert!(playbook::check_step(s.path(), "map").is_ok());
    denies(
        playbook::check_step(s.path(), "ship"),
        "adversary_required",
        "contested feature needs adjudicated adversary evidence",
    );
    put(
        s.path(),
        "unit.json",
        json!({"id":"counter","head":"built-head"}),
    );
    fs::write(s.path().join("synthesis.md"), "adversary examined the selected design").unwrap();
    put(
        s.path(),
        "adversary.json",
        json!({"commit":"stale-head","artifact":"synthesis.md","findings":["fixed"]}),
    );
    denies(
        playbook::check_step(s.path(), "ship"),
        "adversary_required",
        "an adversary run on another commit is stale",
    );
    put(
        s.path(),
        "adversary.json",
        json!({"commit":"built-head","artifact":"synthesis.md","findings":["fixed"]}),
    );
    assert!(playbook::check_step(s.path(), "ship").is_ok());
}

#[test]
fn novel_unit_without_arms_record_not_dispatched() {
    axiom::install_arena_records().unwrap();
    let s = store("figure-it-out");
    put(
        s.path(),
        "unit.json",
        json!({"id":"counter","risk":["novel"]}),
    );
    denies(
        playbook::check_step(s.path(), "dispatch"),
        "arena_required",
        "novel work needs an active engine arena record",
    );
    put(
        s.path(),
        "unit.json",
        json!({"id":"counter","risk":["parser"]}),
    );
    denies(
        playbook::check_step(s.path(), "dispatch"),
        "formal_offer_required",
        "parser work needs a formal check offer",
    );
    let offer = json!({"id":"counter","kind":"formal_offer","reason":"parse transitions"});
    fs::write(
        s.path().join("decisions.jsonl"),
        format!("{offer}\n{offer}\n"),
    )
    .unwrap();
    denies(
        playbook::check_step(s.path(), "dispatch"),
        "formal_offer_required",
        "a formal check is offered only once",
    );
    fs::write(s.path().join("decisions.jsonl"), format!("{offer}\n")).unwrap();
    assert!(playbook::check_step(s.path(), "dispatch").is_ok());
}

#[test]
fn unresolved_playbook_step_blocks_done() {
    let s = store("opening-a-pr");
    denies(
        playbook::done_gate(s.path()),
        "unresolved_step",
        "mandatory todo absent at close",
    );
    let entry = playbook::catalog()
        .unwrap()
        .iter()
        .find(|e| e.playbook == Playbook::OpeningAPr)
        .unwrap();
    let mut rows: Vec<_> = entry
        .steps
        .iter()
        .map(|step| json!({"step":step.id,"state":"skip: not a real PR"}))
        .collect();
    rows[0]["state"] = json!("skip:  ");
    put(s.path(), "step-journal.json", json!(rows));
    denies(
        playbook::done_gate(s.path()),
        "unresolved_step",
        "blank skip reason does not resolve a todo",
    );
    rows[0]["state"] = json!("done");
    put(s.path(), "step-journal.json", json!(rows));
    assert!(playbook::done_gate(s.path()).is_ok());
}

#[test]
fn forensics_answer_without_artifact_refused() {
    let s = store("trace-forensics");
    denies(
        playbook::done_gate(s.path()),
        "artifact_required",
        "forensics cannot close without a capture artifact",
    );
    fs::write(s.path().join("trace.json"), "{}").unwrap();
    put(
        s.path(),
        "answer.json",
        json!({"artifact":"trace.json","format":"trace JSON","finding":"Counter hot path","follow_up":"perf-issue","entries":[{"location":"src/main.rs:42","status":"hypothesis","proof":"trace sample 1"}]}),
    );
    assert_eq!(
        playbook::forensics_follow_up(s.path()).unwrap(),
        Some(Playbook::PerfIssue)
    );
    assert!(
        !s.path().join("follow-up.json").exists(),
        "offer does not start a new wish"
    );
    let mut answer: Value =
        serde_json::from_str(&fs::read_to_string(s.path().join("answer.json")).unwrap()).unwrap();
    answer["entries"][0]["proof"] = json!("");
    put(s.path(), "answer.json", answer.clone());
    denies(
        playbook::done_gate(s.path()),
        "proof_required",
        "diagnosis entry needs proof",
    );
    answer["entries"][0]["proof"] = json!("trace sample 1");
    answer["entries"][0]["location"] = json!("unknown");
    put(s.path(), "answer.json", answer.clone());
    denies(
        playbook::done_gate(s.path()),
        "source_location_required",
        "source line or absent symbols are required",
    );
    answer["entries"][0]["symbols_absent"] = json!(true);
    answer["entries"][0]["status"] = json!("confirmed");
    put(s.path(), "answer.json", answer);
    denies(
        playbook::done_gate(s.path()),
        "confirmation_required",
        "without confirmation it is a hypothesis",
    );
}

#[test]
fn confirmed_forensics_needs_an_independent_capture_or_fault_injection() {
    let s = store("trace-forensics");
    let p = s.path();
    fs::write(p.join("trace.json"), "captured").unwrap();
    let mut answer = json!({
        "artifact":"trace.json", "format":"trace JSON", "finding":"hot counter",
        "entries":[{"proof":"sample 1", "symbols_absent":true, "status":"confirmed",
                    "paired_capture":"./trace.json"}]
    });
    put(p, "answer.json", answer.clone());
    denies(
        playbook::check_step(p, "confirm"),
        "confirmation_required",
        "a second spelling of the first capture cannot confirm a diagnosis",
    );
    fs::write(p.join("second.json"), "independent capture").unwrap();
    answer["entries"][0]["paired_capture"] = json!("second.json");
    put(p, "answer.json", answer.clone());
    assert!(
        playbook::check_step(p, "confirm").is_ok(),
        "a paired capture confirms the finding"
    );
    answer["entries"][0]["paired_capture"] = json!("");
    answer["entries"][0]["fault_injection"] = json!("counter-stall test");
    put(p, "answer.json", answer);
    assert!(
        playbook::check_step(p, "confirm").is_ok(),
        "a fault injection confirms the finding"
    );
}

#[test]
fn authored_structural_skill_is_validated_before_verify() {
    let s = store("authoring-a-skill");
    put(
        s.path(),
        "unit.json",
        json!({"authored_skills":[{"path":"demo/SKILL.md","structural":true}]}),
    );
    let path = s.path().join("demo/SKILL.md");
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(&path, "# no frontmatter").unwrap();
    denies(
        playbook::check_step(s.path(), "VERIFY"),
        "invalid_skill",
        "VERIFY refuses malformed SKILL.md",
    );
    fs::write(
        &path,
        "---\nname: demo\ndescription: Demo validator\n---\n[Example](example.md)\n",
    )
    .unwrap();
    denies(
        playbook::check_step(s.path(), "VERIFY"),
        "invalid_skill",
        "VERIFY refuses dangling skill references",
    );
    fs::write(path.with_file_name("example.md"), "Example").unwrap();
    denies(
        playbook::check_step(s.path(), "VERIFY"),
        "skill_test_required",
        "structural skill requires a test row",
    );
    put(
        s.path(),
        "unit.json",
        json!({"authored_skills":[{"path":"demo/SKILL.md","structural":true,"test_row":"skill-demo"}]}),
    );
    put(
        s.path(),
        "plan.json",
        json!({"verifies":[{"id":"skill-demo","command":"cargo test --test skill_demo"}]}),
    );
    assert!(playbook::check_step(s.path(), "VERIFY").is_ok());
}

fn grounded(p: &Path) {
    fs::create_dir_all(p.join("grounding")).unwrap();
    fs::write(p.join("grounding/how.md"), "The workload is the counter").unwrap();
}

fn good_bench() -> Value {
    json!({"version":1,"method":{"limiter":"cpu","tuning":"warm cache","repeats":5,"end_to_end":"cli startup","work_done":100},"errors":[],"metrics":{"baseline":{"samples":[10,11,12,13,14],"p50":12,"unit":"ms"}}})
}

fn set(value: &mut Value, edits: &[(&str, Value)]) {
    for (pointer, edit) in edits {
        *value.pointer_mut(pointer).unwrap() = edit.clone();
    }
}

type Edits<'a> = Vec<(&'a str, Vec<(&'a str, Value)>)>;

#[test]
fn perf_baseline_vetting_refuses_each_defect() {
    let s = store("perf-issue");
    let p = s.path();
    put(p, "bench/results.json", good_bench());
    denies(
        playbook::check_step(p, "dispatch"),
        "grounding_required",
        "a vetted baseline passes the bench gate and reaches grounding",
    );
    let defects: Edits = vec![
        ("unknown version", vec![("/version", json!(2))]),
        (
            "fewer than five repeats",
            vec![
                ("/method/repeats", json!(4)),
                ("/metrics/baseline/samples", json!([10, 11, 12, 13])),
                ("/metrics/baseline/p50", json!(11.5)),
            ],
        ),
        ("no work done", vec![("/method/work_done", json!(0))]),
        (
            "recorded errors",
            vec![("/errors", json!([{"kind":"crash"}]))],
        ),
        ("empty limiter", vec![("/method/limiter", json!(""))]),
        ("blank tuning", vec![("/method/tuning", json!("  "))]),
        ("empty relevance", vec![("/method/end_to_end", json!(""))]),
        (
            "missing baseline metric",
            vec![(
                "/metrics",
                json!({"other":{"samples":[1,1,1,1,1],"p50":1,"unit":"ms"}}),
            )],
        ),
        (
            "sample count differs from repeats",
            vec![("/metrics/baseline/samples", json!([10, 11, 12, 13]))],
        ),
        ("empty unit", vec![("/metrics/baseline/unit", json!(""))]),
        (
            "p50 above every sample",
            vec![("/metrics/baseline/p50", json!(20))],
        ),
        (
            "p50 below every sample",
            vec![("/metrics/baseline/p50", json!(1))],
        ),
        (
            "p50 is not the sample median",
            vec![("/metrics/baseline/p50", json!(11))],
        ),
    ];
    for (label, edits) in defects {
        let mut bench = good_bench();
        set(&mut bench, &edits);
        put(p, "bench/results.json", bench);
        denies(
            playbook::check_step(p, "dispatch"),
            "baseline_required",
            label,
        );
    }
    let mut even = good_bench();
    set(
        &mut even,
        &[
            ("/method/repeats", json!(6)),
            ("/metrics/baseline/samples", json!([15, 12, 16, 14, 10, 11])),
        ],
    );
    for (p50, ok) in [
        (12, true),
        (13, false),
        (14, false),
        (11, false),
        (15, false),
    ] {
        set(&mut even, &[("/metrics/baseline/p50", json!(p50))]);
        put(p, "bench/results.json", even.clone());
        let result = playbook::check_step(p, "dispatch");
        if ok {
            denies(
                result,
                "grounding_required",
                "even-count median is accepted",
            );
        } else {
            denies(
                result,
                "baseline_required",
                "p50 must match the benchmark producer's nearest rank",
            );
        }
    }
    even["method"]["repeats"] = json!(5);
    even["metrics"]["baseline"]["p50"] = json!(12);
    put(p, "bench/results.json", even.clone());
    denies(
        playbook::check_step(p, "dispatch"),
        "grounding_required",
        "the producer can collect more than one sample in a repeat",
    );
    even["metrics"]["baseline"]["samples"][0] = json!(-1);
    even["metrics"]["baseline"]["p50"] = json!(11);
    put(p, "bench/results.json", even);
    denies(
        playbook::check_step(p, "baseline"),
        "baseline_required",
        "the benchmark gate rejects negative raw samples",
    );
}

#[test]
fn perf_ship_requires_comparable_post_fix_measurement() {
    let s = store("perf-issue");
    let p = s.path();
    grounded(p);
    put(p, "bench/results.json", good_bench());
    denies(
        playbook::check_step(p, "ship"),
        "post_fix_required",
        "no post-fix measurement",
    );
    let mut bench = good_bench();
    bench["metrics"]["post_fix"] = json!({"samples":[1,1,1,1,1],"p50":1,"unit":"s"});
    put(p, "bench/results.json", bench.clone());
    denies(
        playbook::check_step(p, "ship"),
        "post_fix_required",
        "a different unit is not comparable",
    );
    bench["metrics"]["post_fix"] = json!({"samples":[8,9,9,10,10],"p50":12,"unit":"ms"});
    put(p, "bench/results.json", bench.clone());
    denies(
        playbook::check_step(p, "ship"),
        "baseline_required",
        "the post-fix sample set is vetted like the baseline",
    );
    bench["metrics"]["post_fix"] = json!({"samples":[8,9,9,10,10],"p50":9,"unit":"ms"});
    put(p, "bench/results.json", bench);
    assert!(playbook::check_step(p, "ship").is_ok());
}

fn visual_store() -> (tempfile::TempDir, Value) {
    let s = store("visual-parity");
    let p = s.path();
    for (file, text) in [
        ("harness.sh", "capture"),
        ("empty.sh", ""),
        ("base/a.png", "baseline pixels"),
        ("cand/a.png", "candidate pixels"),
        ("cand/empty.png", ""),
    ] {
        fs::create_dir_all(p.join(file).parent().unwrap()).unwrap();
        fs::write(p.join(file), text).unwrap();
    }
    let record = json!({"harness":"harness.sh","components":{"button":{"baseline":"base/a.png","candidate":"cand/a.png","pixel_diff":0}}});
    (s, record)
}

#[test]
fn visual_parity_comparison_needs_distinct_zero_diff_captures() {
    let (s, record) = visual_store();
    let p = s.path();
    let mut baseline_only = record.clone();
    baseline_only["components"]["button"]
        .as_object_mut()
        .unwrap()
        .remove("candidate");
    put(p, "visual-parity.json", baseline_only);
    assert!(
        playbook::check_step(p, "GREEN").is_ok(),
        "migrating needs only the baseline capture"
    );
    put(p, "visual-parity.json", record.clone());
    assert!(playbook::check_step(p, "ship").is_ok());
    put(p, "reply-evidence.json", json!({"remaining":"none"}));
    let reply = playbook::resolved_reply(p);
    assert!(
        reply.as_ref().is_ok_and(|fields| fields
            .contains(&("component_diffs", "button: 0 px".into()))
            && fields.contains(&("baseline_harness", "harness.sh".into()))),
        "the visual-parity reply must cite the measured component and capture harness: {reply:?}"
    );
    let baseline_defects: Edits = vec![
        ("missing harness", vec![("/harness", json!("nope.sh"))]),
        ("empty harness", vec![("/harness", json!("empty.sh"))]),
        ("no components", vec![("/components", json!({}))]),
        (
            "missing baseline capture",
            vec![("/components/button/baseline", json!("base/none.png"))],
        ),
        (
            "baseline outside the store",
            vec![("/components/button/baseline", json!("../outside.png"))],
        ),
    ];
    for (label, edits) in baseline_defects {
        let mut bad = record.clone();
        set(&mut bad, &edits);
        put(p, "visual-parity.json", bad);
        denies(playbook::check_step(p, "ship"), "capture_required", label);
    }
    let diff_defects: Edits = vec![
        (
            "no candidate",
            vec![("/components/button/candidate", Value::Null)],
        ),
        (
            "candidate is the baseline file",
            vec![("/components/button/candidate", json!("base/a.png"))],
        ),
        (
            "candidate capture missing",
            vec![("/components/button/candidate", json!("cand/none.png"))],
        ),
        (
            "candidate capture empty",
            vec![("/components/button/candidate", json!("cand/empty.png"))],
        ),
        (
            "nonzero pixel diff",
            vec![("/components/button/pixel_diff", json!(3))],
        ),
        (
            "unmeasured pixel diff",
            vec![("/components/button/pixel_diff", Value::Null)],
        ),
    ];
    for (label, edits) in diff_defects {
        let mut bad = record.clone();
        set(&mut bad, &edits);
        put(p, "visual-parity.json", bad);
        denies(
            playbook::check_step(p, "ship"),
            "capture_diff_required",
            label,
        );
        denies(playbook::check_reply(p), "capture_diff_required", label);
    }
}

#[test]
fn prototype_writes_are_contained_in_scratch() {
    let s = store("prototype");
    let p = s.path();
    for file in ["scratch/p1/a.rs", "scratch/other/b.rs", "src/lib.rs"] {
        fs::create_dir_all(p.join(file).parent().unwrap()).unwrap();
        fs::write(p.join(file), "x").unwrap();
    }
    fs::write(p.join("scratch/file"), "not a directory").unwrap();
    put(
        p,
        "prototype.json",
        json!({"scratch_path":"scratch/p1","changed":["scratch/p1/a.rs"]}),
    );
    assert!(playbook::check_step(p, "GREEN").is_ok());
    put(
        p,
        "reply-evidence.json",
        json!({"variants":"one","evidence":"fixture","tradeoffs":"none","recommendation":"discard"}),
    );
    let reply = playbook::resolved_reply(p);
    assert!(reply.as_ref().is_ok_and(|fields|
        fields.contains(&("scratch_path", "scratch/p1".into()))
            && fields.iter().any(|(key, value)| *key == "throwaway" && value.contains("throwaway"))),
        "the prototype reply must name the checked scratch directory and its throwaway status: {reply:?}");
    let defects = [
        (
            "path outside scratch",
            json!({"scratch_path":"src","changed":["src/lib.rs"]}),
        ),
        (
            "path traversal out of scratch",
            json!({"scratch_path":"scratch/../src","changed":[]}),
        ),
        (
            "scratch path missing",
            json!({"scratch_path":"scratch/none","changed":[]}),
        ),
        (
            "scratch path is a file",
            json!({"scratch_path":"scratch/file","changed":[]}),
        ),
        (
            "changed file outside scratch",
            json!({"scratch_path":"scratch/p1","changed":["scratch/p1/a.rs","src/lib.rs"]}),
        ),
        (
            "changed file in a sibling scratch",
            json!({"scratch_path":"scratch/p1","changed":["scratch/other/b.rs"]}),
        ),
        (
            "changed file missing",
            json!({"scratch_path":"scratch/p1","changed":["scratch/p1/none.rs"]}),
        ),
    ];
    for (label, record) in defects {
        put(p, "prototype.json", record);
        denies(playbook::check_step(p, "GREEN"), "scratch_required", label);
        denies(playbook::check_reply(p), "scratch_required", label);
    }
}

#[test]
fn cross_module_unit_needs_a_map_before_dispatch() {
    let s = store("figure-it-out");
    let p = s.path();
    assert!(playbook::check_step(p, "dispatch").is_ok());
    put(p, "unit.json", json!({"id":"u","risk":["cross_module"]}));
    denies(
        playbook::check_step(p, "dispatch"),
        "map_required",
        "cross_module risk needs a map",
    );
    fs::write(p.join("map.md"), "").unwrap();
    denies(
        playbook::check_step(p, "dispatch"),
        "map_required",
        "an empty map does not count",
    );
    fs::write(p.join("map.md"), "a -> b").unwrap();
    assert!(playbook::check_step(p, "dispatch").is_ok());
}

#[test]
fn prior_failure_unit_needs_an_adversary_on_the_built_head() {
    let s = store("figure-it-out");
    let p = s.path();
    put(p, "unit.json", json!({"id":"u","head":"h1"}));
    assert!(
        playbook::check_step(p, "ship").is_ok(),
        "no prior failure needs no adversary"
    );
    put(
        p,
        "unit.json",
        json!({"id":"u","head":"h1","risk":["prior_failure"]}),
    );
    denies(
        playbook::check_step(p, "ship"),
        "adversary_required",
        "prior failure needs an adversary run",
    );
    fs::write(p.join("run.md"), "adversary transcript").unwrap();
    let run = json!({"commit":"h1","artifact":"run.md","findings":["fixed","ruled"]});
    put(p, "adversary.json", run.clone());
    assert!(playbook::check_step(p, "ship").is_ok());
    let defects = [
        ("empty commit", "/commit", json!("")),
        ("stale commit", "/commit", json!("h0")),
        ("missing artifact", "/artifact", json!("none.md")),
        ("unresolved finding", "/findings", json!(["fixed", "open"])),
    ];
    for (label, pointer, edit) in defects {
        let mut bad = run.clone();
        set(&mut bad, &[(pointer, edit)]);
        put(p, "adversary.json", bad);
        denies(playbook::check_step(p, "ship"), "adversary_required", label);
    }
    put(p, "unit.json", json!({"id":"u","risk":["prior_failure"]}));
    put(p, "adversary.json", run);
    denies(
        playbook::check_step(p, "ship"),
        "adversary_required",
        "a unit without a built head cannot bind the adversary run",
    );
}

#[test]
fn bug_fix_red_accepts_a_crashing_negative_exit_code() {
    let s = store("bug-fix");
    let p = s.path();
    put(
        p,
        "unit.json",
        json!({"id":"counter","surface":"fixture","base":"old"}),
    );
    let row = |code: i64| {
        json!({"kind":"red","command":"test fixture","exit_code":code,"commit":"old","ts":"1","unit":"counter","surface":"fixture"}).to_string()
    };
    fs::write(p.join("evidence.jsonl"), row(0)).unwrap();
    denies(
        playbook::check_step(p, "GREEN"),
        "red_required",
        "a passing run is not a reproduction",
    );
    fs::write(p.join("evidence.jsonl"), row(-1073741819)).unwrap();
    denies(
        playbook::check_step(p, "GREEN"),
        "grounding_required",
        "a crash with a negative status is a failing reproduction",
    );
}

#[test]
fn changed_skill_md_must_be_in_the_unit_record() {
    let s = store("bug-fix");
    let p = s.path();
    fs::create_dir_all(p.join("skills/new")).unwrap();
    fs::write(
        p.join("skills/new/SKILL.md"),
        "---\nname: new\ndescription: A new skill\n---\nBody\n",
    )
    .unwrap();
    let red = json!({"kind":"red","command":"c","exit_code":1,"commit":"old","ts":"1","unit":"counter","surface":"fixture"});
    fs::write(p.join("evidence.jsonl"), red.to_string()).unwrap();
    let mut unit = json!({"id":"counter","surface":"fixture","base":"old"});
    unit["changed_files"] = json!(["src/a.rs"]);
    put(p, "unit.json", unit.clone());
    denies(
        playbook::check_step(p, "VERIFY"),
        "grounding_required",
        "no changed SKILL.md reaches the next gate",
    );
    unit["changed_files"] = json!(["src/a.rs", "skills/new/SKILL.md"]);
    put(p, "unit.json", unit.clone());
    denies(
        playbook::check_step(p, "VERIFY"),
        "skill_record_required",
        "a changed SKILL.md missing from the record skips validation",
    );
    unit["authored_skills"] = json!([{"path":"skills/new/SKILL.md","structural":false}]);
    put(p, "unit.json", unit);
    denies(
        playbook::check_step(p, "VERIFY"),
        "grounding_required",
        "a recorded changed SKILL.md is validated and passes",
    );
}

#[test]
fn design_checkpoint_blocks_implementation_until_approved() {
    let s = tempfile::tempdir().unwrap();
    let p = s.path();
    put(
        p,
        "goal.json",
        json!({"playbook":"figure-it-out","wish":"Build a counter\nDESIGN_CHECKPOINT: requested"}),
    );
    assert!(
        playbook::check_step(p, "plan").is_ok(),
        "the design itself is allowed before approval"
    );
    for step in ["dispatch", "GREEN", "VERIFY", "ship"] {
        denies(
            playbook::check_step(p, step),
            "checkpoint_required",
            "an unapproved design checkpoint blocks building",
        );
    }
    for record in [
        json!({"approved":false,"approved_by":"user"}),
        json!({"approved":true,"approved_by":" "}),
    ] {
        put(p, "checkpoint.json", record);
        denies(
            playbook::check_step(p, "dispatch"),
            "checkpoint_required",
            "a denied or anonymous approval does not release the checkpoint",
        );
    }
    let map = "## counter\nPURPOSE counter library\n";
    let approval = json!({"kind":"design_checkpoint","approved":true,"approved_by":"user",
        "map_sha256":axiom::seams::sha256_hex(map.as_bytes())});
    put(p, "checkpoint.json", approval.clone());
    denies(
        playbook::check_step(p, "implement"),
        "checkpoint_required",
        "an approval cannot release work without its module map",
    );
    fs::write(p.join("modules.md"), map).unwrap();
    let mut other = approval.clone();
    other["kind"] = json!("publish");
    put(p, "checkpoint.json", other);
    denies(
        playbook::check_step(p, "implement"),
        "checkpoint_required",
        "an unrelated approval cannot release design work",
    );
    put(p, "checkpoint.json", approval);
    assert!(playbook::check_step(p, "dispatch").is_ok());
    assert!(playbook::check_step(p, "apply").is_ok());
    fs::write(p.join("modules.md"), map.replace("library", "binary")).unwrap();
    denies(
        playbook::check_step(p, "implement"),
        "checkpoint_required",
        "changing the design invalidates its previous sign-off",
    );
    let plain = tempfile::tempdir().unwrap();
    put(
        plain.path(),
        "goal.json",
        json!({"playbook":"figure-it-out","wish":"Build a counter"}),
    );
    assert!(
        playbook::check_step(plain.path(), "dispatch").is_ok(),
        "no requested checkpoint needs no approval"
    );
}
