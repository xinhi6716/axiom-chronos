use axiom::engine::{self, pstack, pstack_files};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn paths(dir: &Path) -> BTreeSet<String> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut out = BTreeSet::new();
    visit(dir, dir, &mut out);
    out
}

fn installed() -> (tempfile::TempDir, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let dir = engine::install(home.path(), "pstack-test", engine::FILES).unwrap();
    (home, dir)
}

#[test]
fn engine_install_carries_pstack_files_without_separate_plugin() {
    let (_home, dir) = installed();
    assert!(
        dir.join("pstack/skills/architect/SKILL.md").is_file(),
        "architect is installed by the engine"
    );
    let in_repo = paths(&root().join("engine/pstack"));
    let in_plugin = paths(&dir.join("pstack"));
    let listed: BTreeSet<_> = pstack_files::FILES
        .iter()
        .filter_map(|(path, _)| path.strip_prefix("pstack/").map(str::to_owned))
        .collect();
    assert_eq!(listed, in_repo, "manifest covers all plugin assets");
    assert_eq!(
        in_plugin, in_repo,
        "installed tree equals the source asset tree"
    );
    for (path, text) in pstack_files::FILES {
        assert_eq!(
            fs::read_to_string(dir.join(path)).as_deref().ok(),
            Some(*text),
            "installed bytes: {path}"
        );
    }
}

#[test]
fn vendored_only_files_not_installed() {
    let (_home, dir) = installed();
    let vendor = root().join("third_party/pstack");
    assert!(
        vendor.join("assets/logo.png").is_file(),
        "logo is present in the byte vendor"
    );
    for path in [
        "assets/logo.png",
        ".gitignore",
        "docs/guide/images",
        "skills/poteto-mode/scripts",
        "skills/statechart/scripts",
        "skills/statechart/references/render.md",
        "skills/setup-pstack",
    ] {
        assert!(vendor.join(path).exists(), "missing vendor: {path}");
        assert!(
            !dir.join("pstack").join(path).exists(),
            "vendored-only asset installed: {path}"
        );
    }
}

#[test]
fn vendored_hashes_match_source() {
    let vendor = root().join("third_party/pstack");
    let manifest = fs::read(vendor.join("SOURCE.json"));
    assert!(manifest.is_ok(), "SOURCE.json records the upstream bytes");
    let manifest: Value = serde_json::from_slice(&manifest.unwrap()).unwrap();
    let hashes = manifest["files"].as_object().unwrap();
    assert_eq!(
        hashes.keys().cloned().collect::<BTreeSet<_>>(),
        paths(&vendor)
            .into_iter()
            .filter(|p| p != "SOURCE.json")
            .collect()
    );
    for (path, hash) in hashes {
        assert_eq!(
            hash.as_str(),
            Some(format!("{:x}", Sha256::digest(fs::read(vendor.join(path)).unwrap())).as_str()),
            "hash: {path}"
        );
    }
    for path in ["plugin.json", ".cursor-plugin/plugin.json"] {
        let plugin: Value = serde_json::from_slice(&fs::read(vendor.join(path)).unwrap()).unwrap();
        assert_eq!(plugin["version"], "0.15.42");
    }
    assert_eq!(manifest["version"], "0.15.42");
}

#[test]
fn mit_notice_shipped_with_vendored_copy() {
    let (_home, dir) = installed();
    let notice = fs::read_to_string(dir.join("pstack/NOTICE")).unwrap_or_default();
    assert!(
        notice.contains("0.15.42") && notice.contains("Lauren Tan") && notice.contains("MIT"),
        "installed notice names 0.15.42, Lauren Tan and MIT"
    );
    let license = fs::read_to_string(root().join("licenses/pstack-MIT.txt")).unwrap();
    assert!(notice
        .replace("\r\n", "\n")
        .contains(license.replace("\r\n", "\n").trim_end()));
}

