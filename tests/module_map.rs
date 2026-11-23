#[path = "common/arena.rs"]
mod arena_fixture;

use axiom::orch::{
    lint_map, module_context, parse_map, run, MAX_CONTEXT_BYTES,
};
use std::path::Path;

#[test]
fn scaffold_kind_parses_and_dependents_start_together() {
    let text = section("foundation", "src/base/", "none", "KIND scaffold", "echo ok")
        + &section("feature", "src/feature/", "foundation", "", "echo ok");
    let map = axiom::orch::parse_map(&text).unwrap();
    assert_eq!(
        map.module_kind("foundation"), Some("scaffold"),
        "the parsed map must expose scaffold KIND for an arbitrary id before registration"
    );
    assert_eq!(map.module_kind("feature"), None);
    assert_eq!(map.module_kind("missing"), None);
    assert_eq!(map.modules[1].depends, ["foundation"]);
}

fn section(id: &str, paths: &str, deps: &str, extra: &str, command: &str) -> String {
    format!("## {id}\nPURPOSE purpose\nPATHS {paths}\nDEPENDS {deps}\nCONTRACT contract\nACCEPT test, `{command}`\n{extra}\n")
}
fn call(p: &Path, args: &[&str], json: bool) -> axiom::orch::Output {
    run(
        p,
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        json,
        false,
    )
}
fn init(p: &Path) {
    assert_eq!(call(p, &["init"], false).exit_code, 0);
    std::fs::create_dir_all(p.join("astra")).unwrap();
}
fn write(p: &Path, name: &str, text: &str) {
    std::fs::write(p.join(name), text).unwrap();
}

#[test]
fn surface_and_architecture_requirements_name_each_gap() {
    let map = section("lib", "src/lib.rs", "none", "SERVES A01", "cargo test") + &section("ui", "src/desktop/", "lib", "SERVES A02", "cargo test");
    let plan = "### A01 storage\n### A02 Improve performance of panels\n";
    let problems = lint_map(&map, Some(plan), None);
    for kind in ["depends_reason", "contract_usage", "shared_api_doc", "verify_live", "verify_perf", "accept_path", "alternatives"] {
        assert!(problems.iter().any(|p| p.kind == kind), "map lint must name the missing {kind} obligation: {problems:?}");
    }
}

#[test]
fn check_plan_markdown_port() {
    let map = section("lib", "src/lib.rs", "none", "", "cargo test");
    let issues = |extra: &str| lint_map(&map, Some(&format!("# Demo\n## Close the program\nClose.\n## Appendix Prototype evidence\nRecorded.\n{extra}")), None).into_iter().filter(|p| p.kind == "plan_prose").map(|p| p.message).collect::<Vec<_>>();
    let heading = "\"## Example only\" after Close the program is not an appendix";
    assert!(issues("## Example only\n").iter().any(|m| m.contains(heading)), "outside headings must be rejected by the Rust check-plan port");
    for indent in ["", " ", "  ", "   "] { assert!(issues(&format!("{indent}```markdown\n## Example only\n{indent}```\n")).is_empty()); }
    for (open, inside, close) in [("```markdown", "", "````"), ("````markdown", "```markdown", "````"), ("~~~markdown `info`", "", " ~~~"), ("````markdown", "~~~", "````"), ("````markdown", "```", "````"), ("````markdown", "``` info", "````")] { assert!(issues(&format!("{open}\n{inside}\n## Example only\n{close}\n")).is_empty()); }
    for suffix in ["  ", "\t"] { assert!(issues(&format!("```markdown\n## Example only\n```{suffix}\n## Example only\n")).iter().any(|m| m.contains(heading))); }
    for example in ["```markdown\nThis prose has a mid-sentence colon: inside code\n```\nThis prose has a mid-sentence colon: bad.", "Use ``echo `x`: y``. Bad: prose.", "Use ``unclosed: bad` here."] { assert!(issues(example).iter().any(|p| p.contains("mid-sentence colon"))); }
    assert!(issues("```markdown `invalid`\n## Example only\n```\n").iter().any(|m| m.contains(heading)));
    for count in [2,3,4] { let d = "`".repeat(count); assert!(issues(&format!("Use {d}echo `x`: “quoted” — example{d}.")).is_empty()); }
}

