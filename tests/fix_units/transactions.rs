#[test]
#[cfg(debug_assertions)]
fn interrupted_fix_add_replays_each_persisted_step_once() {
    let mut failures = Vec::new();
    for cut in ["fix_prepared", "fix_units", "fix_evidence", "fix_routing", "fix_brief"] {
        let (dir, brief) = setup();
        let store = dir.path();
        assert_eq!(add(store, "origin", &brief, None, false).exit_code, 0);
        let command = || {
            let mut cmd = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
            common::set_home(&mut cmd, store);
            cmd.env("ORCH_STORE", store).args([
                "orch", "unit", "add", "fix", "--track", "core", "--brief", &brief,
                "--fixes", "origin",
            ]);
            cmd
        };
        let stopped = command().env("AXIOM_TEST_CRASH_AT", cut).output().unwrap();
        assert_eq!(stopped.status.code(), Some(86), "{cut}: interruption seam");
        let restarted = command().output().unwrap();
        if !restarted.status.success() {
            failures.push(format!("{cut}: {}", String::from_utf8_lossy(&restarted.stderr)));
            continue;
        }
        let rows = axiom::orch::store::read_units(store).unwrap();
        assert_eq!(rows.iter().filter(|u| u.id == "fix").count(), 1, "{cut}");
        assert_eq!(rows.iter().find(|u| u.id == "origin").unwrap().superseded_by(), Some("fix"), "{cut}");
        let evidence = evidence(store, "fix").unwrap();
        assert_eq!(evidence.iter().filter(|r| r.kind == FIXES_KIND && r.command == "origin").count(), 1, "{cut}");
        let route = routing::read_fix(store, "fix").unwrap().unwrap();
        assert_eq!((route.parent.as_str(), route.tier, route.effort), ("origin", Tier::Sol, Effort::High), "{cut}");
        let parsed = axiom::orch::parse::parse_brief(&fs::read_to_string(&brief).unwrap()).unwrap();
        assert_eq!((parsed.tier.as_deref(), parsed.effort.as_deref()), (Some("sol"), Some("high")), "{cut}");
        let complete = snapshot(store);
        if !command().output().unwrap().status.success() {
            failures.push(format!("{cut}: repeated fix add failed"));
        }
        assert_eq!(snapshot(store), complete, "{cut}: repeated fix add changed committed files");
    }
    assert!(failures.is_empty(), "fix add must recover each interrupted write: {failures:?}");
}

#[test]
#[cfg(debug_assertions)]
fn interrupted_fix_restores_a_relative_brief_from_another_directory() {
    let (dir, brief) = setup();
    let store = dir.path();
    assert_eq!(add(store, "origin", &brief, None, false).exit_code, 0);
    let before = fs::read(&brief).unwrap();
    let cli = || {
        let mut cmd = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
        common::set_home(&mut cmd, store);
        cmd.env("ORCH_STORE", store);
        cmd
    };
    let stopped = cli().current_dir(store)
        .env("AXIOM_TEST_CRASH_AT", "fix_brief")
        .args(["orch", "unit", "add", "fix", "--track", "core",
            "--brief", "brief.md", "--fixes", "origin"])
        .output().unwrap();
    assert_eq!(stopped.status.code(), Some(86), "relative brief write must be reached");
    assert_ne!(fs::read(&brief).unwrap(), before);

    let other = tempfile::tempdir().unwrap();
    let restarted = cli().current_dir(other.path())
        .args(["orch", "unit", "add", "independent", "--track", "core"])
        .output().unwrap();
    assert!(restarted.status.success(), "{}", String::from_utf8_lossy(&restarted.stderr));
    assert_eq!(fs::read_to_string(&brief).unwrap(), String::from_utf8(before).unwrap(),
        "fix recovery must restore the original brief across working directories");
    assert!(evidence(store, "fix").unwrap().is_empty());
    assert!(routing::read_fix(store, "fix").unwrap().is_none());
}

#[test]
#[cfg(debug_assertions)]
fn fix_recovery_preserves_evidence_appended_after_interruption() {
    for cut in ["fix_prepared", "fix_evidence"] {
        let (dir, brief) = setup();
        let store = dir.path();
        assert_eq!(add(store, "origin", &brief, None, false).exit_code, 0);
        let evidence_row = |command: &str| Evidence {
            kind: "verify".into(), command: command.into(), exit_code: 0,
            commit: String::new(), ts: "2026-01-01T00:00:00Z".into(),
        };
        append_evidence(store, "fix", &evidence_row("before interruption")).unwrap();
        crash_add_fix(store, &brief, cut, &[]);
        append_evidence(store, "fix", &evidence_row("after interruption")).unwrap();
        ok(store, &["unit", "add", "other", "--track", "core"], false);
        let commands: Vec<_> = evidence(store, "fix").unwrap().into_iter().map(|r| r.command).collect();
        assert_eq!(commands, ["before interruption", "after interruption"],
            "{cut}: fix recovery must keep evidence written by another operation");
    }
}

#[cfg(debug_assertions)]
fn crash_add_fix(store: &Path, brief: &str, cut: &str, extra: &[&str]) {
    let mut cmd = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
    common::set_home(&mut cmd, store);
    let stopped = cmd.env("ORCH_STORE", store).env("AXIOM_TEST_CRASH_AT", cut)
        .args(["orch", "unit", "add", "fix", "--track", "core", "--brief", brief,
            "--fixes", "origin"])
        .args(extra).output().unwrap();
    assert_eq!(stopped.status.code(), Some(86), "{cut}: {}", String::from_utf8_lossy(&stopped.stderr));
}

#[test]
#[cfg(debug_assertions)]
fn final_brief_write_failure_rolls_back_all_files() {
    for existing in [false, true] {
        let (dir, brief) = setup();
        let p = dir.path();
        assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
        let evidence_path = p.join("reports/fix.evidence.tsv");
        let fix_path = p.join("routing/fix.fix.json");
        if existing {
            append_evidence(p, "fix", &Evidence {
                kind: "verify".into(),
                command: "echo previous".into(),
                exit_code: 0,
                commit: String::new(),
                ts: "2026-01-01T00:00:00Z".into(),
            }).unwrap();
            fs::create_dir_all(fix_path.parent().unwrap()).unwrap();
            fs::write(&fix_path, b"previous fix record\n").unwrap();
        }
        fs::create_dir_all(p.join("receipts/nested")).unwrap();
        fs::write(p.join("receipts/nested/sentinel.json"), b"{}\n").unwrap();
        let before = snapshot(p);
        let original_evidence = fs::read(&evidence_path).ok();
        let original_fix = fs::read(&fix_path).ok();
        let original_brief = fs::read(&brief).unwrap();

        // A child-local hook fails only after units, evidence and routing were written.
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_axiom"))
            .args(["orch", "unit", "add", "fix", "--track", "core", "--brief", &brief,
                "--fixes", "origin"])
            .env("ORCH_STORE", p)
            .env("AXIOM_TEST_FAIL_FIX_BRIEF_WRITE", "1")
            .output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{stderr}");
        assert!(stderr.contains("injected fix brief write failure"), "{stderr}");
        assert_eq!(fs::read(p.join("units.tsv")).unwrap(), before["units.tsv"]);
        assert_eq!(fs::read(&evidence_path).ok(), original_evidence);
        assert_eq!(fs::read(&fix_path).ok(), original_fix);
        assert_eq!(fs::read(&brief).unwrap(), original_brief);
        assert_eq!(snapshot(p), before, "existing artifacts: {existing}");
    }
}

