//! Chronos's own formal models (SK-35, SK-36, SK-37, SK-49, PO-19, PO-73): UnitLease,
//! LockOrder and SteerControl in the in-house checker, each with broken variants that must
//! give a counterexample, a covered-files list and a sync commit in tests/formal/sync.toml.
#![allow(dead_code, unexpected_cfgs)]

#[path = "formal/checker.rs"]
mod checker;
#[path = "formal/fixture_repo.rs"]
mod fixture_repo;
#[path = "formal/gate.rs"]
mod gate;
#[path = "formal/lock_order.rs"]
mod lock_order;
#[cfg(loom)]
#[path = "formal/loom_claims.rs"]
mod loom_claims;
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
use std::path::Path;
use sync::Record;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn records() -> Vec<Record> {
    let text = std::fs::read_to_string(root().join("tests/formal/sync.toml")).expect("tests/formal/sync.toml");
    match sync::parse(&text) {
        Ok(records) => records,
        Err(e) => {
            assert!(false, "tests/formal/sync.toml parses: {e}");
            Vec::new()
        }
    }
}

fn record_of(name: &str) -> Record {
    let all = records();
    let found = all.iter().find(|r| r.name == name).cloned();
    assert!(found.is_some(), "sync.toml has a record for {name}");
    found.unwrap_or_default()
}

fn assert_holds<M: Model>(model: &M) {
    let outcome = check(model);
    assert!(!outcome.states.is_empty(), "{} explores at least its initial state", model.name());
    assert!(
        outcome.counterexamples.is_empty(),
        "{} holds every rule, but breaks {:?}",
        model.name(),
        outcome.counterexamples
    );
    for rule in model.rules() {
        assert!(outcome.holds(rule.name), "{} checks and holds {}", model.name(), rule.name);
    }
}

fn assert_breaks<M: Model>(model: &M, rule: &str) -> Vec<String> {
    let outcome = check(model);
    let trace = outcome.counterexample(rule);
    assert!(trace.is_some(), "{} must give a counterexample to {rule}; broken rules: {:?}", model.name(), outcome.broken());
    outcome.actions(rule)
}

#[test]
fn fixture_unit_lease_holds_and_broken_variants_fail() {
    use unit_lease::{UnitLease, Variant};
    assert_holds(&UnitLease { variant: Variant::Correct });
    let stale = assert_breaks(&UnitLease { variant: Variant::NoFencing }, "StaleFinishRefused");
    assert_eq!(
        stale,
        ["Claim", "Begin", "Expire", "Reclaim", "Finish"],
        "the shortest stale finish: the lease runs out mid side effect, a new attempt starts, the old runner finishes late"
    );
    let rerun = assert_breaks(&UnitLease { variant: Variant::NoJournal }, "DoneStepNeverReruns");
    assert_eq!(rerun.last().map(String::as_str), Some("Begin"), "without the journal a finished step starts again");
    let retried = assert_breaks(&UnitLease { variant: Variant::NoJournal }, "InterruptedNeverRetried");
    assert_eq!(retried.last().map(String::as_str), Some("Reclaim"), "without the journal a cut-off step is run again");
}

#[test]
fn fixture_lock_order_follows_d1_and_broken_variants_fail() {
    use lock_order::{LockOrder, Variant, D1_ORDER};
    let model = LockOrder { variant: Variant::Correct };
    for actor in 0..3 {
        let order: Vec<&str> = model
            .acquire_order(actor)
            .into_iter()
            .map(|l| if l.starts_with("claims") { "claims" } else { l })
            .collect();
        let ranks: Vec<usize> = order.iter().map(|l| D1_ORDER.iter().position(|d| d == l).unwrap_or(usize::MAX)).collect();
        assert!(ranks.windows(2).all(|w| w[0] < w[1]), "run {actor} takes its locks in D1's order: {order:?}");
    }
    assert_holds(&model);
    let cycle = assert_breaks(&LockOrder { variant: Variant::ReversedAcquire }, "NoWaitCycle");
    assert!(!cycle.is_empty(), "a reversed acquire reaches a wait cycle");
    let child = assert_breaks(&LockOrder { variant: Variant::ChildUnderLock }, "NoChildUnderLock");
    assert_eq!(child, ["Acquire", "Acquire", "RunChild"], "the shortest child under a lock: claims, store, then git");
}