#[test]
fn all_problems_in_one_refusal_without_writes() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    init(p);
    let map = format!(
        "{}{}{}OUT OF SCOPE X reason\n",
        section(
            "a",
            "missing/",
            "b absent",
            "NEW_PATHS outside\nSHARED_OWNER ghost\nSERVES Z",
            "export X=1"
        ),
        section("b", "missing/file", "a", "", "ok && set X=1"),
        "## bad\nPATHS other\nDEPENDS none\n"
    );
    write(p, "modules.md", &map);
    write(p, "astra/plan-final.md", "### P Plan\n### Q Other\n");
    let before = std::fs::read_dir(p).unwrap().count();
    let o = call(p, &["map", "--repo", p.to_str().unwrap()], false);
    assert_eq!(o.exit_code, 1, "{}", o.stderr);
    assert!(o.stdout.is_empty());
    assert_eq!(before, std::fs::read_dir(p).unwrap().count());
    for kind in [
        "parse",
        "paths_unmatched",
        "new_paths",
        "depends_unknown",
        "depends_order",
        "depends_cycle",
        "paths_overlap",
        "shared_owner",
        "accept_env",
        "plan",
    ] {
        assert!(
            o.stderr.contains(&format!("{kind}:")),
            "missing {kind}: {}",
            o.stderr
        );
    }
    assert!(o.stderr.contains("a -> b -> a"));
    assert!(o.stderr.contains("plan item P"));
    assert!(o.stderr.contains("plan item Q"));
}

#[test]
fn valid_new_shared_and_environment() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    init(p);
    let map = format!(
        "{}{}",
        section(
            "a",
            "src/",
            "none",
            "NEW_PATHS src/",
            "cargo test --test set_x"
        ),
        section(
            "b",
            "src/thing",
            "a",
            "NEW_PATHS src/thing\nSHARED_OWNER a",
            "cargo test"
        )
    );
    assert!(parse_map(&map).is_ok());
    assert!(
        lint_map(&map, Some(""), Some(p)).is_empty(),
        "{:?}",
        lint_map(&map, Some(""), Some(p))
    );
    write(p, "modules.md", &map);
    write(p, "astra/plan-final.md", "");
    axiom::cli::compose::compose();
    close_map(p, "map", "claude-fable-5-2", "opus");
    let json = call(p, &["map"], true);
    let json: serde_json::Value = serde_json::from_str(&json.stdout).unwrap();
    for m in json["modules"].as_array().unwrap() {
        assert!(m.get("new_paths").is_none());
        assert!(m.get("shared_owner").is_none());
    }
    let o = call(p, &["map"], false);
    assert_eq!(o.exit_code, 0, "{}", o.stderr);
    assert!(o.stderr.contains("paths not checked: pass --repo <dir>"));
    assert_eq!(
        call(p, &["map", "--repo", p.to_str().unwrap()], false).exit_code,
        0
    );
    for command in [
        "set X=1",
        "export X=1",
        "echo hi && SET X=1",
        "echo %VAR%",
        "(export X=1",
    ] {
        let m = section("x", "x", "none", "", command);
        assert!(
            lint_map(&m, None, None)
                .iter()
                .any(|p| p.kind == "accept_env"),
            "{command}"
        );
    }
    for command in [
        "cargo test --test set_x",
        "echo set X=1",
        "echo export X=1",
        "echo 100% done 50%",
    ] {
        assert!(
            !lint_map(&section("x", "x", "none", "", command), None, None)
                .iter()
                .any(|p| p.kind == "accept_env")
        );
    }
}

#[test]
fn lint_checks_real_repo_paths_and_new_path_coverage() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    std::fs::create_dir_all(p.join("src")).unwrap();
    std::fs::create_dir_all(p.join("sub")).unwrap();
    write(p, "src/x.rs", "");
    write(p, "sub/f", "");
    let map = section(
        "a",
        r"src/x.rs src/ src/*.rs .\sub\f ./sub/f missing/",
        "none",
        "NEW_PATHS missing/child",
        "test",
    );
    let unmatched: Vec<_> = lint_map(&map, None, Some(p))
        .into_iter()
        .filter(|problem| problem.kind == "paths_unmatched")
        .map(|problem| problem.message)
        .collect();
    assert_eq!(
        unmatched,
        [
            "PATHS src/*.rs does not exist",
            "PATHS missing/ does not exist"
        ]
    );
}

