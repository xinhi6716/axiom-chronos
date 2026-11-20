use axiom::{
    base::proc::cmd,
    slop::{edges, lint_diff, Violation},
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path, process::Output, time::Instant};
use tempfile::TempDir;

const INV: &str = "engine/slop/s05-inventory.json";

struct Repo(TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        repo.git(&["init", "-q"]);
        repo.git(&["config", "user.name", "Slop fixture"]);
        repo.git(&["config", "user.email", "slop@example.invalid"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn git(&self, args: &[&str]) -> String {
        let output = cmd("git")
            .args(args)
            .current_dir(self.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "fixture git {args:?}: {:?}",
            output
        );
        String::from_utf8(output.stdout).unwrap().trim().into()
    }

    fn commit(&self) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "-qm", "fixture", "--allow-empty"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn cli(&self, args: &[&str]) -> Output {
        let home = tempfile::tempdir().unwrap();
        let fake = home.path().join("fake-model");
        cmd(env!("CARGO_BIN_EXE_axiom"))
            .args(["lint", "--code"])
            .args(args)
            .current_dir(self.path())
            .env("AXIOM_HOME", home.path())
            .env("AXIOM_CLAUDE_CMD", &fake)
            .env("AXIOM_AGY_CMD", &fake)
            .env("AXIOM_CODEX_CMD", &fake)
            .output()
            .unwrap()
    }

    fn diff(&self, file: &str, before: &str, after: &str) -> (String, String) {
        self.write(file, before);
        let base = self.commit();
        self.write(file, after);
        (base, self.commit())
    }
}

fn layers() -> Value {
    json!([
        {"layer": 0, "name": "lower", "modules": ["a"]},
        {"layer": 1, "name": "higher", "modules": ["b"]}
    ])
}

fn lint(repo: &Repo, base: &str, head: &str, layers: Option<&Value>) -> Vec<Violation> {
    let result = lint_diff(repo.path(), base, head, layers);
    assert!(
        result.is_ok(),
        "valid revision diff must lint: {:?}",
        result.err()
    );
    result.unwrap()
}

fn ids(findings: &[Violation]) -> BTreeSet<&str> {
    findings.iter().map(|v| v.rule_id.as_str()).collect()
}

fn all_rules_fixture() -> (Repo, String, String) {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod a; pub mod b;");
    repo.write("src/b.rs", "pub fn run() {}");
    let clean = "pub fn call() {}";
    let bad = format!(
        "{}// added narrative\nuse crate::b::run;\n#[test]\n#[ignore]\nfn skipped() {{}}\nfn wait() {{ std::thread::sleep(std::time::Duration::ZERO); }}\n",
        "\n".repeat(801),
    );
    let (base, head) = repo.diff("src/a.rs", clean, &bad);
    (repo, base, head)
}

#[test]
fn each_rule_fires_on_fixture_and_not_on_clean() {
    let (repo, base, head) = all_rules_fixture();
    let rules = ids(&lint(&repo, &base, &head, Some(&layers())))
        .into_iter()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        rules,
        ["S01", "S02", "S03", "S04", "S05"]
            .map(str::to_owned)
            .into(),
        "dirty diff must report all five rule ids"
    );
    repo.write("src/a.rs", "pub fn call() {}\npub fn other() {}");
    assert!(
        lint(&repo, &base, &repo.commit(), Some(&layers())).is_empty(),
        "clean diff must give no rules"
    );
}

#[test]
fn s02_file_over_800_lines_flagged() {
    let repo = Repo::new();
    let base = repo.commit();
    repo.write("src/a.rs", &"\n".repeat(800));
    let exact = repo.commit();
    repo.write("src/a.rs", &"\n".repeat(801));
    assert!(
        ids(&lint(&repo, &exact, &repo.commit(), None)).contains("S02"),
        "growth from 800 to 801 lines triggers S02"
    );
    assert!(
        lint(&repo, &base, &exact, None).is_empty(),
        "800 lines is allowed"
    );
    assert!(
        ids(&lint(&repo, &base, "HEAD", None)).contains("S02"),
        "a new 801-line file triggers S02"
    );
    let oversized = repo.git(&["rev-parse", "HEAD"]);
    repo.write("src/other.rs", "fn other() {}\n");
    assert!(
        lint(&repo, &oversized, &repo.commit(), None).is_empty(),
        "unchanged large file is allowed"
    );
}

#[test]
fn s02_allows_edits_and_shrinkage_above_800_lines() {
    let repo = Repo::new();
    repo.write("src/a.rs", &format!("{}fn old() {{}}\n", "\n".repeat(802)));
    let base = repo.commit();
    for blank_lines in [802, 801] {
        repo.write("src/a.rs", &format!("{}fn new() {{}}\n", "\n".repeat(blank_lines)));
        assert!(
            !ids(&lint(&repo, &base, &repo.commit(), None)).contains("S02"),
            "same-size edits and partial shrinkage do not trigger S02 ({blank_lines})"
        );
    }
}

#[test]
fn keep_list_maps_vendored_five_classes() {
    let repo = Repo::new();
    let before = "fn old() {}\n";
    let after = concat!(
        "// SPDX-License-Identifier: MIT\n",
        "//! Documented crate contract.\n",
        "#[rustfmt::skip]\n",
        "fn old() {}\n",
        "/// Reports whether the input is ready.\n",
        "pub fn ready() -> bool { true }\n",
        "// SAFETY: the pointer comes from a live reference.\n",
        "fn deref(p: &u8) -> u8 { unsafe { *(p as *const u8) } }\n",
        "// Windows requires this ordering. https://github.com/org/repo/issues/3\n",
        "// https://www.rfc-editor.org/rfc/rfc8259\n",
        "// TODO this is a normal comment\n",
        "// Copyright 2026 Fake header halfway through a file\n",
        "// rustfmt: skip\n",
        "// clippy: skip\n",
        "// lint: skip\n",
    );
    let (base, head) = repo.diff("src/a.rs", before, after);
    let found: Vec<_> = lint(&repo, &base, &head, None)
        .into_iter()
        .map(|v| v.line)
        .collect();
    assert_eq!(
        found,
        vec![11, 12, 13, 14, 15],
        "five keep classes exempt only their matching sites"
    );
    let vendor =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("third_party/pstack/agents/comment-sicko.md");
    if vendor.is_file() {
        let doc = fs::read_to_string(vendor).unwrap();
        let start = doc.split_once("Only these exceptions").unwrap().1;
        let classes: Vec<_> = start
            .lines()
            .skip_while(|line| !line.starts_with("- "))
            .take_while(|line| line.starts_with("- "))
            .collect();
        let sources = [
            "Legal or license",
            "Non-obvious behavior",
            "`// prettier-ignore`",
            "Doc comments",
            "Issue or RFC links",
        ];
        assert_eq!(
            classes.len(),
            sources.len(),
            "vendored keep-list mappings stay complete"
        );
        for (class, expected) in classes.iter().zip(sources) {
            assert!(
                class[2..].starts_with(expected),
                "unmapped keep-list class {class}"
            );
        }
    }
}

#[test]
fn unchanged_existing_comments_are_not_flagged() {
    let repo = Repo::new();
    let before = "// existing narrative\n";
    let after = "// existing narrative\nfn new() {} // added narrative\n";
    let (base, head) = repo.diff("src/odd name.rs", before, after);
    let found: Vec<_> = lint(&repo, &base, &head, None)
        .into_iter()
        .map(|v| (v.file, v.line))
        .collect();
    assert_eq!(
        found,
        vec![("src/odd name.rs".to_owned(), 2)],
        "only the added trailing comment is reported at its head path and line"
    );
}

#[test]
fn comments_inside_strings_or_blocks_are_not_reported() {
    let repo = Repo::new();
    let after = "const TEXT: &str = r##\"\r\n// raw string\r\n\"##;\r\n/* block /* nested */\r\n// block text\r\n*/\r\nfn run() {} // real\r\n";
    let (base, head) = repo.diff("src/測試.rs", "", after);
    let found: Vec<_> = lint(&repo, &base, &head, None)
        .into_iter()
        .map(|v| v.line)
        .collect();
    assert_eq!(
        found,
        vec![7],
        "only a real comment matches despite raw strings and CRLF"
    );
}

#[test]
fn external_constraint_without_link_routed_to_lane() {
    let repo = Repo::new();
    let (base, head) = repo.diff(
        "src/a.rs",
        "",
        "// Windows requires the handle to close first.\n",
    );
    let found = lint(&repo, &base, &head, None);
    assert!(
        found
            .iter()
            .any(|v| v.rule_id == "S01" && v.kind == "comment" && v.how.contains("comment lane")),
        "unlinked external constraint is an S01 comment lane finding"
    );
}

#[test]
fn layers_are_optional_but_malformed_layers_fail_closed() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "mod a; mod b;");
    repo.write("src/b.rs", "pub fn run() {}");
    let (base, head) = repo.diff("src/a.rs", "", "pub fn call() { crate::b::run(); }");
    assert!(
        ids(&lint(&repo, &base, &head, Some(&layers()))).contains("S03"),
        "upward inline path triggers S03 when layers are configured"
    );
    assert!(
        lint(&repo, &base, &head, None).is_empty(),
        "S03 is disabled with no layers"
    );
    assert!(
        lint_diff(repo.path(), &base, &head, Some(&json!({"layers": [{}]}))).is_err(),
        "malformed supplied layers must fail closed"
    );
}

