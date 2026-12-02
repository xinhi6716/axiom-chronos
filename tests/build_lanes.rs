mod common;
#[path = "build_lanes/worker.rs"]
mod worker;
use axiom::{
    base::Res,
    orch,
    storage::{
        lane,
        ledger::normalize,
        preflight::Probe,
        retention::{self, Mode},
        worktree, Class, EntryState, Ledger, Owner, Policy,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Barrier},
    time::{SystemTime, UNIX_EPOCH},
};

const GIB: u64 = 1024 * 1024 * 1024;

struct Free(u64);
impl Probe for Free {
    fn volume(&self, _: &Path) -> Res<String> {
        Ok("fake".into())
    }
    fn free_bytes(&self, _: &Path) -> Res<u64> {
        Ok(self.0)
    }
}
const PLENTY: Free = Free(u64::MAX / 4);

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    repo: PathBuf,
    store: PathBuf,
    owner: Owner,
}
impl Fixture {
    fn new() -> Self {
        let tmp = common::temp();
        let home = tmp.path().join("home");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname='fixture'\nversion='0.1.0'\n",
        )
        .unwrap();
        fs::write(repo.join(".gitignore"), "/target/\n").unwrap();
        fs::create_dir(repo.join("src")).unwrap();
        fs::write(repo.join("src/lib.rs"), "").unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "init"]);
        let store = home.join("orchestrate/demo/w-1234567890123-abcdef");
        assert_eq!(
            orch::run(&store, &["init".into()], true, false).exit_code,
            0
        );
        Self {
            _tmp: tmp,
            home,
            repo,
            store,
            owner: Owner {
                project: "demo".into(),
                wish: Some("w-1234567890123-abcdef".into()),
            },
        }
    }
    fn shared(&self) -> PathBuf {
        worktree::shared_target(&self.home, &self.repo, &self.owner)
            .unwrap()
            .unwrap()
    }
    /// A warm shared target: a built `debug` with a fingerprint and an artifact.
    fn warm(&self) -> PathBuf {
        let shared = self.shared();
        for (path, body) in [
            ("debug/.fingerprint/dep-1/lib-dep", "fp"),
            ("debug/deps/libdep-1.rlib", "rlib"),
            (".rustc_info.json", "{}"),
        ] {
            let p = shared.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        shared
    }
    fn lane(&self, module: &str, probe: &dyn Probe) -> Res<Option<lane::Lane>> {
        lane::acquire_with_probe(&self.home, &self.repo, &self.owner, module, probe)
    }
}

/// A command that prints its `CARGO_TARGET_DIR` and appends it to `log`.
fn print_target(dir: &Path, log: &Path) -> String {
    let script = dir.join("target.py");
    fs::write(
        &script,
        "import os, sys\nt = os.environ.get('CARGO_TARGET_DIR', 'missing')\nprint(t)\nopen(sys.argv[1], 'a').write(t + '\\n')\n",
    )
    .unwrap();
    format!(
        "\"{}\" \"{}\" \"{}\"",
        common::python(),
        script.display(),
        log.display()
    )
}

