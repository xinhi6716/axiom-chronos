#[test]
fn ladder_every_step() {
    use axiom::codex::routing::{write_snapshot, Effort, Risk, RoutingSnapshot, Rule, Tier};
    let cases = [
        (Tier::Terra, Some(Effort::Medium), "sol", "high"),
        (Tier::Luna, None, "sol", "high"),
        (Tier::Sol, Some(Effort::Low), "sol", "high"),
        (Tier::Sol, Some(Effort::Medium), "sol", "high"),
        (Tier::Sol, Some(Effort::High), "sol", "xhigh"),
        (Tier::Sol, Some(Effort::Xhigh), "sol", "xhigh"),
        (Tier::Sol, Some(Effort::Max), "sol", "max"),
        (Tier::Astra, Some(Effort::High), "sol", "xhigh"),
        (Tier::Astra, Some(Effort::Xhigh), "sol", "xhigh"),
    ];
    for (tier, effort, expected_tier, expected_effort) in cases {
        let (dir, brief) = setup();
        let p = dir.path();
        assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
        write_snapshot(
            p,
            &RoutingSnapshot {
                unit: "origin".into(),
                attempt_id: "a".into(),
                role: "worker".into(),
                tier: Some(tier),
                effort,
                risk: Some(Risk::Standard),
                model: String::new(),
                rule: Rule::Brief,
                reason: String::new(),
                settings_version: None,
            },
        )
        .unwrap();
        let out = add(p, "fix", &brief, Some("origin"), true);
        assert_eq!(out.exit_code, 0, "{}", out.stderr);
        let value: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
        assert_eq!(
            value["routing"]["tier"], expected_tier,
            "{tier:?}/{effort:?}"
        );
        assert_eq!(
            value["routing"]["effort"], expected_effort,
            "{tier:?}/{effort:?}"
        );
    }
}

#[test]
fn escalates_sol_high_to_xhigh() {
    use axiom::codex::routing::{
        read_fix, write_snapshot, Effort, Risk, RoutingSnapshot, Rule, Tier,
    };
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
    write_snapshot(
        p,
        &RoutingSnapshot {
            unit: "origin".into(),
            attempt_id: "a".into(),
            role: "worker".into(),
            tier: Some(Tier::Sol),
            effort: Some(Effort::High),
            risk: Some(Risk::Standard),
            model: String::new(),
            rule: Rule::Brief,
            reason: String::new(),
            settings_version: None,
        },
    )
    .unwrap();
    let out = add(p, "fix", &brief, Some("origin"), true);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let v: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(v["routing"]["tier"], "sol");
    assert_eq!(v["routing"]["effort"], "xhigh");
    assert_eq!(v["routing"]["rule"], "fix_escalation");
    let record = read_fix(p, "fix").unwrap().unwrap();
    assert_eq!(record.parent_tier, Some(Tier::Sol));
    assert_eq!(record.parent_effort, Some(Effort::High));
    assert!(fs::read_to_string(&brief)
        .unwrap()
        .starts_with("GOAL g\nTIER sol\nEFFORT xhigh\n"));
}

#[test]
fn exception_needs_both_flags() {
    let (dir, brief) = setup();
    let p = dir.path();
    assert_eq!(add(p, "origin", &brief, None, false).exit_code, 0);
    let before = snapshot(p);
    for extra in [
        vec!["--routing", "sol/high"],
        vec!["--reason", "x"],
        vec!["--routing", "sol/high", "--reason", " "],
        vec!["--routing", "sol/ultra", "--reason", "x"],
    ] {
        let mut args = vec![
            "unit", "add", "fix", "--track", "core", "--brief", &brief, "--fixes", "origin",
        ];
        args.extend(extra);
        let out = call(p, &args, false);
        assert!(out.stderr.contains("invalid_argument"), "{}", out.stderr);
        assert_eq!(snapshot(p), before);
        assert!(!p.join("routing/fix.fix.json").exists());
    }
    let out = call(
        p,
        &[
            "unit",
            "add",
            "other",
            "--track",
            "core",
            "--brief",
            &brief,
            "--routing",
            "sol/high",
            "--reason",
            "x",
        ],
        false,
    );
    assert!(out.stderr.contains("invalid_argument"), "{}", out.stderr);
    assert_eq!(snapshot(p), before);
}