#[test]
fn edges_count_imported_module_uses() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod a; pub mod b;");
    repo.write(
        "src/b.rs",
        "pub mod nested { pub fn run() {} } pub fn f() {}",
    );
    repo.write(
        "src/a.rs",
        concat!(
            "use crate::{b::{self as imported, nested as sub}};\n",
            "pub use crate::b::f;\n",
            "fn call() { imported::f(); sub::run(); crate::b::f(); }\n",
            "#[cfg(test)]\n",
            "mod test { fn call() { super::super::b::f(); } }\n",
        ),
    );
    repo.write("src/bin/c.rs", "fn main() { axiom::b::f(); }");
    repo.commit();
    let graph = edges(repo.path());
    assert!(
        graph.is_ok(),
        "shared AST graph must resolve all fixture paths: {:?}",
        graph.err()
    );
    let graph = graph.unwrap();
    let uses = graph["uses"].as_array().unwrap();
    assert!(
        uses.iter()
            .any(|r| r["line"] == 3 && r["symbol"] == "b::nested::run"),
        "an imported nested module contributes its actual use"
    );
    assert!(
        uses.iter()
            .any(|r| r["line"] == 5 && r["test_only"] == true),
        "cfg(test) super edge is test-only"
    );
    assert_eq!(
        graph["bin_uses"][0]["module"], "b",
        "binary axiom use must resolve"
    );
    assert_eq!(
        graph["reexports"][0]["symbol"], "b::f",
        "public use must be recorded"
    );
    assert_eq!(
        graph["edges"][0]["test_only"], false,
        "production use keeps the aggregate edge live"
    );
}

