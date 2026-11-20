use axiom::prose::{against_digest, lint, Hit, Profile};
use std::{fs, process::Command};

const UNSLOP: &str = include_str!("fixtures/prose/unslop.tsv");

fn expect(hits: Vec<Hit>, rule: &str) {
    assert!(
        hits.iter().any(|hit| hit.rule == rule),
        "expected {rule}; got {:?}",
        hits.iter()
            .map(|hit| (&hit.rule, hit.line, &hit.excerpt))
            .collect::<Vec<_>>()
    );
}

fn clean(hits: Vec<Hit>) {
    assert!(
        hits.is_empty(),
        "expected clean prose; got {:?}",
        hits.iter()
            .map(|hit| (&hit.rule, hit.line, &hit.excerpt))
            .collect::<Vec<_>>()
    );
}

fn fixtures() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    UNSLOP.lines().map(|line| {
        let mut fields = line.split('\t');
        (
            fields.next().unwrap(),
            fields.next().unwrap(),
            fields.next().unwrap(),
        )
    })
}

#[test]
fn unslop_rule_ids_detected() {
    for (id, bad, good) in fixtures() {
        expect(lint(bad, Profile::En), id);
        clean(lint(good, Profile::En));
    }
}

#[test]
fn sk55_maps_detector_fixtures_with_documented_evidence() {
    let entry = include_str!("../engine/pstack-map/prose-lint.toml")
        .split("[[entry]]")
        .find(|row| row.lines().any(|line| line.trim() == r#"id = "SK-55""#))
        .expect("SK-55 map entry");
    let first = regex::Regex::new(r#"\bfirst\s*=\s*"([^"]+)""#).unwrap();
    let unsupported: Vec<_> = first
        .captures_iter(entry)
        .map(|capture| capture.get(1).unwrap().as_str())
        .filter(|value| !matches!(*value, "beta1-red" | "pre-existing"))
        .collect();
    let runs_fixtures = entry.contains("tests/prose_lint.rs::unslop_rule_ids_detected\"");
    assert!(
        runs_fixtures && unsupported.is_empty(),
        "SK-55 must cite detector fixtures with documented evidence: linked={runs_fixtures}, unsupported={unsupported:?}"
    );
}

fn upstream_unslop(root: &std::path::Path) -> (&'static str, String) {
    let vendor_dir = root.join("third_party/pstack");
    let vendored = vendor_dir.join("skills/unslop/SKILL.md");
    match fs::read_to_string(&vendored) {
        Ok(text) => ("vendored", text),
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                && !vendor_dir.try_exists().expect("inspect vendor directory")
                && !root
                    .join("engine/pstack-triggers.toml")
                    .try_exists()
                    .expect("inspect pstack-skills manifest") =>
        {
            (
                "snapshot",
                include_str!("fixtures/prose/unslop-0.15.42-headings.md").to_owned(),
            )
        }
        Err(err) => panic!(
            "vendored unslop rules unreadable: {}: {err}",
            vendored.display()
        ),
    }
}

#[test]
fn snapshot_fallback_refused_when_vendor_dir_exists() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        upstream_unslop(root.path()).0,
        "snapshot",
        "no vendor dir allows the snapshot"
    );
    fs::create_dir_all(root.path().join("third_party/pstack/skills")).unwrap();
    let refused = std::panic::catch_unwind(|| upstream_unslop(root.path()).0);
    assert!(
        refused.is_err(),
        "vendor dir without the unslop file must not fall back to the snapshot"
    );
}

#[test]
fn installed_pstack_requires_the_vendored_unslop_file() {
    let root = tempfile::tempdir().unwrap();
    let engine = root.path().join("engine");
    fs::create_dir(&engine).unwrap();
    fs::write(engine.join("pstack-triggers.toml"), "").unwrap();
    let missing = std::panic::catch_unwind(|| upstream_unslop(root.path()));
    assert!(
        missing.is_err(),
        "installed pstack with no vendor tree must refuse the snapshot"
    );
    let skill = root.path().join("third_party/pstack/skills/unslop");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "42. **Vendored test rule.**").unwrap();
    let (source, rules) = upstream_unslop(root.path());
    assert_eq!(source, "vendored", "the installed skill is the rule source");
    assert_eq!(rules, "42. **Vendored test rule.**", "read the vendor file");
}