#[test]
fn verify_matrix_accept_use_the_unit_module_lane_and_fulltest_the_shared_target() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let log = f.home.join("targets.log");
    let command = print_target(&f.home, &log).replace('\\', "/");
    let mut rows = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
    for (unit, module) in [("u1", "alpha"), ("u2", "alpha"), ("u3", "beta")] {
        let brief = f.store.join(format!("{unit}.brief"));
        let matrix = if unit == "u2" {
            format!("CONTRACT\n- prints its target\nTEST_MATRIX\nm1 | behaviour | Cargo.toml::case | prints the target | {command}\n")
        } else {
            String::new()
        };
        fs::write(
            &brief,
            format!("GOAL x\nSCOPE Cargo.toml\nVERIFY {command}\n{matrix}"),
        )
        .unwrap();
        rows.push_str(&format!(
            "{unit}\t{module}\tpending\t\t\t\t{}\n",
            brief.display()
        ));
    }
    fs::write(f.store.join("units.tsv"), rows).unwrap();
    fs::write(
        f.store.join("modules.md"),
        format!(
            "## alpha\nPURPOSE x\nPATHS Cargo.toml\nDEPENDS none\nCONTRACT x\nACCEPT test `{command}`\n\n## beta\nPURPOSE y\nPATHS src\nDEPENDS none\nCONTRACT y\nACCEPT test `{command}`\n"
        ),
    )
    .unwrap();
    let target = |run: axiom::base::proc::ShellRun| {
        assert_eq!(run.exit_code, 0, "{}", run.output);
        normalize(Path::new(run.output.trim()))
    };
    let shared = f.shared();
    let lanes = axiom::base::data_home().unwrap().join("build-lanes");
    let numbered = [normalize(&lanes.join("0")), normalize(&lanes.join("1"))];
    let assert_numbered = |operation: &str, observed: PathBuf| {
        assert!(
            numbered.contains(&observed) && observed.is_dir(),
            "{operation} must run in a numbered warm target, used {observed:?}"
        );
    };

    let orch::Begin::Run { attempt_id, .. } =
        orch::begin_unit(&f.store, "u2", "terra", &f.repo, false).unwrap()
    else {
        panic!("RED needs a real attempt");
    };
    let red = orch::lifecycle::record_red(&f.store, "u2", &attempt_id, &f.repo).unwrap_err();
    assert_eq!(red.kind, "red_invalid", "{red:?}");
    assert!(red.message.contains("did not fail its named assertion"), "{red:?}");
    let red_log = fs::read_to_string(&log).unwrap();
    assert_eq!(red_log.lines().count(), 1, "RED must run the candidate subprocess");
    let red_lane = normalize(&shared.join("lanes/alpha"));
    assert_eq!(normalize(Path::new(red_log.trim())), red_lane, "engine RED keeps the module's storage lane");
    assert!(!f.store.join(format!("reports/u2.{attempt_id}.red.m1.txt")).exists());
    assert!(orch::abort_unit(&f.store, "u2", &attempt_id));

    for unit in ["u1", "u2", "u3"] {
        orch::append_evidence(
            &f.store,
            unit,
            &orch::Evidence {
                kind: "run".into(),
                command: "worker".into(),
                exit_code: 0,
                commit: "".into(),
                ts: "now".into(),
            },
        )
        .unwrap();
        assert_numbered(
            &format!("VERIFY {unit}"),
            target(orch::record_verify(&f.store, unit, &f.repo).unwrap()),
        );
    }

    let verify_log = fs::read_to_string(&log).unwrap();
    orch::record_matrix(&f.store, "u2", &f.repo, "a1").unwrap();
    let matrix_log = fs::read_to_string(&log).unwrap();
    let matrix_targets = matrix_log.strip_prefix(&verify_log).unwrap();
    assert_eq!(
        matrix_targets.lines().count(),
        1,
        "orch TEST_MATRIX must log its own subprocess target"
    );
    assert_numbered(
        "orch TEST_MATRIX",
        normalize(Path::new(matrix_targets.trim())),
    );

    for module in ["alpha", "beta"] {
        assert_numbered(
            &format!("ACCEPT {module}"),
            target(orch::record_accept(&f.store, module, &f.repo).unwrap()),
        );
    }
    assert_eq!(
        target(orch::record_full(&f.store, &f.repo, Some(&command)).unwrap()),
        shared,
        "FULL TEST keeps the shared warm target"
    );
    let ledger = Ledger::open(&f.home).unwrap();
    let entry = ledger.get(&red_lane).unwrap().unwrap();
    assert_eq!(entry.class, Class::BuildCache);
    assert_eq!(entry.owner, f.owner);
    assert_eq!(entry.meta["lane"], true);
    assert!(
        !ledger.in_use(&red_lane).unwrap(),
        "storage lane lease released after engine RED"
    );
}

