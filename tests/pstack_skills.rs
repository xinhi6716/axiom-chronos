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
        "skills/show-me-your-work/scripts",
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
fn no_shell_asset_is_embedded_or_installed() {
    let (_home, dir) = installed();
    let shell: Vec<_> = pstack_files::FILES
        .iter()
        .filter(|(path, _)| path.ends_with(".sh") || path.contains("/scripts/"))
        .map(|(path, _)| *path)
        .collect();
    assert!(shell.is_empty(), "shell asset embedded: {shell:?}");
    let installed_shell: Vec<_> = paths(&dir.join("pstack"))
        .into_iter()
        .filter(|path| path.ends_with(".sh") || path.contains("/scripts/"))
        .collect();
    assert!(
        installed_shell.is_empty(),
        "shell asset installed: {installed_shell:?}"
    );
    let skill = pstack::skill("show-me-your-work").unwrap();
    assert!(
        !skill.contains("log.sh") && !skill.contains("scripts/log"),
        "show-me-your-work must not tell agents to run a shell script"
    );
    for guard in ["`=`, `+`, `-`, or `@`", "single quote", "tab"] {
        assert!(
            skill.contains(guard),
            "plain TSV append rule keeps the formula-prefix guard: {guard}"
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
        assert_eq!(plugin["version"], "0.15.48");
    }
    assert_eq!(manifest["version"], "0.15.48");
}

fn vendor_origin(path: &str) -> String {
    let leaf = |prefix: &str| path.strip_prefix(prefix).map(str::to_owned);
    if let Some(name) = leaf("principles/").and_then(|n| n.strip_suffix(".md").map(str::to_owned)) {
        format!("skills/principle-{name}/SKILL.md")
    } else if let Some(name) = leaf("playbooks/") {
        format!("skills/poteto-mode/playbooks/{name}")
    } else if let Some(name) = leaf("roles/reflect-") {
        let name = name.strip_suffix(".md").unwrap();
        let reviewer = if name == "synthesizer" { name.to_owned() } else { format!("{name}-reviewer") };
        format!("skills/reflect/references/{reviewer}.md")
    } else if let Some(name) = leaf("roles/") {
        format!("agents/{name}")
    } else {
        path.to_owned()
    }
}

fn normalize_eol(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            i += 1;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn verify_engine_vs_vendor(
    engine_dir: &Path,
    vendor_dir: &Path,
    manifest: &Value,
) -> Result<(), String> {
    let listed = manifest["adaptations"]
        .as_array()
        .ok_or_else(|| "SOURCE.json lists the adapted engine files".to_owned())?;
    let mut adapted = std::collections::BTreeMap::new();
    for entry in listed {
        let path = entry["path"]
            .as_str()
            .and_then(|path| path.strip_prefix("engine/pstack/"))
            .ok_or_else(|| format!("invalid adaptation path: {entry}"))?;
        if !entry["reason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty())
        {
            return Err(format!("adaptation records why: {path}"));
        }
        if adapted
            .insert(path.to_owned(), entry["source"].clone())
            .is_some()
        {
            return Err(format!("duplicate adaptation: {path}"));
        }
    }
    let engine = paths(engine_dir);
    for listed in adapted.keys() {
        if !engine.contains(listed) {
            return Err(format!("stale adapted entry: {listed}"));
        }
    }
    for path in &engine {
        let installed = normalize_eol(
            &fs::read(engine_dir.join(path))
                .map_err(|err| format!("read engine file {path}: {err}"))?,
        );
        match adapted.get(path) {
            Some(Value::String(origin)) => {
                let original = normalize_eol(
                    &fs::read(vendor_dir.join(origin))
                        .map_err(|_| format!("adapted origin missing: {path} <- {origin}"))?,
                );
                if original == installed {
                    return Err(format!(
                        "listed adapted file is identical to its original: {path}"
                    ));
                }
            }
            Some(Value::Null) => {
                if vendor_dir.join(vendor_origin(path)).exists() {
                    return Err(format!(
                        "engine-original file shadows a vendored file: {path}"
                    ));
                }
            }
            Some(other) => {
                return Err(format!(
                    "adapted entry must name an origin or null: {path}: {other}"
                ));
            }
            None => {
                let original = fs::read(vendor_dir.join(vendor_origin(path)))
                    .ok()
                    .map(|bytes| normalize_eol(&bytes));
                if original.as_ref() != Some(&installed) {
                    return Err(format!(
                        "unlisted engine file differs from its vendored original: {path}"
                    ));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn engine_files_are_vendored_bytes_unless_listed_as_adapted() {
    let vendor = root().join("third_party/pstack");
    let manifest: Value =
        serde_json::from_slice(&fs::read(vendor.join("SOURCE.json")).unwrap()).unwrap();
    let result = verify_engine_vs_vendor(&root().join("engine/pstack"), &vendor, &manifest);
    assert!(result.is_ok(), "{}", result.unwrap_err());
}

#[test]
fn engine_adaptation_check_normalizes_crlf_and_lf() {
    let temp = tempfile::tempdir().unwrap();
    let engine_dir = temp.path().join("engine/pstack");
    let vendor_dir = temp.path().join("third_party/pstack");
    fs::create_dir_all(engine_dir.join("skills/unslop")).unwrap();
    fs::create_dir_all(engine_dir.join("skills/why")).unwrap();
    fs::create_dir_all(vendor_dir.join("skills/unslop")).unwrap();
    fs::create_dir_all(vendor_dir.join("skills/why")).unwrap();
    fs::write(engine_dir.join("skills/unslop/SKILL.md"), "# unslop\nbody\n").unwrap();
    fs::write(vendor_dir.join("skills/unslop/SKILL.md"), "# unslop\r\nbody\r\n").unwrap();
    fs::write(engine_dir.join("skills/why/SKILL.md"), "# why\nchronos\n").unwrap();
    fs::write(vendor_dir.join("skills/why/SKILL.md"), "# why\r\nupstream\r\n").unwrap();
    let manifest = serde_json::json!({
        "adaptations": [{
            "path": "engine/pstack/skills/why/SKILL.md",
            "source": "skills/why/SKILL.md",
            "reason": "adapted for Chronos"
        }]
    });
    let linux_parity = verify_engine_vs_vendor(&engine_dir, &vendor_dir, &manifest);
    assert!(
        linux_parity.is_ok(),
        "LF engine file matches CRLF vendored original (Linux checkout parity): {linux_parity:?}"
    );
    fs::write(engine_dir.join("skills/why/SKILL.md"), "# why\nupstream\n").unwrap();
    let eol_only = verify_engine_vs_vendor(&engine_dir, &vendor_dir, &manifest);
    assert!(
        eol_only
            .as_ref()
            .is_err_and(|msg| msg.contains("listed adapted file is identical to its original")),
        "line-ending-only difference does not count as an adaptation: {eol_only:?}"
    );
    fs::write(engine_dir.join("skills/why/SKILL.md"), "# why\nchronos\n").unwrap();
    fs::write(engine_dir.join("skills/unslop/SKILL.md"), "# unslop\nchanged\n").unwrap();
    let real_drift = verify_engine_vs_vendor(&engine_dir, &vendor_dir, &manifest);
    assert!(
        real_drift
            .as_ref()
            .is_err_and(|msg| msg.contains("unlisted engine file differs from its vendored original")),
        "real content difference on an unlisted file still fails: {real_drift:?}"
    );
}

fn normalize_license_text(text: &str) -> String {
    text.replace("\r\n", "\n")
}

#[test]
fn mit_notice_shipped_with_vendored_copy() {
    let (_home, dir) = installed();
    let notice = fs::read_to_string(dir.join("pstack/NOTICE")).unwrap_or_default();
    assert!(
        notice.contains("0.15.48") && notice.contains("Lauren Tan") && notice.contains("MIT"),
        "installed notice names 0.15.48, Lauren Tan and MIT"
    );
    let license = fs::read_to_string(root().join("licenses/pstack-MIT.txt")).unwrap();
    assert!(notice
        .replace("\r\n", "\n")
        .contains(license.replace("\r\n", "\n").trim_end()));
}

#[test]
fn vendored_license_matches_licenses_dir() {
    let text = |path: &str| {
        fs::read_to_string(root().join(path))
            .ok()
            .map(|text| normalize_license_text(&text))
    };
    let license = text("third_party/pstack/LICENSE");
    assert!(license.is_some(), "vendored MIT notice is present");
    assert_eq!(
        license,
        text("licenses/pstack-MIT.txt"),
        "vendored MIT notice matches the first-party license text, whatever the checkout line endings"
    );
}

#[test]
fn vendored_license_comparison_normalizes_crlf_and_lf() {
    let crlf = "MIT License\r\n\r\nCopyright (c) 2026 Lauren Tan\r\n";
    let lf = "MIT License\n\nCopyright (c) 2026 Lauren Tan\n";
    let different = "MIT License\n\nCopyright (c) 2026 Someone Else\n";
    assert_eq!(
        normalize_license_text(crlf),
        normalize_license_text(lf),
        "CRLF vendored license must match LF first-party license"
    );
    assert_ne!(
        normalize_license_text(crlf),
        normalize_license_text(different),
        "license comparison still rejects content changes"
    );
}

#[test]
fn role_loads_three_aos_roles() {
    for (role, anchors) in [
        (
            "coordinator",
            &[
                "Group reports by likely cause",
                "Confirm each issue on the current integration ref",
            ][..],
        ),
        (
            "verifier",
            &[
                "Replay the affected workflow",
                "Mark each check PASS, FAIL or NOT_RUN",
            ][..],
        ),
        (
            "gardener",
            &[
                "Group recurring corrections by shared cause",
                "Run a trial against real work before promoting a tested lint",
            ][..],
        ),
    ] {
        let text = pstack::role(role);
        assert!(text.is_ok(), "AOS role can be loaded: {role}");
        let text = text.unwrap();
        for anchor in anchors {
            assert!(text.contains(anchor), "{role} keeps its contract: {anchor}");
        }
    }
    let gardener = pstack::role("gardener").unwrap();
    assert!(
        gardener.find("trial").unwrap() < gardener.find("lint").unwrap(),
        "gardener runs the trial before promoting a lint"
    );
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
    let (_home, plugin) = installed();
    let mut unit = attrs();
    unit.mode = "chat".into();
    let selected = pstack::select(&unit);
    for (name, source) in [
        ("teach", "engine/pstack/skills/teach/SKILL.md"),
        ("how", "engine/pstack/skills/how/SKILL.md"),
        ("why", "engine/pstack/skills/why/SKILL.md"),
    ] {
        let path = plugin.join(source.strip_prefix("engine/").unwrap());
        let installed = fs::read_to_string(path).unwrap_or_else(|e| panic!("missing installed {name}: {e}"));
        assert!(!installed.trim().is_empty(), "empty installed {name}");
        let loaded: Vec<_> = selected.iter().filter(|skill| skill.skill == name)
            .map(|skill| skill.text.as_str()).collect();
        assert_eq!(loaded, [installed.as_str()], "chat loads the installed {name} once");
    }
    for mode in ["change", "review", "answer"] {
        unit.mode = mode.into();
        assert!(!pstack::select(&unit).iter().any(|x| x.skill == "teach"), "{mode} must exclude teach");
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
fn no_runtime_fetch_of_pstack() {
    assert!(
        pstack::skill("poteto-help").is_ok(),
        "local help text works without fetching Pstack"
    );
    for (file, source) in [
        ("pstack.rs", include_str!("../src/engine/pstack.rs")),
        ("pstack_files.rs", include_str!("../src/engine/pstack_files.rs")),
    ] {
        for token in [
            "github.com/cursor/plugins",
            "std::net",
            "std::process",
            "reqwest",
            "TcpStream",
            "curl",
        ] {
            assert!(
                !source.contains(token),
                "unexpected runtime fetch capability in {file}: {token}"
            );
        }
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
        .env("CLAUDE_PLUGIN_DATA", &data).env_remove("AXIOM_DATA_HOME")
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
    let (_, output) = command("help", "What are the expert words for what I am building?");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.starts_with("reframe:") && text.contains("pstack/skills/reframe/SKILL.md"),
        "help routes a vocabulary question to /reframe (poteto-help 0.15.48): {text}"
    );
}

#[test]
fn every_worker_brief_carries_the_worker_md_rules() {
    let rules = pstack::worker_rules();
    assert!(rules.is_ok(), "worker.md must be embedded for worker briefs: {:?}", rules.as_ref().err());
    let rules = rules.unwrap();
    let vendored = fs::read_to_string(root().join("third_party/pstack/skills/poteto-mode/worker.md"))
        .expect("Pstack 0.15.48 vendors worker.md");
    let bullets: Vec<_> = vendored.lines().filter(|line| line.starts_with("- ")).collect();
    assert!(bullets.len() >= 9, "worker.md carries its rule bullets");
    for line in vendored.lines().filter(|line| !line.trim().is_empty()) {
        assert!(rules.contains(line.trim_end()), "worker rules miss {line:?}");
    }
    let brief = pstack::worker_brief("GOAL: fix the counter\nSCOPE: src/counter.rs");
    assert!(brief.is_ok(), "a worker brief is built: {:?}", brief.as_ref().err());
    let brief = brief.unwrap();
    assert!(
        brief.starts_with(&rules) && brief.ends_with("GOAL: fix the counter\nSCOPE: src/counter.rs"),
        "the brief opens with the worker rules and keeps the unit brief whole: {brief}"
    );
    assert_eq!(
        pstack::worker_brief(&brief).unwrap(),
        brief,
        "a brief that already carries the rules is not wrapped twice"
    );
}

#[test]
fn only_help_sharpen_reframe_and_chat_teach_are_user_invocable() {
    assert!(
        command("help", "Where do I start?").1.status.success(),
        "public help entry is wired"
    );
    assert!(command("sharpen", "Clarify reports").1.status.success());
    let (effects, reframe) = command("reframe", "a tool that books meeting rooms");
    assert!(reframe.status.success(), "reframe is a user command");
    assert!(effects.is_empty(), "reframe answers without writing files: {effects}");
    for skill in ["architect", "teach", "how", "why", "interrogate", "poteto-mode"] {
        let (effects, refused) = command(skill, "Draft options");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            !refused.status.success()
                && refused.stdout.is_empty()
                && stderr.contains(&format!("unknown command or arguments: {skill}")),
            "{skill} is not a user command: {stderr}"
        );
        assert!(effects.is_empty(), "{skill} refusal wrote files: {effects}");
    }
    let mut unit = attrs();
    unit.mode = "chat".into();
    assert!(pstack::select(&unit).iter().any(|x| x.skill == "teach"));
}

#[test]
fn skill_and_select_are_the_only_paths_to_non_help_skills() {
    for mode in ["change", "review", "research", "batch", "unattended"] {
        let mut unit = attrs();
        unit.mode = mode.into();
        let skills: Vec<_> = pstack::select(&unit).into_iter().map(|x| x.skill).collect();
        for chat_only in ["teach", "how", "why"] {
            assert!(
                !skills.iter().any(|skill| skill == chat_only),
                "{mode} mode selected chat-only {chat_only}"
            );
        }
    }
    let mut callers = Vec::new();
    let mut stack = vec![root().join("src")];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = fs::read_to_string(&path).unwrap();
                let rel = path
                    .strip_prefix(root())
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                if !rel.starts_with("src/engine/pstack") {
                    for line in text.lines().filter(|line| line.contains("pstack::")) {
                        callers.push(format!("{rel}: {}", line.trim()));
                    }
                }
            }
        }
    }
    callers.sort();
    assert_eq!(
        callers,
        [
            "src/bridge/codex_tool.rs: brief = crate::engine::pstack::worker_brief(&brief)?;",
            "src/bridge/codex_tool/services.rs: pstack::select(&pstack::UnitAttrs {",
            "src/bridge/codex_tool/services.rs: tdd_skill: || pstack::skill(\"tdd\"),",
            "src/cli/compose.rs: help: crate::engine::pstack::help_command,",
            "src/cli/compose.rs: sharpen: crate::engine::pstack::sharpen_command,",
            "src/engine/adjudicator.rs: pack.push_str(&format!(\"\\n{}\\nWhy record trail: {record}\", super::pstack::skill(\"why\")?));",
            "src/engine/arena.rs: super::pstack::role(\"architect-runner\")?,",
            "src/engine/arena.rs: super::pstack::role(\"judge\")?,",
            "src/engine/arena.rs: super::pstack::skill(\"architect\")?",
            "src/engine/finding_verification.rs: let instructions = super::pstack::skill(\"show-me-your-work\")?;",
            "src/engine/interjections.rs: .map(|p| super::pstack::resolve_principles(&p.prompt))",
            "src/engine/interjections.rs: let principles = super::pstack::resolve_principles(&next.wish);",
            "src/engine/lanes.rs: .or_else(|_| super::pstack::skill(lane.role()))?;",
            "src/engine/lanes.rs: let instructions = super::pstack::role(lane.role())",
            "src/engine/lanes.rs: super::pstack::skill(\"why\")?, plan[\"comment_review\"][\"trail\"])",
            "src/hook/contract.rs: contract.push_str(&pstack::worker_rules().map_err(|e| e.message)?);",
            "src/hook/contract.rs: for selected in pstack::select(&attrs) {",
            "src/hook/contract.rs: let attrs = pstack::UnitAttrs {",
            "src/hook/contract.rs: let role_text = pstack::role(role).map_err(|e| e.message)?;",
            "src/hook/contract.rs: let skill = pstack::skill(\"poteto-mode\").map_err(|e| e.message)?;",
            "src/lib.rs: _ => return engine::pstack::skill(name),",
            "src/research_program/runner.rs: for id in crate::engine::pstack::principle_ids() {",
            "src/research_program/runner.rs: let leaf = crate::engine::pstack::skill(&format!(\"principle-{id}\"))?;",
            "src/review/candidate.rs: engine::pstack::role(\"judge\")?,",
            "src/session/decision.rs: Some(repo) => render_packet(store, repo, id, pstack::select, pstack::skill),",
            "src/session/decision.rs: engine::pstack::{self, UnitAttrs},",
            "src/session/decision.rs: let packet = prepare_packet(store, repo, &id, pstack::select, pstack::skill)?;",
            "src/session/decision.rs: let principles = pstack::principle_ids();",
            "src/session/decision.rs: select: impl Fn(&UnitAttrs) -> Vec<pstack::Selected>,",
            "src/session/decision.rs: select: impl Fn(&UnitAttrs) -> Vec<pstack::Selected>,",
        ],
        "Pstack access stays in the registered CLI, arena, review, research, hook, worker and routine call sites"
    );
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
    let wish = "Clarify reports";
    let complete = "Wish: {wish}\nPrototype choices: a, b\nOwner choices: c";
    assert_eq!(
        pstack::render_sharpen(complete, wish).as_deref().ok(),
        Some("Wish: Clarify reports\nPrototype choices: a, b\nOwner choices: c"),
        "a complete template preserves both lists and substitutes the wish"
    );
    let (_, invalid) = command("sharpen", "  ");
    assert!(
        !invalid.status.success() && invalid.stdout.is_empty(),
        "the CLI refuses a blank wish without emitting a rewrite"
    );
    let blank = pstack::render_sharpen(complete, "  ");
    assert!(
        blank.is_err_and(|err| err.kind == "invalid_argument"),
        "the renderer refuses a blank wish"
    );
    for (name, template) in [
        ("missing prototype list", "Wish: {wish}\nOwner choices: c"),
        ("missing owner list", "Wish: {wish}\nPrototype choices: a"),
        ("empty prototype list", "Wish: {wish}\nPrototype choices: \nOwner choices: c"),
        ("empty owner list", "Wish: {wish}\nPrototype choices: a\nOwner choices: "),
        ("no wish slot", "Prototype choices: a\nOwner choices: c"),
        ("empty template", ""),
    ] {
        let refused = pstack::render_sharpen(template, wish);
        assert!(
            refused.as_ref().is_err_and(|err| err.kind == "invalid_template"),
            "sharpen output with {name} must be refused: {refused:?}"
        );
    }
}

#[test]
fn embedded_sharpen_template_renders() {
    let skill = pstack::skill("sharpen").unwrap();
    let template = skill
        .split_once("## Chronos answer template")
        .map(|(_, template)| template.trim());
    assert!(
        template.is_some(),
        "sharpen skill carries the Chronos answer template"
    );
    let rendered = pstack::render_sharpen(template.unwrap(), "Reduce loading time");
    assert!(
        rendered.is_ok_and(|text| text.contains("Reduce loading time")),
        "embedded sharpen template passes validation"
    );
}

#[test]
fn pstack_skills_map_satisfies_drift_guard_rules() {
    const CONTRACT_RULINGS: [&str; 3] = ["R13", "R14", "AM-2026-11-25-193"];
    let map = fs::read_to_string(root().join("engine/pstack-map/pstack-skills.toml")).unwrap();
    let field = |block: &str, key: &str| -> Option<String> {
        let pattern = Regex::new(&format!(r#"(?m)^{key}\s*=\s*"([^"]+)"\r?$"#)).unwrap();
        pattern.captures(block).map(|cap| cap[1].to_owned())
    };
    for eol in ["\n", "\r\n"] {
        let entry = format!("id = \"PR-02\"{eol}state = \"mechanism\"{eol}");
        assert_eq!(
            field(&entry, "id").as_deref(),
            Some("PR-02"),
            "map entry fields must parse with checkout line ending {eol:?}"
        );
    }
    let quoted = Regex::new(r#""([^"]+)""#).unwrap();
    let ruling_re = Regex::new(r#"ruling\s*=\s*"([^"]*)""#).unwrap();
    let reason_re = Regex::new(r#"reason\s*=\s*"([^"]*)""#).unwrap();
    let test_fn_re = Regex::new(r#"fn\s*=\s*"([^"]+)""#).unwrap();
    let entries: Vec<_> = map.split("[[entry]]").skip(1).collect();
    assert!(!entries.is_empty(), "pstack-skills.toml has entries");
    let mut violations = Vec::new();
    for block in entries {
        let id = field(block, "id").expect("entry id");
        let state = field(block, "state").expect("entry state");
        let code_line = block
            .lines()
            .find(|line| line.trim_start().starts_with("code ="))
            .unwrap_or_else(|| panic!("{id}: missing code field"));
        let code_paths: Vec<String> = quoted
            .captures_iter(code_line)
            .map(|cap| cap[1].to_owned())
            .collect();
        if code_paths.is_empty() {
            violations.push(format!("{id}: empty code paths"));
        }
        for spec in &code_paths {
            let (rel, symbol) = match spec.split_once("::") {
                Some((path, sym)) => (path, Some(sym)),
                None => (spec.as_str(), None),
            };
            let full = root().join(rel);
            if !full.is_file() {
                violations.push(format!("{id}: missing code path {rel}"));
                continue;
            }
            if let Some(sym) = symbol {
                let src = fs::read_to_string(&full).unwrap();
                if !src.contains(&format!("fn {sym}")) && !src.contains(&format!("const {sym}")) {
                    violations.push(format!("{id}: symbol {sym} not found in {rel}"));
                }
            }
        }
        let has_rust_code = code_paths.iter().any(|spec| {
            let path = spec.split("::").next().unwrap_or(spec);
            path.ends_with(".rs")
        });
        let test_fns: Vec<String> = test_fn_re
            .captures_iter(block)
            .map(|cap| cap[1].to_owned())
            .collect();
        for target in &test_fns {
            let exists = target.split_once("::").is_some_and(|(path, name)| {
                let declaration = format!("fn {name}(");
                fs::read_to_string(root().join(path)).is_ok_and(|source| {
                    source
                        .lines()
                        .any(|line| line.trim_start().starts_with(&declaration))
                })
            });
            if !exists {
                violations.push(format!("{id}: mapped test does not exist: {target}"));
            }
        }
        if state == "mechanism" && !has_rust_code {
            violations.push(format!(
                "{id}: state=mechanism must name a Rust code path, not markdown/TOML only: {code_paths:?}"
            ));
        } else if state == "skill"
            && !has_rust_code
            && !test_fns
                .iter()
                .any(|f| f.starts_with("tests/pstack_skills.rs::"))
        {
            violations.push(format!(
                "{id}: markdown-only state=skill requires a loader test in tests/pstack_skills.rs: {test_fns:?}"
            ));
        }
        if let Some(dev_line) = block
            .lines()
            .find(|line| line.trim_start().starts_with("deviation ="))
        {
            let reason = reason_re
                .captures(dev_line)
                .map(|cap| cap[1].to_owned())
                .unwrap_or_default();
            if reason.trim().is_empty() {
                violations.push(format!("{id}: deviation reason is empty"));
            }
            let ruling = ruling_re
                .captures(dev_line)
                .map(|cap| cap[1].to_owned())
                .unwrap_or_default();
            if !CONTRACT_RULINGS.contains(&ruling.as_str()) {
                violations.push(format!(
                    "{id}: ruling {ruling:?} is absent from refs/pstack-adoption.md §4.3 rulings {CONTRACT_RULINGS:?} (refs/planb/ruling.md D11)"
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "pstack-skills.toml drift-guard violations:\n{}",
        violations.join("\n")
    );
}
