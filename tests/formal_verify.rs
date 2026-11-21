//! The broken-variant check runner and its gate (GD-53), the in-house checker's known-answer
//! tests (PB-8), the statechart regenerated from each model (GD-54), and SK-46's
//! generated-skill validator.
#![allow(dead_code)]

#[path = "formal/checker.rs"]
mod checker;
#[path = "formal/fixture_repo.rs"]
mod fixture_repo;
#[path = "formal/gate.rs"]
mod gate;
#[path = "formal/known.rs"]
mod known;
#[path = "formal/lock_order.rs"]
mod lock_order;
#[path = "formal/skill_check.rs"]
mod skill_check;
#[path = "formal/statechart.rs"]
mod statechart;
#[path = "formal/steer.rs"]
mod steer;
#[path = "formal/sync.rs"]
mod sync;
#[path = "formal/unit_lease.rs"]
mod unit_lease;

use checker::{check, Model};
use fixture_repo::Repo;
use gate::{PropertyCheck, Run};
use known::{Counter, DieHard, RandomGraph};
use std::path::Path;

#[test]
fn checker_counts_every_reachable_state_and_step() {
    let outcome = check(&DieHard);
    assert_eq!(outcome.states.len(), 16, "DieHard has 16 reachable states, as TLC reports");
    assert_eq!(outcome.steps.len(), 96, "DieHard has 96 distinct steps, self-loops included, as TLC reports");
    assert_eq!(outcome.starts, vec![0], "one initial state, found first");
    assert_eq!(outcome.rules, ["TypeOK", "NotSolved", "NoDeadlock"], "invariants in order, then the deadlock rule");
}

#[test]
fn checker_shortest_counterexample_known_answer() {
    let outcome = check(&DieHard);
    assert!(outcome.holds("TypeOK"), "TypeOK holds");
    assert!(outcome.holds("NoDeadlock"), "every DieHard state has a step out");
    let trace = outcome.counterexample("NotSolved").cloned();
    assert!(trace.is_some(), "NotSolved breaks: the puzzle has a solution");
    let trace = trace.unwrap_or_else(|| checker::Trace { rule: String::new(), start: 0, steps: Vec::new() });
    assert_eq!(trace.steps.len(), 6, "the shortest solution takes 6 steps");
    let mut at = outcome.states[trace.start];
    for (action, to) in &trace.steps {
        let next = DieHard.next(&at);
        assert!(next.iter().any(|(a, s)| a == action && *s == outcome.states[*to]), "each step of the path is a real step");
        at = outcome.states[*to];
    }
    assert_eq!(at.0, 4, "the path ends with 4 gallons in the big jug");
}

#[test]
fn checker_deadlock_rule_named_and_found() {
    let outcome = check(&Counter::first_rule());
    assert_eq!(outcome.deadlock_rule.as_deref(), Some("NoDeadlock"), "the deadlock rule is NoDeadlock");
    assert_eq!(outcome.actions("NoDeadlock"), ["Next", "Next", "Next"], "x = 3 has no step out");
    assert_eq!(outcome.broken(), ["NotOne", "NotOneOrThree", "AlsoNotOne", "NoDeadlock"], "rules break in search order, then rule order");
    let named = Counter { top: 1, action: "Next", rules: vec![("NoDeadlock", |_| true)], deadlock: true };
    let outcome = check(&named);
    assert_eq!(outcome.deadlock_rule.as_deref(), Some("CHECK_DEADLOCK"), "a rule named NoDeadlock leaves the deadlock rule CHECK_DEADLOCK");
    assert!(outcome.holds("NoDeadlock") && !outcome.holds("CHECK_DEADLOCK"), "the two rules stay apart");
}

#[test]
fn checker_initial_state_break_has_empty_path() {
    let model = Counter { top: 2, action: "Up", rules: vec![("NotZero", |x| *x != 0)], deadlock: false };
    let outcome = check(&model);
    let trace = outcome.counterexample("NotZero").cloned();
    assert!(trace.is_some(), "an initial state can break a rule");
    assert_eq!(trace.map(|t| t.steps.len()), Some(0), "its path has no steps");
    assert_eq!(outcome.deadlock_rule, None, "no deadlock rule without the deadlock check");
}