#[test]
fn a_lane_is_seeded_once_from_the_shared_warm_target() {
    let f = Fixture::new();
    let shared = f.warm();
    let first = f.lane("alpha", &PLENTY).unwrap().unwrap();
    assert!(first.seeded);
    assert_eq!(first.dir, normalize(&shared.join("lanes/alpha")));
    assert_eq!(
        fs::read_to_string(first.dir.join("debug/deps/libdep-1.rlib")).unwrap(),
        "rlib"
    );
    assert!(first.dir.join("debug/.fingerprint/dep-1/lib-dep").is_file());
    assert!(first.dir.join(".rustc_info.json").is_file());
    assert!(
        !first.dir.join("lanes").exists(),
        "a seed never copies other lanes"
    );
    drop(first);
    fs::write(shared.join("debug/deps/libnew-2.rlib"), "new").unwrap();
    let again = f.lane("alpha", &PLENTY).unwrap().unwrap();
    assert!(
        !again.seeded,
        "an existing lane is reused, not copied again"
    );
    assert!(!again.dir.join("debug/deps/libnew-2.rlib").exists());
    let other = f.lane("beta", &PLENTY).unwrap().unwrap();
    assert!(other.seeded);
    assert!(other.dir.join("debug/deps/libnew-2.rlib").is_file());
    assert_ne!(other.dir, again.dir);
    assert_eq!(
        other.env(),
        vec![(
            "CARGO_TARGET_DIR".to_string(),
            other.dir.to_string_lossy().into_owned()
        )]
    );

    // Concurrent first users of one module: exactly one copies.
    let barrier = Arc::new(Barrier::new(4));
    let (home, repo, owner) = (f.home.clone(), f.repo.clone(), f.owner.clone());
    let seeded: Vec<bool> = (0..4)
        .map(|_| {
            let (barrier, home, repo, owner) =
                (barrier.clone(), home.clone(), repo.clone(), owner.clone());
            std::thread::spawn(move || {
                barrier.wait();
                lane::acquire_with_probe(&home, &repo, &owner, "gamma", &PLENTY)
                    .unwrap()
                    .unwrap()
                    .seeded
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect();
    assert_eq!(seeded.iter().filter(|s| **s).count(), 1, "{seeded:?}");
    assert!(!shared.join("lanes/gamma.partial").exists());

    // A lane outlives its wish: the next wish building in it takes it over.
    let next = Owner {
        project: "demo".into(),
        wish: Some("w-1234567890124-bcdefa".into()),
    };
    let taken = lane::acquire_with_probe(&f.home, &f.repo, &next, "alpha", &PLENTY)
        .unwrap()
        .unwrap();
    assert!(!taken.seeded);
    let entry = Ledger::open(&f.home)
        .unwrap()
        .get(&taken.dir)
        .unwrap()
        .unwrap();
    assert_eq!(entry.owner, next);
}

#[test]
fn a_lane_without_a_warm_shared_target_starts_empty() {
    let f = Fixture::new();
    let lane = f.lane("alpha", &Free(0)).unwrap().unwrap();
    assert!(!lane.seeded);
    assert!(lane.dir.is_dir());
    assert_eq!(fs::read_dir(&lane.dir).unwrap().count(), 0);
}

#[test]
fn non_cargo_repository_has_no_lane() {
    let f = Fixture::new();
    fs::remove_file(f.repo.join("Cargo.toml")).unwrap();
    assert!(f.lane("alpha", &PLENTY).unwrap().is_none());
}

#[test]
fn disk_guard_refuses_a_seed_below_the_build_floor() {
    let f = Fixture::new();
    let shared = f.warm();
    let need = (2 + 4 + 2) as u64; // fingerprint, rlib and .rustc_info.json
    let floor = Policy::default().lane_floor_bytes;
    assert_eq!(floor, 100 * GIB);
    let refused = f.lane("alpha", &Free(floor + need - 1)).err().unwrap();
    assert_eq!(refused.kind, "disk_space", "{}", refused.message);
    assert!(
        refused.message.contains("build lane alpha not seeded"),
        "{}",
        refused.message
    );
    assert!(
        refused.message.contains("lane_floor_bytes"),
        "{}",
        refused.message
    );
    assert!(!shared.join("lanes/alpha").exists());
    assert!(!shared.join("lanes/alpha.partial").exists());
    assert!(
        f.lane("alpha", &Free(floor + need))
            .unwrap()
            .unwrap()
            .seeded
    );

    // A policy reserve above the lane floor governs.
    fs::create_dir_all(f.home.join("storage")).unwrap();
    fs::write(
        f.home.join("storage/policy.json"),
        format!(r#"{{"reserve_bytes": {}}}"#, 200 * GIB),
    )
    .unwrap();
    assert_eq!(
        f.lane("beta", &Free(150 * GIB)).err().unwrap().kind,
        "disk_space"
    );
    assert!(!shared.join("lanes/beta").exists());
    // An existing lane needs no copy and is never refused.
    assert!(!f.lane("alpha", &Free(0)).unwrap().unwrap().seeded);
}

#[test]
fn retention_reclaims_idle_lanes_and_never_a_lane_in_use() {
    let f = Fixture::new();
    f.warm();
    let held = f.lane("alpha", &PLENTY).unwrap().unwrap();
    let dir = held.dir.clone();
    let policy = Policy::default();
    let planned = |mode, at| {
        retention::plan(&f.home, &policy, mode, at, &axiom::engine::build_id())
            .unwrap()
            .items
            .into_iter()
            .find(|i| i.path == dir)
    };
    assert!(
        planned(Mode::Pressure, now()).is_none(),
        "a leased lane is kept"
    );
    let later = now() + 8 * 86_400_000;
    assert!(planned(Mode::Routine, later).is_none());
    let plan = retention::plan(&f.home, &policy, Mode::Pressure, now(), &axiom::engine::build_id()).unwrap();
    let outcome = retention::execute(
        &f.home,
        &plan,
        now(),
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap();
    assert!(outcome
        .records
        .iter()
        .all(|r| normalize(Path::new(&r.path)) != dir));
    assert!(dir.is_dir());
    drop(held);
    assert!(planned(Mode::Routine, now()).is_none(), "recently used");
    assert_eq!(planned(Mode::Routine, later).unwrap().reason, "idle_lane");
    let item = planned(Mode::Pressure, now()).unwrap();
    assert_eq!(item.reason, "idle_lane");
    let plan = retention::Plan {
        items: vec![item],
        ..Default::default()
    };
    let outcome = retention::execute(
        &f.home,
        &plan,
        now(),
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(outcome.records[0].outcome, "done", "{:?}", outcome.records);
    assert!(!dir.exists());
    let ledger = Ledger::open(&f.home).unwrap();
    assert_eq!(
        ledger.get(&dir).unwrap().unwrap().state,
        EntryState::Deleted
    );
    // The shared warm target, holding the lanes directory, is never reclaimed with them.
    assert!(f.shared().join("debug").is_dir());
    let again = f.lane("alpha", &PLENTY).unwrap().unwrap();
    assert!(again.seeded, "a reclaimed lane is seeded again on next use");
    assert_eq!(
        ledger.get(&dir).unwrap().unwrap().state,
        EntryState::Present
    );
}

/// A Cargo checkout whose `probe` test prints `body`, every file dated `age_s` seconds ago.
fn probe_checkout(dir: &Path, body: &str, age_s: u64) {
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::create_dir_all(dir.join("tests")).unwrap();
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"lane-probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(dir.join("src/lib.rs"), "pub fn probe() -> u32 {\n    1\n}\n").unwrap();
    fs::write(
        dir.join("tests/probe.rs"),
        format!("#[test]\nfn probe() {{\n    assert_eq!(lane_probe::probe(), 1);\n    println!(\"{body}\");\n}}\n"),
    )
    .unwrap();
    fs::write(dir.join(".gitignore"), "/target/\n").unwrap();
    let lock = Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(lock.status.success(), "{}", String::from_utf8_lossy(&lock.stderr));
    let when = SystemTime::now() - std::time::Duration::from_secs(age_s);
    for file in ["Cargo.toml", "Cargo.lock", "src/lib.rs", "tests/probe.rs"] {
        fs::File::options().write(true).open(dir.join(file)).unwrap().set_modified(when).unwrap();
    }
}

fn verify_unit(store: &Path, unit: &str, checkout: &Path, worker_run: bool) {
    let brief = store.join(format!("{unit}.brief"));
    fs::write(
        &brief,
        "GOAL x\nSCOPE tests/probe.rs\nVERIFY cargo test --locked --offline --test probe -- --nocapture\n",
    )
    .unwrap();
    let mut rows = fs::read_to_string(store.join("units.tsv"))
        .unwrap_or_else(|_| "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n".into());
    rows.push_str(&format!("{unit}\tprobe\tpending\t\t\t\t{}\n", brief.display()));
    fs::write(store.join("units.tsv"), rows).unwrap();
    if !worker_run {
        return;
    }
    let tree = orch::snapshot(checkout, &["tests/probe.rs".into()]);
    orch::append_evidence(
        store,
        unit,
        &orch::Evidence { kind: "run".into(), command: "worker".into(), exit_code: 0, commit: tree, ts: "now".into() },
    )
    .unwrap();
}

#[test]
fn a_lane_shared_by_two_checkouts_runs_the_second_checkouts_code() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let (first, second) = (f.home.join("checkout-a"), f.home.join("checkout-b"));
    probe_checkout(&first, "BODY-FIRST", 0);
    probe_checkout(&second, "BODY-SECOND", 86_400);
    for checkout in [&first, &second] {
        git(checkout, &["init", "-q"]);
        git(checkout, &["add", "."]);
        git(checkout, &["commit", "-qm", "init"]);
    }
    let lanes = axiom::base::data_home().unwrap().join("build-lanes");
    for (unit, checkout, body) in [("a", &first, "BODY-FIRST"), ("b", &second, "BODY-SECOND")] {
        verify_unit(&f.store, unit, checkout, true);
        let run = orch::record_verify(&f.store, unit, checkout).unwrap();
        assert_eq!(run.exit_code, 0, "{}", run.output);
        assert!(
            run.output.contains(body),
            "the VERIFY evidence run for checkout {unit} must execute that checkout's test body {body}: {}",
            run.output
        );
    }
    assert!(
        lanes.read_dir().unwrap().count() >= 1,
        "both checkouts built in the numbered lane pool"
    );
}

#[test]
fn a_module_lane_shared_by_two_worktrees_runs_the_second_worktrees_code() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let (main, second) = (f.home.join("main"), f.home.join("second"));
    probe_checkout(&main, "BODY-FIRST", 0);
    git(&main, &["init", "-q"]);
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "init"]);
    git(&main, &["worktree", "add", "-q", second.to_str().unwrap()]);
    probe_checkout(&second, "BODY-SECOND", 86_400);
    fs::write(
        f.store.join("modules.md"),
        "## probe\nPURPOSE x\nPATHS tests/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n",
    )
    .unwrap();
    for (unit, checkout, body) in [("a", &main, "BODY-FIRST"), ("b", &second, "BODY-SECOND")] {
        verify_unit(&f.store, unit, checkout, false);
        let orch::Begin::Run { attempt_id, .. } =
            orch::begin_unit(&f.store, unit, "terra", checkout, false).unwrap()
        else {
            panic!("unit {unit} needs a real attempt");
        };
        let finished = orch::finish_unit(
            &f.store, unit, &attempt_id, checkout, "terra", "model",
            &serde_json::json!({"status":"completed","file_changes":[]}),
        )
        .unwrap();
        let output = fs::read_to_string(finished.verify_output.as_ref().unwrap()).unwrap();
        assert_eq!(finished.verify_exit, Some(0), "{output}");
        assert!(
            output.contains(body),
            "the engine VERIFY for worktree {unit} must execute that worktree's test body {body}: {output}"
        );
    }
}

/// Registers `unit` of module `probe` in `store` with VERIFY `verify` on `tests/probe.rs`.
fn unit_with_verify(store: &Path, unit: &str, verify: &str) {
    let brief = store.join(format!("{unit}.brief"));
    fs::write(&brief, format!("GOAL x\nSCOPE tests/probe.rs\nVERIFY {verify}\n")).unwrap();
    let mut rows = fs::read_to_string(store.join("units.tsv"))
        .unwrap_or_else(|_| "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n".into());
    rows.push_str(&format!("{unit}\tprobe\tpending\t\t\t\t{}\n", brief.display()));
    fs::write(store.join("units.tsv"), rows).unwrap();
}

/// A probe checkout without a lockfile, committed, so Cargo cannot clean it by package.
fn unlocked_checkout(dir: &Path) {
    probe_checkout(dir, "BODY", 0);
    fs::remove_file(dir.join("Cargo.lock")).unwrap();
    git(dir, &["init", "-q"]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "init"]);
}

/// Files another repository's builds left in both pool lanes, and a stale fingerprint of the
/// probe package itself.
fn plant_pool(lanes: &Path) -> Vec<PathBuf> {
    let mut foreign = Vec::new();
    for slot in ["0", "1"] {
        for (path, theirs) in [
            ("debug/.fingerprint/other-0123456789abcdef/lib-other", true),
            ("debug/deps/libother-0123456789abcdef.rlib", true),
            ("debug/.fingerprint/lane-probe-0123456789abcdef/lib-lane-probe", false),
        ] {
            let p = lanes.join(slot).join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "x").unwrap();
            if theirs {
                foreign.push(p);
            }
        }
    }
    foreign
}

#[test]
fn a_pool_lane_clean_keeps_other_packages_artifacts() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let lanes = axiom::base::data_home().unwrap().join("build-lanes");
    let foreign = plant_pool(&lanes);
    let checkout = f.home.join("checkout");
    unlocked_checkout(&checkout);
    verify_unit(&f.store, "a", &checkout, true);
    orch::record_verify(&f.store, "a", &checkout).unwrap();
    for path in &foreign {
        assert!(
            path.exists(),
            "a clean for one checkout must leave other packages' artifacts in the shared pool lane: {} is gone",
            path.display()
        );
    }
    assert!(
        ["0", "1"].iter().any(|slot| !lanes.join(slot).join("debug/.fingerprint/lane-probe-0123456789abcdef").exists()),
        "the probe package's own stale fingerprint is removed in the lane the run used"
    );
}