#[test]
fn judgment_rules_are_exposed_by_the_library() {
    let rules = axiom::prose::judgment_rules().expect("judgment catalog loads");
    let ids = rules.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>();
    assert_eq!(
        ids,
        ["10", "11", "27", "28", "32"],
        "judgment-only rule ids"
    );
    assert!(
        rules.iter().all(|(_, reason)| reason.len() > 10),
        "every judgment rule has a reason"
    );
}

#[test]
fn common_tools_and_flags_are_not_code_names() {
    let repo = fixture_repo();
    fs::write(repo.path().join("code.rs"), "pub fn check_input() {}\n").unwrap();
    let out = cli(
        repo.path(),
        "mode: reference\n\nRun `cargo` with `--locked` and `--write`, or `git`.",
        "docs",
    );
    assert!(
        out.status.success(),
        "tools and flags stay clean: {}",
        diagnostic(&out)
    );
}

#[test]
fn inline_values_are_distinct_from_repo_names() {
    let repo = fixture_repo();
    fs::write(
        repo.path().join("code.rs"),
        "struct ImportState;\nfn load() {}\nfn read_file() {}\n",
    )
    .unwrap();
    for profile in ["en", "docs", "pr-body"] {
        let prefix = if profile == "docs" {
            "mode: reference\n\n"
        } else {
            ""
        };
        let text = format!(
            "{prefix}Set `auto`.\nSelect `read-only`.\nUse `HashMap` with `cargo` and `--write`.\nUse `std::collections::VecDeque`.\n\nSee `read_file`, `ImportState`, `load()` and `code.rs`."
        );
        let good = cli(repo.path(), &text, profile);
        assert!(
            good.status.success(),
            "{profile}: inline values, external names and real repo symbols stay clean: {}",
            diagnostic(&good)
        );
        let text = format!(
            "{prefix}See `missing_file`.\nSee `MissingState`.\nSee `fetch()`.\nSee `src/missing.rs`."
        );
        let bad = cli(repo.path(), &text, profile);
        let output = diagnostic(&bad);
        assert_eq!(
            bad.status.code(),
            Some(1),
            "{profile}: missing repo names fail lint: {output}"
        );
        for name in ["missing_file", "MissingState", "fetch", "src/missing.rs"] {
            assert!(
                output.contains(&format!("code-name: {name}")),
                "{profile}: check {name}: {output}"
            );
        }
    }
}

#[test]
fn utf8_bom_does_not_break_digest_first_sentence() {
    let digest = r#"{"waiting_on_owner":[{"kind":"approval","id":"approval-12"}]}"#;
    clean(against_digest(
        "\u{feff}# Status\n\nApproval approval-12 waits on you.",
        digest,
    ));
    clean(lint(
        "\u{feff}mode: reference\n\nThe check passed.",
        Profile::Docs,
    ));
}

#[test]
fn usage_line_lists_project_flag() {
    let repo = fixture_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .args(["lint", "--prose"])
        .current_dir(repo.path())
        .env("AXIOM_HOME", repo.path().join("home"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        diagnostic(&out).contains("--project"),
        "usage names --project: {}",
        diagnostic(&out)
    );
}

#[test]
fn every_vendored_unslop_rule_id_detected_or_judgment() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let judgment = axiom::prose::judgment_rules().expect("judgment catalog must load");
    let (source, upstream) = upstream_unslop(root);
    eprintln!("unslop rule source: {source}");
    let skill_present = root
        .join("third_party/pstack/skills/unslop/SKILL.md")
        .try_exists()
        .expect("inspect vendored skill");
    assert_eq!(
        source,
        if skill_present {
            "vendored"
        } else {
            "snapshot"
        },
        "source of unslop rule coverage"
    );
    let rules = upstream
        .lines()
        .filter_map(|line| {
            let (id, title) = line.split_once(". ")?;
            (id.parse::<usize>().is_ok() && title.starts_with("**")).then_some(id)
        })
        .collect::<std::collections::BTreeSet<_>>();
    let mut accounted = std::collections::BTreeSet::new();
    for (id, _, _) in fixtures() {
        assert!(accounted.insert(id), "duplicate detector fixture {id}");
    }
    for (id, reason) in &judgment {
        assert!(reason.trim().len() > 10, "missing judgment reason {id}");
        assert!(
            accounted.insert(id.as_str()),
            "detector/judgment overlap {id}"
        );
    }
    assert_eq!(
        rules, accounted,
        "every upstream rule must have a fixture or a judgment reason"
    );
}