#[test]
fn checker_random_graphs_match_reference() {
    for seed in 0..300u64 {
        let graph = RandomGraph::seeded(seed);
        let outcome = check(&graph);
        assert_eq!(outcome.states.len(), graph.reachable(), "seed {seed}: every reachable node is a state");
        let found = outcome.counterexample("Safe").map(|t| t.steps.len());
        assert_eq!(found, graph.reference_distance(), "seed {seed}: the counterexample is as short as the reference's");
        if let Some(t) = outcome.counterexample("Safe") {
            let end = t.steps.last().map(|(_, s)| *s).unwrap_or(t.start);
            assert!(graph.bad.contains(&outcome.states[end]), "seed {seed}: the path ends in a bad node");
        }
    }
}

const LEASE_CMD: &str = "cargo test --locked --offline --test formal_models fixture_unit_lease";

fn broken_run<M: Model>(model: &M) -> Run {
    gate::run_of(model, &check(model), LEASE_CMD)
}

#[test]
fn property_check_must_fail_on_broken_variant_before_gating() {
    let mut lease = PropertyCheck {
        property: "StaleFinishRefused".into(),
        broken_variant: "UnitLeaseNoFencing".into(),
        command: "cargo test --locked --offline --test formal_models fixture_unit_lease".into(),
        covered: unit_lease::COVERED.iter().map(|s| s.to_string()).collect(),
        commit: "eefb92a5bb0779407a31fa3790f054c1e08c1a8d".into(),
        broken_runs: Vec::new(),
    };
    assert_eq!(gate::gate(&lease).map_err(|r| r.code), Err("no_broken_variant_run"), "a check never seen failing cannot gate");
    let passing = broken_run(&unit_lease::UnitLease { variant: unit_lease::Variant::Correct });
    assert_eq!(passing.exit, 0, "the correct model passes");
    lease.broken_runs = vec![passing];
    assert_eq!(gate::gate(&lease).map_err(|r| r.code), Err("broken_variant_passed"), "a broken-variant run that passes does not count");
    let other = broken_run(&unit_lease::UnitLease { variant: unit_lease::Variant::NoJournal });
    lease.broken_runs = vec![other];
    assert_eq!(gate::gate(&lease).map_err(|r| r.code), Err("broken_variant_passed"), "a failure of another property does not count");
    let failing = broken_run(&unit_lease::UnitLease { variant: unit_lease::Variant::NoFencing });
    assert_eq!(failing.exit, 1, "the no-fencing variant fails");
    assert!(gate::proves(&failing.output,"property_failed",LEASE_CMD,"UnitLeaseNoFencing","StaleFinishRefused"), "the failing run names the property: {}", failing.output);
    assert!(!gate::proves(&failing.output,"property_failed","unrelated command","UnitLeaseNoFencing","StaleFinishRefused"));
    assert!(!gate::proves(&failing.output,"property_failed",LEASE_CMD,"different mutation","StaleFinishRefused"));
    lease.broken_runs.push(failing);
    assert_eq!(gate::gate(&lease).map_err(|r| r.code), Ok(()), "a recorded failing broken-variant run lets the check gate");
}