use axiom::codex::routing::{self, Effort, Risk, RoutingSnapshot, Rule, Tier};
fn parent(p: &Path, tier: Tier, effort: Effort, risk: Risk) {
    routing::write_snapshot(
        p,
        &RoutingSnapshot {
            unit: "origin".into(),
            attempt_id: "a".into(),
            role: "worker".into(),
            tier: Some(tier),
            effort: Some(effort),
            risk: Some(risk),
            model: String::new(),
            rule: Rule::Brief,
            reason: String::new(),
            settings_version: None,
        },
    )
    .unwrap();
}
fn exception(p: &Path, brief: &str, route: &str, reason: &str) -> Output {
    call(
        p,
        &[
            "unit",
            "add",
            "fix",
            "--track",
            "core",
            "--brief",
            brief,
            "--fixes",
            "origin",
            "--routing",
            route,
            "--reason",
            reason,
        ],
        true,
    )
}
#[test]
fn sol_xhigh_without_failed_rounds_stays_on_sol() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Sol, Effort::Xhigh, Risk::Standard);
    let o = add(p, "fix", &b, Some("origin"), true);
    assert_eq!(o.exit_code, 0, "{}", o.stderr);
    let v: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["routing"]["tier"], "sol");
    assert_eq!(v["routing"]["effort"], "xhigh");
    assert!(fs::read_to_string(b)
        .unwrap()
        .starts_with("GOAL g\nTIER sol\nEFFORT xhigh\n"));
}
#[test]
fn parent_from_map_when_no_snapshot() {
    for (lines, snap, expected) in [
        (
            "  default sol/high standard reason\n  origin terra/medium trivial reason",
            false,
            "high",
        ),
        ("  default sol/high standard reason", false, "xhigh"),
        ("  default sol/high standard reason", true, "high"),
    ] {
        let (d, b) = setup();
        let p = d.path();
        assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
        fs::write(p.join("modules.md"),format!("## core\nPURPOSE x\nPATHS src/a\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\nROUTING\n{lines}\n")).unwrap();
        if snap {
            parent(p, Tier::Terra, Effort::Medium, Risk::Trivial);
        }
        let o = add(p, "fix", &b, Some("origin"), true);
        assert_eq!(o.exit_code, 0, "{}", o.stderr);
        let v: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
        assert_eq!(v["routing"]["tier"], "sol");
        assert_eq!(v["routing"]["effort"], expected);
    }
}
#[test]
fn explicit_exception() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Sol, Effort::Xhigh, Risk::Standard);
    let o = exception(p, &b, "astra/high", "needs astra");
    assert_eq!(o.exit_code, 0, "{}", o.stderr);
    let v: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["routing"]["rule"], "plan_exception");
    assert_eq!(v["routing"]["reason"], "needs astra");
    assert_eq!(v["routing"]["tier"], "astra");
    assert_eq!(v["routing"]["effort"], "high");
    let r = routing::read_fix(p, "fix").unwrap().unwrap();
    assert_eq!(
        (r.tier, r.effort, r.rule, r.reason.as_str()),
        (
            Tier::Astra,
            Effort::High,
            Rule::PlanException,
            "needs astra"
        )
    );
    assert!(fs::read_to_string(b)
        .unwrap()
        .starts_with("GOAL g\nTIER astra\nEFFORT high\n"));
}
#[test]
fn exception_rubric_violation() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Sol, Effort::Xhigh, Risk::Parser);
    let before = snapshot(p);
    let o = exception(p, &b, "terra/medium", "x");
    assert!(o.stderr.contains("routing_rubric"), "{}", o.stderr);
    assert_eq!(snapshot(p), before);
}
#[test]
fn saturated_parent() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Astra, Effort::Max, Risk::Standard);
    let before = snapshot(p);
    let o = add(p, "fix", &b, Some("origin"), false);
    assert!(o.stderr.contains("escalation_saturated"), "{}", o.stderr);
    assert_eq!(snapshot(p), before);
    assert!(routing::read_fix(p, "fix").unwrap().is_none());
    let o = exception(p, &b, "astra/max", "x");
    assert_eq!(o.exit_code, 0, "{}", o.stderr);
}
#[test]
fn brief_line_mismatch() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    parent(p, Tier::Sol, Effort::Xhigh, Risk::Standard);
    fs::write(&b, "GOAL g\nTIER astra\nSCOPE src/a\nVERIFY echo ok\n").unwrap();
    let before = snapshot(p);
    let o = add(p, "fix", &b, Some("origin"), false);
    assert!(o.stderr.contains("routing_mismatch"), "{}", o.stderr);
    assert_eq!(snapshot(p), before);
    fs::write(
        &b,
        "GOAL g\nTIER sol\nEFFORT xhigh\nSCOPE src/a\nVERIFY echo ok\n",
    )
    .unwrap();
    let o = add(p, "fix", &b, Some("origin"), false);
    assert_eq!(o.exit_code, 0, "{}", o.stderr);
    let t = fs::read_to_string(b).unwrap();
    assert_eq!(t.matches("TIER ").count(), 1);
    assert_eq!(t.matches("EFFORT ").count(), 1);
}
#[test]
fn duplicate_add_writes_no_record() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    let before = snapshot(p);
    assert_ne!(add(p, "origin", &b, Some("origin"), false).exit_code, 0);
    assert_eq!(snapshot(p), before);
    assert!(routing::read_fix(p, "origin").unwrap().is_none());
}
#[test]
fn concurrent_adds_one_record() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    let r = std::thread::scope(|s| {
        let a = s.spawn(|| add(p, "one", &b, Some("origin"), false));
        let c = s.spawn(|| add(p, "two", &b, Some("origin"), false));
        [a.join().unwrap(), c.join().unwrap()]
    });
    assert_eq!(r.iter().filter(|o| o.exit_code == 0).count(), 1);
    assert_eq!(
        ["one", "two"]
            .iter()
            .filter(|id| routing::read_fix(p, id).unwrap().is_some())
            .count(),
        1
    );
}
#[test]
fn third_round_unchanged() {
    let (d, b) = setup();
    let p = d.path();
    assert_eq!(add(p, "origin", &b, None, false).exit_code, 0);
    assert_eq!(add(p, "one", &b, Some("origin"), false).exit_code, 0);
    assert_eq!(add(p, "two", &b, Some("one"), false).exit_code, 0);
    for unit in ["one", "two"] {
        record_implementation(p, unit);
    }
    let before = snapshot(p);
    let o = add(p, "three", &b, Some("two"), false);
    assert!(o.stderr.contains("fix_rounds"), "{}", o.stderr);
    assert_eq!(snapshot(p), before);
    assert!(routing::read_fix(p, "three").unwrap().is_none());
    assert_eq!(fixed_unit(p, "two").unwrap().as_deref(), Some("one"));
}