#[test]
fn narrator_text_with_long_dash_rejected() {
    expect(lint("It shipped – and works.", Profile::En), "13");
}

#[test]
fn narrator_text_with_mid_sentence_colon_rejected() {
    expect(lint("It loads: the check passed.", Profile::En), "14");
    clean(lint(
        "Pick a file:\n- The first file\n- The next file",
        Profile::En,
    ));
}

#[test]
fn plan_prose_fixture_flags_long_dash() {
    let hits = lint(
        "## Run the check\n\n~~~sh\necho '—'\n~~~\n\nRun it — then read the log.",
        Profile::En,
    );
    let lines = hits
        .iter()
        .filter(|hit| hit.rule == "13")
        .map(|hit| hit.line)
        .collect::<Vec<_>>();
    assert_eq!(
        lines,
        [7],
        "only the plan's prose dash is flagged at line 7"
    );
}

#[test]
fn flags_semicolon_and_slash() {
    expect(lint("Use one; then the other.", Profile::En), "semicolon");
    expect(lint("Choose local/remote.", Profile::En), "slash");
    clean(lint(
        "Open `src/lib.rs` or [the guide](docs/guide.md).",
        Profile::En,
    ));
}

#[test]
fn technical_writing_mechanics() {
    for (text, rule) in [
        ("Open the file(s).", "plural-s"),
        ("Click here to read more.", "click-here"),
        ("Open it. Simply press Enter.", "procedure-word"),
        ("This is one sentence with so many words that the reader has to hold the whole thought until the writer gets around to making a point.", "sentence-length"),
    ] {
        expect(lint(text, Profile::En), rule);
    }
    clean(lint("The switch is easy to reach.", Profile::En));
}

#[test]
fn zh_tw_dash_flagged() {
    expect(lint("測試完成——可以使用。", Profile::ZhTw), "zh-dash");
    expect(lint("這可能或許會失敗。", Profile::ZhTw), "zh-hedges");
    clean(lint("這可能會失敗。", Profile::ZhTw));
}

#[test]
fn owner_summary_without_raw_hashes_or_tags() {
    for (text, rule) in [
        ("See fa4b93c1.", "owner-hash"),
        ("U-012 shipped.", "owner-unit"),
        ("It is accept-failed.", "owner-tag"),
        ("It is in `src/prose/mod.rs`.", "owner-path"),
    ] {
        expect(lint(text, Profile::Owner), rule);
    }
    clean(lint(
        "The import check (U-012) passed. Open `src/lib.rs` to approve the change.",
        Profile::Owner,
    ));
}

fn cli(repo: &std::path::Path, text: &str, profile: &str) -> std::process::Output {
    let input = repo.join("note.md");
    fs::write(&input, text).unwrap();
    Command::new(env!("CARGO_BIN_EXE_axiom"))
        .args(["lint", "--prose"])
        .arg(input)
        .args(["--profile", profile])
        .current_dir(repo)
        .env("AXIOM_HOME", repo.join("home"))
        .output()
        .unwrap()
}

fn fixture_repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    for args in [
        ["init", "--quiet", ".", ""],
        [
            "remote",
            "add",
            "origin",
            "git@github.com:owner/project.git",
        ],
    ] {
        let output = Command::new("git")
            .args(args.into_iter().filter(|s| !s.is_empty()))
            .current_dir(repo.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "fixture git setup failed: {:?}",
            output
        );
    }
    repo
}

