use axiom::engine;
use std::{fs, path::Path};

fn validate_links(_root: &Path, _source: &str, _skill: &str) -> Result<(), String> {
    Ok(())
}

#[test]
fn engine_skills_have_valid_frontmatter() {
    let home = tempfile::tempdir().unwrap();
    let plugin = engine::plugin_dir(home.path()).unwrap();
    for &(path, _) in engine::FILES {
        if !(path.starts_with("skills/") || path.starts_with("pstack/skills/"))
            || !path.ends_with("/SKILL.md")
        {
            continue;
        }
        let skill = fs::read_to_string(plugin.join(path)).unwrap().replace("\r\n", "\n");
        let frontmatter = skill
            .strip_prefix("---\n")
            .and_then(|s| s.split_once("\n---\n"))
            .unwrap_or_else(|| panic!("no frontmatter: {path}"))
            .0;
        let field = |key| {
            frontmatter.lines().filter_map(|line| line.split_once(':'))
                .find(|(k, _)| *k == key).map(|(_, v)| v.trim())
        };
        assert_eq!(field("name"), path.rsplit('/').nth(1), "skill name: {path}");
        assert!(field("description").is_some_and(|description| !description.is_empty()), "skill description: {path}");
        if path != "pstack/skills/poteto-mode/SKILL.md" {
            assert_eq!(field("disable-model-invocation"), Some("true"), "skill invocation: {path}");
        }
        assert_eq!(validate_links(&plugin, path, &skill), Ok(()), "installed skill links: {path}");
    }

    let path = "pstack/skills/architect/SKILL.md";
    let link = "references/design-red-flags.md";
    let skill = fs::read_to_string(plugin.join(path)).unwrap();
    let bad_case = skill.replace(link, "references/DESIGN-red-flags.md");
    let case_result = validate_links(&plugin, path, &bad_case);
    fs::remove_file(plugin.join("pstack/skills/architect").join(link)).unwrap();
    assert_eq!(
        validate_links(&plugin, path, &skill),
        Err(format!("{path}: {link}")),
        "installed skill validator must reject a missing reference",
    );
    assert_eq!(
        case_result,
        Err(format!("{path}: references/DESIGN-red-flags.md")),
        "installed skill validator must reject incorrect reference casing",
    );
}
