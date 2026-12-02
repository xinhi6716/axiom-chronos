use super::*;
use axiom::bridge::{call, Bridge, Config};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const CARGO: &str = "cargo test --offline --test probe -- --nocapture";

fn checkouts(f: &Fixture, lockfile: bool) -> (PathBuf, PathBuf) {
    let a = f.home.join("candidate");
    let b = f.home.join("worker");
    probe_checkout(&a, "CANDIDATE-BODY", 86_400);
    if !lockfile {
        fs::remove_file(a.join("Cargo.lock")).unwrap();
        fs::write(a.join(".gitignore"), "/target/\n/Cargo.lock\n").unwrap();
    }
    git(&a, &["init", "-q"]);
    git(&a, &["add", "."]);
    git(&a, &["commit", "-qm", "init"]);
    git(&a, &["worktree", "add", "-q", b.to_str().unwrap()]);
    probe_checkout(&b, "WORKER-BODY", 0);
    fs::write(b.join(".gitignore"), "/target/\n/Cargo.lock\n").unwrap();
    if !lockfile {
        fs::remove_file(b.join("Cargo.lock")).unwrap();
    }
    (a, b)
}

fn worker(f: &Fixture, repo: &Path, unit: &str, verify: &str) -> std::thread::JoinHandle<Value> {
    worker_with_options(f, repo, unit, verify, &[])
}

fn worker_with_options(
    f: &Fixture, repo: &Path, unit: &str, verify: &str, options: &[String],
) -> std::thread::JoinHandle<Value> {
    let home = f.home.clone();
    let store = orch::store_for(&home, "worker").unwrap();
    if !store.is_dir() {
        assert_eq!(
            orch::run(&store, &["init".into()], true, false).exit_code,
            0
        );
    }
    unit_with_verify(&store, unit, verify);
    let brief = store.join(format!("{unit}.brief"));
    let body = fs::read_to_string(&brief).unwrap();
    let output = format!("tests/{unit}.out");
    fs::write(
        &brief,
        format!(
            "{}CONTEXT\nFAKE_LANE_PROBE {output}\nFAKE_WRITE tests/worker-note.txt\n",
            body.replace("SCOPE tests/probe.rs", "RISK trivial\nSCOPE tests/")
        ),
    )
    .unwrap();
    let args = json!({"project":"worker","unit":unit,"role":"terra","cwd":repo});
    let mut command = common::fake("fake_codex");
    command.extend_from_slice(options);
    std::thread::spawn(move || {
        let mut config = Config::from_home(Some(home));
        config.codex = Ok(command);
        config.wsl = None;
        config.on_windows = false;
        call(&Bridge::new(config), "codex_run", &args)["structuredContent"].clone()
    })
}

fn wait_for(path: &Path, duration: Duration) -> bool {
    let end = Instant::now() + duration;
    while !path.is_file() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(25));
    }
    path.is_file()
}

fn begin(store: &Path, unit: &str, repo: &Path) -> String {
    match orch::begin_unit(store, unit, "terra", repo, false).unwrap() {
        orch::Begin::Run { attempt_id, .. } => attempt_id,
        _ => panic!("{unit} needs a real attempt"),
    }
}

fn finish(store: &Path, unit: &str, attempt: &str, repo: &Path) -> String {
    let finished = orch::finish_unit(
        store,
        unit,
        attempt,
        repo,
        "terra",
        "model",
        &json!({"status":"completed","file_changes":[]}),
    )
    .unwrap();
    assert_eq!(finished.verify_exit, Some(0), "{}", finished.verify_tail);
    fs::read_to_string(finished.verify_output.unwrap()).unwrap()
}

fn init() {
    axiom::cli::compose::compose();
    common::enable_sandbox_fixtures();
}