fn diagnostic(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn code_name_must_exist_in_repo() {
    let repo = fixture_repo();
    fs::write(repo.path().join("code.rs"), "pub fn check_input() {}\n").unwrap();
    let bad = cli(
        repo.path(),
        "mode: reference\n\nThe file exports `imaginary_check`.",
        "docs",
    );
    assert_eq!(
        bad.status.code(),
        Some(1),
        "missing code name fails lint, not usage: {}",
        diagnostic(&bad)
    );
    assert!(
        diagnostic(&bad).contains("3: code-name"),
        "code-name hit has the source line: {}",
        diagnostic(&bad)
    );
    let good = cli(
        repo.path(),
        "mode: reference\n\nThe file exports `check_input`.",
        "docs",
    );
    assert!(
        good.status.success(),
        "existing code name passes: {}",
        diagnostic(&good)
    );
    let wrong = cli(
        repo.path(),
        "mode: reference\n\nThe file exports `check`.",
        "docs",
    );
    assert_eq!(
        wrong.status.code(),
        Some(1),
        "substrings are not real code names"
    );
}

#[test]
fn pr_reference_without_full_url_flagged() {
    expect(lint("See PR #17.", Profile::PrBody), "pr-link");
    let repo = fixture_repo();
    let good = cli(
        repo.path(),
        "See [PR #17](https://github.com/owner/project/pull/17).",
        "pr-body",
    );
    assert!(
        good.status.success(),
        "same-repo full link passes: {}",
        diagnostic(&good)
    );
    for url in [
        "https://github.com/owner/foreign/pull/17",
        "http://github.com/owner/project/pull/17",
        "https://github.com/owner/project/issues/17",
    ] {
        let bad = cli(repo.path(), &format!("See [PR #17]({url})."), "pr-body");
        assert_eq!(
            bad.status.code(),
            Some(1),
            "wrong repository, scheme or kind fails: {}",
            diagnostic(&bad)
        );
    }
}

#[test]
fn bare_issue_reference_flagged() {
    expect(lint("See issue #17.", Profile::PrBody), "pr-link");
    let repo = fixture_repo();
    let good = cli(
        repo.path(),
        "See [issue #17](https://github.com/owner/project/issues/17).",
        "pr-body",
    );
    assert!(
        good.status.success(),
        "same-repo full issue link passes: {}",
        diagnostic(&good)
    );
}

#[test]
fn cli_uses_scaffold_route_and_returns_diagnostics() {
    let repo = tempfile::tempdir().unwrap();
    let bad = cli(repo.path(), "The check passed.\nIt works — now.", "en");
    assert_eq!(
        bad.status.code(),
        Some(1),
        "CLI exits 1 for a violation: {}",
        diagnostic(&bad)
    );
    assert!(
        diagnostic(&bad).contains("2: 13"),
        "CLI reports the line and rule: {}",
        diagnostic(&bad)
    );
    let good = cli(repo.path(), "The check passed.", "en");
    assert!(
        good.status.success(),
        "CLI exits 0 for clean prose: {}",
        diagnostic(&good)
    );
    assert_eq!(
        cli(repo.path(), "The check passed.", "typo").status.code(),
        Some(2),
        "CLI exits 2 for bad usage"
    );
}

#[test]
fn worked_example_before_fails_after_passes() {
    let example = include_str!("fixtures/prose/technical-writing.md").replace("\r\n", "\n");
    let (before, after) = example.split_once("\n\n").unwrap();
    expect(lint(before, Profile::En), "26");
    clean(lint(after, Profile::En));
}

#[test]
fn reference_doc_with_procedure_steps_flagged() {
    expect(
        lint(
            "---\nmode: reference\n---\n\n1. Open the file.",
            Profile::Docs,
        ),
        "docs-procedure",
    );
    expect(
        lint("# Missing mode\n\nThe file has data.", Profile::Docs),
        "docs-mode",
    );
    expect(
        lint("---\nmode: tutorial\nmode: reference\n---", Profile::Docs),
        "docs-mode",
    );
    clean(lint("mode: how-to\n\n1. Open the file.", Profile::Docs));
}

#[test]
fn pr_body_with_sha_list_flagged() {
    expect(
        lint("Commits: 8f913d2 cfd921b 4c7fcd30", Profile::PrBody),
        "pr-sha-list",
    );
    expect(
        lint(
            &format!("{}\n\n## Changes", "word ".repeat(201)),
            Profile::PrBody,
        ),
        "pr-length",
    );
    expect(
        lint(
            &format!("| Check |\n| --- |\n{}", "| Pass |\n".repeat(11)),
            Profile::PrBody,
        ),
        "pr-table",
    );
}

#[test]
fn monotone_paragraph_flagged() {
    expect(
        lint(
            "mode: explanation\n\nThe files load. The tasks run. The jobs finish. The tests pass.",
            Profile::Docs,
        ),
        "docs-monotone",
    );
}

#[test]
fn docs_sentence_style() {
    for (text, rule) in [
        ("The file is opened by the reader.", "29"),
        ("You will click Run.", "docs-future"),
        ("Run the test in a terminal from the project directory with the required file as the input and read the log.", "docs-instruction-length"),
        ("The proto import budget check script prints a number.", "docs-noun-chain"),
    ] {
        expect(lint(&format!("mode: how-to\n\n{text}"), Profile::Docs), rule);
    }
}

#[test]
fn count_claim_without_command_flagged() {
    let mode = "mode: reference\n\n";
    expect(
        lint(&format!("{mode}The suite has 9 tests."), Profile::Docs),
        "docs-count-proof",
    );
    expect(
        lint(
            &format!("{mode}The suite has 9 tests in `suite.rs`."),
            Profile::Docs,
        ),
        "docs-count-proof",
    );
    clean(lint(
        &format!("{mode}Run `cargo test -- --list`.\n\nThe suite has 9 tests."),
        Profile::Docs,
    ));
    expect(
        lint(
            &format!("{mode}```text\nroot\n└── file\n```"),
            Profile::Docs,
        ),
        "docs-tree-proof",
    );
    clean(lint(
        &format!("{mode}Run `tree src`.\n\n```text\nroot\n└── file\n```"),
        Profile::Docs,
    ));
}

#[test]
fn space_indented_snippet_flagged_except_yaml() {
    let mode = "mode: reference\n\n";
    expect(
        lint(
            &format!("{mode}```rust\nfn main() {{\n    run();\n}}\n```"),
            Profile::Docs,
        ),
        "docs-snippet-indent",
    );
    clean(lint(
        &format!(
            "{mode}```rust\nfn main() {{\n\trun();\n}}\n```\n\n```yaml\nmap:\n  key: value\n```"
        ),
        Profile::Docs,
    ));
}

#[test]
fn confidence_word_without_citation_flagged() {
    expect(
        lint(
            "The check passed because the file changed.",
            Profile::Epistemics,
        ),
        "epistemics-citation",
    );
    expect(
        lint(
            "See [the log](notes/check.md). The check passed because the file changed.",
            Profile::Epistemics,
        ),
        "epistemics-citation",
    );
    clean(lint(
        "Inferred from the log, the check passed because the file changed.",
        Profile::Epistemics,
    ));
    clean(lint(
        "The check passed because the file changed, per [the log](notes/check.md).",
        Profile::Epistemics,
    ));
}

const DIGEST: &str = r#"{"units":[{"id":"U-012","state":"verified","confidence":"direct"},{"id":"U-008","state":"blocked","confidence":"inferred"}],"paths":["src/lib.rs"],"url":"https://github.com/owner/project/pull/10","tests":19}"#;

#[test]
fn narrator_unit_not_in_digest_fails() {
    expect(against_digest("U-019 shipped.", DIGEST), "digest-unit");
    clean(against_digest("U-012 is verified.", DIGEST));
}

#[test]
fn narrator_link_not_in_digest_fails() {
    expect(
        against_digest("See https://github.com/owner/project/pull/1.", DIGEST),
        "digest-url",
    );
    expect(against_digest("Read `src/lib.r`.", DIGEST), "digest-path");
    clean(against_digest(
        "Read `src/lib.rs` and [the change](https://github.com/owner/project/pull/10).",
        DIGEST,
    ));
}

#[test]
fn number_not_in_digest_fails() {
    expect(
        against_digest("The suite ran 9 tests.", DIGEST),
        "digest-number",
    );
    expect(
        against_digest("Measured in the log. The suite ran 9 tests.", DIGEST),
        "digest-number",
    );
    clean(against_digest(
        "The suite ran 19 tests. Inferred from the logs, it skipped 9 tests.",
        DIGEST,
    ));
}

#[test]
fn narrator_preserves_confidence_tier() {
    expect(
        against_digest("U-012 has inferred confidence.", DIGEST),
        "digest-confidence",
    );
    clean(against_digest(
        "U-012 has direct confidence. U-008 has inferred confidence.",
        DIGEST,
    ));
}

#[test]
fn narrator_states_match_digest() {
    expect(against_digest("U-012 is blocked.", DIGEST), "digest-state");
    expect(
        against_digest("U-012 is not verified.", DIGEST),
        "digest-state",
    );
    clean(against_digest(
        "U-012 is verified. U-008 is blocked.",
        DIGEST,
    ));
    expect(
        against_digest("U-012 is verified.", "not verified:\n  U-012  blocked\n"),
        "digest-state",
    );
}

#[test]
fn narrator_omits_waiting_item_fails() {
    let digest = r#"{"waiting_on_owner":[{"kind":"approval","id":"approval-12"},{"kind":"person_request","id":"request-15"}]}"#;
    expect(
        against_digest("Approval approval-12 waits on you.", digest),
        "digest-wait-item",
    );
    expect(
        against_digest(
            "The run ended. Approval approval-12 and request-15 wait on you.",
            digest,
        ),
        "digest-wait-lead",
    );
    clean(against_digest(
        "Approval approval-12 and request-15 wait on you.",
        digest,
    ));
    expect(
        against_digest("The run ended.", r#"{"waiting_on_owner":[]}"#),
        "digest-wait-lead",
    );
    clean(against_digest(
        "Nothing waits on you.",
        r#"{"waiting_on_owner":[]}"#,
    ));
}

#[test]
fn mermaid_over_six_nodes_or_long_label_flagged() {
    expect(
        lint(
            "```mermaid\nflowchart LR\nA-->B-->C-->D-->E-->F-->G\n```",
            Profile::En,
        ),
        "visual-node-count",
    );
    expect(
        lint(
            "```mermaid\nflowchart LR\nA[One two three four five six seven eight nine]-->B\n```",
            Profile::ZhTw,
        ),
        "visual-label-length",
    );
    expect(
        lint(
            "```mermaid\nflowchart LR\nA[Tests: pass]-->B\n```",
            Profile::Owner,
        ),
        "visual-tag",
    );
}

#[test]
fn mermaid_without_edges_flagged() {
    expect(
        lint(
            "```mermaid\nflowchart LR\nA[Open]\nB[Close]\n```",
            Profile::En,
        ),
        "visual-no-edges",
    );
    expect(
        lint(
            "```mermaid\nflowchart LR\nA[Open]-->B[Close]\nC[Check]\n```",
            Profile::En,
        ),
        "visual-disconnected",
    );
    clean(lint("| State |\n| --- |\n| Done |", Profile::En));
}

#[test]
fn diagram_label_repeating_text_flagged() {
    let diagram = "```mermaid\nflowchart LR\nA[The task starts]-->B[The task ends]\n```";
    expect(
        lint(&format!("The task starts.\n\n{diagram}"), Profile::En),
        "visual-repeat",
    );
    expect(
        lint(&format!("{diagram}\n\n{diagram}"), Profile::En),
        "visual-repeat",
    );
    clean(lint(diagram, Profile::En));
    expect(
        against_digest(
            "```mermaid\nflowchart LR\nA[Measured 8 tests]-->B\n```",
            DIGEST,
        ),
        "digest-number",
    );
}

#[test]
fn visible_unit_without_capture_needs_no_screenshot_yet() {
    let digest = r#"{"units":[{"id":"U-012","visible_surface":true,"captures":[]},{"id":"U-008","visible_surface":true,"captures":["artifacts/status.png"]}]}"#;
    expect(
        against_digest("U-012 adds a button. U-008 changes the menu.", digest),
        "digest-screenshot",
    );
    expect(
        against_digest("U-012. No screenshot yet.", digest),
        "digest-visible-change",
    );
    expect(
        against_digest("![menu](artifacts/other.png)", digest),
        "digest-image",
    );
    clean(against_digest("U-012 adds a button. No screenshot yet.\n\nU-008 changes the menu. ![menu](artifacts/status.png)", digest));
}