#[test]
fn lint_reports_each_cycle_and_overlap_despite_third_party_owner() {
    let map = format!(
        "{}{}{}",
        section("a", "shared/", "a b c", "SHARED_OWNER c", "test"),
        section("b", "shared/file", "a", "", "test"),
        section("c", "shared/", "a", "SHARED_OWNER c", "test")
    );
    let problems = lint_map(&map, None, None);
    let cycles: Vec<_> = problems
        .iter()
        .filter(|p| p.kind == "depends_cycle")
        .map(|p| p.message.as_str())
        .collect();
    assert_eq!(cycles, ["a -> a", "a -> b -> a", "a -> c -> a"]);
    let overlaps: Vec<_> = problems
        .iter()
        .filter(|p| p.kind == "paths_overlap")
        .map(|p| (p.module.as_deref(), p.message.as_str()))
        .collect();
    assert_eq!(overlaps, [(Some("b"), "PATHS overlap module a")]);
}

#[test]
fn outside_paths_are_unmatched_and_do_not_exist_in_context() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    write(root, "outside", "");
    write(&repo, "inside", "");
    init(&repo);
    let absolute = root.join("outside").to_string_lossy().replace('\\', "/");
    let paths = format!("inside ../outside sub/../../outside {absolute}");
    let map = section("a", &paths, "none", "", "test");
    write(&repo, "modules.md", &map);
    let problems = lint_map(&map, None, Some(&repo));
    let unmatched: Vec<_> = problems
        .iter()
        .filter(|p| p.kind == "paths_unmatched")
        .map(|p| p.message.clone())
        .collect();
    assert_eq!(
        unmatched,
        [
            "PATHS ../outside does not exist".to_string(),
            "PATHS sub/../../outside does not exist".to_string(),
            format!("PATHS {absolute} does not exist")
        ]
    );
    let context = module_context(&repo, "a", &repo).unwrap();
    assert_eq!(
        context.paths.iter().map(|p| p.exists).collect::<Vec<_>>(),
        [true, false, false, false]
    );
}

#[test]
fn context_carries_the_plans_restated_wish_goal() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    init(p);
    write(
        p,
        "modules.md",
        &section("a", "src/", "none", "SERVES X", "cargo test"),
    );
    write(p, "astra/plan-final.md", "### X Search\nAdd a search filter.\n");
    let goal = "Let users find saved work.";
    write(
        p,
        "astra/plan.json",
        &serde_json::json!({"restated_goal": goal}).to_string(),
    );
    let args = ["module-context", "a", "--repo", p.to_str().unwrap()];
    let json = call(p, &args, true);
    assert_eq!(json.exit_code, 0, "{}", json.stderr);
    let object: serde_json::Value = serde_json::from_str(&json.stdout).unwrap();
    assert_eq!(
        object["restated_goal"], goal,
        "module context must provide the approved restatement beside the unit plan"
    );
    let plain = call(p, &args, false);
    assert!(plain.stdout.lines().any(|line| line == format!("RESTATED_GOAL {goal}")));
}

