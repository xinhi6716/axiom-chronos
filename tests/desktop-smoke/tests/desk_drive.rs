#[path = "isolation_support/drive.rs"]
mod drive;
#[path = "isolation_support/keys.rs"]
mod keys;
#[path = "isolation_support/session_watch.rs"]
mod session_watch;

#[cfg(windows)]
#[path = "release_support/mod.rs"]
mod release_support;

use drive::{Command, Invocation};
use std::path::PathBuf;

const SIX: [&str; 6] = ["inspect", "navigate", "act", "perf", "logs", "health"];

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|a| (*a).to_owned()).collect()
}
fn parsed(list: &[&str]) -> Result<Command, String> {
    drive::parse(&args(list)).map(|invocation| invocation.command)
}
fn tool() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_desk-drive"))
}

#[test]
fn shipped_driver_matches_desktop_surface() {
    let spec: serde_json::Value =
        serde_json::from_str(include_str!("../verify-chronos/driver.json")).unwrap();
    assert_eq!(spec["surface"], "desktop", "the desktop unit must select the shipped driver");
}

#[test]
fn chronos_journey_contract_has_observed_end_state_and_effects() {
    let spec: serde_json::Value =
        serde_json::from_str(include_str!("../verify-chronos/driver.json")).unwrap();
    let run = tempfile::tempdir().unwrap();
    let artifact = run.path().join(spec["artifact"].as_str().unwrap());
    let result = drive::record_journey(&artifact, || Ok((100, 75, b"fake PNG".to_vec())));
    assert!(result.is_ok(), "successful fake observation must emit journey JSON: {result:?}");
    let evidence: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
    let end = evidence["end_state"].as_str().unwrap();
    assert!(end.contains("100") && end.contains("75"), "end state must describe the observed frame");
    assert_eq!(evidence["writes"].as_bool(), Some(false), "the Tab journey is read-only");
    assert_eq!(std::fs::read(&artifact).unwrap(), b"fake PNG");
    assert!(drive::record_journey(&artifact, || Ok((100, 75, b"replacement".to_vec()))).is_err());
    assert_eq!(std::fs::read(&artifact).unwrap(), b"fake PNG", "an evidence retry must not replace the retained PNG");
    assert_eq!(spec["commands"]["evidence"][2], "inspect");
    assert_eq!(spec["commands"]["evidence"][3], "journey");
    let absent = run.path().join("failed.png");
    assert!(drive::record_journey(&absent, || Err("isolated observation failed".into())).is_err());
    assert!(!absent.exists(), "failed observation cannot leave an artifact");
}

#[test]
fn relaunch_never_uses_a_locked_stale_perf_log() {
    let run = tempfile::tempdir().unwrap();
    let old = run.path().join("perf.jsonl");
    let records = b"{\"t\":\"first_frame\"}\n{\"t\":\"content_ready\"}\n";
    std::fs::write(&old, records).unwrap();
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let _locked = options.open(&old).unwrap();
    let first = drive::fresh_launch_dir(run.path());
    assert!(first.is_ok(), "locked stale data must allow a fresh launch path: {first:?}");
    let first = first.unwrap();
    let second = drive::fresh_launch_dir(run.path()).unwrap();
    assert_ne!(first.path(), second.path(), "two launches must have distinct log paths");
    assert!(!first.path().join("perf.jsonl").exists());
    assert_eq!(std::fs::read(&old).unwrap(), records);
}

#[test]
fn session_watch_retains_a_violation_between_commands() {
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join("isolation-error");
    let mut samples = [Ok(()), Err("transient foreground violation".to_owned()), Ok(())].into_iter();
    let mut exited = [false, false, true].into_iter();
    let result = session_watch::observe_until_exit(&record, || samples.next().unwrap(), || Ok(exited.next().unwrap()));
    assert_eq!(
        session_watch::read_optional(&record).ok().flatten().as_deref(), Some("transient foreground violation"),
        "later evidence must be able to read a vanished violation from disk"
    );
    assert_eq!(result.unwrap_err(), "transient foreground violation");
    #[cfg(windows)]
    exercise_windowless_supervisor();
}

