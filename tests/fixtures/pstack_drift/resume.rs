#[test]
fn fixture_split_rust_test_references_follow_modules_and_includes() {
    let mut fixture = Fixture::new();
    put(
        &fixture.repo,
        "tests/fixture_gate.rs",
        "#[path = \"../tools/fixture/shared.rs\"]\nmod split_cases;\n",
    );
    put(
        &fixture.repo,
        "tools/fixture/shared.rs",
        "include!(\"cases.rs\");\n",
    );
    put(
        &fixture.repo,
        "tools/fixture/cases.rs",
        "#[test]\nfn enforces_demo() {}\nfn helper() {}\n",
    );
    fixture.entry.tests[0].function = "tests/fixture_gate.rs::split_cases::enforces_demo".into();
    fixture.save_map();
    assert_clean(&fixture.check(), "reachable split Rust test must count");

    fixture.entry.tests[0].function = "tests/fixture_gate.rs::split_cases::helper".into();
    fixture.save_map();
    finding(
        &fixture.check(),
        &["missing named test", "split_cases::helper"],
    );
}

#[test]
fn fixture_planned_entry_names_future_paths() {
    let mut fixture = Fixture::new();
    fixture.entry.state = "planned".into();
    fixture.entry.code = vec!["src/future.rs::enforce".into()];
    fixture.entry.tests[0].function = "tests/future.rs::proves_it".into();
    fixture.save_map();
    assert_clean(
        &fixture.check(),
        "a plan can name its future code and test paths",
    );

    fixture.entry.tests[0].function.clear();
    fixture.save_map();
    finding(&fixture.check(), &[ROW, "named test"]);
}

#[test]
fn fixture_watch_ports_reference_reviewed_tests() {
    let path = repo().join("engine/pstack-map/pstack-drift-guard.toml");
    let map = guard::parse_map(&fs::read_to_string(path).unwrap()).unwrap();
    let pm42 = map.entries.iter().find(|e| e["id"] == "PM-42").unwrap();
    let prefix = "tests/no_silent_waits.rs::watch_pr_port_tests::";
    for (source, cases) in [
        (
            "cli.test.ts",
            &[
                "watch_pr_cli_parse_args_defaults_and_queued_stack",
                "watch_pr_cli_rendering_and_main_behaviors",
            ][..],
        ),
        (
            "github.test.ts",
            &[
                "watch_pr_github_checks_fallback_and_rollup_mapping",
                "watch_pr_github_closed_enums_and_bugbot_pagination",
                "watch_pr_github_context_stack_and_fake_gh_fork_identity",
            ][..],
        ),
        (
            "policy.test.ts",
            &[
                "watch_pr_policy_readiness_truth_table_and_snapshot_planning",
                "watch_pr_policy_tier_major_stack_and_draft_gate",
                "watch_pr_policy_queued_stack_cadence_and_deadlines",
            ][..],
        ),
    ] {
        let upstream = format!("skills/poteto-mode/scripts/watch-pr/{source}");
        let port = map
            .ports
            .iter()
            .find(|p| p["upstream"] == upstream)
            .unwrap();
        assert_eq!(
            port["state"], "ported",
            "reviewed {source} port must be recorded"
        );
        assert!(
            cases
                .iter()
                .any(|case| port["port"] == format!("{prefix}{case}")),
            "{source} must link to a test in its reviewed Rust suite"
        );
        for case in cases {
            let reference = format!("{prefix}{case}");
            assert!(
                pm42["tests"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["fn"] == reference),
                "PM-42 release evidence must require {reference}"
            );
        }
    }
}

#[test]
fn fixture_capture_keep_rows_use_content_ready() {
    let path = repo().join("engine/pstack-map/pstack-drift-guard.toml");
    let map = guard::parse_map(&fs::read_to_string(path).unwrap()).unwrap();
    for id in ["PL-124", "PL-067"] {
        let entry = map.entries.iter().find(|e| e["id"] == id).unwrap();
        assert_eq!(
            entry["state"], "mechanism",
            "{id} content-ready mechanism landed in int3"
        );
        assert!(
            entry["tests"].as_array().unwrap().iter().any(|t| {
                t["fn"] == "tests/desktop-smoke/tests/png_capture.rs::waits_for_content_ready"
                    && t["first"] == "beta1-red"
                    && t["platforms"] == serde_json::json!(["windows"])
            }),
            "{id} must require the reviewed Windows content-ready test"
        );
    }
}

#[test]
fn fixture_errata_rows_match_map() {
    let path = repo().join("engine/pstack-map/pstack-drift-guard.toml");
    let map = guard::parse_map(&fs::read_to_string(path).unwrap()).unwrap();
    for id in ["GD-02", "PK-03"] {
        let entry = map.entries.iter().find(|e| e["id"] == id).unwrap();
        assert!(
            entry.get("deviation").is_none(),
            "{id} must remove the worker-pin deviation superseded by PB-18"
        );
        match entry["state"].as_str() {
            Some("planned") => assert_eq!(entry["pending_owner"], "pstack-gates"),
            Some("mechanism") => assert!(entry["tests"].as_array().is_some_and(|t| !t.is_empty())),
            state => panic!("{id} needs the PB-18 mechanism or a named owner, got {state:?}"),
        }
    }
}

#[test]
fn fixture_potato_index_is_separate_from_pstack_fragments() {
    let fixture = Fixture::new();
    put(
        &fixture.maps,
        "potato.toml",
        "[[entry]]\nid = \"PO-01\"\ndisposition = \"reference\"\nowner = \"demo\"\nreason = \"Reference unit\"\n",
    );
    assert_clean(
        &fixture.check(),
        "the separate Potato index leaves Pstack coverage intact",
    );
}

#[test]
fn fixture_real_tree_hash_check_needs_no_output_file() {
    let fixture = Fixture::new();
    let run = std::process::Command::new(env::current_exe().unwrap())
        .args(["--ignored", "--exact", "real_tree_emit_unit_hashes"])
        .env("AXIOM_PSTACK_ROOT", &fixture.root)
        .env_remove("AXIOM_PSTACK_EMIT")
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "real-tree hash check must run with no output filename:\n{}",
        String::from_utf8_lossy(&run.stdout)
    );
}

#[test]
fn fixture_po113_names_the_release_gate() {
    let run = std::process::Command::new(env::current_exe().unwrap())
        .args([
            "--ignored",
            "--list",
            "release_every_unit_has_mechanism_or_deviation",
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success()
            && String::from_utf8_lossy(&run.stdout)
                .lines()
                .any(|line| { line == "release_every_unit_has_mechanism_or_deviation: test" }),
        "PO-113 must name an executable release test"
    );
}