#[test]
fn a_manifest_cargo_cannot_load_cleans_nothing_and_leaves_the_lane_unclaimed() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let lanes = axiom::base::data_home().unwrap().join("build-lanes");
    let foreign = plant_pool(&lanes);
    let checkout = f.home.join("checkout");
    unlocked_checkout(&checkout);
    let manifest = fs::read_to_string(checkout.join("Cargo.toml")).unwrap();
    fs::write(checkout.join("Cargo.toml"), "this is not a manifest\n").unwrap();
    for unit in ["a", "b"] {
        verify_unit(&f.store, unit, &checkout, true);
    }
    let run = orch::record_verify(&f.store, "a", &checkout);
    assert!(matches!(&run, Err(error) if error.message.contains("metadata")),
        "VERIFY must stop explicitly when the workspace package listing fails: {:?}", run.as_ref().map(|r| &r.output));
    for path in &foreign {
        assert!(
            path.exists(),
            "a workspace Cargo cannot load must not wipe the shared pool lane: {} is gone",
            path.display()
        );
    }
    let stale = |slot: &str| lanes.join(slot).join("debug/.fingerprint/lane-probe-0123456789abcdef");
    assert!(stale("0").exists() && stale("1").exists(), "nothing of the unlisted workspace is cleaned");
    fs::write(checkout.join("Cargo.toml"), manifest).unwrap();
    orch::record_verify(&f.store, "b", &checkout).unwrap();
    assert!(
        !stale("0").exists() || !stale("1").exists(),
        "the lane was never recorded as clean for this checkout, so the next run cleans it"
    );
    assert!(foreign.iter().all(|path| path.exists()));
}