#[cfg(windows)]
fn exercise_windowless_supervisor() {
    use std::fs;
    let run = tempfile::tempdir().unwrap();
    let session_dir = run.path().join("desk-drive");
    let fake = run.path().join("fake-chronos.cmd");
    let stop = run.path().join("finish-fake");
    struct Stop(std::path::PathBuf);
    impl Drop for Stop {
        fn drop(&mut self) {
            let _ = fs::write(&self.0, []);
        }
    }
    fs::write(&fake, format!("@echo off\r\nfor /L %%x in (1,1,1000000) do @if exist \"{}\" exit /b 0\r\n", stop.display())).unwrap();
    let _stop = Stop(stop);
    let command = |argv: &[&str]| axiom::base::proc::cmd(tool())
        .arg("--session").arg(&session_dir).arg("--exe").arg(&fake).args(argv).output().unwrap();
    let launched = command(&["navigate", "open", "mini"]);
    assert!(launched.status.success(), "real CLI must supervise a windowless fake: {}",
        String::from_utf8_lossy(&launched.stderr));
    let session = drive::Session::load(&session_dir).unwrap();
    let root = session.launch_dir(&session_dir).unwrap().unwrap();
    fs::write(&session.perf_log, b"{\"t\":\"first_frame\"}\n{\"t\":\"content_ready\"}\n").unwrap();
    let perf = command(&["perf", "record"]);
    let spec: serde_json::Value =
        serde_json::from_str(include_str!("../verify-chronos/driver.json")).unwrap();
    let fake_image = std::env::var_os("ComSpec").expect("cmd.exe path for the batch fixture");
    let built = serde_json::json!({"reason":"compiler-artifact","target":{"name":"chronos","kind":["bin"]},
        "executable":fake_image.to_str().unwrap()});
    let cargo = run.path().join("fake-cargo.cmd");
    fs::write(&cargo, format!("@echo off\r\necho {built}\r\n")).unwrap();
    let verify_stage = |stage: &str| {
        let argv = spec["commands"][stage].as_array().unwrap();
        axiom::base::proc::cmd(tool())
            .current_dir(run.path())
            .env("AXIOM_VERIFY_OUT", run.path()).env("AXIOM_VERIFY_FEATURE", "mini")
            .env_remove("DESK_DRIVE_EXE").env("CARGO", &cargo)
            .args(argv.iter().skip(1).map(|arg| arg.as_str().unwrap())).output().unwrap()
    };
    let drive_without_mini = verify_stage("drive");
    let capture_without_mini = verify_stage("evidence");
    fs::write(root.join("isolation-error"), "transient foreground violation").unwrap();
    let evidence = verify_stage("evidence");
    let cleanup = command(&["health", "cleanup"]);
    assert!(perf.status.success(), "a separate command must reach the live supervisor: {}\nFake stderr: {}",
        String::from_utf8_lossy(&perf.stderr),
        fs::read_to_string(session_dir.join("evidence/stderr.log")).unwrap_or_default());
    assert!(String::from_utf8_lossy(&perf.stdout).contains("content_ready: yes"));
    let mut missing_mini_errors = Vec::new();
    for (stage, output) in [("drive", drive_without_mini), ("evidence", capture_without_mini)] {
        let error = String::from_utf8_lossy(&output.stderr);
        if output.status.success() || !error.contains("no visible Mini window") || !output.stdout.is_empty() {
            missing_mini_errors.push(format!("{stage}: {error}"));
        }
    }
    assert!(missing_mini_errors.is_empty(),
        "the shipped drive and evidence commands must require the session's Mini window: {missing_mini_errors:?}");
    assert!(!evidence.status.success() && String::from_utf8_lossy(&evidence.stderr).contains("transient foreground violation"),
        "the shipped journey command must reject persisted window violations: {}", String::from_utf8_lossy(&evidence.stderr));
    assert!(evidence.stdout.is_empty() && !run.path().join("chronos.png").exists());
    assert!(!cleanup.status.success() && String::from_utf8_lossy(&cleanup.stderr).contains("transient foreground violation"));
    assert!(!session_dir.join("session.json").exists());
    assert!(session_dir.join("evidence/perf.jsonl").is_file());
    assert!(root.join("monitor-done").is_file());
}

