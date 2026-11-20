use axiom::engine::FILES;

#[test]
fn installed_assets_do_not_use_retired_review_tool() {
    for &(path, text) in FILES {
        if !path.starts_with("pstack/") {
            assert!(!text.contains("review_code"), "retired review tool in {path}");
        }
    }
}

#[test]
fn reviewer_can_read_its_pack_and_write_its_verdict() {
    let (_, reviewer) = FILES.iter().find(|(path, _)| *path == "agents/reviewer.md").unwrap();
    let tools: Vec<_> = reviewer.lines().find_map(|s| s.strip_prefix("tools:")).unwrap().split(',').map(str::trim).collect();
    assert!(tools.contains(&"Read") && tools.contains(&"Write"));
    assert!(!tools.contains(&"Bash") && !tools.contains(&"Agent"));
}
