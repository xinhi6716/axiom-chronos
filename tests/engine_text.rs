use axiom::engine::FILES;

fn asset(path: &str) -> &'static str {
    FILES.iter().find(|(name, _)| *name == path).unwrap().1
}

#[test]
fn memory_reads_verified_units_first() {
    let text = asset("agents/memory-keeper.md");
    let list = "1. Read `<store>/units.tsv` and list the units whose state is `verified`; skip every other unit without reading its files.";
    let read = "2. For each listed unit only, read `<store>/reports/<unit>.md`";
    let ordered = |text: &str| matches!((text.find(list), text.find(read)), (Some(a), Some(b)) if a < b);
    assert!(ordered(text));
    assert!(!ordered(&text.replace(list, "")));
}

#[test]
fn contract_sentences_are_embedded() {
    let dispatcher = asset("agents/dispatcher.md");
    assert!(dispatcher.contains("Before writing any brief, call `memory_search` once per module"));
    assert!(dispatcher.contains("use `memory_get` as needed"));
    assert!(dispatcher.contains("The pack contains contract, all diffs including tests"));
    assert!(asset("agents/reviewer.md").contains("Read the review pack you were given."));
}

#[test]
fn reviewer_and_critic_use_claude() {
    let reviewer = asset("agents/reviewer.md");
    assert!(reviewer.lines().any(|line| line == "model: sonnet"));
    assert!(!reviewer.contains("Gemini"), "reviewer must not describe a conflicting provider");
    let critic = asset("agents/critic.md");
    assert!(critic.lines().any(|line| line == "model: sonnet"));
    assert!(!critic.contains("Gemini"));
}

#[test]
fn installed_assets_do_not_use_retired_review_tool() {
    let retired: Vec<_> = FILES.iter()
        .filter(|(path, text)| !path.starts_with("pstack/") && text.contains("review_code"))
        .map(|(path, _)| *path)
        .collect();
    assert!(retired.is_empty(), "retired review tool in {retired:?}");
}

#[test]
fn reviewer_can_read_its_pack_and_write_its_verdict() {
    let (_, reviewer) = FILES.iter().find(|(path, _)| *path == "agents/reviewer.md").unwrap();
    let tools: Vec<_> = reviewer.lines().find_map(|s| s.strip_prefix("tools:")).unwrap().split(',').map(str::trim).collect();
    assert!(tools.contains(&"Read") && tools.contains(&"Write"));
    assert!(!tools.contains(&"Bash") && !tools.contains(&"Agent"));
}