#[test]
fn context_budget_marks_exact_cut_sources_and_keeps_headers() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    init(p);
    std::fs::create_dir_all(p.join("src")).unwrap();
    let map = section(
        "a",
        "src/",
        "none",
        "NEW_PATHS src/new\nSERVES X",
        "cargo test",
    );
    write(p, "modules.md", &map);
    let args = ["module-context", "a", "--repo", p.to_str().unwrap()];
    let read_context = || {
        let output = call(p, &args, true);
        assert_eq!(output.exit_code, 0, "{}", output.stderr);
        assert!(output.stdout.len() <= MAX_CONTEXT_BYTES);
        let v: serde_json::Value = serde_json::from_str(&output.stdout).unwrap();
        assert_eq!(v["module"], "a");
        assert_eq!(v["purpose"], "purpose");
        assert_eq!(
            v["paths"],
            serde_json::json!([{"path":"src/", "exists":true}])
        );
        assert_eq!(v["depends"], serde_json::json!([]));
        assert_eq!(v["accept_file"], "test");
        assert_eq!(v["accept_command"], "cargo test");
        assert_eq!(v["new_paths"], serde_json::json!(["src/new"]));
        assert_eq!(v["shared_owner"], serde_json::Value::Null);
        assert_eq!(v["serves"], serde_json::json!(["X"]));
        v
    };
    let expected = |sections: &[(&str, &str)]| {
        serde_json::Value::Array(sections.iter().map(|(section, source)| {
            let path = source.split('/').fold(p.to_path_buf(), |path, part| path.join(part));
            serde_json::json!({
                "section": section,
                "source": path.display().to_string(),
                "sha256": axiom::seams::sha256_hex(&std::fs::read(&path).unwrap()),
            })
        }).collect())
    };

    write(
        p,
        "astra/plan-final.md",
        &format!("### X Long\n{}\n", "long ".repeat(5000)),
    );
    write(p, "decisions.md", "- short decision\n");
    let v = read_context();
    assert_eq!(
        v["incomplete"],
        expected(&[("plan", "astra/plan-final.md")]),
        "an over-budget plan must reference the complete source by SHA-256"
    );
    assert!(v["plan"].as_array().unwrap().is_empty());
    assert_eq!(v["decisions"].as_array().unwrap().len(), 1);

    write(p, "astra/plan-final.md", "### X Short\nshort\n");
    write(
        p,
        "decisions.md",
        &format!("- {}\n", "decision ".repeat(3000)),
    );
    let v = read_context();
    assert_eq!(
        v["incomplete"],
        expected(&[("decisions", "decisions.md")]),
        "over-budget decisions must reference the complete source by SHA-256"
    );
    assert_eq!(v["plan"].as_array().unwrap().len(), 1);

    let mut rows = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
    for i in 0..50 {
        rows.push_str(&format!(
            "unit-{i:04}-{}\ta\tpending\t\t\t\t\n",
            "x".repeat(45)
        ));
    }
    write(p, "units.tsv", &rows);
    write(
        p,
        "astra/plan-final.md",
        &format!("### X Long\n{}\n", "long ".repeat(5000)),
    );
    write(
        p,
        "decisions.md",
        &format!(
            "{}",
            "- a decision with enough detail to consume space\n".repeat(1000)
        ),
    );
    let v = read_context();
    assert_eq!(
        v["incomplete"],
        expected(&[
            ("plan", "astra/plan-final.md"),
            ("decisions", "decisions.md")
        ])
    );
    assert_eq!(v["units"].as_array().unwrap().len(), 50);
    assert!(v["decisions"].as_array().unwrap().len() < 1000);
}