fn record_implementation(store: &Path, unit: &str) {
    append_evidence(store, unit, &Evidence {
        kind:"run".into(), command:"fixture".into(), exit_code:0,
        commit:String::new(), ts:"fixture".into(),
    }).unwrap();
}

#[test]
fn fix_round_limit_counts_implementation_even_if_lint_prevents_run_receipt() {
    use axiom::orch::events::{append_event, WORKER_STARTED};
    let (dir, brief) = setup();
    let p = dir.path();
    ok(p, &["unit", "add", "origin", "--track", "core", "--brief", &brief], false);
    let matrix_brief = p.join("matrix.md");
    fs::write(&matrix_brief, "GOAL g\nRISK trivial\nSCOPE src/a\nVERIFY echo ok\nCONTRACT checks x\nTEST_MATRIX\nred | failure | src/a::case | checks x | echo failure\n").unwrap();
    let matrix_brief = matrix_brief.to_str().unwrap();
    let result = add(p, "red-refused", matrix_brief, Some("origin"), false);
    assert_eq!(result.exit_code, 0, "{result:?}");
    // An older bridge reported a worker start and only then rejected a missing RED.
    append_event(p, WORKER_STARTED, None, Some("red-refused"),
        serde_json::json!({"attempt":"1-rejected"})).unwrap();
    let result = add(p, "brief-refused", &brief, Some("red-refused"), false);
    assert_eq!(result.exit_code, 0, "{result:?}");
    let linted = add(p, "lint-refused", matrix_brief, Some("brief-refused"), false);
    assert_eq!(linted.exit_code, 0, "pre-implementation refusals must leave room for a fix: {linted:?}");
    append_evidence(p, "lint-refused", &Evidence {
        kind:"red".into(), command:"1-lint|red|echo failure".into(), exit_code:101,
        commit:"tree:fixture".into(), ts:"fixture".into(),
    }).unwrap();
    for _ in 0..2 {
        append_event(p, WORKER_STARTED, None, Some("lint-refused"),
            serde_json::json!({"attempt":"1-lint"})).unwrap();
    }
    let result = add(p, "implemented", &brief, Some("lint-refused"), false);
    assert_eq!(result.exit_code, 0, "{result:?}");
    record_implementation(p, "implemented");
    let blocked = add(p, "third", &brief, Some("implemented"), false);
    assert!(blocked.stderr.starts_with("error: fix_rounds:")
        && blocked.stderr.contains("lint-refused, implemented")
        && !blocked.stderr.contains("brief-refused") && !blocked.stderr.contains("red-refused"),
        "two distinct implementation rounds must exhaust the original cap: {blocked:?}");
}