#[test]
fn steer_handover_broken_variant_counterexample() {
    use steer::{SteerControl, Variant};
    assert_holds(&SteerControl { variant: Variant::Correct });
    let two = assert_breaks(&SteerControl { variant: Variant::NoAttachedElsewhereCheck }, "OneSteeringClient");
    assert_eq!(two, ["Attach", "Attach"], "without attached_elsewhere a second client takes over a steered wish");
    let lost = assert_breaks(&SteerControl { variant: Variant::NoAttachedElsewhereCheck }, "NoInterjectionLost");
    assert_eq!(lost, ["Attach", "Inject", "Attach"], "a take-over drops the first client's waiting message");
}

#[test]
fn broken_variant_gives_counterexample() {
    let mut broken = Vec::new();
    broken.extend(check(&unit_lease::UnitLease { variant: unit_lease::Variant::NoFencing }).broken().iter().map(|s| s.to_string()));
    broken.extend(check(&unit_lease::UnitLease { variant: unit_lease::Variant::NoJournal }).broken().iter().map(|s| s.to_string()));
    broken.extend(check(&lock_order::LockOrder { variant: lock_order::Variant::ReversedAcquire }).broken().iter().map(|s| s.to_string()));
    broken.extend(check(&lock_order::LockOrder { variant: lock_order::Variant::ChildUnderLock }).broken().iter().map(|s| s.to_string()));
    broken.extend(check(&steer::SteerControl { variant: steer::Variant::NoAttachedElsewhereCheck }).broken().iter().map(|s| s.to_string()));
    for record in records() {
        for (property, _) in &record.as_is {
            assert!(broken.contains(property), "{}'s property {property} fails on a broken variant", record.name);
        }
    }
    assert!(broken.len() >= 7, "every property of every model fails on some broken variant: {broken:?}");
}

#[test]
fn fixture_each_model_lists_covered_files() {
    let expected: [(&str, &[&str]); 3] = [
        ("UnitLease", unit_lease::COVERED),
        ("LockOrder", lock_order::COVERED),
        ("SteerControl", steer::COVERED),
    ];
    for (name, covered) in expected {
        let record = record_of(name);
        assert_eq!(record.covered, covered, "sync.toml's covered list for {name} equals the model's");
        assert!(!record.covered.is_empty(), "{name} lists its covered files");
        for file in &record.covered {
            assert!(root().join(file).is_file(), "{name}'s covered file {file} exists");
        }
        assert_eq!(record.sync_commit.len(), 40, "{name} records a full sync commit");
        let rules: Vec<&str> = match name {
            "UnitLease" => unit_lease::UnitLease { variant: unit_lease::Variant::Correct }.rules().iter().map(|r| r.name).collect(),
            "LockOrder" => lock_order::LockOrder { variant: lock_order::Variant::Correct }.rules().iter().map(|r| r.name).collect(),
            _ => steer::SteerControl { variant: steer::Variant::Correct }.rules().iter().map(|r| r.name).collect(),
        };
        let recorded: Vec<&str> = record.as_is.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(recorded, rules, "{name}'s as-is run lists each property of the model");
    }
}

fn fixture_with_model() -> (Repo, Record) {
    let repo = Repo::new();
    repo.write("src/lease.rs", "pub fn claim() {}\n");
    repo.write("src/other.rs", "pub fn other() {}\n");
    repo.write("tests/formal/Lease.model", "model\n");
    let sync = repo.commit("base");
    let record = Record {
        name: "Lease".into(),
        covered: vec!["src/lease.rs".into()],
        sync_commit: sync,
        outcomes: vec!["in_sync".into()],
        as_is: vec![("Fenced".into(), "holds".into())],
        ..Record::default()
    };
    (repo, record)
}

#[test]
fn fixture_covered_file_changed_after_sync_fails() {
    let (repo, record) = fixture_with_model();
    repo.write("src/other.rs", "pub fn other() { }\n");
    repo.commit("unrelated change");
    assert_eq!(sync::check_sync(repo.path(), std::slice::from_ref(&record)), Ok(()), "a change outside the covered files keeps the model in sync");
    repo.write("src/lease.rs", "pub fn claim() { todo!() }\n");
    repo.commit("covered change");
    assert_eq!(sync::stale(repo.path(), &record), Ok(vec!["src/lease.rs".to_string()]), "the covered change is listed");
    let err = sync::check_sync(repo.path(), &[record]).err().unwrap_or_default();
    assert!(err.contains("Lease") && err.contains("src/lease.rs"), "the sync check names the model to re-sync and the file: {err}");
}

