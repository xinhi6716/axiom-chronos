use axiom::engine;
use regex::Regex;
use std::{fs, path::Path, sync::OnceLock};

fn validate_links(root: &Path, source: &str, skill: &str) -> Result<(), String> {
    static LINKS: OnceLock<Regex> = OnceLock::new();
    let links = LINKS.get_or_init(|| {
        Regex::new(r#"\]\(<?([^\s)>]+)|(\$\{CLAUDE_PLUGIN_ROOT\}/[^\s`"'\)\]>]+)"#).unwrap()
    });
    for captures in links.captures_iter(skill) {
        let link = captures.get(1).or_else(|| captures.get(2)).unwrap().as_str();
        if link.starts_with('#') || link.starts_with("https://") || link.starts_with("http://") {
            continue;
        }
        let (base, reference) = match link.strip_prefix("${CLAUDE_PLUGIN_ROOT}/") {
            Some(reference) => ("", reference),
            None => (source.rsplit_once('/').unwrap().0, link),
        };
        let reference = reference.split('#').next().unwrap();
        let target = local_target(base, &reference.replace("%20", " "));
        if !target.is_some_and(|target| exact_target(root, &target, reference.ends_with('/'))) {
            return Err(format!("{source}: {link}"));
        }
    }
    Ok(())
}

fn local_target(base: &str, reference: &str) -> Option<String> {
    if reference.is_empty() || reference.starts_with('/') || reference.contains('\\') {
        return None;
    }
    let mut path: Vec<_> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in reference.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                path.pop()?;
            }
            _ => path.push(part),
        }
    }
    Some(path.join("/"))
}

fn exact_target(root: &Path, target: &str, directory: bool) -> bool {
    let mut path = root.to_path_buf();
    for part in target.split('/') {
        if !fs::read_dir(&path).is_ok_and(|entries| {
            entries.flatten().any(|entry| entry.file_name() == part)
        }) {
            return false;
        }
        path.push(part);
    }
    if directory {
        path.is_dir()
    } else {
        path.is_file()
    }
}

fn validate_skill(root: &Path, path: &str, require_disable: bool) {
    let skill = fs::read_to_string(root.join(path)).unwrap().replace("\r\n", "\n");
    let frontmatter = skill
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .unwrap_or_else(|| panic!("no frontmatter: {path}"))
        .0;
    let field = |key| {
        frontmatter
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.trim())
    };
    assert_eq!(field("name"), path.rsplit('/').nth(1), "skill name: {path}");
    assert!(
        field("description").is_some_and(|description| !description.is_empty()),
        "skill description: {path}"
    );
    if require_disable {
        assert_eq!(field("disable-model-invocation"), Some("true"), "skill invocation: {path}");
    }
    assert_eq!(validate_links(root, path, &skill), Ok(()), "skill links: {path}");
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
        validate_skill(&plugin, path, path != "pstack/skills/poteto-mode/SKILL.md");
    }

    let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("third_party/pstack");
    for entry in fs::read_dir(vendor.join("skills")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            let name = entry.file_name().into_string().unwrap();
            validate_skill(&vendor, &format!("skills/{name}/SKILL.md"), name != "setup-pstack");
        }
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
