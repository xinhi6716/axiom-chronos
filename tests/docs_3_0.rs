mod common;

use regex::Regex;
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    process::{Command, Stdio},
};

const PUBLIC_DOCS: &[&str] = &[
    "README.md",
    "README.zh-TW.md",
    "docs/README.md",
    "docs/releases/3.0.0.md",
    "docs/release-readiness-3.0.0.md",
    "docs/github-about.json",
    "docs/app-design.md",
    "docs/bridge.md",
    "docs/integration-3.0.md",
    "docs/modes.md",
    "docs/round4-adoption.zh-TW.md",
    "docs/round5-adoption.zh-TW.md",
    "docs/storage.md",
    "docs/seams.md",
    "docs/ui-after.md",
    "docs/ui-baseline.md",
    "docs/readme-artwork.md",
];

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn readme_sections(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.strip_prefix("## "))
        .collect()
}

#[test]
fn readmes_follow_the_same_section_order() {
    assert_eq!(
        readme_sections(&read("README.md")),
        [
            "What Chronos does",
            "How a wish runs",
            "Install",
            "Make your first wish",
            "Desktop app",
            "Council and optional costs",
            "Status"
        ]
    );
    assert_eq!(
        readme_sections(&read("README.zh-TW.md")),
        [
            "Chronos 能做什麼",
            "一個願望怎麼跑",
            "安裝",
            "許下第一個願望",
            "桌面應用程式",
            "議會與額外費用",
            "狀態"
        ]
    );
}

#[test]
fn public_docs_use_portable_paths_and_current_council_settings() {
    let disallowed = Regex::new(
        r"(?i)(?:^|[^\w:])(?:[a-z]:[/\\](?:[^/\\]|$)|~[/\\]|/(?:home|users)/|/(?:mnt/)?[a-z]/users/)|\bAXIOM_[A-Z0-9_]*CAP(?:_[A-Z0-9_]+)?\b"
    ).unwrap();
    for path in PUBLIC_DOCS {
        for (line, text) in read(path).lines().enumerate() {
            let text = text
                .split_whitespace()
                .filter(|word| !word.starts_with("https://") && !word.starts_with("http://"))
                .collect::<Vec<_>>()
                .join(" ");
            assert!(!disallowed.is_match(&text), "{path}:{}", line + 1);
        }
    }
}

#[test]
fn readme_commands_exist_in_axiom_dispatch() {
    let example = Regex::new(r"(?m)(?:^\s*|`+)axiom[ \t]+([\w-]+)").unwrap();
    let mut commands = BTreeSet::new();
    for path in ["README.md", "README.zh-TW.md"] {
        let text = read(path);
        let documented: BTreeSet<_> = example
            .captures_iter(&text)
            .map(|m| m.get(1).unwrap().as_str())
            .collect();
        assert!(
            documented.contains("wish") && documented.contains("doctor"),
            "{path}"
        );
        commands.extend(documented.into_iter().map(str::to_owned));
    }

    let home = common::temp();
    for command in commands {
        // Only launch probes with a known, local-only execution path.
        assert!(
            matches!(command.as_str(), "wish" | "doctor"),
            "no safe probe for README command: {command}"
        );
        let mut cli = Command::new(env!("CARGO_BIN_EXE_axiom"));
        common::set_home(&mut cli, home.path());
        let result = cli
            .current_dir(home.path())
            .stdin(Stdio::null())
            .arg(&command)
            .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&common::fake("fake_claude")).unwrap())
            .env("AXIOM_CODEX_CMD", serde_json::to_string(&common::fake_codex(&[&common::tested_codex_flag()])).unwrap())
            .env("AXIOM_AGY_CMD", "[]")
            .env("AXIOM_WSL_CMD", "[]")
            .env("AXIOM_PWSH_CMD", serde_json::to_string(&[common::python()]).unwrap())
            .output()
            .unwrap_or_else(|error| panic!("axiom {command}: {error}"));
        let stdout = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        if command == "wish" {
            assert_eq!(result.status.code(), Some(2), "{stderr}");
            assert!(stderr.contains("wish: say what you want"), "{stderr}");
        } else {
            assert!(result.status.success(), "{stdout}{stderr}");
            assert!(stdout.contains("codex parallel") && stdout.contains("plugin"), "{stdout}");
        }
    }
}

#[test]
fn readme_assets_match_the_renderer() {
    let result = Command::new(common::python())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["tools/render_readme_workflow.py", "--check"])
        .output()
        .expect("run the workflow diagram renderer");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