#[test]
fn shipped_chronos_feature_map_passes_lint() {
    use axiom::verify_harness::feature_map::{lint, MapProfile};
    let skill = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("verify-chronos");
    let feature_map = skill.join("features");
    let index = std::fs::read_to_string(feature_map.join("README.md")).unwrap();
    assert!(
        index.lines().any(|line| line == "## Feature entry contract"),
        "the shipped index must define the SK-47 feature entry contract"
    );
    let issues = lint(&feature_map, MapProfile::Verify);
    assert!(
        issues.is_empty(),
        "the shipped map must pass the verify-harness lint: {:?}",
        issues.iter().map(|issue| (&issue.file, &issue.rule)).collect::<Vec<_>>()
    );
    let driver = std::fs::read(skill.join("driver.json"));
    assert!(driver.is_ok(), "the shipped verification skill must declare a driver: {driver:?}");
    let driver: serde_json::Value = serde_json::from_slice(&driver.unwrap()).unwrap();
    for (section, keys) in [
        ("commands", &["launch", "doctor", "drive", "evidence", "cleanup"][..]),
        ("adapter", &["bring_up", "drive_ui", "drive_feature", "inspect_state", "screenshot", "record", "cleanup"][..]),
    ] {
        let commands = driver[section].as_object().unwrap();
        assert_eq!(commands.len(), keys.len(), "exact {section} roster");
        for key in keys {
            let command = commands[*key].as_array().unwrap();
            assert_eq!(command[0], "desk-drive", "{key} must call the real driver");
            assert_eq!(command[1], "--verify-context", "{key} must use the scoped verification context");
            let argv = command[2..].iter().map(|arg| arg.as_str().unwrap().to_owned()).collect::<Vec<_>>();
            assert!(drive::parse(&argv).is_ok(), "{key} must bind a real desk-drive command: {argv:?}");
        }
    }
    assert_eq!(driver["artifact"], "chronos.png");
    assert_eq!(driver["harmless_feature"], "usage");
    let features = driver["features"].as_object().expect("the verification engine requires feature metadata");
    let files: std::collections::BTreeSet<_> = std::fs::read_dir(&feature_map).unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
        .filter(|name| name != "README")
        .collect();
    assert_eq!(features.keys().cloned().collect::<std::collections::BTreeSet<_>>(), files);
    for feature in features.values() {
        for field in ["name", "purpose", "entry"] {
            assert!(feature[field].as_str().is_some_and(|value| !value.trim().is_empty()), "missing feature {field}");
        }
    }
}

#[test]
fn verify_cli_requires_explicit_run_context() {
    let output = axiom::base::proc::cmd(tool())
        .env_remove("AXIOM_VERIFY_OUT")
        .env_remove("AXIOM_VERIFY_FEATURE")
        .args(["--verify-context", "health", "cleanup"])
        .output().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && error.contains("AXIOM_VERIFY_OUT"),
        "verify CLI must refuse missing run output before touching any session: {error}"
    );
}

#[test]
fn cli_lists_six_groups_without_eval() {
    let (code, stdout, stderr) = drive::run_tool(&tool(), &["groups"]).expect("run desk-drive groups");
    assert_eq!(code, 0, "groups must succeed: {stderr}");
    let listed: Vec<&str> = stdout.lines().filter_map(|line| line.split(':').next()).map(str::trim).collect();
    assert_eq!(listed, SIX, "desk-drive groups must list exactly the six groups in order, got: {stdout}");
    let lowered = stdout.to_lowercase();
    for banned in ["eval", "setter", "inject", "exec"] {
        assert!(!lowered.contains(banned), "the group list must not offer {banned}: {stdout}");
    }
    for (group, commands) in drive::GROUPS {
        for (name, _) in *commands {
            assert!(stdout.contains(name), "group {group} must list command {name}: {stdout}");
        }
    }

    for refused in [&["eval", "1+1"][..], &["act", "eval", "x"], &["act", "set-state", "x"], &["health", "exec", "x"], &[]] {
        let (code, _, stderr) = drive::run_tool(&tool(), refused).expect("run desk-drive");
        assert_ne!(code, 0, "{refused:?} must be refused");
        assert!(stderr.contains("unknown") || stderr.contains("usage"), "{refused:?} must name the problem: {stderr}");
    }
    let names: Vec<&str> = drive::GROUPS.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, SIX);
    for (_, commands) in drive::GROUPS {
        for (name, _) in *commands {
            for banned in ["eval", "set", "exec", "script", "inject"] {
                assert!(!name.contains(banned), "command {name} must not be an escape hatch");
            }
        }
    }
}

