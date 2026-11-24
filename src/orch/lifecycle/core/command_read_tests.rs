use crate::base;

#[path = "command_cost_fixture.rs"]
mod fixture;

#[test]
fn ready_returns_both_lists_from_one_map_read() {
    use crate::orch;
    let temp = tempfile::tempdir().unwrap();
    let fixture = fixture::generate(temp.path());
    orch::evidence::read_count::take();
    let out = orch::run(&fixture.store, &["ready".into()], true, false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let rows: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    assert!(rows["ready"].as_array().unwrap().iter().any(|id| id == "u002"));
    assert!(rows["waiting"].as_array().unwrap().iter().any(|u| u["unit"] == "u030"));
    assert_eq!(orch::evidence::read_count::take().1, 1, "ready and waiting must use the same modules.md read");
}

#[test]
fn verify_reports_the_next_step_without_reading_all_unit_evidence() {
    use crate::orch;
    let temp = tempfile::tempdir().unwrap();
    let fixture = fixture::generate(temp.path());
    let args = ["verify", "u000", "--repo", fixture.repo.to_str().unwrap()].map(str::to_owned);

    orch::evidence::read_count::take();
    let out = orch::run(&fixture.store, &args, true, false);
    let (reads, _) = orch::evidence::read_count::take();

    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let row: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(row["state"], "built");
    assert_eq!(row["next"], "accept");
    assert!(
        reads < fixture::UNITS,
        "reporting the next step after VERIFY read {reads} evidence files for {} units",
        fixture::UNITS
    );
}

#[test]
fn accept_and_verify_on_150_units_keep_their_git_snapshot_budget() {
    use crate::orch::{self, evidence::snapshots::git_calls};
    crate::install_arena_records().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let fixture = fixture::generate(temp.path());
    fixture::accept_receipts(&fixture);
    let mut calls = std::collections::BTreeMap::new();
    let mut toolchain_reads = 0;
    for args in fixture::commands(&fixture) {
        let name = fixture::label(&args);
        let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        git_calls::take();
        crate::orch::validation::toolchain_reads::take();
        let out = orch::run(&fixture.store, &args, true, false);
        assert_eq!(out.exit_code, 0, "{name}: {}", out.stderr);
        calls.insert(name.clone(), git_calls::take());
        if name == "accept" {
            toolchain_reads = crate::orch::validation::toolchain_reads::take();
            break;
        }
    }
    let (verify, accept) = (calls["verify"], calls["accept"]);
    assert!(
        toolchain_reads == 1 && verify <= 6 && accept <= 13,
        "toolchain identifications in ACCEPT {toolchain_reads} (budget 1: once per store, reused while its stamps are unchanged); snapshot git processes: verify {verify} (budget 6: the review gate reuses the tree VERIFY just checked), accept {accept} (budget 13: one git add per path kind and one write-tree per snapshot, no process for an empty scope, and ACCEPT runs on the tree its pre-run check just took)"
    );
}

#[test]
#[ignore = "engine-integration ACCEPT (AM-2026-11-21-05)"]
fn commands_read_events_and_map_at_most_once_on_150_units() {
    use crate::orch;
    crate::install_arena_records().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let fixture = fixture::generate(temp.path());
    fixture::accept_receipts(&fixture);
    let store = &fixture.store;
    assert_eq!(orch::read_units(store).unwrap().len(), fixture::UNITS);
    let mut failures = Vec::new();
    for args in fixture::commands(&fixture) {
        let name = fixture::label(&args);
        let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        orch::evidence::read_count::take();
        crate::base::events::take_test_reads();
        let result = orch::run(store, &args, true, false);
        let (_, maps) = orch::evidence::read_count::take();
        let events = crate::base::events::take_test_reads();
        eprintln!("A11 {name} modules.md={maps} metered reads, events.jsonl={events} reads");
        let needs_map = matches!(name.as_str(), "ready" | "map" | "module-context");
        let needs_events = matches!(name.as_str(), "activity start" | "activity finish" | "schedule next");
        if result.exit_code != 0 || maps > 1 || events > 1 || (needs_map && maps == 0) || (needs_events && events == 0) {
            failures.push(format!("{name}: modules.md={maps} events.jsonl={events} exit={} {}", result.exit_code, result.stderr.trim()));
        }
    }
    assert!(failures.is_empty(), "each 150-unit command must read modules.md and events.jsonl at most once:\n{}", failures.join("\n"));
}

#[test]
fn a_review_gate_on_the_tree_verify_checked_still_refuses_a_changed_scope() {
    use crate::orch::{self, hooks};
    crate::install_arena_records().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let fixture = fixture::generate(temp.path());
    let args = ["verify", "u000", "--repo", fixture.repo.to_str().unwrap()].map(str::to_owned);
    let out = orch::run(&fixture.store, &args, true, false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let checked = orch::snapshot(&fixture.repo, &["src/m0/u000.rs".into()]);
    std::fs::write(fixture.repo.join("src/m0/u000.rs"), "fn changed() {}").unwrap();
    let unit = hooks::UnitId::new("u000");
    let refused = hooks::reviewer_start_checked(&fixture.store, &unit, &fixture.repo, Some(&checked));
    assert!(
        refused.as_ref().is_err_and(|error| error.kind == "stale_review"),
        "a scope changed after VERIFY's own snapshot is refused by the review gate's later snapshot: {:?}",
        refused.map(|pack| pack.path)
    );
}