#[test]
fn stale_coverage_forces_rerun() {
    let check = PropertyCheck {
        property: "NoWaitCycle".into(),
        broken_variant: "LockOrderReversedAcquire".into(),
        command: "cargo test --locked --offline --test formal_models fixture_lock_order".into(),
        covered: lock_order::COVERED.iter().map(|s| s.to_string()).collect(),
        commit: "eefb92a5bb0779407a31fa3790f054c1e08c1a8d".into(),
        broken_runs: Vec::new(),
    };
    let untouched = vec!["src/desktop/shell.rs".to_string(), "README.md".to_string()];
    assert!(gate::needs_rerun(&check, &untouched).is_empty(), "changes outside the covered files force nothing");
    let touched = vec!["src/desktop/shell.rs".to_string(), "src/base/events.rs".to_string()];
    assert_eq!(gate::needs_rerun(&check, &touched), ["src/base/events.rs"], "a changed covered file forces a rerun");
    let windows = vec!["src\\orch\\store.rs".to_string()];
    assert_eq!(gate::needs_rerun(&check, &windows), ["src/orch/store.rs"], "a Windows path names the same file");
}

fn chart_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/formal/charts")
}

fn regenerate<M: Model>(model: &M, view: &statechart::View, leaves_out: &[&str], filter: &str) -> statechart::Output {
    let outcome = check(model);
    let (rules, graph) = statechart::graph_of(model, &outcome);
    let spec = statechart::Spec {
        module: model.name().into(),
        tool: "The checker".into(),
        rules,
        leaves_out: leaves_out.iter().map(|s| s.to_string()).collect(),
        rerun: Some(format!("cargo test --locked --offline --test formal_models {filter}")),
    };
    statechart::compile(&spec, &graph, view).expect("the model must produce formal evidence")
}

#[test]
fn review_committed_lock_charts_obey_the_default_budget() {
    use lock_order::{LockOrder, Variant};
    let run = |variant| regenerate(&LockOrder { variant }, &lock_order::view(), lock_order::LEAVES_OUT, "fixture_lock_order");
    let correct = run(Variant::Correct);
    assert!(correct.chart.is_none(), "a production model over 500 states with no bugs emits the report only");
    assert!(correct.report.contains("chart budget of 500, so the command wrote no chart.mmd"));
    let reversed = run(Variant::ReversedAcquire);
    assert!(reversed.report.contains("chart budget of 500, so the chart draws only the bug paths"), "an oversized broken model must draw only its shortest counterexamples");
    assert!(reversed.report.contains("The shortest path has 2 steps:"));
    assert!(reversed.chart.as_deref().is_some_and(|chart| chart.contains("refuse the request") && !chart.contains("read the dirty files")), "the broken chart shows the rejection and omits unrelated transitions");
}

/// Set AXIOM_FORMAL_BLESS=1 to write the charts after an intended model change.
#[test]
fn statechart_regenerated_from_model_matches_committed() {
    let outputs = [
        ("UnitLease", regenerate(&unit_lease::UnitLease { variant: unit_lease::Variant::Correct }, &unit_lease::view(), unit_lease::LEAVES_OUT, "fixture_unit_lease")),
        ("UnitLeaseNoFencing", regenerate(&unit_lease::UnitLease { variant: unit_lease::Variant::NoFencing }, &unit_lease::view(), unit_lease::LEAVES_OUT, "fixture_unit_lease")),
        ("LockOrder", regenerate(&lock_order::LockOrder { variant: lock_order::Variant::Correct }, &lock_order::view(), lock_order::LEAVES_OUT, "fixture_lock_order")),
        ("LockOrderReversedAcquire", regenerate(&lock_order::LockOrder { variant: lock_order::Variant::ReversedAcquire }, &lock_order::view(), lock_order::LEAVES_OUT, "fixture_lock_order")),
        ("SteerControl", regenerate(&steer::SteerControl { variant: steer::Variant::Correct }, &steer::view(), steer::LEAVES_OUT, "steer_handover")),
    ];
    let bless = std::env::var("AXIOM_FORMAL_BLESS").is_ok_and(|v| v == "1");
    for (name, out) in outputs {
        let chart = out.chart.clone().unwrap_or_default();
        if let Some(chart) = &out.chart {
            assert!(chart.starts_with("---\ntitle:"), "{name} draws a titled chart: {}", out.report);
        }
        for (file, text) in [(format!("{name}.chart.mmd"), chart), (format!("{name}.report.md"), out.report.clone())] {
            let path = chart_dir().join(&file);
            if bless {
                std::fs::create_dir_all(chart_dir()).expect("charts dir");
                let snapshot = if text.is_empty() { String::new() } else { format!("{text}\n") };
                std::fs::write(&path, snapshot).expect("write chart or report snapshot");
            }
            let committed = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
            assert_eq!(committed.trim_end(), text.trim_end(), "tests/formal/charts/{file} is regenerated from the model; rerun with AXIOM_FORMAL_BLESS=1 after an intended change");
        }
    }
}