#[test]
fn verify_can_build_while_a_foreign_worker_is_waiting_to_start_its_thread() {
    if !common::in_isolated_member_home() {
        return;
    }
    init();
    let f = Fixture::new();
    let (a, b) = checkouts(&f, true);
    let gate = f.home.join("thread-gate");
    let entered = f.home.join("verify-entered");
    unit_with_verify(
        &f.store,
        "a",
        &format!(
            "\"{}\" -I -c \"import pathlib,sys; pathlib.Path(sys.argv[1]).touch()\" \"{}\" && {CARGO}",
            common::python(),
            entered.display()
        ),
    );
    let attempt = begin(&f.store, "a", &a);
    let worker = worker_with_options(
        &f, &b, "b", "echo ok", &[format!("--fake-thread-start-gate={}", gate.display())],
    );
    let at_gate = wait_for(&gate.with_extension("entered"), Duration::from_secs(20));
    let verify = std::thread::spawn({
        let store = f.store.clone();
        move || finish(&store, "a", &attempt, &a)
    });
    let verified_while_waiting = wait_for(&entered, Duration::from_secs(8));
    fs::write(&gate, "").unwrap();
    let verified = verify.join().unwrap();
    let reply = worker.join().unwrap();
    let waits: Vec<_> = axiom::base::events::read_events(&f.store, 0).unwrap()
        .into_iter().filter(|event| event.kind == "build_lane_wait")
        .map(|event| event.data).collect();
    assert!(at_gate, "foreign worker must reach the thread/start gate: {reply}");
    assert!(verified_while_waiting && waits.is_empty() && verified.contains("CANDIDATE-BODY"),
        "VERIFY must run while an unrelated worker is waiting for thread/start: waits={waits:?}; {verified}");
}

#[test]
fn a_codex_worker_cannot_build_between_verify_clean_and_build() {
    if !common::in_isolated_member_home() {
        return;
    }
    init();
    let f = Fixture::new();
    let (a, b) = checkouts(&f, true);
    let (entered, proceed) = (f.home.join("entered"), f.home.join("proceed"));
    let script = f.home.join("wait.py");
    fs::write(&script, "import pathlib, sys, time\nentered, proceed = map(pathlib.Path, sys.argv[1:])\nentered.touch()\nend = time.monotonic() + 45\nwhile not proceed.exists() and time.monotonic() < end:\n    time.sleep(.025)\nassert proceed.exists()\n").unwrap();
    unit_with_verify(
        &f.store,
        "a",
        &format!(
            "\"{}\" \"{}\" \"{}\" \"{}\" && {CARGO}",
            common::python(),
            script.display(),
            entered.display(),
            proceed.display()
        ),
    );
    let attempt = begin(&f.store, "a", &a);
    let verify = std::thread::spawn({
        let store = f.store.clone();
        move || finish(&store, "a", &attempt, &a)
    });
    assert!(
        wait_for(&entered, Duration::from_secs(30)),
        "VERIFY entered after its clean"
    );
    let worker = worker(&f, &b, "b", "echo ok");
    let ran_during_verify = wait_for(&b.join("tests/b.out"), Duration::from_secs(8));
    fs::write(proceed, "").unwrap();
    let verified = verify.join().unwrap();
    let reply = worker.join().unwrap();
    assert!(
        b.join("tests/b.out").is_file(),
        "the real codex_run worker must build: {reply}"
    );
    assert!(!ran_during_verify && verified.contains("CANDIDATE-BODY"),
        "a foreign worker must wait until VERIFY has executed its own Cargo artifacts: worker ran early={ran_during_verify}, VERIFY={verified}");
    let store = orch::store_for(&f.home, "worker").unwrap();
    assert!(
        axiom::base::events::read_events(&store, 0)
            .unwrap()
            .iter()
            .any(|e| e.kind == "build_lane_wait"),
        "a worker admitted after a contended lane lock must record the wait"
    );
}

#[test]
fn matrix_cleans_after_a_foreign_codex_worker_and_lockfileless_checkouts_run_their_own_code() {
    if !common::in_isolated_member_home() {
        return;
    }
    init();
    let f = Fixture::new();
    let (a, b) = checkouts(&f, false);
    unit_with_verify(&f.store, "a", CARGO);
    let brief = f.store.join("a.brief");
    let body = fs::read_to_string(&brief).unwrap();
    fs::write(brief, format!("{body}CONTRACT runs the candidate\nTEST_MATRIX probe | check | tests/probe.rs::probe | reason: observes checkout-specific build output | {CARGO}\n")).unwrap();
    let attempt = begin(&f.store, "a", &a);
    orch::lifecycle::record_red(&f.store, "a", &attempt, &a).unwrap();
    let verified = finish(&f.store, "a", &attempt, &a);
    assert!(verified.contains("CANDIDATE-BODY"), "{verified}");
    let reply = worker(&f, &b, "b", CARGO).join().unwrap();
    let built = fs::read_to_string(b.join("tests/b.out"))
        .unwrap_or_else(|error| panic!("worker build: {error}: {reply}"));
    assert!(built.contains("WORKER-BODY"), "{built}");
    orch::lifecycle::final_matrix(&f.store, "a", &a, &attempt).unwrap();
    let output = fs::read_to_string(
        f.store
            .join(format!("reports/a.{attempt}.matrix.probe.txt")),
    )
    .unwrap();
    assert!(
        output.contains("CANDIDATE-BODY"),
        "TEST_MATRIX must execute its own checkout after a foreign worker build: {output}"
    );
}

