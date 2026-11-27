mod common;

use regex::Regex;
use std::{collections::BTreeSet, fs, path::Path, process::Command};
use syn::{Expr, Item, Pat, Stmt};

const PUBLIC_DOCS: &[&str] = &[
    "README.md",
    "README.zh-TW.md",
    "docs/README.md",
    "docs/releases/3.0.0.md",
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

fn cli_commands() -> BTreeSet<String> {
    let cli = syn::parse_file(&read("src/cli/mod.rs")).expect("parse axiom CLI");
    let main = cli
        .items
        .iter()
        .find_map(|item| match item {
            Item::Fn(function) if function.sig.ident == "main" => Some(function),
            _ => None,
        })
        .expect("axiom CLI entry point");
    let Some(Stmt::Expr(Expr::Match(dispatch), None)) = main.block.stmts.last() else {
        panic!("axiom CLI entry point must end in its command dispatch");
    };
    dispatch
        .arms
        .iter()
        .flat_map(|arm| match &arm.pat {
            Pat::Or(pattern) => pattern.cases.iter().collect::<Vec<_>>(),
            pattern => vec![pattern],
        })
        .filter_map(|pattern| match pattern {
            Pat::Lit(literal) => match &literal.lit {
                syn::Lit::Str(command) => Some(command.value()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn readme_commands_exist_in_axiom_dispatch() {
    let commands = cli_commands();
    let example = Regex::new(r"(?m)(?:^\s*|`+)axiom[ \t]+([\w-]+)").unwrap();
    for path in ["README.md", "README.zh-TW.md"] {
        let text = read(path);
        let documented: Vec<_> = example
            .captures_iter(&text)
            .map(|m| m.get(1).unwrap().as_str())
            .collect();
        assert!(
            documented.contains(&"wish") && documented.contains(&"doctor"),
            "{path}"
        );
        for command in documented {
            assert!(
                commands.contains(command),
                "{path}: unknown axiom command {command}"
            );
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