fn dispatch_fixture() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf, axiom::bridge::Bridge) {
    dispatch_fixture_with_fake_flags(&[])
}

fn dispatch_fixture_with_fake_flags(flags: &[&str]) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf, axiom::bridge::Bridge) {
    let d = tempfile::tempdir().unwrap();
    let repo = d.path().join("repo");
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::write(repo.join("src/mod.py"), "fixture").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "src/mod.py"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "fixture",
        ],
    ] {
        assert!(axiom::base::proc::cmd("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap()
            .success());
    }
    let p = axiom::orch::store_for(d.path(), "demo").unwrap();
    fs::create_dir_all(&p).unwrap();
    ok(&p, &["init"], false);
    fs::write(
        p.join("modules.md"),
        "## core\nPURPOSE x\nPATHS src/mod.py\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n",
    )
    .unwrap();
    let log = d.path().join("codex.log");
    let wrapper = d.path().join("fake.py");
    fs::write(&wrapper,"import os,runpy,sys\nos.environ['FAKE_CODEX_LOG']=sys.argv[1]\nos.environ['FAKE_CODEX_MODELS']='gpt-6.2-sol,gpt-6.2-astra'\nsys.argv=sys.argv[2:]\nrunpy.run_path(sys.argv[0],run_name='__main__')\n").unwrap();
    let mut cfg = axiom::bridge::Config::from_home(Some(d.path().into()));
    let mut cmd = vec![
        common::python(),
        wrapper.to_string_lossy().into_owned(),
        log.to_string_lossy().into_owned(),
        common::repo_root()
            .join("tests/fakes/fake_codex.py")
            .to_string_lossy()
            .into_owned(),
    ];
    cmd.extend(flags.iter().map(|flag| flag.to_string()));
    cfg.codex = Ok(cmd);
    cfg.wsl = None;
    cfg.on_windows = false;
    (d, repo, p, axiom::bridge::Bridge::new(cfg))
}