#[test]
fn context_selection_bounds_and_missing() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    init(p);
    // Checkout may already use CRLF; normalize before constructing CRLF inputs.
    let crlf = |text: &str| text.replace("\r\n", "\n").replace('\n', "\r\n");
    let map = crlf(include_str!("fixtures/module_map/modules.md"));
    let plan = crlf(include_str!("fixtures/module_map/plan.md"));
    let decisions = crlf(include_str!("fixtures/module_map/decisions.md"));
    write(p, "modules.md", &map);
    write(p, "astra/plan-final.md", &plan);
    write(p, "decisions.md", &decisions);
    let args = ["module-context", "a", "--repo", p.to_str().unwrap()];
    for json in [false, true] {
        let o = call(p, &args, json);
        assert_eq!(o.exit_code, 0, "{}", o.stderr);
        assert!(o.stdout.contains("alpha contract 中文"));
        assert!(o.stdout.contains("global decision"));
        assert!(!o.stdout.contains("beta secret"));
        assert!(!o.stdout.contains("Beta"));
        assert!(!o.stdout.contains("ab secret"));
        assert!(!o.stdout.contains("src/c/file"));
        assert!(!o.stdout.contains('\r'));
        if json {
            let v: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
            assert_eq!(v["units"].as_array().unwrap().len(), 0);
        }
    }
    let trailing = call(
        p,
        &[
            "module-context",
            "a",
            "--repo",
            p.to_str().unwrap(),
            "--json",
        ],
        false,
    );
    assert!(serde_json::from_str::<serde_json::Value>(&trailing.stdout).is_ok());
    assert!(trailing.stdout.len() <= MAX_CONTEXT_BYTES);
    let long = map.replace(
        "  alpha contract 中文",
        &format!("  {}", "中文".repeat(12000)),
    );
    write(p, "modules.md", &long);
    for json in [false, true] {
        let o = call(p, &args, json);
        assert_eq!(o.exit_code, 0, "{}", o.stderr);
        assert!(o.stdout.len() <= MAX_CONTEXT_BYTES, "{}", o.stdout.len());
        assert!(o.stdout.contains("modules.md"));
        assert!(o.stdout.to_lowercase().contains("incomplete"));
    }
    write(p, "modules.md", &map);
    std::fs::remove_file(p.join("astra/plan-final.md")).unwrap();
    std::fs::remove_file(p.join("decisions.md")).unwrap();
    let c = module_context(p, "a", p).unwrap();
    assert_eq!(c.missing.len(), 2);
    assert!(c.missing.iter().any(|s| s.ends_with("plan-final.md")));
    assert!(c.missing.iter().any(|s| s.ends_with("decisions.md")));
    let o = call(
        p,
        &["module-context", "unknown", "--repo", p.to_str().unwrap()],
        false,
    );
    assert_eq!(o.exit_code, 2);
    assert!(o.stderr.contains("modules.md"));
    axiom::cli::compose::compose();
    let map_result = call(p, &["map"], false);
    assert!(map_result.stderr.contains("arena_required"), "{map_result:?}");
    std::fs::write(p.join("astra/plan-final.md"), [0xff]).unwrap();
    let o = call(p, &["map"], false);
    assert_eq!(o.exit_code, 1);
    assert!(o.stderr.contains("plan-final.md"));
}

#[test]
fn context_units_and_entry_boundaries() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    init(p);
    write(
        p,
        "modules.md",
        include_str!("fixtures/module_map/modules.md"),
    );
    write(p, "astra/plan-final.md", "### X Unrelated\nsrc/ab/file\n### Y Related\nsrc/a/file\n## Coverage\n### Z Hidden\nsrc/a/file\n");
    write(p, "decisions.md", "- general choice\n  - src/ab/file secret continuation\n- src/a/file selected\n1. ab secret\nplain global\n");
    write(p, "units.tsv", "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu-a\ta\tpending\t\t\t\t\nu-ab\tab\tpending\t\t\t\t\n");
    let c = module_context(p, "a", p).unwrap();
    assert_eq!(c.units.len(), 1);
    assert_eq!(c.units[0].unit, "u-a");
    assert_eq!(c.units[0].state, "pending");
    assert_eq!(c.units[0].next, "blocked");
    assert_eq!(
        c.plan.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
        ["Y"]
    );
    assert_eq!(c.decisions, ["- src/a/file selected", "plain global"]);
    std::fs::remove_file(p.join("modules.md")).unwrap();
    let o = call(
        p,
        &["module-context", "a", "--repo", p.to_str().unwrap()],
        false,
    );
    assert_eq!(o.exit_code, 1);
    assert!(o.stderr.contains("modules.md"));
    let o = call(
        p,
        &[
            "module-context",
            "a",
            "--repo",
            p.join("absent").to_str().unwrap(),
        ],
        false,
    );
    assert_eq!(o.exit_code, 1);
    assert!(o.stderr.contains("--repo"));
}

#[test]
fn long_header_that_fits_is_not_charged_for_unused_markers() {
    let t = tempfile::Builder::new()
        .prefix(&"d".repeat(110))
        .tempdir()
        .unwrap();
    let p = t.path();
    init(p);
    let write_purpose = |purpose: &str| {
        write(
            p,
            "modules.md",
            &section("m", "p", "none", "", "test")
                .replace("PURPOSE purpose", &format!("PURPOSE {purpose}")),
        );
    };
    write_purpose("x");
    let short = module_context(p, "m", p).unwrap();
    let overhead = serde_json::to_string_pretty(&short).unwrap().len() + 1 - short.purpose.len();
    let purpose = "x".repeat(MAX_CONTEXT_BYTES - overhead);
    write_purpose(&purpose);
    let c = module_context(p, "m", p).unwrap();
    assert_eq!(c.purpose, purpose);
    assert!(c.incomplete.is_empty());
    assert_eq!(
        serde_json::to_string_pretty(&c).unwrap().len() + 1,
        MAX_CONTEXT_BYTES
    );

    write_purpose(&format!("{purpose}x"));
    let error = module_context(p, "m", p).unwrap_err();
    assert!(error.message.contains("exceeds byte limit"), "{error:?}");
}