#[test]
fn every_command_parses_to_its_variant() {
    let cases: Vec<(Vec<&str>, Command)> = vec![
        (vec!["groups"], Command::Groups),
        (vec!["help"], Command::Help),
        (vec!["inspect", "info"], Command::InspectInfo),
        (vec!["inspect", "screenshot"], Command::InspectScreenshot(None)),
        (vec!["inspect", "screenshot", "out.png"], Command::InspectScreenshot(Some("out.png".into()))),
        (vec!["inspect", "targets"], Command::InspectTargets),
        (vec!["navigate", "open", "paper.write"], Command::NavigateOpen { target: "paper.write".into(), state: None }),
        (vec!["navigate", "open", "run", "--state", "empty"], Command::NavigateOpen { target: "run".into(), state: Some("empty".into()) }),
        (vec!["act", "click", "120", "-4"], Command::ActClick { x: 120, y: -4 }),
        (vec!["act", "wheel", "-120"], Command::ActWheel(-120)),
        (vec!["act", "key", "Enter"], Command::ActKey(0x0D)),
        (vec!["act", "type", "hello world"], Command::ActType("hello world".into())),
        (vec!["perf", "record"], Command::PerfRecord),
        (vec!["perf", "wait-ready"], Command::PerfWaitReady { timeout_secs: 30 }),
        (vec!["perf", "wait-ready", "--timeout", "5"], Command::PerfWaitReady { timeout_secs: 5 }),
        (vec!["logs", "tail"], Command::LogsTail(40)),
        (vec!["logs", "tail", "7"], Command::LogsTail(7)),
        (vec!["health", "doctor"], Command::HealthDoctor),
        (vec!["health", "cleanup"], Command::HealthCleanup),
        (vec!["health", "relaunch"], Command::HealthRelaunch { args: vec![] }),
        (vec!["health", "relaunch", "--", "--light", "--english"], Command::HealthRelaunch { args: vec!["--light".into(), "--english".into()] }),
    ];
    let mut errors = Vec::new();
    for (input, expected) in cases {
        match parsed(&input) {
            Ok(got) if got == expected => {}
            other => errors.push(format!("{input:?}: expected {expected:?}, got {other:?}")),
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    let global = drive::parse(&args(&["--session", "S", "--exe", "E.exe", "health", "doctor"])).expect("global flags");
    assert_eq!(global, Invocation { session: Some("S".into()), exe: Some("E.exe".into()), command: Command::HealthDoctor });
}

#[test]
fn bad_invocations_are_refused_by_name() {
    for (input, needle) in [
        (vec!["eval", "x"], "unknown group"),
        (vec!["inspect", "set"], "unknown command"),
        (vec!["act", "key", "NoSuchKey"], "unknown key"),
        (vec!["act", "click", "1"], "usage"),
        (vec!["act", "click", "a", "b"], "usage"),
        (vec!["act", "wheel", "999999"], "usage"),
        (vec!["navigate", "open"], "usage"),
        (vec!["perf", "wait-ready", "--timeout", "soon"], "usage"),
        (vec!["logs", "tail", "many"], "usage"),
        (vec!["--session"], "usage"),
        (vec![], "usage"),
    ] {
        let error = parsed(&input).expect_err(&format!("{input:?} must be refused"));
        assert!(error.contains(needle), "{input:?}: expected {needle:?} in {error:?}");
    }
}

#[test]
fn key_names_map_to_virtual_keys() {
    for (name, code) in [("Enter", 0x0D), ("escape", 0x1B), ("TAB", 0x09), ("space", 0x20), ("left", 0x25), ("a", 0x41), ("Z", 0x5A), ("7", 0x37), ("f1", 0x70), ("F12", 0x7B), ("delete", 0x2E)] {
        assert_eq!(keys::key_code(name), Some(code), "key {name}");
    }
    for name in ["", "f13", "ctrl", "ab", "f0", "é", "eval"] {
        assert_eq!(keys::key_code(name), None, "key {name:?} must be unknown");
    }
}

fn session_in(dir: &std::path::Path) -> drive::Session {
    drive::Session {
        pid: 4242,
        start: 133_000_000_000_000_000,
        exe: dir.join("chronos.exe"),
        home: dir.join("home"),
        perf_log: dir.join("perf.jsonl"),
        stderr_log: dir.join("stderr.log"),
        place: "secondary".into(),
        window_role: axiom::desktop::targets::place::WindowRole::Main,
    }
}

#[test]
fn session_round_trips_and_a_missing_session_is_explicit() {
    let dir = tempfile::tempdir().unwrap();
    let missing = drive::Session::load(dir.path()).expect_err("no session file yet");
    assert!(missing.contains("no desk-drive session") && missing.contains("health relaunch"), "{missing}");
    let session = session_in(dir.path());
    session.save(dir.path()).expect("save session");
    assert_eq!(drive::Session::load(dir.path()).expect("load session"), session);
    std::fs::write(dir.path().join("session.json"), "{not json").unwrap();
    let corrupt = drive::Session::load(dir.path()).expect_err("corrupt session must fail loudly");
    assert!(corrupt.contains("session.json"), "{corrupt}");
}

#[test]
fn logs_tail_returns_the_last_lines_or_fails_loudly() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("app.log");
    std::fs::write(&log, "one\ntwo\nthree\nfour\n").unwrap();
    assert_eq!(drive::tail(&log, 2).expect("tail"), "three\nfour\n");
    assert_eq!(drive::tail(&log, 10).expect("tail"), "one\ntwo\nthree\nfour\n");
    let error = drive::tail(&dir.path().join("none.log"), 3).expect_err("a missing log must be an error");
    assert!(error.contains("none.log"), "{error}");
}

#[test]
fn perf_summary_reports_readiness_and_counts() {
    let log = "{\"t\":\"first_frame\",\"since_start_us\":100}\nnot json\n{\"t\":\"frame\"}\n{\"t\":\"frame\"}\n{\"t\":\"pixel\",\"seq\":1,\"latency_us\":900}\n";
    let waiting = drive::perf_summary(log);
    assert!(waiting.contains("frames: 2") && waiting.contains("first_frame: yes") && waiting.contains("content_ready: no"), "{waiting}");
    assert!(waiting.contains("pixel_latency_max_us: 900"), "{waiting}");
    let ready = drive::perf_summary(&format!("{log}{{\"t\":\"content_ready\",\"since_start_us\":2700000}}\n"));
    assert!(ready.contains("content_ready: yes"), "{ready}");
    let reversed = drive::perf_summary("{\"t\":\"content_ready\"}\n{\"t\":\"first_frame\"}\n");
    assert!(reversed.contains("content_ready: no"), "content_ready before first_frame is not readiness: {reversed}");
}

#[test]
fn perf_summary_reports_unknown_latency_without_samples() {
    let absent = drive::perf_summary("{\"t\":\"pixel\",\"latency_us\":null}\n");
    assert!(absent.contains("pixel_latency_max_us: unknown"),
        "a missing latency sample must remain unknown: {absent}");
    let zero = drive::perf_summary("{\"t\":\"pixel\",\"latency_us\":0}\n");
    assert!(zero.contains("pixel_latency_max_us: 0"), "a measured zero is a valid sample: {zero}");
}

#[test]
fn cleanup_stops_only_the_recorded_process_and_keeps_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let session = session_in(dir.path());
    std::fs::create_dir_all(&session.home).unwrap();
    std::fs::write(session.home.join("scratch.db"), "scratch").unwrap();
    std::fs::write(&session.perf_log, "{\"t\":\"first_frame\"}\n").unwrap();
    std::fs::write(&session.stderr_log, "stderr text\n").unwrap();
    session.save(dir.path()).expect("save session");
    let evidence = dir.path().join("evidence");
    std::fs::create_dir_all(&evidence).unwrap();
    std::fs::write(evidence.join("shot.png"), "png bytes").unwrap();

    let stopped = std::cell::RefCell::new(Vec::new());
    let kept = drive::cleanup_session(dir.path(), &|pid, start| {
        stopped.borrow_mut().push((pid, start));
        Ok(())
    })
    .expect("cleanup");
    assert_eq!(*stopped.borrow(), vec![(4242, 133_000_000_000_000_000)], "stop exactly the recorded pid and start time");
    assert!(!session.home.exists(), "the scratch home must be removed");
    assert!(!dir.path().join("session.json").exists(), "the session record must be removed");
    assert_eq!(std::fs::read(evidence.join("shot.png")).unwrap(), b"png bytes", "earlier evidence must survive");
    for kept_file in ["perf.jsonl", "stderr.log"] {
        let copied = std::fs::read_to_string(evidence.join(kept_file)).unwrap_or_default();
        assert!(!copied.is_empty(), "{kept_file} must be copied into evidence before removal");
    }
    assert!(kept.iter().all(|path| path.exists()) && kept.len() >= 3, "cleanup must report the evidence it kept: {kept:?}");

    let again = drive::cleanup_session(dir.path(), &|_, _| panic!("no process is recorded any more"));
    assert!(again.expect_err("a second cleanup has nothing to clean").contains("no desk-drive session"));

    let failing = tempfile::tempdir().unwrap();
    let session = session_in(failing.path());
    std::fs::write(&session.perf_log, "x\n").unwrap();
    session.save(failing.path()).expect("save session");
    let error = drive::cleanup_session(failing.path(), &|_, _| Err("cannot stop".into())).expect_err("a process that will not stop is an error");
    assert!(error.contains("cannot stop"), "{error}");
    assert!(failing.path().join("session.json").exists(), "a failed stop must keep the session so cleanup can be retried");
}