fn dispatch_brief(store: &Path, unit: &str, verify: &str) -> String {
    let path = store.join(format!("{unit}.brief"));
    let risk = if unit == "origin" { "RISK novel\n" } else { "" };
    fs::write(&path, format!("GOAL g\n{risk}SCOPE src/mod.py\nVERIFY {verify}\n")).unwrap();
    path.to_string_lossy().into_owned()
}

fn ensure_dispatch_arena(store: &Path, unit: &str) {
    if unit_brief(store, unit).unwrap().risk.as_deref() == Some("novel")
        && axiom::engine::arena::active(store, unit).unwrap().is_none()
    {
        arena_fixture::close_design(store, unit);
    }
}

fn dispatch(bridge: &axiom::bridge::Bridge, repo: &Path, unit: &str) -> serde_json::Value {
    let store = axiom::orch::store_for(repo.parent().unwrap(), "demo").unwrap();
    ensure_dispatch_arena(&store, unit);
    let result = axiom::bridge::call(
        bridge,
        "codex_run",
        &serde_json::json!({"project":"demo","unit":unit,"role":"terra","cwd":repo}),
    )["structuredContent"]
        .clone();
    if result["state"] == "failed" {
        let tree = axiom::orch::snapshot(repo, &["src/mod.py".into()]);
        fs::write(
            store.join(format!("reports/{unit}.verdict.json")),
            serde_json::json!({
                "unit": unit, "tree": tree, "verdict":"fail",
                "findings":[{"class":"real_defect","severity":"major","text":"fixture VERIFY regression"}]
            }).to_string(),
        ).unwrap();
    }
    result
}

fn gate_worker(brief: &str, gate: &Path) {
    let text = fs::read_to_string(brief).unwrap();
    fs::write(brief, format!("{text}CONTEXT\nFAKE_GATE {}\n", gate.display())).unwrap();
}

fn wait_for_turn(log: &Path, run: &std::thread::ScopedJoinHandle<'_, serde_json::Value>) {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if fs::read_to_string(log).is_ok_and(|raw| raw.contains("\"turn/start\"")) {
            return;
        }
        assert!(!run.is_finished() && Instant::now() < deadline, "worker did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn assert_dispatch(log: &Path, model: &str, effort: &str) {
    let raw = fs::read_to_string(log).unwrap();
    let last = |method: &str, field: &str| {
        raw.lines().rev()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .find(|entry| entry["method"] == method)
            .unwrap()["params"][field].clone()
    };
    assert_eq!(last("thread/start", "model"), model, "launched model");
    assert_eq!(last("turn/start", "effort"), effort, "launched effort");
}

#[test]
#[cfg(debug_assertions)]
fn parent_dispatch_after_interruption_uses_original_shared_brief() {
    let (dir, repo, store, bridge) = dispatch_fixture();
    let brief = dispatch_brief(&store, "origin", "echo ok");
    let before = fs::read(&brief).unwrap();
    assert_eq!(add(&store, "origin", &brief, None, false).exit_code, 0);
    parent(&store, Tier::Sol, Effort::Xhigh, Risk::Novel);
    ensure_dispatch_arena(&store, "origin");
    crash_add_fix(&store, &brief, "fix_brief", &["--routing", "astra/xhigh", "--reason", "recorded judgement"]);
    assert_ne!(fs::read(&brief).unwrap(), before, "shared brief rewrite must be reached");
    let result = dispatch(&bridge, &repo, "origin");
    assert_eq!(result["model"], "gpt-6.2-sol", "parent dispatch must keep its original route: {result}");
    assert_dispatch(&dir.path().join("codex.log"), "gpt-6.2-sol", "xhigh");
    assert_eq!(fs::read(&brief).unwrap(), before);
    assert!(evidence(&store, "fix").unwrap().is_empty());
}