#[test]
fn verify_lane_wait_has_a_deadline_and_timeout_event() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let (repo, _) = checkouts(&f, true);
    unit_with_verify(&f.store, "a", CARGO);
    let attempt = begin(&f.store, "a", &repo);
    let lane = orch::unit_lane(&f.store, "a", &repo).unwrap().unwrap();
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lane.dir.with_extension("evidence.lock"))
        .unwrap();
    lock.lock_shared().unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        drop(lock);
    });
    let result = axiom::base::locks::with_test_tick(Duration::from_micros(400), || {
        orch::finish_unit(
            &f.store,
            "a",
            &attempt,
            &repo,
            "terra",
            "model",
            &json!({"status":"completed","file_changes":[]}),
        )
    });
    release.join().unwrap();
    assert!(
        result.as_ref().is_err()
            || result
                .as_ref()
                .is_ok_and(|finish| finish.verify_exit.is_none()),
        "VERIFY must fail explicitly when the evidence lane remains locked past its deadline"
    );
    assert!(
        axiom::base::events::read_events(&f.store, 0)
            .unwrap()
            .iter()
            .any(|e| e.kind == "build_lane_timeout"),
        "VERIFY must record the build lane timeout event"
    );
}

#[test]
fn a_verify_after_its_own_codex_worker_does_not_call_cargo_clean() {
    if !common::in_isolated_member_home() {
        return;
    }
    init();
    let f = Fixture::new();
    let (repo, _) = checkouts(&f, true);
    let log = f.home.join("cargo-clean-calls");
    let bin = f.home.join("bin");
    fs::create_dir(&bin).unwrap();
    let tool = if cfg!(windows) { "cargo.exe" } else { "cargo" };
    let lookup = if cfg!(windows) { "where.exe" } else { "which" };
    let real = Command::new(lookup).arg(tool).output().unwrap();
    assert!(real.status.success());
    let real = String::from_utf8(real.stdout).unwrap();
    let proxy = bin.join("proxy.rs");
    fs::write(&proxy, format!("{}\nconst CARGO: &str = {:?};\nconst LOG: &str = {:?};\n", r#"
        fn main() {
            use std::io::Write;
            let args: Vec<_> = std::env::args_os().skip(1).collect();
            if args.first().is_some_and(|arg| arg == "clean") {
                let mut log = std::fs::OpenOptions::new().create(true).append(true).open(LOG).unwrap();
                writeln!(log, "clean").unwrap();
            }
            let status = std::process::Command::new(CARGO).args(args).status().unwrap();
            std::process::exit(status.code().unwrap_or(1));
        }
    "#, real.lines().next().unwrap(), log.to_str().unwrap())).unwrap();
    assert!(Command::new("rustc")
        .arg(&proxy)
        .arg("-o")
        .arg(bin.join(tool))
        .status()
        .unwrap()
        .success());
    let path = std::env::var_os("PATH").unwrap();
    std::env::set_var(
        "PATH",
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path))).unwrap(),
    );
    let reply = worker(&f, &repo, "warm", CARGO).join().unwrap();
    assert_eq!(
        reply["verify_exit"], 0,
        "the worker and its own VERIFY must both run: {reply}"
    );
    assert_eq!(
        fs::read_to_string(log).unwrap_or_default().lines().count(),
        0,
        "a VERIFY immediately after its own worker must call cargo clean zero times"
    );
}

#[test]
fn full_test_cleans_artifacts_from_a_foreign_checkout_in_the_shared_target() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let (a, b) = checkouts(&f, true);
    let target = worktree::shared_target(&f.home, &b, &f.owner)
        .unwrap()
        .unwrap();
    let seeded = axiom::base::proc::run_shell_env(
        CARGO,
        &b,
        Duration::from_secs(60),
        &[(
            "CARGO_TARGET_DIR".into(),
            target.to_string_lossy().into_owned(),
        )],
    )
    .unwrap();
    assert!(
        seeded.exit_code == 0 && seeded.output.contains("WORKER-BODY"),
        "{}",
        seeded.output
    );
    let result = orch::record_full(&f.store, &a, Some(CARGO)).unwrap();
    assert!(
        result.exit_code == 0 && result.output.contains("CANDIDATE-BODY"),
        "FULL TEST must execute its checkout even when the shared target has a foreign build: {}",
        result.output
    );
}