#[test]
fn cleanup_refuses_session_paths_outside_the_run() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("run");
    let outside = temp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let mut session = session_in(&dir);
    session.home = outside.clone();
    session.save(&dir).unwrap();
    let attempted = std::cell::Cell::new(false);
    let result = drive::cleanup_session(&dir, &|_, _| {
        attempted.set(true);
        Ok(())
    });
    assert!(result.is_err() && !attempted.get() && outside.is_dir(),
        "cleanup must reject a foreign home before stopping a process or removing its files: {result:?}");
}

#[test]
fn relaunch_distinguishes_missing_from_corrupt_session() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(drive::Session::load_optional(dir.path()), Ok(None));
    std::fs::write(dir.path().join("session.json"), b"invalid JSON").unwrap();
    let result = drive::Session::load_optional(dir.path());
    assert!(matches!(result, Err(ref error) if error.contains("not valid JSON")),
        "relaunch must treat a corrupt session as an error, not an empty slot: {result:?}");
}

#[test]
fn prototype_cli_refuses_mismatched_scope_before_spawning() {
    let temp = tempfile::tempdir().unwrap();
    let scratch = temp.path().join("arena-1");
    std::fs::create_dir(&scratch).unwrap();
    let fake = temp.path().join("fake.exe");
    std::fs::write(&fake, b"fake").unwrap();
    let output = axiom::base::proc::cmd(tool()).arg("--session").arg(&scratch)
        .arg("--exe").arg(&fake)
        .args(["inspect", "prototype", "arena-2", "first", "first.png"]).output().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && error.contains("scratch directory does not belong"),
        "the real prototype command must reject a mismatched arena before spawning: {error}");
}