#[test]
fn vendored_license_matches_licenses_dir() {
    let license = fs::read(root().join("third_party/pstack/LICENSE"));
    assert_eq!(
        license.ok(),
        fs::read(root().join("licenses/pstack-MIT.txt")).ok(),
        "vendored MIT notice matches the first-party license verbatim"
    );
}

#[test]
fn role_loads_three_aos_roles() {
    for (role, anchor) in [
        ("coordinator", "integration"),
        ("verifier", "NOT_RUN"),
        ("gardener", "trial"),
    ] {
        let text = pstack::role(role);
        assert!(
            text.as_ref().is_ok_and(|text| text.contains(anchor)),
            "AOS role can be loaded: {role}"
        );
    }
}

#[test]
fn playbooks_loaded() {
    assert!(
        pstack::skill("bug-fix").is_ok(),
        "embedded bug-fix playbook is loadable"
    );
    let vendor = root().join("third_party/pstack/skills/poteto-mode/playbooks");
    for name in paths(&vendor) {
        assert!(
            pstack::skill(name.strip_suffix(".md").unwrap()).is_ok(),
            "missing playbook: {name}"
        );
    }
}

#[test]
fn how_skill_installed_and_loadable() {
    let (_home, dir) = installed();
    for name in ["how", "why"] {
        let skill = pstack::skill(name);
        assert!(skill.is_ok(), "{name} skill loads");
        let path = dir.join(format!("pstack/skills/{name}"));
        assert_eq!(
            skill.ok(),
            fs::read_to_string(path.join("SKILL.md")).ok(),
            "{name} loads as a self-contained installed skill"
        );
        assert_eq!(paths(&path), BTreeSet::from(["SKILL.md".into()]));
    }
}

#[test]
fn skill_text_loads_without_skill_tool() {
    assert!(
        pstack::skill("architect").is_ok_and(|text| text.contains("name: architect")),
        "skill loader returns the embedded text directly"
    );
    for invalid in [
        "../architect",
        "architect/SKILL.md",
        "ARCHITECT",
        "not-a-skill",
    ] {
        assert!(pstack::skill(invalid).is_err());
    }
}

fn attrs() -> pstack::UnitAttrs {
    pstack::UnitAttrs {
        risk: vec![],
        area: None,
        scope: vec![],
        mode: "change".into(),
        role: "worker".into(),
        unattended: false,
    }
}