#[test]
fn astra_escalation_requires_recorded_judgement_or_two_failed_sol_rounds() {
    let (d, repo, store, bridge) = dispatch_fixture();
    let log = d.path().join("codex.log");
    let origin = dispatch_brief(&store, "origin", "exit 1");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    let first = dispatch(&bridge, &repo, "origin");
    assert_eq!(first["state"], "failed", "origin must fail VERIFY: {first}");
    assert_dispatch(&log, "gpt-6.2-sol", "xhigh");

    let fix = dispatch_brief(&store, "fix1", "exit 1");
    let out = add(&store, "fix1", &fix, Some("origin"), false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let record = routing::read_fix(&store, "fix1").unwrap().unwrap();
    assert_eq!((record.tier, record.effort), (Tier::Sol, Effort::Xhigh),
        "one failed Sol round must stay on Sol");
    let second = dispatch(&bridge, &repo, "fix1");
    assert_eq!(second["state"], "failed", "first fix must fail VERIFY: {second}");
    assert_dispatch(&log, "gpt-6.2-sol", "xhigh");

    let fix = dispatch_brief(&store, "fix2", "echo ok");
    let out = add(&store, "fix2", &fix, Some("fix1"), false);
    assert_eq!(out.exit_code, 0, "a generated fix must carry the parent risk: {}", out.stderr);
    let record = routing::read_fix(&store, "fix2").unwrap().unwrap();
    assert_eq!((record.tier, record.effort, record.rule), (Tier::Astra, Effort::Xhigh, Rule::FixEscalation),
        "two failed Sol rounds on the fix chain permit Astra");
    let last = dispatch(&bridge, &repo, "fix2");
    assert_eq!(last["state"], "built", "{last}");
    assert_dispatch(&log, "gpt-6.2-astra", "xhigh");
}

#[test]
fn successful_round_does_not_count_as_a_sol_failure() {
    let (d, repo, store, bridge) = dispatch_fixture();
    let origin = dispatch_brief(&store, "origin", "echo ok");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    let result = dispatch(&bridge, &repo, "origin");
    assert_eq!(result["state"], "built", "{result}");
    let fix = dispatch_brief(&store, "fix", "exit 1");
    let out = add(&store, "fix", &fix, Some("origin"), false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let failed = dispatch(&bridge, &repo, "fix");
    assert_eq!(failed["state"], "failed", "{failed}");
    let routes = axiom::orch::receipts::read_routing(&store).unwrap();
    for (unit, report) in [("origin", result), ("fix", failed)] {
        assert!(routes.iter().any(|route| route.unit == unit
            && report["attempt_id"] == route.attempt && route.tier.as_deref() == Some("sol")),
            "{unit} must have matching Sol routing evidence");
    }
    let next = dispatch_brief(&store, "next", "echo ok");
    let out = add(&store, "next", &next, Some("fix"), false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let record = routing::read_fix(&store, "next").unwrap().unwrap();
    assert_eq!((record.tier, record.effort), (Tier::Sol, Effort::Xhigh),
        "one success and one failure on an evidenced chain must stay on Sol");
    let next = dispatch(&bridge, &repo, "next");
    assert_eq!(next["state"], "built", "{next}");
    assert_dispatch(&d.path().join("codex.log"), "gpt-6.2-sol", "xhigh");
}

#[test]
fn routing_receipt_io_failure_resumes_the_same_sol_round() {
    for name in ["routing.jsonl", "routing.lock"] {
        let (d, repo, store, bridge) = dispatch_fixture();
        let origin = dispatch_brief(&store, "origin", "exit 1");
        let gate = d.path().join("finish-turn");
        gate_worker(&origin, &gate);
        assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
        ensure_dispatch_arena(&store, "origin");
        let blocked = store.join("receipts").join(name);
        let stopped = std::thread::scope(|scope| {
            let run = scope.spawn(|| dispatch(&bridge, &repo, "origin"));
            wait_for_turn(&d.path().join("codex.log"), &run);
            fs::create_dir(&blocked).unwrap();
            fs::write(&gate, "go").unwrap();
            run.join().unwrap()
        });
        assert_eq!(stopped["error"]["kind"], "io",
            "{name}: routing receipt IO must stop before settling: {stopped}");
        let attempt = routing::read_snapshot(&store, "origin").unwrap().unwrap().attempt_id;
        let receipts = fs::read_to_string(store.join("receipts/attempts.jsonl")).unwrap();
        assert!(receipts.lines().all(|line| {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            row["attempt_id"] != attempt || row["kind"] != "settle"
        }), "{name}: attempt was settled before the routing receipt");
        fs::remove_dir(&blocked).unwrap();
        let resumed = dispatch(&bridge, &repo, "origin");
        assert_eq!(resumed["state"], "failed", "{name}: {resumed}");
        assert_eq!(resumed["attempt_id"], attempt, "{name}: resume the same attempt");
        let routes = axiom::orch::receipts::read_routing(&store).unwrap();
        assert_eq!(routes.iter().filter(|r| r.unit == "origin" && r.attempt == attempt).count(), 1, "{name}");
        let calls = fs::read_to_string(d.path().join("codex.log")).unwrap();
        assert_eq!(calls.lines().filter(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["method"] == "turn/start"
        }).count(), 1, "{name}: recovery must not run the worker again");

        if name == "routing.lock" {
            let fix = dispatch_brief(&store, "fix", "exit 1");
            let out = add(&store, "fix", &fix, Some("origin"), false);
            assert_eq!(out.exit_code, 0, "{}", out.stderr);
            let failed = dispatch(&bridge, &repo, "fix");
            assert_eq!(failed["state"], "failed", "{failed}");
            let next = dispatch_brief(&store, "next", "echo ok");
            let out = add(&store, "next", &next, Some("fix"), false);
            assert_eq!(out.exit_code, 0, "{}", out.stderr);
            let record = routing::read_fix(&store, "next").unwrap().unwrap();
            assert_eq!(record.tier, Tier::Astra, "the recovered Sol failure must count once for escalation");
        }
    }
}

#[test]
#[cfg(windows)]
fn routing_receipt_failure_with_blocked_claim_write_resumes_the_checkpoint() {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, repo, store, bridge) = dispatch_fixture();
    let gate = dir.path().join("finish-turn");
    let brief = dispatch_brief(&store, "origin", "exit 1");
    gate_worker(&brief, &gate);
    assert_eq!(add(&store, "origin", &brief, None, false).exit_code, 0);
    ensure_dispatch_arena(&store, "origin");
    let blocked = store.join("receipts/routing.jsonl");
    let log = dir.path().join("codex.log");
    let (stopped, claims) = std::thread::scope(|scope| {
        let run = scope.spawn(|| dispatch(&bridge, &repo, "origin"));
        wait_for_turn(&log, &run);
        fs::create_dir(&blocked).unwrap();
        let claims = fs::OpenOptions::new().read(true).share_mode(3).open(store.join("claims.tsv"));
        fs::write(&gate, "go").unwrap();
        (run.join().unwrap(), claims.unwrap())
    });
    assert_eq!(stopped["error"]["kind"], "io", "both writes must fail before settlement: {stopped}");
    let checkpoint: serde_json::Value = serde_json::from_slice(&fs::read(store.join("checkpoints/origin.json")).unwrap()).unwrap();
    assert_eq!(checkpoint["pid"], 0, "suspension must reach its checkpoint write");
    assert_eq!(checkpoint["stage"], "worker_done");
    drop(claims);
    fs::remove_dir(&blocked).unwrap();
    let recovered = dispatch(&bridge, &repo, "origin");
    assert_eq!(recovered["attempt_id"], checkpoint["attempt_id"],
        "a failed claims.tsv write must allow the same checkpoint to resume: {recovered}");
    assert_eq!(recovered["state"], "failed", "{recovered}");
    assert_eq!(fs::read_to_string(log).unwrap().matches("\"turn/start\"").count(), 1);
    assert_eq!(axiom::orch::receipts::read_routing(&store).unwrap().len(), 1);
}

#[test]
fn bridge_role_spend_preserves_unknown_codex_tokens() {
    let (_d, repo, store, bridge) = dispatch_fixture_with_fake_flags(&["--fake-usage=none"]);
    let origin = dispatch_brief(&store, "origin", "exit 1");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    let report = dispatch(&bridge, &repo, "origin");
    assert_eq!(report["state"], "failed", "{report}");
    let events = axiom::orch::events::read_events(&store, 0).unwrap();
    let rows: Vec<_> = events.iter().filter(|e| e.kind == "role_spend"
        && e.data["call"] == "codex_run" && e.data["attempt_id"] == report["attempt_id"]).collect();
    assert_eq!(rows.len(), 1);
    for field in ["input_tokens", "output_tokens", "usd"] {
        assert_eq!(rows[0].data.get(field), Some(&serde_json::Value::Null),
            "missing Bridge Codex {field} must be recorded as null");
    }
}

fn two_failed_rounds() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf, axiom::bridge::Bridge, String) {
    let (d, repo, store, bridge) = dispatch_fixture();
    let origin = dispatch_brief(&store, "origin", "exit 1");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    let result = dispatch(&bridge, &repo, "origin");
    assert_eq!(result["state"], "failed", "{result}");
    let first = dispatch_brief(&store, "fix", "exit 1");
    let out = exception(&store, &first, "sol/max", "reproduce with Sol");
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let result = dispatch(&bridge, &repo, "fix");
    assert_eq!(result["state"], "failed", "{result}");
    let attempt = result["attempt_id"].as_str().unwrap().to_owned();
    (d, repo, store, bridge, attempt)
}