#[test]
fn running_command_holds_the_session_lease() {
    let dir = tempfile::tempdir().unwrap();
    let lease = drive::session_lease(dir.path()).unwrap();
    let result = || {
        let output = axiom::base::proc::cmd(tool()).arg("--session").arg(dir.path())
            .args(["health", "cleanup"]).output().unwrap();
        String::from_utf8(output.stderr).unwrap()
    };
    let blocked = result();
    assert!(blocked.contains("session_busy"),
        "a concurrent desk-drive process must refuse to mutate a leased session: {blocked}");
    drop(lease);
    assert!(result().contains("no desk-drive session"), "dropping the lease permits a retry");
}

#[test]
fn verify_skill_is_complete_and_its_map_resolves() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("verify-chronos");
    let skill = std::fs::read_to_string(root.join("SKILL.md")).expect("verify-chronos/SKILL.md");
    let mut lines = skill.lines();
    assert!(
        lines.next() == Some("---")
            && lines.next() == Some("name: verify-chronos")
            && lines.next().and_then(|line| line.strip_prefix("description: "))
                .is_some_and(|description| !description.trim().is_empty()),
        "frontmatter must register the skill"
    );
    for section in ["## Launch", "## Doctor", "## Drive", "## Evidence", "## Cleanup", "## Helpers"] {
        assert!(skill.contains(section), "SKILL.md must have {section}");
    }
    for group in SIX {
        assert!(skill.contains(group), "SKILL.md must name the {group} group");
    }
    let index = std::fs::read_to_string(root.join("features/README.md")).expect("features/README.md");
    let linked: Vec<&str> = index.lines().filter_map(|line| line.split("](").nth(1)).filter_map(|rest| rest.split(')').next()).collect();
    assert!(linked.len() >= 3, "the map must list features: {linked:?}");
    for file in linked {
        let text = std::fs::read_to_string(root.join("features").join(file)).unwrap_or_else(|e| panic!("mapped feature file {file}: {e}"));
        for heading in ["## Sub-features", "## How to get to it (user POV)", "## Driving it with desk-drive", "## Gotchas"] {
            assert!(text.contains(heading), "{file} must have {heading}");
        }
    }
}