#[test]
fn trigger_table_targets_exist() {
    let table = pstack_files::FILES
        .iter()
        .find(|(path, _)| *path == "pstack-triggers.toml");
    assert!(table.is_some(), "the plugin carries the trigger table");
    let (_, table) = table.unwrap();
    let lanes = include_str!("../src/engine/lanes.rs")
        .split("pub enum Lane {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    let targets = Regex::new(r#"(?m)^(skill|lanes)\s*=\s*(.+)$"#).unwrap();
    let quoted = Regex::new(r#""([a-z-]+)""#).unwrap();
    assert!(targets.captures_iter(table).count() > 10);
    for field in targets.captures_iter(table) {
        for name in quoted.captures_iter(&field[2]) {
            let name = &name[1];
            if &field[1] == "skill" {
                assert!(
                    pstack::skill(name).is_ok(),
                    "unshipped trigger skill: {name}"
                );
            } else {
                let variant: String = name
                    .split('-')
                    .map(|word| format!("{}{}", word[..1].to_uppercase(), &word[1..]))
                    .collect();
                assert!(
                    lanes
                        .lines()
                        .any(|line| line.trim() == format!("{variant},")),
                    "missing lane variant: {name}"
                );
            }
        }
    }
}

#[test]
fn perf_area_unit_gets_benchmark_text() {
    let mut unit = attrs();
    unit.area = Some("performance".into());
    let selected = pstack::select(&unit);
    assert!(
        selected
            .iter()
            .any(|x| x.skill == "benchmark-checklist"
                && x.text.contains("name: benchmark-checklist")),
        "perf area selects benchmark text"
    );
    assert!(!pstack::select(&attrs())
        .iter()
        .any(|x| x.skill == "benchmark-checklist"));
    assert!(selected.iter().any(|x| x.skill == "show-me-your-work"));
}

#[test]
fn state_machine_unit_gets_adversary_lane() {
    let mut unit = attrs();
    unit.risk.push("state_machine".into());
    assert!(
        pstack::select(&unit)
            .iter()
            .any(|x| x.skill == "interrogate" && x.lanes == ["adversary"]),
        "state machine selects interrogate with the adversary lane"
    );
}

#[test]
fn chat_mode_can_load_teach() {
    let mut unit = attrs();
    unit.mode = "chat".into();
    let selected = pstack::select(&unit);
    for name in ["teach", "how", "why"] {
        assert!(
            selected
                .iter()
                .any(|x| x.skill == name && !x.text.is_empty()),
            "chat loads {name}"
        );
    }
    assert!(!pstack::select(&attrs()).iter().any(|x| x.skill == "teach"));
}

fn frontmatter(text: &str) -> Option<&str> {
    let content = text
        .strip_prefix("---")?
        .trim_start_matches('\r')
        .strip_prefix('\n')?;
    content.split_once("\n---").map(|(header, _)| header)
}

#[test]
fn skill_frontmatter_complete() {
    let skills: Vec<_> = pstack_files::FILES
        .iter()
        .filter(|(path, _)| path.ends_with("/SKILL.md"))
        .collect();
    assert!(
        !skills.is_empty(),
        "installed Pstack skills are present for frontmatter validation"
    );
    for (path, text) in skills {
        let header = frontmatter(text).unwrap_or_else(|| panic!("missing frontmatter: {path}"));
        let name = path.split('/').rev().nth(1).unwrap();
        assert!(
            header.lines().any(|line| line
                .strip_prefix("name:")
                .is_some_and(|value| value.trim() == name)),
            "name: {path}"
        );
        assert!(
            header.lines().any(|line| line
                .strip_prefix("description:")
                .is_some_and(|value| !value.trim().is_empty())),
            "description: {path}"
        );
        if name != "poteto-mode" {
            assert!(
                header
                    .lines()
                    .any(|line| line.trim_end() == "disable-model-invocation: true"),
                "auto-invocation not disabled: {path}"
            );
        }
    }
}

#[test]
fn cross_skill_links_resolve_locally() {
    let refs = Regex::new(r"(?:\.\./[a-z0-9-]+/SKILL\.md|playbooks/[a-z0-9-]+\.md)").unwrap();
    let paths: BTreeSet<_> = pstack_files::FILES.iter().map(|(path, _)| *path).collect();
    let mut checked = 0;
    for (path, text) in pstack_files::FILES
        .iter()
        .filter(|(path, _)| path.ends_with(".md"))
    {
        for m in refs.find_iter(text) {
            if m.start() > 0 && text.as_bytes()[m.start() - 1] == b'/' {
                continue;
            }
            let link = m.as_str();
            let resolved = if let Some(sibling) = link.strip_prefix("../") {
                let parent = path.rsplit_once('/').unwrap().0;
                format!("{}/{sibling}", parent.rsplit_once('/').unwrap().0)
            } else {
                format!("pstack/{link}")
            };
            assert!(
                paths.contains(resolved.as_str()),
                "broken link {path}: {link} -> {resolved}"
            );
            checked += 1;
        }
    }
    assert!(
        checked > 0,
        "installed text exercises the local cross-skill link checker"
    );
}

#[test]
fn cross_skill_links_resolve() {
    cross_skill_links_resolve_locally();
}

#[test]
fn no_runtime_fetch_of_pstack() {
    let source = include_str!("../src/engine/pstack.rs");
    assert!(
        pstack::skill("poteto-help").is_ok(),
        "local help text works without fetching Pstack"
    );
    for token in [
        "github.com/cursor/plugins",
        "std::net",
        "std::process::Command",
        "reqwest",
    ] {
        assert!(
            !source.contains(token),
            "unexpected runtime fetch capability: {token}"
        );
    }
}

#[test]
fn benny_templates_installed_and_loadable() {
    let (_home, dir) = installed();
    for name in [
        "FOR_AGENTS.md",
        "templates/triage-automation-prompt.md",
        "templates/reproduce-automation-prompt.md",
    ] {
        let text = fs::read_to_string(dir.join("pstack/automations/benny").join(name));
        assert!(
            text.is_ok_and(|text| !text.trim().is_empty()),
            "installed Benny asset: {name}"
        );
    }
}

#[test]
fn source_roster_installed_with_probes() {
    let roster = pstack_files::FILES
        .iter()
        .find(|(path, _)| *path == "pstack/sources.toml")
        .map(|(_, text)| *text)
        .unwrap_or_default();
    assert!(
        roster.contains("gh auth status") && roster.contains("always") && roster.contains("mcp"),
        "source roster distinguishes Git, GitHub authentication and configured MCP probes"
    );
}

fn command(subcommand: &str, input: &str) -> (String, std::process::Output) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let data = temp.path().join("data");
    let output = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .args([subcommand, input])
        .current_dir(temp.path())
        .env("AXIOM_HOME", &home)
        .env("AXIOM_DATA_HOME", &data)
        .env_remove("ORCH_STORE")
        .env("AXIOM_CLAUDE_CMD", "[\"must-not-launch\"]")
        .env("AXIOM_CODEX_CMD", "[\"must-not-launch\"]")
        .env("AXIOM_AGY_CMD", "[\"must-not-launch\"]")
        .output()
        .unwrap();
    let effects = paths(temp.path())
        .into_iter()
        .collect::<Vec<_>>()
        .join(", ");
    (effects, output)
}

#[test]
fn help_answers_without_opening_goal() {
    let (effects, output) = command("help", "How can I bisect a regression?");
    assert!(
        output.status.success(),
        "CLI help answers instead of returning not_implemented: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("bug-fix") && text.contains("Wish:") && text.contains("Source:"));
    assert!(
        effects.is_empty(),
        "help writes no goal or other files: {effects}"
    );
}

#[test]
fn poteto_help_text_drives_axiom_help() {
    let (_, output) = command("help", "How can I prove this change works?");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("prove-it-works") && text.contains("pstack/principles/prove-it-works.md"),
        "help routes to a shipped principle and its source: {text}"
    );
    assert!(pstack::skill("poteto-help").is_ok());
}

#[test]
fn only_help_sharpen_and_chat_teach_are_user_invocable() {
    assert!(
        command("help", "Where do I start?").1.status.success(),
        "public help entry is wired"
    );
    assert!(command("sharpen", "Clarify reports").1.status.success());
    assert!(!command("architect", "Draft options").1.status.success());
    assert!(!command("teach", "Explain reports").1.status.success());
    let mut unit = attrs();
    unit.mode = "chat".into();
    assert!(pstack::select(&unit).iter().any(|x| x.skill == "teach"));
}

#[test]
fn sharpen_skill_installed_and_runs_in_answer_mode_without_dispatch() {
    let (effects, output) = command("sharpen", "Reduce the dashboard's loading time");
    assert!(
        output.status.success(),
        "CLI sharpen returns a rewritten wish: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    for part in [
        "Reduce the dashboard's loading time",
        "Prototype choices:",
        "Owner choices:",
    ] {
        assert!(text.contains(part), "missing {part}: {text}");
    }
    assert!(
        effects.is_empty(),
        "sharpen writes no goal or other files: {effects}"
    );
}

#[test]
fn sharpen_output_without_prototype_and_owner_lists_refused() {
    let (_, valid) = command("sharpen", "Clarify reports");
    assert!(
        valid.status.success(),
        "a real wish is sharpened before validating the rejected case"
    );
    let (_, invalid) = command("sharpen", "  ");
    assert!(!invalid.status.success() && invalid.stdout.is_empty());
}