#[test]
fn unreadable_attempt_evidence_refuses_before_fix_persistence() {
    let (_d, _, store, _, _) = two_failed_rounds();
    let attempt_log = store.join("receipts/attempts.jsonl");
    fs::write(attempt_log, "invalid attempt evidence\n").unwrap();
    let next = dispatch_brief(&store, "next", "echo ok");
    let before = snapshot(&store);
    let out = add(&store, "next", &next, Some("fix"), false);
    assert!(out.exit_code != 0 && out.stderr.contains("attempts.jsonl"),
        "invalid attempt evidence must refuse the fix: {out:?}");
    assert_eq!(snapshot(&store), before);
}

#[test]
fn stale_attempt_on_fix_chain_does_not_count_as_a_failure() {
    let (d, repo, store, bridge, second_attempt) = two_failed_rounds();
    let mut origin = routing::read_snapshot(&store, "origin").unwrap().unwrap();
    origin.attempt_id = second_attempt;
    routing::write_snapshot(&store, &origin).unwrap();
    let next = dispatch_brief(&store, "next", "echo ok");
    let out = add(&store, "next", &next, Some("fix"), false);
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let record = routing::read_fix(&store, "next").unwrap().unwrap();
    assert_eq!(record.tier, Tier::Sol, "another unit's attempt must not count");
    let result = dispatch(&bridge, &repo, "next");
    assert_eq!(result["state"], "built", "{result}");
    assert_dispatch(&d.path().join("codex.log"), "gpt-6.2-sol", "max");
}

#[test]
fn recorded_judgement_can_launch_astra_without_failed_rounds() {
    let (d, repo, store, bridge) = dispatch_fixture();
    let origin = dispatch_brief(&store, "origin", "echo ok");
    assert_eq!(add(&store, "origin", &origin, None, false).exit_code, 0);
    parent(&store, Tier::Sol, Effort::Xhigh, Risk::Novel);
    let fix = dispatch_brief(&store, "fix", "echo ok");
    let result = exception(&store, &fix, "astra/high", "owner authorised Astra");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let record = routing::read_fix(&store, "fix").unwrap().unwrap();
    assert_eq!((record.tier, record.rule, record.reason.as_str()),
        (Tier::Astra, Rule::PlanException, "owner authorised Astra"));
    let result = dispatch(&bridge, &repo, "fix");
    assert_eq!(result["state"], "built", "{result}");
    assert_dispatch(&d.path().join("codex.log"), "gpt-6.2-astra", "high");
}