#[cfg(windows)]
struct Managed {
    session: PathBuf,
    exe: PathBuf,
}
#[cfg(windows)]
impl Managed {
    fn new(name: &str) -> Self {
        let requested = std::env::var_os("DESK_DRIVE_EXE");
        let exe = release_support::evidence_exe(
            &release_support::repo(),
            requested.as_deref().map(std::path::Path::new),
            release_support::candidate_build,
        ).expect("release executable for the tree under test");
        let session = tempfile::Builder::new().prefix(name)
            .tempdir().expect("isolated desk-drive session").keep();
        eprintln!("desk-drive session evidence: {}", session.display());
        Self { session, exe }
    }
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let session = self.session.to_str().expect("UTF-8 session path");
        let exe = self.exe.to_str().expect("UTF-8 exe path");
        let mut full = vec!["--session", session, "--exe", exe];
        full.extend_from_slice(args);
        drive::run_tool(&tool(), &full).expect("run desk-drive")
    }
    fn ok(&self, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.run(args);
        assert_eq!(code, 0, "desk-drive {args:?} failed: {stdout}{stderr}");
        stdout
    }
}
#[cfg(windows)]
impl Drop for Managed {
    fn drop(&mut self) {
        let _ = self.run(&["health", "cleanup"]);
    }
}

#[cfg(windows)]
#[test]
#[ignore]
fn six_groups_drive_isolated_instance() {
    let app = Managed::new("desk-drive-six-groups");
    let launched = app.ok(&["health", "relaunch"]);
    assert!(launched.contains("placed secondary") || launched.contains("placed offscreen"),
        "the instance must never be placed on the primary display: {launched}");
    app.ok(&["perf", "wait-ready", "--timeout", "30"]);
    assert!(app.ok(&["perf", "record"]).contains("content_ready: yes"));
    assert!(app.ok(&["inspect", "targets"]).lines().count() > 3, "targets list");
    let info = app.ok(&["inspect", "info"]);
    assert!(info.contains("alive: true") && info.contains("running binary_id"), "{info}");
    let shot = app.ok(&["inspect", "screenshot"]);
    assert!(shot.contains("sha256"), "{shot}");
    app.ok(&["act", "wheel", "-120"]);
    app.ok(&["act", "click", "300", "200"]);
    app.ok(&["act", "key", "Escape"]);
    app.ok(&["act", "type", "x"]);
    app.ok(&["logs", "tail", "5"]);
    app.ok(&["health", "doctor"]);
    app.ok(&["navigate", "open", "usage"]);
    app.ok(&["perf", "wait-ready", "--timeout", "30"]);
    let (code, _, stderr) = app.run(&["act", "key", "NoSuchKey"]);
    assert_ne!(code, 0, "unknown keys are refused: {stderr}");
    app.ok(&["health", "cleanup"]);
    let (code, _, stderr) = app.run(&["health", "doctor"]);
    assert_ne!(code, 0, "no instance remains after cleanup");
    assert!(stderr.contains("no desk-drive session"), "{stderr}");
}