#[test]
fn one_checkouts_repeated_evidence_runs_keep_its_pool_lane_warm() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let checkout = f.home.join("checkout");
    probe_checkout(&checkout, "BODY-ONE", 0);
    git(&checkout, &["init", "-q"]);
    git(&checkout, &["add", "."]);
    git(&checkout, &["commit", "-qm", "init"]);
    for unit in ["a", "b"] {
        verify_unit(&f.store, unit, &checkout, true);
    }
    let first = orch::record_verify(&f.store, "a", &checkout).unwrap();
    assert!(first.exit_code == 0 && first.output.contains("BODY-ONE"), "{}", first.output);
    let second = orch::record_verify(&f.store, "b", &checkout).unwrap();
    assert_eq!(second.exit_code, 0, "{}", second.output);
    assert!(
        second.output.contains("BODY-ONE") && !second.output.contains("Compiling lane-probe"),
        "a second evidence run of the checkout that built the pool lane last must find it warm: {}",
        second.output
    );
}

#[test]
fn an_evidence_run_holds_its_module_lane_from_clean_to_build() {
    if !common::in_isolated_member_home() {
        return;
    }
    let f = Fixture::new();
    let (main, old) = (f.home.join("main"), f.home.join("old"));
    probe_checkout(&main, "BODY-B", 0);
    git(&main, &["init", "-q"]);
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "init"]);
    git(&main, &["worktree", "add", "-q", old.to_str().unwrap()]);
    probe_checkout(&old, "BODY-A", 86_400);
    let script = f.home.join("signal.py");
    fs::write(
        &script,
        "import os, sys, time\nopen(sys.argv[1], 'w').close()\nend = time.time() + 300\n\
         while len(sys.argv) > 2 and not os.path.exists(sys.argv[2]) and time.time() < end:\n    time.sleep(0.1)\n",
    )
    .unwrap();
    let (a_started, b_started, go) = (f.home.join("a-started"), f.home.join("b-started"), f.home.join("go"));
    let python = common::python();
    let cargo = "cargo test --locked --offline --test probe -- --nocapture";
    let other = f.home.join("orchestrate/demo/w-2234567890123-abcdef");
    assert_eq!(orch::run(&other, &["init".into()], true, false).exit_code, 0);
    for store in [&f.store, &other] {
        fs::write(
            store.join("modules.md"),
            "## probe\nPURPOSE x\nPATHS tests/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n",
        )
        .unwrap();
    }
    unit_with_verify(
        &f.store,
        "a",
        &format!("\"{python}\" \"{}\" \"{}\" \"{}\" && {cargo}", script.display(), a_started.display(), go.display()),
    );
    unit_with_verify(&other, "b", &format!("\"{python}\" \"{}\" \"{}\" && {cargo}", script.display(), b_started.display()));
    let finish = |store: PathBuf, unit: &'static str, checkout: PathBuf| {
        let orch::Begin::Run { attempt_id, .. } = orch::begin_unit(&store, unit, "terra", &checkout, false).unwrap() else {
            panic!("unit {unit} needs a real attempt");
        };
        std::thread::spawn(move || {
            let finished = orch::finish_unit(
                &store, unit, &attempt_id, &checkout, "terra", "model",
                &serde_json::json!({"status":"completed","file_changes":[]}),
            )
            .unwrap();
            fs::read_to_string(finished.verify_output.unwrap()).unwrap()
        })
    };
    let wait = |path: &Path, secs: u64| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        while !path.exists() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        path.exists()
    };
    let a = finish(f.store.clone(), "a", old.clone());
    assert!(wait(&a_started, 300), "unit a's VERIFY never started");
    let b = finish(other.clone(), "b", main.clone());
    let mut b = Some(b);
    let mut b_output = None;
    if wait(&b_started, 15) {
        b_output = b.take().map(|b| b.join().unwrap());
    }
    fs::write(&go, "").unwrap();
    let a_output = a.join().unwrap();
    let b_output = b_output.unwrap_or_else(|| b.unwrap().join().unwrap());
    assert!(
        a_output.contains("BODY-A"),
        "unit a's VERIFY must execute its own checkout's test body while another wish's evidence run shares the module lane: {a_output}"
    );
    assert!(b_output.contains("BODY-B"), "{b_output}");
}