fn refusal_code(repo: &Repo, record: &Record) -> &'static str {
    match sync::validate(repo.path(), record) {
        Ok(()) => "accepted",
        Err(r) => r.code,
    }
}

#[test]
fn fixture_sync_move_without_rerun_refused() {
    let (repo, mut record) = fixture_with_model();
    repo.write("src/lease.rs", "pub fn claim() { }\n");
    let moved = repo.commit("covered change");
    record.previous_sync = Some(record.sync_commit.clone());
    record.sync_commit = moved;
    record.commits_read = vec![record.sync_commit.clone()];
    assert_eq!(refusal_code(&repo, &record), "sync_move_without_rerun", "a sync move without a recorded rerun is refused");
    record.rerun = vec![("Fenced".into(), "holds".into())];
    assert_eq!(refusal_code(&repo, &record), "sync_move_without_rerun", "a rerun without the broken variant is not enough");
    record.broken_rerun = vec![("Fenced".into(), "breaks".into())];
    assert_eq!(refusal_code(&repo, &record), "accepted", "a sync move with both reruns is accepted");
}

#[test]
fn fixture_resync_outcome_outside_enum_refused() {
    let (repo, mut record) = fixture_with_model();
    record.outcomes = vec!["fine".into()];
    assert_eq!(refusal_code(&repo, &record), "outcome_outside_enum", "an outcome outside the four is refused");
    record.outcomes = Vec::new();
    assert_eq!(refusal_code(&repo, &record), "outcome_set_invalid", "an empty outcome set is refused");
    record.outcomes = vec!["in_sync".into(), "bug".into()];
    assert_eq!(refusal_code(&repo, &record), "outcome_set_invalid", "in_sync stands alone");
    record.outcomes = vec!["blocked".into(), "updated".into()];
    assert_eq!(refusal_code(&repo, &record), "outcome_set_invalid", "blocked stands alone");
}

#[test]
fn fixture_updated_and_bug_outcome_accepted() {
    let (repo, mut record) = fixture_with_model();
    repo.write("src/lease.rs", "pub fn claim() { }\n");
    repo.commit("covered change");
    repo.write("tests/formal/Lease.model", "model v2\n");
    let resync = repo.commit("re-sync Lease");
    record.outcomes = vec!["updated".into(), "bug".into()];
    record.resync_commit = Some(resync);
    record.as_is = vec![("Fenced".into(), "breaks".into())];
    record.rerun = vec![("Fenced".into(), "breaks".into())];
    assert_eq!(refusal_code(&repo, &record), "accepted", "updated and bug together are accepted");
}

#[test]
fn fixture_updated_without_broken_variant_rerun_refused() {
    let (repo, mut record) = fixture_with_model();
    repo.write("tests/formal/Lease.model", "model v2\n");
    let resync = repo.commit("re-sync Lease");
    record.outcomes = vec!["updated".into()];
    record.resync_commit = Some(resync);
    record.rerun = vec![("Fenced".into(), "holds".into())];
    assert_eq!(refusal_code(&repo, &record), "updated_without_broken_rerun", "updated without a broken-variant rerun is refused");
    record.broken_rerun = vec![("Fenced".into(), "holds".into())];
    assert_eq!(refusal_code(&repo, &record), "updated_without_broken_rerun", "a broken-variant rerun that passes does not count");
    record.broken_rerun = vec![("Fenced".into(), "breaks".into())];
    assert_eq!(refusal_code(&repo, &record), "accepted", "a failing broken-variant rerun is accepted");
}

#[test]
fn fixture_property_weakened_to_pass_refused() {
    let (repo, mut record) = fixture_with_model();
    repo.write("tests/formal/Lease.model", "weaker model\n");
    let resync = repo.commit("re-sync Lease");
    record.outcomes = vec!["updated".into()];
    record.resync_commit = Some(resync);
    record.as_is = vec![("Fenced".into(), "breaks".into())];
    record.rerun = vec![("Fenced".into(), "holds".into())];
    record.broken_rerun = vec![("Fenced".into(), "breaks".into())];
    assert_eq!(
        refusal_code(&repo, &record),
        "property_weakened",
        "a failing property made to pass with no covered product change is refused"
    );
}

