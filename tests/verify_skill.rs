mod common;

use axiom::{base::proc, cli::setup, orch::forensics, verify_harness};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};

struct Project {
    temp: tempfile::TempDir,
    repo: PathBuf,
    store: PathBuf,
}

impl Project {
    fn new() -> Self {
        let temp = common::temp();
        let repo = temp.path().join("repo");
        let store = temp.path().join("orchestrate/project");
        fs::create_dir_all(repo.join(".axiom")).unwrap();
        git(&repo, &["init", "-q"]);
        fs::write(repo.join("app.txt"), "fixture").unwrap();
        git(&repo, &["add", "app.txt"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "base",
            ],
        );
        let setup = json!({"version":1,"steps":[{"id":"index","argv":["unused"]}]});
        fs::write(repo.join(setup::MANIFEST), setup.to_string()).unwrap();
        Self { temp, repo, store }
    }

    fn declare(&self, cleanup: &str, mode: &str, add_driver: bool) {
        let script = self.repo.join("fixture.py");
        fs::write(
            &script,
            format!(
                r#"
import os, pathlib, sys
out = pathlib.Path(os.environ['AXIOM_VERIFY_OUT'])
stage = sys.argv[1]
if stage == 'launch':
    (out / 'app').write_text('ready')
elif stage == 'doctor':
    assert (out / 'app').read_text() == 'ready'
elif stage == 'drive':
    assert os.environ['AXIOM_VERIFY_FEATURE'] == 'open'
    (out / 'action').write_text('open')
elif stage == 'evidence':
    assert (out / 'action').read_text() == 'open'
    (out / 'proof.txt').write_text('opened the fixture')
    print('{{"end_state":"opened","writes":false}}')
elif stage == 'cleanup':
    (out / 'app').unlink()
    {cleanup}
"#
            ),
        )
        .unwrap();
        let driver = |stage| json!([common::python(), "fixture.py", stage]);
        let mut manifest = json!({
            "mode":mode,"surface":"cli",
            "features":{"open":{"name":"Open","purpose":"Open the fixture.","entry":"Run open."}},
            "artifact":"proof.txt"
        });
        if add_driver {
            manifest["commands"] = json!({
                "launch":driver("launch"),"doctor":driver("doctor"),"drive":driver("drive"),
                "evidence":driver("evidence"),"cleanup":driver("cleanup")
            });
        }
        fs::write(
            self.repo.join(".axiom/verify-project.json"),
            manifest.to_string(),
        )
        .unwrap();
    }

    fn cli_setup(&self) -> Output {
        self.setup_command().output().unwrap()
    }

    fn setup_command(&self) -> std::process::Command {
        let mut command = proc::cmd(env!("CARGO_BIN_EXE_axiom"));
        command
            .args(["orch", "--store"])
            .arg(&self.store)
            .args(["setup", "start", "--repo"])
            .arg(&self.repo)
            .env("AXIOM_HOME", self.temp.path());
        command
    }

    fn rerun_harness(&self) -> axiom::base::Res<Option<Value>> {
        verify_harness::setup(
            &self.store,
            &self.repo,
            None,
            &verify_harness::Execution {
                timeout: std::time::Duration::from_secs(30),
                clock: &std::time::Instant::now,
                lease: &|_| Ok(()),
                control: &(),
            },
        )
    }

    fn prove(&self) -> axiom::base::Res<Option<Value>> {
        let _steps = setup::start(&self.store, &self.repo)?;
        verify_harness::proof(&self.store)
    }
}