#[cfg(windows)]
#[test]
#[ignore]
fn proving_run_keeps_evidence_after_cleanup() {
    let app = Managed::new("desk-drive-proving-run");
    app.ok(&["health", "relaunch", "--", "--target", "usage"]);
    app.ok(&["perf", "wait-ready", "--timeout", "30"]);
    app.ok(&["health", "doctor"]);
    let shot = app.ok(&["inspect", "screenshot"]);
    let cleaned = app.ok(&["health", "cleanup"]);
    assert!(cleaned.contains("evidence kept"), "{cleaned}");
    let evidence = app.session.join("evidence");
    let names: Vec<String> = std::fs::read_dir(&evidence).expect("evidence directory survives cleanup")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
    for expected in ["perf.jsonl", "stderr.log"] {
        assert!(names.iter().any(|n| n == expected), "{expected} must survive cleanup: {names:?}");
    }
    let png = names.iter().find(|n| n.ends_with(".png")).unwrap_or_else(|| panic!("the screenshot must survive cleanup: {names:?} after {shot}"));
    assert!(std::fs::metadata(evidence.join(png)).unwrap().len() > 1000, "the evidence screenshot must be a real image");
    assert!(!app.session.join("home").exists(), "the scratch home is removed");
}

#[cfg(windows)]
#[test]
fn verify_context_runs_only_the_candidate_trees_own_build() {
    let temp = tempfile::tempdir().unwrap();
    let candidate = temp.path().join("candidate");
    let run = temp.path().join("run");
    let target = temp.path().join("target");
    std::fs::create_dir_all(candidate.join("src")).unwrap();
    std::fs::create_dir_all(candidate.join("target/release")).unwrap();
    std::fs::create_dir_all(&run).unwrap();
    let stale = candidate.join("target/release/chronos.exe");
    std::fs::copy(tool(), &stale).unwrap();
    let manifest = "[package]\nname = \"candidate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n\n[features]\napp = []\n";
    std::fs::write(candidate.join("Cargo.toml"), manifest).unwrap();
    std::fs::write(candidate.join("Cargo.lock"), "version = 4\n\n[[package]]\nname = \"candidate\"\nversion = \"0.1.0\"\n").unwrap();
    std::fs::write(candidate.join("src/lib.rs"), "").unwrap();
    let doctor = |named: Option<&std::path::Path>| {
        let mut command = axiom::base::proc::cmd(tool());
        command.current_dir(&candidate)
            .env("AXIOM_VERIFY_OUT", &run)
            .env("AXIOM_VERIFY_FEATURE", "usage")
            .env("CARGO_TARGET_DIR", &target)
            .env_remove("DESK_DRIVE_DIR")
            .args(["--verify-context", "health", "doctor"]);
        match named {
            Some(path) => command.env("DESK_DRIVE_EXE", path),
            None => command.env_remove("DESK_DRIVE_EXE"),
        };
        let output = command.output().unwrap();
        (output.status.success(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    let (ok, error) = doctor(Some(&stale));
    assert!(!ok && error.contains("DESK_DRIVE_EXE"),
        "verification must refuse a Chronos build named outside the candidate tree: {error}");
    let (ok, error) = doctor(None);
    assert!(!ok && error.contains("candidate build") && error.contains("chronos"),
        "a candidate tree that cannot build Chronos must fail before any stale build runs: {error}");
    std::fs::write(candidate.join("Cargo.toml"),
        format!("{manifest}\n[[bin]]\nname = \"chronos\"\npath = \"src/main.rs\"\n")).unwrap();
    std::fs::write(candidate.join("src/main.rs"), "fn main() {}\n").unwrap();
    let (ok, error) = doctor(None);
    assert!(!ok && error.contains("no desk-drive session"),
        "once the candidate builds, verification must reach the session check: {error}");
    assert!(target.join("release/chronos.exe").is_file(),
        "the driver must build Chronos from the candidate tree into the configured target");
}
