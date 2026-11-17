use axiom::engine::FILES;

#[test]
fn skill_frontmatter_is_valid() {
    for &(path, skill) in FILES {
        if !path.starts_with("skills/") || !path.ends_with("/SKILL.md") {
            continue;
        }
        let skill = skill.replace("\r\n", "\n");
        let frontmatter = skill.strip_prefix("---\n").and_then(|s| s.split_once("\n---\n"))
            .unwrap_or_else(|| panic!("no frontmatter: {path}")).0;
        let field = |key| frontmatter.lines().filter_map(|line| line.split_once(':')).find(|(k, _)| *k == key).map(|(_, v)| v.trim());
        assert_eq!(field("name"), path.split('/').nth(1), "skill name: {path}");
        assert!(field("description").is_some_and(|description| !description.is_empty()), "skill description: {path}");
        assert_eq!(field("disable-model-invocation"), Some("true"), "skill invocation: {path}");
    }
}