fn git(path: &Path, args: &[&str]) {
    let out = proc::cmd("git")
        .args(args)
        .current_dir(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn setup_without_verify_path_generates_and_proves_once() {
    let p = Project::new();
    p.declare("pass", "change", true);
    let first = p.cli_setup();
    let result = serde_json::from_slice::<Value>(&first.stdout).unwrap_or(Value::Null);
    assert!(
        first.status.success()
            && result.as_array().is_some_and(|steps| steps
                .iter()
                .any(|s| s["id"] == "verify-harness" && s["state"] == "succeeded")),
        "CLI setup must execute the verify-harness builtin: {first:?}"
    );
    assert!(p.repo.join(".axiom/verify/SKILL.md").is_file());
    let proof = verify_harness::proof(&p.store).unwrap().unwrap();
    let again = p.cli_setup();
    assert!(again.status.success());
    assert_eq!(verify_harness::proof(&p.store).unwrap(), Some(proof));
    assert_eq!(
        fs::read_dir(p.store.join("verify/runs")).unwrap().count(),
        1
    );
}

#[test]
fn generated_skill_proof_run_recorded() {
    let p = Project::new();
    p.declare("pass", "change", true);
    let result = p.prove();
    assert!(
        matches!(&result, Ok(Some(r)) if r["e04_proof"]["status"] == "PASS"),
        "setup must record a passing proof: {result:?}"
    );
    let proof = verify_harness::proof(&p.store).unwrap().unwrap();
    let checks = proof["e04_proof"]["checks"].as_array().unwrap();
    assert_eq!(
        checks
            .iter()
            .map(|x| x["check"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["launch", "doctor", "drive", "evidence", "cleanup"]
    );
    assert!(checks.iter().all(|x| x["status"] == "PASS"));
    let artifact = p
        .store
        .join(proof["e04_proof"]["artifact"].as_str().unwrap());
    assert_eq!(fs::read_to_string(&artifact).unwrap(), "opened the fixture");
    fs::write(&artifact, "changed").unwrap();
    assert!(
        verify_harness::proof(&p.store).is_err(),
        "tampered proof must fail closed"
    );
}

#[test]
fn evidence_survives_cleanup() {
    let p = Project::new();
    p.declare("(out / 'proof.txt').unlink()", "change", true);
    let recorded = p.prove();
    assert!(
        matches!(&recorded, Ok(Some(r)) if r["e04_proof"]["status"] == "FAIL"
        && r.to_string().contains("evidence did not survive cleanup")),
        "losing evidence must fail the proof: {recorded:?}"
    );
}

#[test]
fn generated_harness_must_have_launch_doctor_drive_evidence_cleanup() {
    let p = Project::new();
    p.declare("pass", "change", false);
    let outcome = p.prove();
    assert!(
        matches!(&outcome, Ok(Some(r)) if r["e04_proof"]["status"] == "NOT_RUN"
        && r["e05_limits"]["not_run"].as_array().is_some_and(|checks| checks.len() == 5)),
        "every missing lifecycle tool must be recorded: {outcome:?}"
    );
    assert!(!p.repo.join(".axiom/verify").exists());
}

#[test]
fn concurrent_setup_publishes_one_proof_and_repairs_missing_state() {
    let p = Project::new();
    p.declare("pass", "change", true);
    let start = || {
        setup::start(&p.store, &p.repo)
            .unwrap()
            .into_iter()
            .find(|step| step.id == "verify-harness")
            .unwrap()
    };
    let outcomes = std::thread::scope(|scope| {
        let a = scope.spawn(start);
        let b = scope.spawn(start);
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert!(
        outcomes
            .iter()
            .all(|step| matches!(step.state.as_str(), "running" | "succeeded"))
            && outcomes.iter().any(|step| step.state == "succeeded"),
        "concurrent setup must report the active or successful builtin: {outcomes:?}"
    );
    let proof = verify_harness::proof(&p.store).unwrap().unwrap();
    assert_eq!(proof["e04_proof"]["status"], "PASS");
    assert!(p.cli_setup().status.success());
    fs::remove_file(p.store.join("setup/verify-harness.json")).unwrap();
    assert!(p.cli_setup().status.success());
    assert_eq!(verify_harness::proof(&p.store).unwrap(), Some(proof));
    assert_eq!(
        setup::status(&p.store)
            .unwrap()
            .into_iter()
            .find(|step| step.id == "verify-harness")
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        fs::read_dir(p.store.join("verify/runs")).unwrap().count(),
        1
    );
}

#[test]
fn existing_e2e_is_detected_without_generating_a_skill() {
    let p = Project::new();
    fs::write(p.repo.join("playwright.config.ts"), "").unwrap();
    p.declare("pass", "change", true);
    let detected = verify_harness::detect(&p.repo);
    assert!(
        matches!(detected, Some(h) if h.dir == p.repo),
        "an existing project e2e entry must be detected"
    );
    assert!(p.cli_setup().status.success());
    assert_eq!(
        verify_harness::proof(&p.store).unwrap().unwrap()["e04_proof"]["status"],
        "PASS",
        "a mapped e2e driver must actually prove a feature"
    );
    assert!(!p.repo.join(".axiom/verify").exists());
}

#[test]
fn generation_module_offered_without_project_declaration() {
    let p = Project::new();
    let offer = verify_harness::generation_module(&p.repo);
    assert!(
        matches!(&offer, Ok(Some(_))),
        "a project without a declaration or harness must get a generation module: {offer:?}"
    );
    let offer = offer.unwrap().unwrap();
    let problems = axiom::orch::lint_map(&offer, None, Some(&p.repo));
    assert!(
        problems.is_empty(),
        "the offered module must pass map lint: {problems:?}"
    );
    let map = axiom::orch::parse_map(&offer).unwrap();
    assert_eq!(map.modules.len(), 1);
    let module = &map.modules[0];
    assert_eq!(module.paths, [".axiom/verify/"]);
    assert_eq!(
        module.accept_command, "axiom orch setup prove --repo .",
        "the generation ACCEPT must call the required proof entry"
    );

    let e2e = p.repo.join("playwright.config.ts");
    fs::write(&e2e, "").unwrap();
    assert!(
        matches!(verify_harness::generation_module(&p.repo), Ok(Some(_))),
        "an unmapped e2e configuration must still offer verification"
    );
    fs::remove_file(e2e).unwrap();
    let skill = p.repo.join(".axiom/verify/SKILL.md");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::write(skill, "# Fixture verify skill").unwrap();
    assert!(
        matches!(verify_harness::generation_module(&p.repo), Ok(None)),
        "an existing verification skill must suppress the generation offer"
    );
}

#[test]
fn required_setup_proof_replays_legacy_evidence_as_a_journey() {
    let p = Project::new();
    p.declare("pass", "change", true);
    p.prove().unwrap().unwrap();
    let result = setup::prove(&p.store, &p.repo);
    let proof = verify_harness::proof(&p.store).unwrap().unwrap();
    assert!(
        matches!(&result, Ok(step) if step.state == "succeeded")
            && proof["e04_proof"]["end_state"] == "opened"
            && proof["e04_proof"]["writes"] == false
            && proof["e04_proof"]["journey_stdout"].is_string(),
        "strict setup must retain a journey even after a legacy setup run: {result:?}, {proof:?}"
    );
}

#[test]
fn required_setup_proof_rejects_missing_invalid_or_overwritten_journey() {
    for (case, observation, cleanup) in [
        ("missing", "", "pass"),
        ("invalid", "print('invalid JSON')", "pass"),
        (
            "unchecked",
            r#"print('{"end_state":"opened","writes":true}')"#,
            "pass",
        ),
        (
            "overwritten",
            r#"print('{"end_state":"opened","writes":false}')"#,
            r#"(out / 'evidence.stdout').write_text('{"end_state":"different","writes":false}')"#,
        ),
    ] {
        let p = Project::new();
        p.declare(cleanup, "change", true);
        let script = p.repo.join("fixture.py");
        let source = fs::read_to_string(&script).unwrap();
        let source = source
            .lines()
            .map(|line| {
                if line.trim_start().starts_with("print(") {
                    format!("    {observation}")
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(script, source).unwrap();
        let result = setup::prove(&p.store, &p.repo);
        assert!(
            matches!(&result, Err(e) if e.kind == "missing_check")
                && verify_harness::proof(&p.store).unwrap().unwrap()["e04_proof"]["status"]
                    == "FAIL",
            "strict setup must reject {case} journey evidence: {result:?}"
        );
    }
}

#[test]
fn required_setup_proof_accepts_registered_writer_checkout_only() {
    let p = Project::new();
    p.declare("pass", "change", true);
    git(&p.repo, &["add", "."]);
    git(
        &p.repo,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "add driver",
        ],
    );
    let writers = p.store.join("writer-worktrees");
    let writer = writers.join("prove-unit");
    fs::create_dir_all(&writers).unwrap();
    git(
        &p.repo,
        &[
            "worktree",
            "add",
            "--detach",
            writer.to_str().unwrap(),
            "HEAD",
        ],
    );
    let result = setup::prove(&p.store, &writer);
    assert!(
        matches!(&result, Ok(step) if step.state == "succeeded")
            && verify_harness::proof(&p.store).unwrap().unwrap()["e04_proof"]["status"] == "PASS",
        "strict setup must accept the registered writer layout: {result:?}"
    );
    let impostor = writers.join("unregistered");
    fs::create_dir_all(&impostor).unwrap();
    git(&impostor, &["init", "-q"]);
    assert!(setup::prove(&p.store, &impostor).is_err());

    let nested = p.store.join("verify/unexpected");
    git(
        &p.repo,
        &[
            "worktree",
            "add",
            "--detach",
            nested.to_str().unwrap(),
            "HEAD",
        ],
    );
    let result = setup::prove(&p.store, &nested);
    assert!(
        result.is_err(),
        "the evidence tree may not contain a verification checkout"
    );
}

#[test]
fn required_setup_proof_accepts_only_retained_pass() {
    let p = Project::new();
    p.declare("pass", "change", true);
    let result = setup::prove(&p.store, &p.repo);
    assert!(
        matches!(&result, Ok(step) if step.state == "succeeded"),
        "the required-proof entry must accept a retained PASS: {result:?}"
    );
    assert_eq!(
        verify_harness::proof(&p.store).unwrap().unwrap()["e04_proof"]["status"],
        "PASS"
    );
    fs::write(p.repo.join("fixture.py"), "raise SystemExit(1)\n").unwrap();
    let failed = setup::prove(&p.store, &p.repo);
    assert!(
        matches!(&failed, Err(e) if e.kind == "missing_check" && e.message.contains("failed")),
        "a failing driver must fail the required-proof entry despite a previous PASS: {failed:?}"
    );
    assert_eq!(
        verify_harness::proof(&p.store).unwrap().unwrap()["e04_proof"]["status"],
        "FAIL"
    );

    let skipped_project = Project::new();
    skipped_project.declare("pass", "change", false);
    let skipped = setup::prove(&skipped_project.store, &skipped_project.repo);
    assert!(
        matches!(&skipped, Err(e) if e.kind == "missing_check" && e.message.contains("skipped")),
        "NOT_RUN must fail the required-proof entry: {skipped:?}"
    );
    assert_eq!(
        verify_harness::proof(&skipped_project.store)
            .unwrap()
            .unwrap()["e04_proof"]["status"],
        "NOT_RUN"
    );
    let missing_project = Project::new();
    let missing = setup::prove(&missing_project.store, &missing_project.repo);
    assert!(
        matches!(&missing, Err(e) if e.kind == "missing_check" && e.message.contains("missing")),
        "a missing harness must fail the required-proof entry: {missing:?}"
    );
}

#[test]
fn cli_setup_replays_after_retained_evidence_is_damaged() {
    let p = Project::new();
    p.declare("pass", "change", true);
    assert!(p.cli_setup().status.success());
    let mut proof = verify_harness::proof(&p.store).unwrap().unwrap();
    for remove in [false, true] {
        let artifact = p
            .store
            .join(proof["e04_proof"]["artifact"].as_str().unwrap());
        if remove {
            fs::remove_file(artifact).unwrap();
        } else {
            fs::write(artifact, "tampered").unwrap();
        }
        assert!(verify_harness::proof(&p.store).is_err());
        let result = p.cli_setup();
        let fresh = verify_harness::proof(&p.store);
        assert!(
            result.status.success()
                && matches!(&fresh, Ok(Some(row))
                if row["e04_proof"]["status"] == "PASS"
                && row["e04_proof"]["artifact"] != proof["e04_proof"]["artifact"]),
            "running CLI setup must replace invalid proof with a fresh PASS: {result:?}, {fresh:?}"
        );
        proof = fresh.unwrap().unwrap();
    }
    fs::write(p.store.join("verify/proof.json"), "{invalid").unwrap();
    assert!(
        setup::prove(&p.store, &p.repo).is_ok(),
        "required setup must replace an invalid receipt with fresh retained proof"
    );
    assert_ne!(
        verify_harness::proof(&p.store).unwrap().unwrap()["e04_proof"]["artifact"],
        proof["e04_proof"]["artifact"]
    );
}

#[test]
fn generation_module_fails_closed_on_discovery_errors() {
    let p = Project::new();
    let absent = verify_harness::generation_module(&p.repo.join("absent"));
    assert!(
        matches!(&absent, Err(err) if err.kind == "io"),
        "an unreadable project must report the discovery error: {absent:?}"
    );
    fs::create_dir(p.repo.join("playwright.config.ts")).unwrap();
    let malformed = verify_harness::generation_module(&p.repo);
    assert!(
        matches!(&malformed, Err(err) if err.kind == "verify_driver"),
        "a malformed harness must report the discovery error: {malformed:?}"
    );
}

#[test]
fn cli_setup_reserves_builtin_verification_id() {
    let p = Project::new();
    p.declare("pass", "change", true);
    fs::write(
        p.repo.join(setup::MANIFEST),
        json!({"version":1,"steps":[{
            "id":"verify-harness",
            "plan_independent":true,
            "argv":[common::python(),"-c","import pathlib; pathlib.Path('overrode-verification').touch()"]
        }]}).to_string(),
    ).unwrap();
    let first = p.cli_setup();
    assert!(
        first.status.success()
            && matches!(verify_harness::proof(&p.store), Ok(Some(row))
                if row["e04_proof"]["status"] == "PASS")
            && !p.repo.join("overrode-verification").exists(),
        "a manifest step must not replace builtin verification: {first:?}"
    );
    let absent = Project::new();
    fs::copy(p.repo.join(setup::MANIFEST), absent.repo.join(setup::MANIFEST)).unwrap();
    let start = absent.cli_setup();
    let state = serde_json::from_slice::<Vec<setup::StepStatus>>(&start.stdout).unwrap();
    assert!(state.iter().any(|step| step.id == "verify-harness" && step.state == "missing"));
    assert!(!absent.repo.join("overrode-verification").exists());
}

#[test]
fn cli_setup_recovers_with_corrected_cleanup_after_failure() {
    let p = Project::new();
    p.declare("pass", "change", true);
    let fixture = p.repo.join("fixture.py");
    let body = fs::read_to_string(&fixture).unwrap()
        .replace("    (out / 'app').write_text('ready')",
            "    with pathlib.Path('../resource').open('x') as resource:\n        resource.write(out.name)\n    (out / 'app').write_text('ready')")
        .replace("    (out / 'app').unlink()",
            "    resource = pathlib.Path('../resource')\n    assert resource.read_text() == out.name\n    resource.unlink()\n    (out / 'app').unlink()");
    fs::write(fixture, body).unwrap();
    let declaration = p.repo.join(".axiom/verify-project.json");
    let mut spec: Value = serde_json::from_slice(&fs::read(&declaration).unwrap()).unwrap();
    let corrected = spec["commands"]["cleanup"].clone();
    let missing = p.temp.path().join("missing-cleanup.exe");
    spec["commands"]["cleanup"] = json!([missing]);
    fs::write(declaration, spec.to_string()).unwrap();
    assert!(p.cli_setup().status.success());
    let first = verify_harness::proof(&p.store).unwrap().unwrap();
    assert!(
        first["e04_proof"]["checks"].as_array().unwrap().iter().any(|check|
            check["check"] == "cleanup" && check["status"] == "NOT_RUN"),
        "the first setup must record the missing Cleanup: {first:?}"
    );
    let resource = p.temp.path().join("resource");
    let old_run = fs::read_to_string(&resource).unwrap();
    let old_dir = p.store.join("verify/runs").join(old_run);
    assert!(old_dir.join("app").is_file());

    spec["commands"]["cleanup"] = corrected;
    fs::write(p.repo.join(".axiom/verify/driver.json"), spec.to_string()).unwrap();
    let restarted = p.cli_setup();
    let proof = verify_harness::proof(&p.store);
    assert!(
        restarted.status.success()
            && !resource.exists() && !old_dir.join("app").exists()
            && matches!(&proof, Ok(Some(row)) if row["e04_proof"]["status"] == "PASS"
                && row["e04_proof"]["artifact"].as_str().is_some_and(|path|
                    !p.store.join(path).starts_with(&old_dir))),
        "corrected Cleanup must retire the failed run's resources before setup publishes a fresh PASS: {restarted:?}, {proof:?}"
    );
}

#[test]
#[cfg(windows)]
fn cli_setup_recovers_driver_after_supervisor_is_killed() {
    use std::{thread, time::{Duration, Instant}};

    let p = Project::new();
    p.declare("pass", "change", true);
    let fixture = p.repo.join("fixture.py");
    let body = fs::read_to_string(&fixture).unwrap()
        .replace("    (out / 'app').write_text('ready')",
            "    assert not pathlib.Path('../resource').exists()\n    pathlib.Path('../resource').touch()\n    (out / 'app').write_text('ready')")
        .replace("    assert (out / 'app').read_text() == 'ready'",
            "    assert (out / 'app').read_text() == 'ready'\n    if not pathlib.Path('../doctor-started').exists():\n        import time\n        pathlib.Path('../doctor-started').touch()\n        time.sleep(20)")
        .replace("    (out / 'app').unlink()",
            "    (out / 'app').unlink()\n    pathlib.Path('../resource').unlink()");
    fs::write(fixture, body).unwrap();
    let mut first = p.setup_command().spawn().unwrap();
    let ready = p.temp.path().join("doctor-started");
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ready.is_file() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let live = setup::status(&p.store).unwrap().into_iter()
        .find(|step| step.id == "verify-harness" && step.state == "running")
        .and_then(|step| step.pid);
    let identity = live.and_then(|pid| Some((pid, forensics::process_start_token(pid)?)));
    first.kill().unwrap();
    first.wait().unwrap();
    let restarted = p.cli_setup();
    let driver_running = identity.is_some_and(|(pid, token)| {
        proc::pid_alive(pid) && forensics::process_start_token(pid) == Some(token)
    });
    let recovered = ready.is_file()
        && restarted.status.success()
        && identity.is_some() && !driver_running
        && !p.temp.path().join("resource").exists()
        && matches!(verify_harness::proof(&p.store), Ok(Some(row)) if row["e04_proof"]["status"] == "PASS");
    if let Some((pid, _)) = identity.filter(|_| driver_running) {
        let _ = proc::kill_pid_tree(pid);
        proc::wait_pid_exit(pid, Duration::from_secs(10));
    }
    assert!(recovered,
        "setup must retire the orphaned Doctor, run the interrupted Cleanup, and publish a fresh PASS: {restarted:?}");
}

#[test]
fn cli_setup_persists_missing_verification_without_project_declaration() {
    let p = Project::new();
    for _ in 0..2 {
        let output = p.cli_setup();
        let steps = serde_json::from_slice::<Value>(&output.stdout).unwrap_or(Value::Null);
        assert!(
            output.status.success()
                && steps.as_array().is_some_and(|steps| steps
                    .iter()
                    .any(|s| s["id"] == "verify-harness" && s["state"] == "missing")),
            "CLI setup must report the missing verify-harness builtin: {output:?}"
        );
        assert!(
            setup::status(&p.store).unwrap().iter().any(|s| {
                s.id == "verify-harness"
                    && s.state == "missing"
                    && s.pid.is_none()
                    && s.ended_at.is_some()
            }),
            "setup status must retain the terminal missing state"
        );
    }
    assert!(!p.repo.join(".axiom/verify").exists());
    assert!(matches!(verify_harness::proof(&p.store), Ok(None)));
}

#[test]
fn investigation_setup_never_generates_a_skill() {
    let p = Project::new();
    p.declare("pass", "investigation", true);
    assert!(
        matches!(p.prove(), Ok(None)),
        "an investigation has no generation offer"
    );
    assert!(!p.repo.join(".axiom/verify").exists());
}

#[test]
fn maintain_routine_never_writes_outside_verify_dir() {
    let p = Project::new();
    let result = verify_harness::maintenance(
        &p.store,
        &p.repo,
        &json!({
            "directory": "../outside", "base":"HEAD", "head":"HEAD","features":{}
        }),
    );
    assert!(
        matches!(result, Err(e) if e.kind == "verify_scope"),
        "maintenance must refuse a verify directory escaping the project"
    );
    assert!(!p.temp.path().join("outside").exists());
}

#[test]
fn chronos_repo_maintain_enabled_after_proving_run() {
    let p = Project::new();
    p.declare("pass", "change", true);
    git(
        &p.repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/xinhi6716/axiom-chronos.git",
        ],
    );
    let first = p.prove();
    assert!(
        matches!(&first, Ok(Some(r)) if r["e04_proof"]["status"] == "PASS"),
        "fixture must publish a valid initial proof: {first:?}"
    );
    let target = p.repo.join("tests/desktop-smoke/verify-chronos");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::rename(p.repo.join(".axiom/verify"), &target).unwrap();
    assert_eq!(
        verify_harness::maintenance_policy(&p.store, &p.repo, false).unwrap()["enabled"],
        false
    );
    assert_eq!(p.prove().unwrap().unwrap()["e04_proof"]["status"], "PASS");
    assert_eq!(
        verify_harness::maintenance_policy(&p.store, &p.repo, false).unwrap()["enabled"],
        true
    );
    git(
        &p.repo,
        &[
            "remote",
            "set-url",
            "origin",
            "https://example.invalid/another/chronos.git",
        ],
    );
    assert_eq!(
        verify_harness::maintenance_policy(&p.store, &p.repo, false).unwrap()["enabled"],
        false
    );
}

#[test]
fn generated_harness_feature_map_linted() {
    let p = Project::new();
    p.declare("pass", "change", true);
    let first = p.prove();
    assert!(
        matches!(&first, Ok(Some(r)) if r["e04_proof"]["status"] == "PASS"),
        "a valid generated feature map must prove before the negative control: {first:?}"
    );
    let entry = p.repo.join(".axiom/verify/features/open.md");
    let broken = fs::read_to_string(&entry)
        .unwrap()
        .replace("## Gotchas", "## Wrong");
    fs::write(entry, broken).unwrap();
    assert!(matches!(p.rerun_harness(), Err(e) if e.kind == "verify_map"));
}

#[test]
fn cli_setup_reports_verification_failure_and_starts_later_step() {
    for malformed_declaration in [false, true] {
        let p = Project::new();
        p.declare("pass", "change", true);
        assert!(p.cli_setup().status.success());
        let entry = p.repo.join(".axiom/verify/features/open.md");
        let broken = fs::read_to_string(&entry)
            .unwrap()
            .replace("## Gotchas", "## Wrong");
        fs::write(entry, broken).unwrap();
        if malformed_declaration {
            fs::write(p.repo.join(".axiom/verify-project.json"), "{broken").unwrap();
        }
        fs::write(
            p.repo.join(setup::MANIFEST),
            json!({"version":1,"steps":[
                {"id":"index","argv":["unused"]},
                {"id":"later","plan_independent":true,"argv":[common::python(),"-c","pass"]}
            ]})
            .to_string(),
        )
        .unwrap();
        let output = p.cli_setup();
        let steps = serde_json::from_slice::<Vec<setup::StepStatus>>(&output.stdout);
        let expected = if malformed_declaration {
            "verify_driver"
        } else {
            "verify_map"
        };
        assert!(
            output.status.success() && matches!(&steps, Ok(steps)
                if steps.iter().any(|s| s.id == "verify-harness" && s.state == "failed"
                    && s.reason.as_deref().is_some_and(|reason| reason.contains(expected)))
                && steps.iter().any(|s| s.id == "later" && matches!(s.state.as_str(), "running" | "succeeded"))),
            "CLI setup must report the failed verification and continue to the next manifest step: {output:?}, {steps:?}"
        );
    }
}

#[test]
fn setup_replays_after_an_untracked_driver_changes() {
    let p = Project::new();
    p.declare("pass", "change", true);
    assert_eq!(p.prove().unwrap().unwrap()["e04_proof"]["status"], "PASS");
    fs::write(p.repo.join("fixture.py"), "raise SystemExit(1)\n").unwrap();
    let result = p.prove();
    assert!(
        matches!(&result, Ok(Some(r)) if r["e04_proof"]["status"] == "FAIL"),
        "a changed untracked driver must invalidate the setup proof: {result:?}"
    );
}

#[test]
fn setup_recovers_after_legacy_verification_lock_is_left_behind() {
    let p = Project::new();
    p.declare("pass", "change", true);
    fs::create_dir_all(p.store.join("setup/.verify-harness.lock")).unwrap();
    let output = p.cli_setup();
    assert!(
        output.status.success() && verify_harness::proof(&p.store).unwrap().is_some(),
        "an orphaned directory lock must not wedge verification setup: {output:?}"
    );
}

#[test]
fn setup_rejects_malformed_declaration_even_when_e2e_exists() {
    let p = Project::new();
    fs::write(p.repo.join("playwright.config.ts"), "").unwrap();
    fs::write(p.repo.join(".axiom/verify-project.json"), "{broken").unwrap();
    let result = setup::load_steps(&p.repo);
    assert!(
        matches!(&result, Err(e) if e.kind == "verify_driver"),
        "setup discovery must report malformed declarations even with a detected harness: {result:?}"
    );
}

#[test]
fn generated_skill_missing_doctor_is_refused() {
    let p = Project::new();
    p.declare("pass", "change", true);
    assert!(p.cli_setup().status.success());
    let skill = p.repo.join(".axiom/verify/SKILL.md");
    let text = fs::read_to_string(&skill).unwrap();
    fs::write(&skill, text.replace("## Doctor", "## Removed")).unwrap();
    let result = p.rerun_harness();
    assert!(
        matches!(&result, Err(e) if e.kind == "verify_driver" && e.message.contains("Doctor")),
        "a generated skill without Doctor must fail verification: {result:?}"
    );
}

#[test]
fn concurrent_cli_setup_returns_running_state_without_replaying() {
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let p = Project::new();
    p.declare("pass", "change", true);
    let script = p.repo.join("fixture.py");
    let body = fs::read_to_string(&script).unwrap().replace(
        "import os, pathlib, sys",
        "import os, pathlib, sys, time",
    ).replace(
        "if stage == 'launch':",
        "if stage == 'launch':\n    pathlib.Path('../driver-started').touch()\n    deadline = time.monotonic() + 5\n    while not pathlib.Path('../release-driver').exists() and time.monotonic() < deadline:\n        time.sleep(0.02)",
    );
    fs::write(script, body).unwrap();
    let (first, second) = thread::scope(|scope| {
        let first = scope.spawn(|| p.cli_setup());
        let deadline = Instant::now() + Duration::from_secs(10);
        let started = p.temp.path().join("driver-started");
        while !started.is_file() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(started.is_file(), "the first CLI must reach the driver");
        let second = p.cli_setup();
        fs::write(p.temp.path().join("release-driver"), "").unwrap();
        (first.join().unwrap(), second)
    });
    let steps = serde_json::from_slice::<Vec<setup::StepStatus>>(&second.stdout);
    assert!(
        second.status.success()
            && matches!(&steps, Ok(steps) if steps.iter()
            .any(|s| s.id == "verify-harness" && s.state == "running" && s.pid.is_some())),
        "a second CLI must return the active verification driver state: {second:?}, {steps:?}"
    );
    assert!(first.status.success(), "{first:?}");
    assert_eq!(
        verify_harness::proof(&p.store).unwrap().unwrap()["e04_proof"]["status"],
        "PASS"
    );
    assert_eq!(
        fs::read_dir(p.store.join("verify/runs")).unwrap().count(),
        1
    );
}

#[test]
fn setup_driver_deadline_terminates_hung_stage() {
    let p = Project::new();
    p.declare("pass", "change", true);
    fs::write(
        p.repo.join("fixture.py"),
        "import sys, time\nif sys.argv[1] == 'launch':\n    time.sleep(2)\n",
    )
    .unwrap();
    let now = std::time::Instant::now();
    let ticks = std::sync::atomic::AtomicU64::new(0);
    let clock = std::sync::Arc::new(move || {
        use std::sync::atomic::Ordering;
        now + std::time::Duration::from_secs(ticks.fetch_add(601, Ordering::Relaxed))
    });
    let result = setup::start_with_clock(&p.store, &p.repo, clock);
    assert!(
        matches!(&result, Ok(steps) if steps.iter().any(|step|
            step.id == "verify-harness" && step.state == "timeout")),
        "a hung verification stage must reach the setup timeout state: {result:?}"
    );
    let proof = verify_harness::proof(&p.store).unwrap().unwrap();
    assert_eq!(proof["e04_proof"]["checks"][0]["status"], "FAIL");
    assert_eq!(proof["e04_proof"]["checks"][0]["reason"], "timeout");
}

#[test]
fn cli_setup_cancel_stops_the_active_driver() {
    use std::thread;
    use std::time::{Duration, Instant};

    let p = Project::new();
    p.declare("pass", "change", true);
    fs::write(
        p.repo.join("fixture.py"),
        "import os, pathlib, sys, time\nif sys.argv[1] == 'launch':\n    pathlib.Path('../driver-started').write_text(str(os.getpid()))\n    deadline = time.monotonic() + 60\n    while not pathlib.Path('../release-driver').exists() and time.monotonic() < deadline:\n        time.sleep(0.02)\n    pathlib.Path('../driver-finished').write_text('late')\n",
    )
    .unwrap();
    let (active, identity, cancelled, started) = thread::scope(|scope| {
        let start = scope.spawn(|| p.cli_setup());
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut identity = None;
        while identity.is_none() && Instant::now() < deadline {
            identity = fs::read_to_string(p.temp.path().join("driver-started"))
                .ok()
                .and_then(|text| text.parse::<u32>().ok())
                .and_then(|pid| Some((pid, forensics::process_start_token(pid)?)));
            if identity.is_none() {
                thread::sleep(Duration::from_millis(20));
            }
        }
        let active = setup::status(&p.store)
            .unwrap()
            .into_iter()
            .find(|s| s.id == "verify-harness" && s.state == "running" && s.pid.is_some());
        let cancel = proc::cmd(env!("CARGO_BIN_EXE_axiom"))
            .args(["orch", "--store"])
            .arg(&p.store)
            .args(["setup", "cancel", "verify-harness"])
            .env("AXIOM_HOME", p.temp.path())
            .output()
            .unwrap();
        (active, identity, cancel, start.join().unwrap())
    });
    assert!(active.is_some(), "setup must persist a running driver PID");
    let (driver, token) = identity.expect("the driver must record its PID while it runs");
    assert!(cancelled.status.success(), "{cancelled:?}");
    assert!(started.status.success(), "{started:?}");
    assert!(setup::status(&p.store)
        .unwrap()
        .iter()
        .any(|s| s.id == "verify-harness" && s.state == "cancelled"));
    let driver_running =
        proc::pid_alive(driver) && forensics::process_start_token(driver) == Some(token);
    if driver_running {
        let _ = proc::kill_pid_tree(driver);
        proc::wait_pid_exit(driver, Duration::from_secs(10));
    }
    assert!(!driver_running, "cancel must stop the driver before it reports success");
    assert!(!p.temp.path().join("driver-finished").exists());
    assert!(verify_harness::proof(&p.store).unwrap().is_none());
}

#[test]
fn cli_setup_cancel_runs_cleanup_after_launch() {
    use std::{
        thread,
        time::{Duration, Instant},
    };
    let p = Project::new();
    p.declare("pass", "change", true);
    fs::write(
        p.repo.join("fixture.py"),
        r#"
import pathlib, sys, time
stage = sys.argv[1]
if stage == 'launch':
    pathlib.Path('../resource').touch()
elif stage == 'doctor':
    pathlib.Path('../doctor-started').touch()
    time.sleep(5)
elif stage == 'cleanup':
    pathlib.Path('../resource').unlink()
    pathlib.Path('../cleaned').touch()
"#,
    )
    .unwrap();
    let (cancel, start) = thread::scope(|scope| {
        let start = scope.spawn(|| p.cli_setup());
        let ready = p.temp.path().join("doctor-started");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready.is_file() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.is_file(), "fixture must reach Doctor after Launch");
        let cancel = proc::cmd(env!("CARGO_BIN_EXE_axiom"))
            .args(["orch", "--store"])
            .arg(&p.store)
            .args(["setup", "cancel", "verify-harness"])
            .env("AXIOM_HOME", p.temp.path())
            .output()
            .unwrap();
        (cancel, start.join().unwrap())
    });
    assert!(
        cancel.status.success() && start.status.success()
            && p.temp.path().join("cleaned").is_file()
            && !p.temp.path().join("resource").exists()
            && setup::status(&p.store).unwrap().iter().any(|s| s.id == "verify-harness" && s.state == "cancelled")
            && verify_harness::proof(&p.store).unwrap().is_none(),
        "cancelling Doctor must clean up the launched resource and retain the cancelled state: {cancel:?}, {start:?}"
    );
}

fn declare_repro_adapter(p: &Project, feature: &str, failing: bool) {
    p.declare("pass", "change", true);
    let declaration = p.repo.join(".axiom/verify-project.json");
    let mut spec: Value = serde_json::from_slice(&fs::read(&declaration).unwrap()).unwrap();
    spec["features"]["safe"] =
        json!({"name":"Safe","purpose":"Inspect a fixture.","entry":"Run safe."});
    spec["harmless_feature"] = json!(feature);
    for stage in [
        "bring_up",
        "drive_ui",
        "drive_feature",
        "inspect_state",
        "screenshot",
        "record",
        "cleanup",
    ] {
        spec["adapter"][stage] = json!([
            common::python(),
            "adapter.py",
            stage,
            feature,
            failing.to_string()
        ]);
    }
    fs::write(declaration, spec.to_string()).unwrap();
    fs::write(
        p.repo.join("adapter.py"),
        r#"
import os, pathlib, sys
stage, feature, failing = sys.argv[1:]
assert os.environ['AXIOM_VERIFY_FEATURE'] == feature
out = pathlib.Path(os.environ['AXIOM_VERIFY_OUT'])
with (out / 'steps').open('a') as stream:
    print(stage, file=stream)
if stage == 'drive_ui' and failing == 'true':
    sys.exit(1)
if stage == 'record':
    (out / 'proof.txt').write_text('adapter drove ' + feature)
if stage == 'cleanup':
    (out / 'cleanup-done').touch()
"#,
    )
    .unwrap();
}

#[test]
fn repro_enablement_rejects_failing_declared_adapter() {
    let p = Project::new();
    declare_repro_adapter(&p, "open", true);
    let proof = p.prove().unwrap().unwrap();
    assert_eq!(proof["e04_proof"]["status"], "PASS");
    let result = verify_harness::repro_enabled(&p.store, &p.repo);
    assert!(
        matches!(&result, Err(e) if e.kind == "missing_check"),
        "ordinary setup PASS must not enable a failing repro adapter: {result:?}"
    );
}

#[test]
fn repro_enablement_uses_retained_adapter_proof_of_selected_feature() {
    let p = Project::new();
    declare_repro_adapter(&p, "safe", false);
    let steps = setup::start(&p.store, &p.repo).unwrap();
    let record = verify_harness::proof(&p.store).unwrap();
    let result = verify_harness::repro_enabled(&p.store, &p.repo);
    assert!(
        result.is_ok() && record.as_ref().is_some_and(|proof| proof["feature"] == "open"),
        "repro enablement must prove the declared harmless feature through the adapter: {result:?}, {steps:?}"
    );
    let proof = record.unwrap();
    let adapter_proof = &proof["repro_adapter"];
    let path = p.store.join(adapter_proof["artifact"].as_str().unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), "adapter drove safe");
    let steps = fs::read_to_string(path.with_file_name("steps")).unwrap();
    assert_eq!(
        steps.lines().collect::<Vec<_>>(),
        [
            "bring_up",
            "drive_ui",
            "drive_feature",
            "inspect_state",
            "screenshot",
            "record",
            "cleanup"
        ]
    );
    assert!(path.with_file_name("cleanup-done").is_file());
    fs::write(&path, "changed observation").unwrap();
    assert!(verify_harness::repro_enabled(&p.store, &p.repo).is_err());
    let _ = p.prove().unwrap().unwrap();
    assert!(verify_harness::repro_enabled(&p.store, &p.repo).is_ok());
    fs::write(p.repo.join("adapter.py"), "raise SystemExit(1)\n").unwrap();
    assert!(verify_harness::repro_enabled(&p.store, &p.repo).is_err());
}