struct Skill {
    repo: Repo,
    sync: String,
}

const AREA: &str = "lease";

#[test]
fn fix_checker_distinguishes_both_deadlock_names() {
    let model = Counter { top: 1, action: "Next", rules: vec![("NoDeadlock", |_| true), ("CHECK_DEADLOCK", |_| true)], deadlock: true };
    let out = check(&model);
    assert!(out.holds("NoDeadlock") && out.holds("CHECK_DEADLOCK") && out.broken().len() == 1, "both declared invariants hold at deadlock");
}

#[test]
fn fix_bug_path_self_loop_needs_brackets() {
    use statechart::{Graph, Rule, State, Step, View};
    let graph = Graph { states: vec![State { vars: vec![], start: true, breaks: vec![] }, State { vars: vec![], start: false, breaks: vec![Rule::invariant("Safe")] }], steps: vec![Step { from:0, to:1, action:"advance".into() }] };
    let view = View { state:Some(Box::new(|_| "Waiting".into())), ..View::default() };
    let problems = statechart::check_labels(&graph,&view,&[]).unwrap();
    assert!(problems.iter().any(|p| p.contains("conditional arrow")), "drawn conditional bug-path loops require brackets");
}

#[test]
fn fix_gate_rejects_unrelated_failures() {
    let mut check = PropertyCheck { property:"Fenced".into(), broken_variant:"NoFence".into(), command:"verify lease".into(), ..Default::default() };
    for text in ["error compiling assertion: Fenced breaks", "NotFenced breaks after 1 steps: Commit"] {
        check.broken_runs = vec![Run { variant:"NoFence".into(), exit:1, output:text.into() }];
        assert!(gate::gate(&check).is_err(), "unrelated diagnostic is not a property failure: {text}");
    }
}

#[test]
fn fix_skill_rejects_unrelated_failures() {
    let skill = Skill::new();
    for text in ["error[E0425]: missing StaleFinishRefused", "NotStaleFinishRefused breaks after 5 steps"] {
        skill.edit(&skill_evidence(false), text);
        assert!(!skill.problems().is_empty(), "generated skill cannot cite unrelated diagnostic: {text}");
    }
    for (from,to) in [("StaleFinishRefused","AnotherStaleFinishRefused"),("--test lease_model","--test other_model"),("drop the token comparison","drop a different comparison")] {
        let run = skill_evidence(false);
        skill.edit(&run,&run.replace(from,to));
        assert!(skill.problems().iter().any(|p| p == "broken_run_property_unnamed"),"evidence must match the property, command and exact change");
    }
}

