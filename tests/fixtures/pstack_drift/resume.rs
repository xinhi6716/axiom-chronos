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
    let path = repo().join("engine/pstack-map/pstack-drift-guard-3-1.toml");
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
    check_unit_hash_emission(&fixture.root, None);
}

#[test]
fn fixture_po113_names_the_release_gate() {
    let run = axiom::base::proc::cmd(env::current_exe().unwrap())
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

#[test]
fn fixture_manual_gates_require_the_vendored_tree() {
    const CHILD_GATE: &str = "AXIOM_PSTACK_FIXTURE_GATE";
    if let Ok(gate) = env::var(CHILD_GATE) {
        let repo = env::current_dir().unwrap();
        match gate.as_str() {
            "integration" => real_tree_check(&repo),
            "release" => real_release_check(&repo),
            _ => panic!("unknown fixture gate {gate:?}"),
        }
        return;
    }

    let fixture = Fixture::new();
    let alternate = fixture._tmp.path().join("alternate-pstack");
    fs::rename(&fixture.root, &alternate).unwrap();
    let evidence = fixture.evidence(&["windows", "linux"]);
    let mut failures = Vec::new();
    for gate in ["integration", "release"] {
        let run = axiom::base::proc::cmd(env::current_exe().unwrap())
            .args(["--exact", "fixture_manual_gates_require_the_vendored_tree"])
            .current_dir(&fixture.repo)
            .env(CHILD_GATE, gate)
            .env("AXIOM_PSTACK_ROOT", &alternate)
            .env("AXIOM_PSTACK_EVIDENCE", &evidence)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout);
        let rejected_default_root = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("missing Pstack tree "))
            .any(|path| Path::new(path) == fixture.root);
        if run.status.success() || !rejected_default_root {
            failures.push(format!("{gate}: {}\n{stdout}", run.status));
        }
    }
    assert!(
        failures.is_empty(),
        "integration and release must reject absent vendoring despite the alternate root:\n{}",
        failures.join("\n")
    );
}

#[test]
fn fixture_release_red_evidence_requires_the_exact_test_row() {
    let fixture = Fixture::new();
    let evidence = fixture.evidence(&["windows", "linux"]);
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(&fixture.release(), "release RED row names the exact test");
    let readiness = fixture.repo.join("docs/release-readiness-3.0.0.md");
    let valid = fs::read_to_string(&readiness).unwrap();
    for wrong in [
        valid.replace(NAMED_TEST, &format!("{NAMED_TEST}_sibling")),
        valid
            .replace(NAMED_TEST, "tests/fixture_gate.rs::another_test")
            .replace("demo_is_enforced", NAMED_TEST),
        valid.replace("| FAIL |", "| PASS |").replace(
            "demo_is_enforced",
            "FAIL appears in the assertion text",
        ),
    ] {
        fs::write(&readiness, wrong).unwrap();
        fixture.evidence(&["windows", "linux"]);
        let expected = format!(
            "{ROW}: {NAMED_TEST} lacks named-assertion fail-first evidence on stub tree"
        );
        assert_eq!(
            fixture.release(),
            vec![expected],
            "only a failed stub-tree row for the exact test can supply its RED evidence"
        );
    }
}

#[test]
fn fixture_release_deviation_evidence_requires_exact_identifiers() {
    let mut fixture = Fixture::new();
    let row = PARTIAL_DEVIATION_ROW;
    fixture.set_row_id(row);
    let reason = "Deliberate fixture difference";
    fixture.entry.deviation = Some((
        reason.into(),
        vec!["docs/fixture-evidence.md".into()],
        "R13".into(),
    ));
    fixture.save_map();
    let readiness = fixture.repo.join("docs/release-readiness-3.0.0.md");
    let original = fs::read_to_string(&readiness).unwrap();
    let write_row = |id: &str, ruling: &str| {
        fs::write(&readiness, format!("{original}\n{id}: {reason}; {ruling}.\n")).unwrap();
        fixture.evidence(&["windows", "linux"])
    };
    let evidence = write_row(row, "R13");
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(
        &fixture.release(),
        "release notes list the exact deviation and ruling",
    );

    let wrong_ids = [(format!("{row}-sibling"), "R13"), (row.into(), "R130")];
    let findings = wrong_ids.map(|(id, ruling)| {
        write_row(&id, ruling);
        fixture.release()
    });
    let expected = vec![format!(
        "{row}: deviation missing reason/ruling in Pstack adoption"
    )];
    assert_eq!(
        findings,
        [expected.clone(), expected],
        "a deviation must name the exact row and ruling identifiers"
    );
}