#[test]
fn fixture_resync_touching_product_code_refused() {
    let (repo, mut record) = fixture_with_model();
    repo.write("tests/formal/Lease.model", "model v2\n");
    repo.write("src/lease.rs", "pub fn claim() { /* fixed */ }\n");
    let resync = repo.commit("re-sync Lease and edit product code");
    record.outcomes = vec!["updated".into()];
    record.resync_commit = Some(resync);
    record.rerun = vec![("Fenced".into(), "holds".into())];
    record.broken_rerun = vec![("Fenced".into(), "breaks".into())];
    match sync::validate(repo.path(), &record) {
        Ok(()) => assert!(false, "a re-sync commit that edits src/lease.rs is refused"),
        Err(r) => {
            assert_eq!(r.code, "resync_touches_product", "the refusal names the edit-scope rule");
            assert!(r.message.contains("src/lease.rs"), "the refusal names the product file: {}", r.message);
        }
    }
}

fn compiled<M: Model>(model: &M, view: &statechart::View, leaves_out: &[&str]) -> statechart::Output {
    let outcome = check(model);
    let (rules, graph) = statechart::graph_of(model, &outcome);
    let spec = statechart::Spec {
        module: model.name().into(),
        tool: "The checker".into(),
        rules,
        leaves_out: leaves_out.iter().map(|s| s.to_string()).collect(),
        rerun: Some(format!("cargo test --locked --offline --test formal_models {}", model.name())),
    };
    match statechart::compile(&spec, &graph, view) {
        Ok(out) => out,
        Err(e) => {
            assert!(false, "{} draws a statechart: {e}", model.name());
            statechart::Output { chart: None, report: String::new() }
        }
    }
}

#[test]
fn fixture_statechart_report_names_broken_rule_path() {
    let model = unit_lease::UnitLease { variant: unit_lease::Variant::NoFencing };
    let out = compiled(&model, &unit_lease::view(), unit_lease::LEAVES_OUT);
    let report = &out.report;
    assert!(report.contains("## StaleFinishRefused breaks\nThe shortest path has 5 steps:\n0. Waiting for a runner\n1. a runner takes the lease: Claimed, work not started\n"), "the report gives the shortest path to the broken rule in the reader's words:\n{report}");
    assert!(report.contains("5. a late result is recorded [after the lease ran out]: Done (a rule is broken)"), "the path ends at the late result:\n{report}");
    assert!(report.contains("## What the model leaves out\n- Time: a lease runs out at any moment"), "the report says what the model leaves out:\n{report}");
    assert!(report.contains("## Rerun\ncargo test --locked --offline --test formal_models UnitLeaseNoFencing"), "the report gives the rerun command:\n{report}");
    let chart = out.chart.unwrap_or_default();
    assert!(chart.contains("classDef breaks"), "the chart marks the state that breaks the rule:\n{chart}");
}

#[test]
fn fixture_statechart_labels_use_reader_words() {
    let checks: [(&str, Vec<String>); 3] = [
        ("UnitLease", labels_of(&unit_lease::UnitLease { variant: unit_lease::Variant::Correct }, &unit_lease::view(), unit_lease::IDENTIFIERS)),
        ("UnitLeaseNoFencing", labels_of(&unit_lease::UnitLease { variant: unit_lease::Variant::NoFencing }, &unit_lease::view(), unit_lease::IDENTIFIERS)),
        ("SteerControl", labels_of(&steer::SteerControl { variant: steer::Variant::Correct }, &steer::view(), steer::IDENTIFIERS)),
    ];
    for (name, problems) in checks {
        assert!(problems.is_empty(), "{name}'s chart uses reader words and brackets every condition: {problems:?}");
    }
}

fn labels_of<M: Model>(model: &M, view: &statechart::View, identifiers: &[&str]) -> Vec<String> {
    let outcome = check(model);
    let (_, graph) = statechart::graph_of(model, &outcome);
    statechart::check_labels(&graph, view, identifiers).unwrap_or_else(|e| vec![e])
}

#[test]
#[ignore = "release_formal: the sync check on the release tree (registered in engine/arch/ignored.toml by arch-ignores; AMENDMENT A3)"]
fn release_formal_sync_commit_current_on_release_tree() {
    let records = records();
    assert_eq!(records.len(), 3, "one record per model");
    for record in &records {
        assert_eq!(sync::validate(root(), record), Ok(()), "{}'s sync record is valid", record.name);
    }
    assert_eq!(sync::check_sync(root(), &records), Ok(()), "every model is in sync with its covered files");
}