#[test]
fn package_clean_includes_source_free_dependencies_in_cargo_lock() {
    if !common::in_isolated_member_home() {
        return;
    }
    init();
    let f = Fixture::new();
    let (a, b) = checkouts(&f, true);
    for (repo, answer, age) in [(&a, "PATCH-A", 86_400), (&b, "PATCH-B", 0)] {
        let path = repo.join("Cargo.toml");
        let manifest = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{manifest}\n[workspace]\nexclude=['patched']\n[dependencies]\nfixture-patched={{path='patched'}}\n")).unwrap();
        fs::create_dir_all(repo.join("patched/src")).unwrap();
        fs::write(
            repo.join("patched/Cargo.toml"),
            "[package]\nname='fixture-patched'\nversion='0.1.0'\nedition='2021'\n",
        )
        .unwrap();
        fs::write(
            repo.join("patched/src/lib.rs"),
            format!("pub fn answer() -> &'static str {{ \"{answer}\" }}\n"),
        )
        .unwrap();
        fs::write(
            repo.join("tests/probe.rs"),
            "#[test]\nfn probe() { println!(\"{}\", fixture_patched::answer()); }\n",
        )
        .unwrap();
        assert!(Command::new("cargo")
            .args(["generate-lockfile", "--offline"])
            .current_dir(repo)
            .output()
            .unwrap()
            .status
            .success());
        git(
            repo,
            &[
                "add",
                "-f",
                "patched",
                "Cargo.toml",
                "Cargo.lock",
                "tests/probe.rs",
            ],
        );
        git(repo, &["commit", "-qm", "add path dependency"]);
        let when = SystemTime::now() - Duration::from_secs(age);
        for file in [
            "Cargo.toml",
            "Cargo.lock",
            "patched/Cargo.toml",
            "patched/src/lib.rs",
            "tests/probe.rs",
        ] {
            fs::File::options()
                .write(true)
                .open(repo.join(file))
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
    }
    let reply = worker(&f, &b, "b", CARGO).join().unwrap();
    assert_eq!(reply["verify_exit"], 0, "{reply}");
    assert!(fs::read_to_string(b.join("tests/b.out"))
        .unwrap()
        .contains("PATCH-B"));
    unit_with_verify(&f.store, "a", CARGO);
    let attempted = begin(&f.store, "a", &a);
    let output = finish(&f.store, "a", &attempted, &a);
    assert!(
        output.contains("PATCH-A"),
        "VERIFY must rebuild source-free path packages listed in Cargo.lock: {output}"
    );
}

#[test]
fn fingerprint_fallback_waits_for_the_cargo_profile_lock() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let (repo, _) = checkouts(&f, false);
    unit_with_verify(&f.store, "a", CARGO);
    let attempt = begin(&f.store, "a", &repo);
    let lane = orch::unit_lane(&f.store, "a", &repo).unwrap().unwrap();
    let profile = lane.dir.join("release");
    let stale = profile.join(".fingerprint/lane-probe-0123456789abcdef");
    fs::create_dir_all(&stale).unwrap();
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(profile.join(".cargo-lock"))
        .unwrap();
    lock.lock().unwrap();
    let result = axiom::base::locks::with_test_tick(Duration::from_micros(400), || {
        orch::finish_unit(
            &f.store,
            "a",
            &attempt,
            &repo,
            "terra",
            "model",
            &json!({"status":"completed","file_changes":[]}),
        )
    })
    .unwrap();
    assert!(
        result.verify_exit.is_none() && stale.is_dir(),
        "fingerprint fallback must not remove a fingerprint while Cargo's profile lock is held"
    );
    let events = axiom::base::events::read_events(&f.store, 0).unwrap();
    assert!(
        events.iter().any(|event| event.kind == "build_lane_timeout"
            && event.data["path"]
                .as_str()
                .is_some_and(|path| path.ends_with("release\\.cargo-lock")
                    || path.ends_with("release/.cargo-lock"))),
        "the fallback must report the Cargo profile lock that timed out"
    );
}