/// Generated-unit ACCEPT entry point. The unit's caller supplies its project and area.
#[test]
#[ignore = "manual generated-unit ACCEPT; requires AXIOM_FORMAL_PROJECT and AXIOM_FORMAL_AREA"]
fn generated_unit_skill_accept() {
    let project = std::env::var_os("AXIOM_FORMAL_PROJECT").expect("generated-unit project required");
    let area = std::env::var("AXIOM_FORMAL_AREA").expect("generated-unit area required");
    assert!(!area.is_empty() && area.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'), "invalid skill area");
    let problems = skill_check::check_skill(Path::new(&project), &area);
    assert!(problems.is_empty(), "generated skill refused: {problems:?}");
}

#[test]
fn generated_unit_accept_propagates_validator_failure() {
    let skill = Skill::new();
    let run = || std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored","--exact","generated_unit_skill_accept"])
        .env("AXIOM_FORMAL_PROJECT",skill.repo.path()).env("AXIOM_FORMAL_AREA",AREA).output().unwrap();
    let valid = run();
    assert!(valid.status.success() && String::from_utf8_lossy(&valid.stdout).contains("1 passed"));
    skill.edit(&skill_evidence(false),"compiler error");
    let invalid = run();
    assert!(!invalid.status.success() && String::from_utf8_lossy(&invalid.stdout).contains("broken_run_property_unnamed"));
}

fn skill_evidence(clean: bool) -> String {
    serde_json::json!({"kind":if clean {"property_passed"} else {"property_failed"},"command":"cargo test --locked --offline --test lease_model","variant":if clean {"clean"} else {"drop the token comparison in src/lease.rs finish()."},"property":"StaleFinishRefused","path":if clean {vec![]} else {vec!["Claim","Begin","Expire","Finish"]}}).to_string()
}

fn skill_text(sync: &str) -> String {
    let broken = skill_evidence(false);
    let clean = skill_evidence(true);
    format!(
        "---
name: verify-formal-lease
description: Check that a runner whose lease ran out can never record its result. Use when a change touches src/lease.rs.
---

# Verify the lease fencing

## Property

Name: StaleFinishRefused
A runner whose lease ran out can never record its result.

## Run

```sh
cargo test --locked --offline --test lease_model
```

## Bounds

Two runners, one unit, two attempts.

## Covered files

- src/lease.rs

## Sync commit

{sync}

## Broken-change run

Change: drop the token comparison in src/lease.rs finish().
Exit: 101
Output: {broken}

## Clean run

Exit: 0
Output: {clean}

## Hand-off

- Tool: the in-house explicit-state model checker
- Reason: the question is whether steps can happen in a bad order, which a model checker answers over every order
- Bounds: two runners, one unit, two attempts
- Finding: none; the property holds in every order of steps
- Not covered: lease renewal timing and more than one unit

Read every result with /statechart.
"
    )
}

impl Skill {
    fn new() -> Skill {
        let repo = Repo::new();
        repo.write("src/lease.rs", "pub fn finish() {}\n");
        let sync = repo.commit("lease");
        let skill = Skill { repo, sync };
        skill.write(&skill_text(&skill.sync));
        skill
    }

    fn write(&self, text: &str) {
        self.repo.write(&format!(".claude/skills/verify-formal-{AREA}/SKILL.md"), text);
    }

    fn edit(&self, from: &str, to: &str) {
        let text = skill_text(&self.sync);
        assert!(text.contains(from), "fixture text contains {from:?}");
        self.write(&text.replace(from, to));
    }

    fn problems(&self) -> Vec<String> {
        skill_check::check_skill(self.repo.path(), AREA)
    }
}

#[test]
fn skill_valid_passes() {
    let skill = Skill::new();
    assert_eq!(skill.problems(), Vec::<String>::new(), "a complete generated skill passes");
}

#[test]
fn skill_without_frontmatter_refused() {
    let skill = Skill::new();
    let text = skill_text(&skill.sync);
    let body = text.splitn(3, "---\n").nth(2).unwrap_or_default().to_string();
    skill.write(&body);
    assert!(skill.problems().contains(&"frontmatter_missing".to_string()), "a skill without frontmatter is refused: {:?}", skill.problems());
    skill.edit("description: Check that a runner whose lease ran out can never record its result. Use when a change touches src/lease.rs.\n", "");
    assert!(skill.problems().contains(&"description_missing".to_string()), "frontmatter without a description is refused: {:?}", skill.problems());
}

#[test]
fn skill_missing_broken_change_run_refused() {
    let skill = Skill::new();
    skill.edit(&format!("## Broken-change run\n\nChange: drop the token comparison in src/lease.rs finish().\nExit: 101\nOutput: {}\n\n",skill_evidence(false)), "");
    assert!(skill.problems().contains(&"broken_run_missing".to_string()), "a skill never run on a breaking change is refused: {:?}", skill.problems());
    skill.edit("Exit: 101", "Exit: 0");
    assert!(skill.problems().contains(&"broken_run_not_failing".to_string()), "a broken-change run that passed is refused: {:?}", skill.problems());
    skill.edit(&skill_evidence(false), "something failed");
    assert!(skill.problems().contains(&"broken_run_property_unnamed".to_string()), "a broken-change run must name the property: {:?}", skill.problems());
    skill.edit("## Clean run\n\nExit: 0\n", "## Clean run\n\nExit: 1\n");
    assert!(skill.problems().contains(&"clean_run_not_passing".to_string()), "the clean run after dropping the change must pass: {:?}", skill.problems());
}

#[test]
fn skill_handoff_without_not_covered_refused() {
    let skill = Skill::new();
    skill.edit("- Not covered: lease renewal timing and more than one unit\n", "");
    assert!(skill.problems().contains(&"handoff_not_covered_missing".to_string()), "a hand-off without what is not covered is refused: {:?}", skill.problems());
}

#[test]
fn skill_handoff_without_tool_reason_refused() {
    let skill = Skill::new();
    skill.edit("- Reason: the question is whether steps can happen in a bad order, which a model checker answers over every order\n", "- Reason:\n");
    assert!(skill.problems().contains(&"handoff_reason_missing".to_string()), "an empty reason line is refused: {:?}", skill.problems());
    skill.edit("- Tool: the in-house explicit-state model checker", "- Tool: the model checker and proptest");
    assert!(skill.problems().contains(&"handoff_tool_not_one".to_string()), "a tool line naming two tools is refused: {:?}", skill.problems());
    skill.edit("- Tool: the in-house explicit-state model checker\n", "");
    assert!(skill.problems().contains(&"handoff_tool_missing".to_string()), "a hand-off without a tool is refused: {:?}", skill.problems());
}

#[test]
fn skill_rest_of_row_checked() {
    let skill = Skill::new();
    skill.edit("```sh\ncargo test --locked --offline --test lease_model\n```", "```sh\ncargo test --test a\ncargo test --test b\n```");
    assert!(skill.problems().contains(&"rerun_command_count".to_string()), "exactly one rerun command: {:?}", skill.problems());
    skill.edit("## Bounds\n\nTwo runners, one unit, two attempts.\n\n", "");
    assert!(skill.problems().contains(&"bounds_missing".to_string()), "the bounds are stated: {:?}", skill.problems());
    skill.edit("- src/lease.rs", "- src/gone.rs");
    assert!(skill.problems().contains(&"covered_path_missing:src/gone.rs".to_string()), "each covered path exists: {:?}", skill.problems());
    skill.edit(&skill.sync.clone(), "0123456789012345678901234567890123456789");
    assert!(skill.problems().contains(&"sync_commit_unknown".to_string()), "the sync commit exists: {:?}", skill.problems());
    skill.edit("Read every result with /statechart.\n", "");
    assert!(skill.problems().contains(&"statechart_missing".to_string()), "a model-checker skill names statechart: {:?}", skill.problems());
    skill.edit(
        "- Finding: none; the property holds in every order of steps\n",
        "- Finding: no verifier runs on this language, so the property is tested on generated inputs\n",
    );
    assert!(skill.problems().contains(&"handoff_generated_input_missing".to_string()), "no verifier means a named generated-input test: {:?}", skill.problems());
    skill.edit(
        "- Finding: none; the property holds in every order of steps\n",
        "- Finding: no verifier runs on this language, so the property is tested on generated inputs\n- Generated-input test: tests/lease_props.rs::finish_any_order\n",
    );
    assert!(!skill.problems().contains(&"handoff_generated_input_missing".to_string()), "a named generated-input test satisfies it: {:?}", skill.problems());
    assert!(skill_check::check_skill(skill.repo.path(), "absent").contains(&"skill_missing".to_string()), "a missing skill is refused");
}
