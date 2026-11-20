#[path = "command_cost_fixture.rs"]
mod fixture;

#[test]
fn commands_read_events_and_map_at_most_once_on_150_units() {
    use crate::orch;
    let temp = tempfile::tempdir().unwrap();
    let (store, repo) = fixture::generate(temp.path());
    assert_eq!(orch::read_units(&store).unwrap().len(), fixture::UNITS);
    let mut failures = Vec::new();
    for args in fixture::commands(&repo) {
        let name = fixture::label(&args);
        let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        orch::evidence::read_count::take();
        crate::base::events::take_test_reads();
        let result = orch::run(&store, &args, true, false);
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
