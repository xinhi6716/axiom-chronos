use axiom::orch;

#[test]
fn orch_template_example_passes_the_map_section_checks() {
    let root = tempfile::tempdir().unwrap();
    let out = orch::run(root.path(), &["map".into(), "--template".into()], false, false);
    assert_eq!(out.exit_code, 0, "map template must be available before modules.md");
    let example = out.stdout.split("```text\n").nth(1).unwrap()
        .split("\n```").next().unwrap();
    let plan = "### state State management\n### surface Surface performance\n";
    let problems = orch::lint_map(example, Some(plan), None);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(orch::parse_map(example).unwrap().modules.len(), 2);

    let missing_perf = example.replace("VERIFY_PERF", "PERF_NOTE");
    let problems = orch::lint_map(&missing_perf, Some(plan), None);
    assert!(problems.iter().any(|problem| problem.kind == "verify_perf"));
}
