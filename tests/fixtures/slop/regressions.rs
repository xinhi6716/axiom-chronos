use super::{ids, lint, Repo, INV, LISTED_SLEEP};
use axiom::slop::{edges, lint_diff};
use serde_json::{json, Value};
use std::fs;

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
fn s02_allows_edits_and_shrinkage_above_800_lines() {
    let repo = Repo::new();
    repo.write("src/a.rs", &format!("{}fn old() {{}}\n", "\n".repeat(802)));
    let base = repo.commit();
    for blank_lines in [802, 801] {
        repo.write(
            "src/a.rs",
            &format!("{}fn new() {{}}\n", "\n".repeat(blank_lines)),
        );
        assert!(
            !ids(&lint(&repo, &base, &repo.commit(), None)).contains("S02"),
            "same-size edits and partial shrinkage do not trigger S02 ({blank_lines})"
        );
    }
    let before_rename = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["mv", "src/a.rs", "src/renamed file.rs"]);
    assert!(
        lint(&repo, &before_rename, &repo.commit(), None).is_empty(),
        "renaming an unchanged oversized file does not trigger S02"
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
fn s04_checks_nested_conditional_ignores() {
    let repo = Repo::new();
    let ignored = concat!(
        "#[test]\n#[cfg_attr(unix, cfg_attr(debug_assertions, ignore = \"manual\"))]\n",
        "#[cfg_attr(windows, ignore = \"manual\")]\n",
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
            "version = 1\n[[ignore]]\nfile = \"tests/example.rs\"\ntest = \"checked\"\n",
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

    let renamed_repo = Repo::new();
    listed_delay(&renamed_repo);
    let base = renamed_repo.commit();
    renamed_repo.git(&["mv", "src/a.rs", "src/renamed file.rs"]);
    let head = renamed_repo.commit();
    let args = ["--ratchet", "--base", &base, "--head", &head];
    let run = renamed_repo.cli(&args);
    assert!(run.status.success(), "pure renames can be ratcheted: {run:?}");
    let renamed: Value =
        serde_json::from_str(&fs::read_to_string(renamed_repo.path().join(INV)).unwrap()).unwrap();
    assert_eq!(
        renamed,
        json!([{"file":"src/renamed file.rs","line":2,"snippet":LISTED_SLEEP,"class":"retry_backoff"}]),
        "ratchet follows a Git rename even when it has no added lines"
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