#[test]
fn unresolved_path_is_error() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "mod a;");
    repo.write("src/a.rs", "fn call() { crate::misspelled::f(); }");
    repo.commit();
    let result = edges(repo.path());
    assert!(
        result.is_err_and(|e| e.kind == "unresolved_path" && e.message.contains("misspelled")),
        "a missing crate module produces an unresolved path error with the symbol"
    );
}

#[test]
fn edges_measure_the_reported_commit() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod a; pub mod b;\n");
    repo.write("src/a.rs", "fn call() { crate::b::run(); }\n");
    repo.write("src/b.rs", "pub fn run() {}\n");
    let commit = repo.commit();
    let before = edges(repo.path()).unwrap();
    assert_eq!(before["commit"], commit);
    assert!(!before["edges"].as_array().unwrap().is_empty());
    repo.write("src/a.rs", "fn call() {}\n");
    repo.write("src/untracked.rs", "fn unexpected() {}\n");
    assert_eq!(
        edges(repo.path()).unwrap(),
        before,
        "working-tree edits must not change metrics for the reported commit"
    );
}

#[test]
fn s03_catches_an_added_import_through_an_existing_alias() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "mod a; mod b;");
    repo.write("src/b.rs", "pub fn run() {}");
    let (base, head) = repo.diff(
        "src/a.rs",
        "use crate::b as imported;\n",
        "use crate::b as imported;\nuse imported::run;\n",
    );
    let got = lint(&repo, &base, &head, Some(&layers()));
    assert!(
        got.iter().any(|row| row.rule_id == "S03" && row.line == 2),
        "an added import through an unchanged module alias must trigger S03"
    );
}