#[test]
fn command_list_keeps_legacy_prefix_and_documents_new_options() {
    let t = tempfile::tempdir().unwrap();
    let output = call(t.path(), &["help"], false);
    assert!(output
        .stderr
        .starts_with("error: unknown command help; commands: init, map, status,"));
    assert!(output.stderr.contains("map [--repo <dir>]"));
    assert!(output
        .stderr
        .contains("module-context <module> --repo <dir>"));
}

#[test]
fn directory_without_slash_is_a_plan_match_but_not_a_decision_path_tag() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    init(p);
    let map = format!(
        "{}{}",
        section("alpha", "src/a/", "none", "", "test"),
        section("beta", "src/b/", "none", "", "test")
    );
    write(p, "modules.md", &map);
    write(
        p,
        "astra/plan-final.md",
        "### X Selected\nsrc/a\n### Y Other\nsrc/ab\n",
    );
    write(p, "decisions.md", "- src/a\n- src/a/file\n");
    let alpha = module_context(p, "alpha", p).unwrap();
    assert_eq!(
        alpha.plan.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        ["X"]
    );
    let beta = module_context(p, "beta", p).unwrap();
    assert_eq!(beta.decisions, ["- src/a"]);
}

#[test]
fn windows_refuses_posix_env_prefix_on_accept_and_full_test() {
    use axiom::orch::{lint_map_for_os, posix_env_prefix};
    let prefixed = "CARGO_HOME=x CARGO_INCREMENTAL=0 cargo test --offline --locked";
    let plain = "cargo test --offline --locked";
    let map = |accept: &str, full: &str| {
        format!("{}FULL TEST `{full}`\n", section("a", "src/", "none", "", accept))
    };
    let problems = |text: &str, windows: bool| {
        lint_map_for_os(text, None, None, windows)
            .into_iter()
            .map(|p| (p.kind, p.message))
            .collect::<Vec<_>>()
    };
    let wish_env = |found: &[(String, String)], kind: &str| {
        found
            .iter()
            .any(|(k, m)| k == kind && m.contains("CARGO_HOME=x") && m.contains("wish environment"))
    };
    let found = problems(&map(prefixed, plain), true);
    assert!(wish_env(&found, "accept_env"), "{found:?}");
    let found = problems(&map(&format!("{plain} && {prefixed}"), plain), true);
    assert!(wish_env(&found, "accept_env"), "{found:?}");
    let found = problems(&map(plain, prefixed), true);
    assert!(wish_env(&found, "full_test_env"), "{found:?}");
    for (accept, full) in [
        (plain, plain),
        ("cargo test -- --test-threads=1", "python -m pytest -k a=b"),
        ("\"C:/tools/python.exe\" -m unittest test_x", plain),
    ] {
        let found = problems(&map(accept, full), true);
        assert!(found.is_empty(), "{accept} / {full}: {found:?}");
    }
    // cmd takes separators inside double quotes literally: quoted text opens no segment.
    for quoted in [
        r#"curl -f "http://127.0.0.1:8000/h?a=1&b=2""#,
        r#"python -c "import json; d=json.load(open('x'))""#,
        r#"go test -run "A|B=1""#,
        r#"npm test -- --grep "a&b=c""#,
    ] {
        assert_eq!(posix_env_prefix(quoted), None, "{quoted}");
        let found = problems(&map(quoted, quoted), true);
        assert!(
            !found.iter().any(|(k, _)| k == "accept_env" || k == "full_test_env"),
            "{quoted}: {found:?}"
        );
    }
    // A quote closes; a segment after it still opens with the assignment.
    assert_eq!(
        posix_env_prefix(r#""C:/my tools/python.exe" -V && CARGO_HOME=x cargo test"#).as_deref(),
        Some("CARGO_HOME=x")
    );
    assert_eq!(
        posix_env_prefix(r#"RUSTFLAGS="-D warnings" cargo test"#).as_deref(),
        Some(r#"RUSTFLAGS="-D warnings""#)
    );
    let posix = problems(&map(prefixed, prefixed), false);
    assert_eq!(posix.iter().filter(|(k, _)| k == "accept_shell").count(), 2);
    assert_eq!(posix_env_prefix(prefixed).as_deref(), Some("CARGO_HOME=x"));
    assert_eq!(posix_env_prefix(plain), None);
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    init(p);
    write(p, "modules.md", &map(prefixed, plain));
    let o = call(p, &["map"], false);
    assert_eq!(o.exit_code, 1, "{}", o.stdout);
    assert!(o.stderr.contains("accept_shell:") && o.stderr.contains("wish environment"), "{}", o.stderr);
    write(p, "modules.md", &map(plain, plain));
    axiom::cli::compose::compose();
    write(p, "astra/plan-final.md", "# Environment plan\n");
    close_map(p, "map", "claude-fable-5-2", "opus");
    assert_eq!(call(p, &["map"], false).exit_code, 0);
}

#[test]
fn desktop_module_without_surface_accept_refused() {
    let fixture = |surface: &str, driver: &str, accept: &str| {
        format!("## engine\nPURPOSE test\nKIND investigation\nPATHS src/main.rs\nDEPENDS none\nCONTRACT shape\nSURFACE {surface}\n{driver}ACCEPT src/main.rs `{accept}`\n")
    };
    for surface in ["desktop", "cli"] {
        for driver in ["", "SURFACE_ACCEPT cargo test --test driver\n"] {
            let text = fixture(surface, driver, "cargo test --test unit");
            let issues = axiom::orch::lint_map(&text, None, None);
            assert!(issues.iter().any(|issue| issue.kind == "surface_accept_required"),
                "{surface} must execute its declared driver: {issues:?}");
        }
    }
    let text = fixture("desktop", "SURFACE_ACCEPT cargo test --test driver\n",
        "cargo test --test unit && cargo test --test driver");
    assert!(axiom::orch::lint_map(&text, None, None).is_empty(), "matching driver step is accepted");
    let parsed = axiom::orch::parse_map(&text).unwrap();
    assert_eq!(parsed.modules[0].surface.unwrap().as_str(), "desktop");
    assert_eq!(parsed.modules[0].surface_accept.as_ref().unwrap().argv,
        ["cargo", "test", "--test", "driver"]);
}

#[test]
fn surface_map_without_harness_requires_generation_module() {
    axiom::cli::compose::compose();
    let repo = tempfile::tempdir().unwrap();
    std::fs::create_dir(repo.path().join("src")).unwrap();
    std::fs::write(repo.path().join("src/main.rs"), "fn main() {}").unwrap();
    let text = "## engine\nPURPOSE test\nPATHS src/main.rs\nDEPENDS none\nCONTRACT shape\nSURFACE cli\nSURFACE_ACCEPT cargo test --test driver\nACCEPT src/main.rs `cargo test --test driver`\n";
    let lint = |text| axiom::orch::lint_map(text, None, Some(repo.path()));
    let issues = lint(text);
    let offer = issues.iter().find(|issue| issue.kind == "verify_generation_module_missing")
        .unwrap_or_else(|| panic!("surface change must get the generate-and-prove module: {issues:?}"));
    assert!(offer.message.contains("axiom orch setup prove --repo ."), "{offer:?}");
    let amended = format!("{text}{}", offer.message);
    assert!(lint(&amended).is_empty(), "adding the offered module satisfies the gate: {:?}", lint(&amended));
    let investigation = text.replace("PURPOSE", "KIND investigation\nPURPOSE");
    assert!(lint(&investigation).is_empty(), "investigation remains exempt");
}

fn close_map(store: &Path, id: &str, first: &str, second: &str) {
    let merged = section("a", "src/a.rs", "none", "", "echo ok");
    let split = merged.clone() + &section("b", "src/b.rs", "a", "", "echo ok");
    let closed = arena_fixture::closed_arena(store, "map", id, "map",
        &[(first, &merged), (second, &split)], &[]);
    assert!(closed.status.success(), "{}", String::from_utf8_lossy(&closed.stderr));
}

#[test]
fn final_map_without_two_candidates_refused() {
    axiom::cli::compose::compose();
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path();
    init(store);
    let text = section("a", "src/a.rs", "none", "", "echo ok")
        + &section("b", "src/b.rs", "a", "", "echo ok");
    write(store, "modules.md", &text);
    write(store, "astra/plan-final.md", "# Candidate plan\n");
    let check = |kind| {
        let out = call(store, &["map"], false);
        assert!(out.exit_code != 0 && out.stderr.contains(kind), "expected {kind}: {out:?}");
    };
    check("arena_required");
    write(store, "arms.json", r#"{"candidates":[{},{}],"synthesis":"claimed"}"#);
    check("arena_required");
    close_map(store, "map", "claude-fable-5-2", "opus");
    assert_eq!(call(store, &["map"], false).exit_code, 0);
    assert_eq!(call(store, &["map"], false).exit_code, 0);
    let log = std::fs::read_to_string(store.join("decisions.tsv")).unwrap();
    assert_eq!(log.matches("arena/map/closed.json").count(), 1, "{log}");
    write(store, "astra/plan-final.md", "# Revised plan\n");
    check("arena_stale");
}

#[test]
fn single_file_wish_exemption_recorded() {
    axiom::cli::compose::compose();
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path();
    init(store);
    write(store, "modules.md", &section("a", "src/a.rs", "none", "", "echo ok"));
    for _ in 0..2 {
        assert_eq!(call(store, &["map"], false).exit_code, 0);
    }
    let log = std::fs::read_to_string(store.join("decisions.tsv"))
        .expect("single-file exemption must be recorded in decisions.tsv");
    assert_eq!(log.matches("architect exemption: single change src/a.rs").count(), 1);
    write(store, "modules.md", &section("a", "src/a.rs src/b.rs", "none", "", "echo ok"));
    let out = call(store, &["map"], false);
    assert!(out.exit_code != 0 && out.stderr.contains("arena_required"), "{out:?}");
}

fn typed_map(store: &Path, repo: &Path, ticket: &str, text: &str) -> axiom::base::Res<()> {
    use axiom::orch::events::append_event;
    use serde_json::json;
    let row = json!({"id":ticket,"role":"core","unit":null,"repo":repo,
        "answer":{"decision":"two-module map","reason":"fixture mapping","action":"map","content":text}});
    append_event(store, "core_decision_pending", None, None, json!({"id":ticket,"phase":"map"})).unwrap();
    append_event(store, "supervisor_decision", None, None,
        json!({"id":ticket,"role":"core","status":"STARTED"})).unwrap();
    append_event(store, "supervisor_decision", None, None,
        json!({"id":ticket,"role":"core","status":"RESULT","detail":{"row":row}})).unwrap();
    axiom::orch::decide::decide(store, &row)
}

#[test]
fn supervised_typed_map_uses_the_active_map_arena() {
    axiom::cli::compose::compose();
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("store");
    let repo = temp.path().join("repo");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/a.rs"), "").unwrap();
    std::fs::write(repo.join("src/b.rs"), "").unwrap();
    init(&store);
    write(&store, "astra/plan-final.md", "# Candidate plan\n");
    let text = section("a", "src/a.rs", "none", "", "echo ok")
        + &section("b", "src/b.rs", "a", "", "echo ok");
    let refused = typed_map(&store, &repo, "map/first", &text);
    assert!(refused.as_ref().is_err_and(|error| error.kind == "arena_required"),
        "a multi-module supervised map without an arena must be refused by name: {refused:?}");
    assert!(!store.join("modules.md").exists());
    close_map(&store, "map", "claude-fable-5-2", "opus");
    let accepted = typed_map(&store, &repo, "map/second", &text);
    assert!(accepted.is_ok(), "the closed, current map arena must admit the supervised map: {accepted:?}");
    assert_eq!(std::fs::read_to_string(store.join("modules.md")).unwrap(), text);
}