#[test]
fn s03_catches_explicit_and_imported_paths_inside_macros() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "mod a; mod b;");
    repo.write("src/b.rs", "pub fn ready() -> bool { true }");
    let before = "use crate::b as imported;\nfn run() {}\n";
    let after = "use crate::b as imported;\nfn run() {\n    assert!(crate::b::ready());\n    assert!(imported::ready());\n}\n";
    let (base, head) = repo.diff("src/a.rs", before, after);
    let lines: Vec<_> = lint(&repo, &base, &head, Some(&layers()))
        .into_iter()
        .filter(|row| row.rule_id == "S03")
        .map(|row| row.line)
        .collect();
    assert_eq!(
        lines,
        [3, 4],
        "macro arguments must not hide upward dependency paths"
    );
}

#[test]
fn s03_reports_the_added_prefix_of_a_grouped_use() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "mod a; mod b; mod c;");
    repo.write("src/b.rs", "pub fn run() {}");
    repo.write("src/c.rs", "pub fn run() {}");
    let (base, head) = repo.diff(
        "src/a.rs",
        "use crate::c::{\n    run,\n};\n",
        "use crate::b::{\n    run,\n};\n",
    );
    let mut tiers = layers();
    tiers[0]["modules"] = json!(["a", "c"]);
    let got = lint(&repo, &base, &head, Some(&tiers));
    assert!(
        got.iter().any(|row| row.rule_id == "S03" && row.line == 1),
        "a changed grouped-use prefix must be reported at its added line"
    );
}

#[test]
fn graph_scans_the_production_source_tree() {
    fn copy_rs(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_rs(&entry.path(), &target);
            } else if entry.path().extension().is_some_and(|ext| ext == "rs") {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let repo = Repo::new();
    repo.commit();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"));
    copy_rs(&source.join("src"), &repo.path().join("src"));
    copy_rs(&source.join("tests"), &repo.path().join("tests"));
    let got = edges(repo.path());
    assert!(
        got.is_ok(),
        "the shared classifier must scan this production tree: {:?}",
        got.err()
    );
    let graph = got.unwrap();
    assert!(
        graph["edges"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty()),
        "production architecture graph must contain dependency edges"
    );
}

#[test]
fn s04_accepts_a_registered_ignore() {
    let repo = Repo::new();
    let ignored = "#[test]\n#[ignore = \"manual\"]\nfn checked() {}\n";
    let (base, unregistered) = repo.diff("tests/example.rs", "", ignored);
    assert!(
        ids(&lint(&repo, &base, &unregistered, None)).contains("S04"),
        "an absent ignore registry cannot exempt a new ignore"
    );
    repo.write(
        "engine/arch/ignored.toml",
        concat!(
            "[[ignore]]\nfile = \"tests/example.rs\"\ntest = \"checked\"\n",
            "reason = \"manual\"\nowner = \"release\"\n",
            "resolution = \"manual_runner\"\nrunner = \"release fixture\"\n",
        ),
    );
    assert!(
        lint(&repo, &base, &repo.commit(), None).is_empty(),
        "the head registry matches file, named test and reason"
    );
}

#[test]
fn s04_checks_nested_conditional_ignores() {
    let repo = Repo::new();
    let ignored = concat!(
        "#[test]\n#[cfg_attr(unix, cfg_attr(debug_assertions, ignore = \"manual\"))]\n",
        "fn checked() {}\n",
    );
    let (base, head) = repo.diff("tests/example.rs", "", ignored);
    assert!(
        lint(&repo, &base, &head, None)
            .iter()
            .any(|v| v.rule_id == "S04" && v.line == 2),
        "unregistered conditional ignore triggers S04 on its attribute"
    );
    repo.write(
        "engine/arch/ignored.toml",
        concat!(
            "[[ignore]]\nfile = \"tests/example.rs\"\ntest = \"checked\"\n",
            "reason = \"manual\"\nowner = \"release\"\n",
            "resolution = \"manual_runner\"\nrunner = \"release fixture\"\n",
        ),
    );
    assert!(
        lint(&repo, &base, &repo.commit(), None).is_empty(),
        "conditional ignores honor the same registry and reason"
    );
}

#[test]
fn s05_new_fixed_delay_flagged() {
    let repo = Repo::new();
    let after = concat!(
        "use std::thread::sleep as delay;\n",
        "fn wait() { loop { delay(std::time::Duration::ZERO); } }\n",
        "async fn render(cx: Executor) { cx.background_executor().timer(dur()).await; }\n",
        "async fn future(clock: Clock) { clock.timer(dur()).await; }\n",
    );
    let (base, head) = repo.diff("src/a.rs", "", after);
    let found: Vec<_> = lint(&repo, &base, &head, None)
        .into_iter()
        .map(|v| v.line)
        .collect();
    assert_eq!(
        found,
        vec![2, 3],
        "S05 detects an aliased sleep and awaited gpui timer only"
    );
}

#[test]
fn s05_recognizes_executor_aliases_and_their_shadowing() {
    let repo = Repo::new();
    let after = concat!(
        "async fn draw(cx: Context) {\n",
        "    let clock = cx.background_executor().clone();\n",
        "    let alias = clock.clone();\n",
        "    alias.timer(dur()).await;\n",
        "    let alias = custom_clock();\n",
        "    alias.timer(dur()).await;\n",
        "}\n",
    );
    let (base, head) = repo.diff("src/a.rs", "", after);
    let lines: Vec<_> = lint(&repo, &base, &head, None)
        .into_iter()
        .filter(|row| row.rule_id == "S05")
        .map(|row| row.line)
        .collect();
    assert_eq!(
        lines,
        [4],
        "only the timer on the locally aliased gpui executor triggers S05"
    );
}

#[test]
fn normal_lint_rejects_an_inventory_expansion_without_code_changes() {
    let repo = Repo::new();
    repo.write(INV, "[]");
    let base = repo.commit();
    repo.write(INV, &json!([
        {"file": "src/a.rs", "line": 1, "snippet": "std::thread::sleep(delay())", "class": "event_poll"}
    ]).to_string());
    let head = repo.commit();
    assert!(
        lint_diff(repo.path(), &base, &head, None).is_err_and(|e| e.kind == "slop_inventory"),
        "a committed candidate cannot expand the inventory with an unchanged Rust tree"
    );
}

const LISTED_SLEEP: &str = "std::thread::sleep(delay())";

fn listed_delay(repo: &Repo) {
    repo.write(
        INV,
        &json!([
            {"file": "src/a.rs", "line": 2, "snippet": LISTED_SLEEP, "class": "retry_backoff"}
        ])
        .to_string(),
    );
    repo.write(
        "src/a.rs",
        &format!("fn stays() {{}}\nfn wait() {{ {LISTED_SLEEP}; }}\n"),
    );
}

#[test]
fn s05_split_moves_one_site_without_grandfathering_copies() {
    let repo = Repo::new();
    listed_delay(&repo);
    let base = repo.commit();
    repo.write("src/a.rs", "fn stays() {}\n");
    repo.write("src/b.rs", &format!("fn moved() {{ {LISTED_SLEEP}; }}\n"));
    let moved = repo.commit();
    assert!(
        lint(&repo, &base, &moved, None).is_empty(),
        "a split preserves a listed snippet across files"
    );
    let run = repo.cli(&["--ratchet", "--base", &base, "--head", &moved]);
    assert!(run.status.success(), "real ratchet accepts the split: {run:?}");
    let inventory = fs::read_to_string(repo.path().join(INV)).unwrap();
    let rows: Value = serde_json::from_str(&inventory).unwrap();
    assert_eq!(
        rows,
        json!([{"file":"src/b.rs","line":1,"snippet":LISTED_SLEEP,"class":"retry_backoff"}]),
        "ratchet moves the unique entry and preserves its audited class"
    );
    let committed = repo.commit();
    assert!(
        lint(&repo, &base, &committed, None).is_empty(),
        "normal lint accepts the committed ratchet output"
    );
    repo.write("src/c.rs", &format!("fn copied() {{ {LISTED_SLEEP}; }}\n"));
    let copied = repo.commit();
    assert_eq!(
        lint(&repo, &committed, &copied, None)
            .into_iter()
            .map(|v| (v.rule_id, v.file))
            .collect::<Vec<_>>(),
        [("S05".into(), "src/c.rs".into())],
        "a retained snippet cannot also exempt a copy"
    );
    assert_eq!(
        lint(&repo, &base, &copied, None)
            .into_iter()
            .map(|v| (v.rule_id, v.file))
            .collect::<Vec<_>>(),
        [("S05".into(), "src/c.rs".into())],
        "one moved inventory entry cannot exempt two new occurrences"
    );
}

#[test]
fn normal_lint_refuses_to_retire_a_live_wait() {
    let repo = Repo::new();
    listed_delay(&repo);
    let base = repo.commit();
    repo.write(INV, "[]");
    let hidden = repo.commit();
    assert!(
        lint_diff(repo.path(), &base, &hidden, None)
            .is_err_and(|e| e.kind == "slop_inventory"),
        "removing an inventory row cannot hide a live wait in an unchanged source file"
    );
    repo.write("src/a.rs", "fn stays() {}\n");
    repo.write("src/b.rs", &format!("fn moved() {{ {LISTED_SLEEP}; }}\n"));
    assert!(
        lint_diff(repo.path(), &base, &repo.commit(), None)
            .is_err_and(|e| e.kind == "slop_inventory"),
        "removing an inventory row cannot hide a wait moved to another file"
    );
}

#[test]
fn s05_initial_inventory_is_checked_against_the_base_tree() {
    let repo = Repo::new();
    repo.write("src/a.rs", &format!("fn wait() {{ {LISTED_SLEEP}; }}\n"));
    let base = repo.commit();
    repo.write(
        INV,
        &json!([{"file":"src/a.rs","line":1,"snippet":LISTED_SLEEP,"class":"retry_backoff"}])
            .to_string(),
    );
    let head = repo.commit();
    assert!(
        lint_diff(repo.path(), &base, &head, None).is_ok_and(|found| found.is_empty()),
        "one-off inventory can list an existing wait on a repository's actual base"
    );
    repo.write("src/a.rs", &format!("fn wait() {{ {LISTED_SLEEP}; }}\nfn extra() {{ {LISTED_SLEEP}; }}\n"));
    repo.write(
        INV,
        &json!([
            {"file":"src/a.rs","line":1,"snippet":LISTED_SLEEP,"class":"retry_backoff"},
            {"file":"src/a.rs","line":2,"snippet":LISTED_SLEEP,"class":"retry_backoff"}
        ])
        .to_string(),
    );
    assert!(
        lint_diff(repo.path(), &base, &repo.commit(), None)
            .is_err_and(|e| e.kind == "slop_inventory"),
        "the initial inventory cannot seed a wait introduced by the candidate"
    );
}

#[test]
fn s05_stale_rows_do_not_exempt_new_waits() {
    let repo = Repo::new();
    listed_delay(&repo);
    repo.write("src/a.rs", "fn stays() {}\n");
    let base = repo.commit();
    repo.write("src/a.rs", &format!("fn new() {{ {LISTED_SLEEP}; }}\n"));
    assert!(
        ids(&lint(&repo, &base, &repo.commit(), None)).contains("S05"),
        "an inventory row whose snippet is absent at base grants no exemption"
    );
}

#[test]
fn s05_registered_wait_helper_exempt() {
    let repo = Repo::new();
    let sleep = "fn wait() { std::thread::sleep(std::time::Duration::ZERO); }\n";
    repo.write("src/base/proc.rs", sleep);
    repo.write("src/other/proc.rs", sleep);
    let head = repo.commit();
    let base = repo.git(&["commit-tree", &repo.git(&["mktree"])]);
    let found: Vec<_> = lint(&repo, &base, &head, None)
        .into_iter()
        .map(|v| v.file)
        .collect();
    assert_eq!(
        found,
        ["src/other/proc.rs"],
        "only the registered process wait helper is exempt"
    );
}

#[test]
fn s05_inventory_only_shrinks() {
    let repo = Repo::new();
    let old_sleep = "std::thread::sleep(std::time::Duration::ZERO)";
    let extra_sleep = "std::thread::sleep(delay())";
    repo.write(
        INV,
        &json!([
            {"file": "src/a.rs", "line": 1, "snippet": old_sleep, "class": "event_poll"},
            {"file": "src/b.rs", "line": 1, "snippet": old_sleep, "class": "retry_backoff"}
        ])
        .to_string(),
    );
    repo.write("src/a.rs", &format!("fn a() {{ {old_sleep}; }}\n"));
    repo.write("src/b.rs", &format!("fn b() {{ {old_sleep}; }}\n"));
    let base = repo.commit();
    repo.write("src/a.rs", "fn a() {}\n");
    repo.write("src/b.rs", &format!("\n\nfn b() {{ {old_sleep}; }}\n"));
    let head = repo.commit();
    let run = repo.cli(&["--ratchet", "--base", &base, "--head", &head]);
    assert!(
        run.status.success(),
        "ratchet accepts removal and a moved listed site: {run:?}"
    );
    let updated = fs::read_to_string(repo.path().join(INV)).unwrap();
    let rows: Value = serde_json::from_str(&updated).unwrap();
    assert_eq!(
        rows.as_array().unwrap().len(),
        1,
        "ratchet removes only the vanished site"
    );
    assert_eq!(
        rows[0]["file"], "src/b.rs",
        "ratchet keeps moved matching snippet"
    );
    repo.write(
        "src/b.rs",
        &format!("fn b() {{ {old_sleep}; {extra_sleep}; }}\n"),
    );
    let bad = repo.commit();
    let run = repo.cli(&["--ratchet", "--base", &base, "--head", &bad]);
    assert_eq!(
        run.status.code(),
        Some(1),
        "new site is a violation, even under ratchet"
    );
    assert_eq!(
        fs::read_to_string(repo.path().join(INV)).unwrap(),
        updated,
        "a rejected ratchet leaves the prior inventory byte-for-byte intact"
    );
}

#[test]
fn ratchet_refuses_a_retired_site_and_releases_its_lock() {
    let repo = Repo::new();
    let old_sleep = "std::thread::sleep(std::time::Duration::ZERO)";
    let old_code = format!("fn a() {{ {old_sleep}; }}\n");
    repo.write(
        INV,
        &json!([{"file": "src/a.rs", "line": 1, "snippet": old_sleep, "class": "event_poll"}])
            .to_string(),
    );
    repo.write("src/a.rs", &old_code);
    let base = repo.commit();
    repo.write("src/a.rs", "fn a() {}\n");
    let removed = repo.commit();
    assert!(
        repo.cli(&["--ratchet", "--base", &base, "--head", &removed])
            .status
            .success(),
        "retiring a wait must shrink the inventory"
    );
    let updated = fs::read_to_string(repo.path().join(INV)).unwrap();
    repo.write("src/a.rs", &old_code);
    let resurrected = repo.commit();
    let result = repo.cli(&["--ratchet", "--base", &base, "--head", &resurrected]);
    assert!(
        !result.status.success() && String::from_utf8_lossy(&result.stderr).contains("retired"),
        "the same old base cannot resurrect a retired inventory entry: {result:?}"
    );
    assert_eq!(fs::read_to_string(repo.path().join(INV)).unwrap(), updated);
    repo.write("src/a.rs", "fn a() {}\n");
    let removed = repo.commit();
    std::thread::scope(|scope| {
        let run = || repo.cli(&["--ratchet", "--base", &base, "--head", &removed]);
        let first = scope.spawn(run);
        let second = scope.spawn(run);
        for result in [first.join().unwrap(), second.join().unwrap()] {
            assert!(
                result.status.success(),
                "both retries must take and release the lock: {result:?}"
            );
        }
    });
    assert_eq!(fs::read_to_string(repo.path().join(INV)).unwrap(), updated);
}

#[test]
fn rule_path_exemption_respected() {
    let repo = Repo::new();
    let base = repo.commit();
    let line = "fn run() {} // new narrative\n";
    repo.write("src/fmt.rs", line);
    repo.write("tests/fixtures/slop/nested/fmt.rs", line);
    let found: Vec<_> = lint(&repo, &base, &repo.commit(), None)
        .into_iter()
        .map(|v| (v.rule_id, v.file))
        .collect();
    assert_eq!(
        found,
        vec![("S01".into(), "src/fmt.rs".into())],
        "the rule's fixture glob exempts only the fixtures"
    );
}

#[test]
fn every_rule_example_path_exists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let example = root.join("tests/fixtures/slop/examples.rs");
    assert!(
        example.is_file(),
        "canonical rule example fixture must ship"
    );
    let (repo, base, head) = all_rules_fixture();
    let found = lint(&repo, &base, &head, Some(&layers()));
    assert!(
        ids(&found).len() == 5
            && found
                .iter()
                .all(|v| !v.example.is_empty() && root.join(&v.example).is_file()),
        "all five rule findings must link to canonical examples on disk"
    );
    for name in ["pstack-map/slop-lint.toml", "slop/s05-inventory.json"] {
        let embedded = axiom::engine::FILES
            .iter()
            .find_map(|&(path, text)| (path == name).then_some(text));
        let disk = fs::read_to_string(root.join("engine").join(name)).unwrap();
        assert_eq!(embedded, Some(disk.as_str()), "engine install ships {name}");
    }
}

#[test]
fn for_worker_has_why_how_example() {
    let violation = Violation {
        file: "src/a.rs".into(),
        line: 42,
        rule_id: "S01".into(),
        why: "narration drifts".into(),
        how: "rename the function".into(),
        example: "tests/fixtures/slop/examples.rs".into(),
        kind: "slop",
    };
    assert_eq!(violation.for_worker(),
        "[RULE S01] at src/a.rs:42\nWHY: narration drifts\nHOW TO FIX: rename the function\nEXAMPLE: tests/fixtures/slop/examples.rs\n",
        "worker text is exactly the four ruled lines");
}

#[test]
fn cli_reports_violations_and_propagates_git_failure() {
    let repo = Repo::new();
    let (base, head) = repo.diff("src/a.rs", "", "// added narrative\n");
    let run = repo.cli(&["--base", &base, "--head", &head]);
    assert_eq!(
        run.status.code(),
        Some(1),
        "real lint entry must fail for a violation: {run:?}"
    );
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("[RULE S01] at src/a.rs:1"),
        "real lint entry prints the worker finding"
    );
    let run = repo.cli(&["--base", "--help", "--head", &head]);
    assert_eq!(
        run.status.code(),
        Some(2),
        "an invalid revision is a CLI error"
    );
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("git"),
        "CLI must show git failure"
    );
}

#[test]
fn cli_uses_baseline_when_no_record_exists() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod a; pub mod b;");
    repo.write("src/b.rs", "pub fn run() {}");
    repo.write(
        "engine/arch/baseline.json",
        &json!({"layers": layers()}).to_string(),
    );
    let (base, head) = repo.diff("src/a.rs", "", "fn a() { crate::b::run(); }\n");
    let run = repo.cli(&["--base", &base, "--head", &head]);
    assert_eq!(
        run.status.code(),
        Some(1),
        "baseline layers must trigger the uphill edge"
    );
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("[RULE S03]"),
        "CLI emits S03"
    );
}

#[test]
fn a_two_thousand_line_diff_takes_under_one_second() {
    let repo = Repo::new();
    let source: String = (0..2_000)
        .map(|line| format!("fn symbol_{line}() {{}}\n"))
        .collect();
    let (base, head) = repo.diff("src/a.rs", "", &source);
    let start = Instant::now();
    let violations = lint(&repo, &base, &head, None);
    assert!(
        ids(&violations).contains("S02"),
        "timed lint must evaluate the added Rust file"
    );
    assert!(
        start.elapsed().as_secs_f64() < 1.0,
        "2,000-line lint exceeded one second: {:?}",
        start.elapsed()
    );
}
