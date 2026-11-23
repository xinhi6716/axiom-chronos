mod common;

use axiom::orch::{self, dag, lifecycle::scheduler};
use serde_json::json;
use std::{fs, path::PathBuf, time::Duration};

struct Fixture {
    _home: tempfile::TempDir,
    store: PathBuf,
}

#[test]
fn amendment_oracle_classifies_owned_writes_and_reports_index_state() {
    use axiom::{
        graph::{code::index, conflicts::GraphConflictOracle, GraphStore},
        seams::{ConflictOracle, ConflictVerdict::*},
    };
    axiom::compose_graph();
    let home = common::temp();
    let repo = home.path().join("repo");
    fs::create_dir(&repo).unwrap();
    fs::write(repo.join("one.rs"), "pub fn alpha() {}\n").unwrap();
    fs::write(repo.join("two.rs"), "fn beta() { crate::alpha(); }\n").unwrap();
    let oracle = GraphConflictOracle(home.path().into());
    let one = ["one.rs".into()];
    let two = ["two.rs".into()];
    assert_eq!(
        oracle.check(&repo, &one, &two),
        Unknown {
            reason: "graph missing".into()
        },
        "missing index is explicit"
    );
    let db = GraphStore::open(home.path()).unwrap();
    index::sync(&db, &repo, None, &Default::default()).unwrap();
    assert_eq!(
        oracle.check(&repo, &one, &two),
        Disjoint,
        "code references do not share writes"
    );
    assert_eq!(
        oracle.check(&repo, &one, &one),
        Overlap {
            paths: one.to_vec()
        },
        "only owned writes overlap"
    );
    fs::write(repo.join("two.rs"), "fn changed() {}\n").unwrap();
    assert_eq!(
        oracle.check(&repo, &one, &two),
        Unknown {
            reason: "graph stale".into()
        },
        "modified source invalidates the index verdict"
    );
}

#[test]
fn amendment_composition_installs_and_scheduler_uses_oracle() {
    if std::env::var_os("SCHED_COMPOSE_TEST_CHILD").is_none() {
        let home = common::temp();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "amendment_composition_installs_and_scheduler_uses_oracle",
                "--nocapture",
            ])
            .env("SCHED_COMPOSE_TEST_CHILD", "1")
            .env("AXIOM_HOME", home.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    axiom::cli::compose::compose();
    axiom::cli::compose::compose();
    assert!(
        axiom::seams::conflict_oracle().is_some(),
        "composition installs the conflict oracle once"
    );
    let source = include_str!("../src/orch/lifecycle/scheduler.rs");
    assert!(
        !source.contains("graph::") && source.contains("conflict_oracle()"),
        "scheduler consults the lower seam"
    );
    let f = Fixture::new(&[
        ("a", "one*", "none"),
        ("b", "one.rs", "none"),
        ("c", "two.rs", "none"),
    ]);
    let repo = f._home.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let inputs = scheduler::ScheduleInputs {
        repo: Some(repo.clone()),
        ..Default::default()
    };
    let reply =
        scheduler::next_with_inputs(&f.store, None, Duration::ZERO, || inputs.clone()).unwrap();
    assert_eq!(reply.start, ["a", "c"]);
    assert_eq!(reply.waiting[0].on, ["a"]);
    assert!(reply
        .events
        .iter()
        .any(|e| e.kind == "conflict_fallback" && e.data["reason"] == "graph missing"));
    fs::write(repo.join("one.rs"), "pub fn alpha() {}\n").unwrap();
    fs::write(repo.join("two.rs"), "fn beta() { crate::alpha(); }\n").unwrap();
    let db = axiom::graph::GraphStore::open(&axiom::base::axiom_home().unwrap()).unwrap();
    axiom::graph::code::index::sync(&db, &repo, None, &Default::default()).unwrap();
    let err = scheduler::claim_with_inputs(&f.store, "b", &inputs).unwrap_err();
    assert_eq!(
        (err.kind.as_str(), err.message.as_str()),
        ("conflict", "a: path one.rs")
    );
    fs::write(repo.join("two.rs"), "fn changed() {}\n").unwrap();
    assert_eq!(
        scheduler::claim_with_inputs(&f.store, "b", &inputs)
            .unwrap_err()
            .kind,
        "conflict"
    );
    assert!(orch::events::read_events(&f.store, 0)
        .unwrap()
        .iter()
        .any(|e| e.kind == "conflict_fallback" && e.data["reason"] == "graph stale"));
}

#[test]
fn amendment_unknown_uses_paths_and_records_reason() {
    let f = Fixture::new(&[
        ("a", "src/*", "none"),
        ("b", "src/file", "none"),
        ("c", "lib/file", "none"),
    ]);
    let next = scheduler::next(&f.store, None, Duration::ZERO).unwrap();
    assert_eq!(
        next.start,
        ["a", "c"],
        "fallback admits every disjoint writer"
    );
    let wait = next.waiting.iter().find(|w| w.module == "b");
    assert!(
        wait.is_some_and(|w| w.on == ["a"]),
        "fallback preserves wildcard ownership"
    );
    assert!(
        orch::events::read_events(&f.store, 0)
            .unwrap()
            .iter()
            .any(|e| e.kind == "conflict_fallback"
                && e.data["reason"].as_str().is_some_and(|r| !r.is_empty())),
        "PATHS-only fallback has a recorded reason"
    );
}

#[test]
fn amendment_passed_inputs_govern_claims_and_replies() {
    use axiom::base::Failure;
    use scheduler::ScheduleInputs;
    let f = Fixture::new(&[("a", "src/", "none")]);
    let late_error = Err(Failure::new("io", "unreadable goal"));
    let mut inputs = ScheduleInputs {
        interjection_paused: Ok(Some("ij-7".into())),
        goal_hold: late_error.clone(),
        ..Default::default()
    };
    for reason in ["interjection ij-7 paused", "stopped", "disk_space"] {
        let err = scheduler::claim_with_inputs(&f.store, "a", &inputs).err();
        assert!(
            err.is_some_and(|e| e.kind == "held" && e.message == reason),
            "explicit claim honors passed hold precedence: {reason}"
        );
        let next =
            scheduler::next_with_inputs(&f.store, None, Duration::ZERO, || inputs.clone()).unwrap();
        assert_eq!(next.held.as_deref(), Some(reason));
        assert!(next.start.is_empty() && next.running.is_empty() && next.units_ready.is_empty());
        inputs.interjection_paused = Ok(None);
        inputs.goal_hold = Ok((reason.contains("ij-7")).then(|| "stopped".into()));
        inputs.disk_pause = Ok(Some("disk_space".into()));
    }
    inputs.disk_pause = late_error;
    assert_eq!(
        scheduler::claim_with_inputs(&f.store, "absent", &inputs)
            .unwrap_err()
            .kind,
        "not_found"
    );
    assert_eq!(
        scheduler::claim_with_inputs(&f.store, "a", &inputs)
            .unwrap_err()
            .kind,
        "io"
    );
    let next = scheduler::next_with_inputs(&f.store, None, Duration::ZERO, ScheduleInputs::default)
        .unwrap();
    assert_eq!(next.start, ["a"], "clearing the hold admits the writer");
}

impl Fixture {
    fn cli(&self, args: &[&str]) -> std::process::Output {
        axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"))
            .args(["orch", "--store"])
            .arg(&self.store)
            .arg("--json")
            .args(args)
            .env("AXIOM_HOME", self._home.path())
            .env("AXIOM_DATA_HOME", self._home.path())
            .env("AXIOM_CODEX_MAX_PARALLEL", "48")
            .output()
            .unwrap()
    }

    fn schedule(&self, args: &[&str]) -> serde_json::Value {
        let output = self.cli(args);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn new(modules: &[(&str, &str, &str)]) -> Self {
        let home = common::temp();
        let store = home.path().join("orchestrate/demo");
        fs::create_dir_all(store.join("reports")).unwrap();
        let map: String = modules
            .iter()
            .map(|(id, paths, deps)| format!(
                "## {id}\nPURPOSE x\nPATHS {paths}\nDEPENDS {deps}\nCONTRACT x\nACCEPT test `echo ok`\n"
            ))
            .collect();
        if !map.is_empty() {
            fs::write(store.join("modules.md"), map).unwrap();
        }
        fs::write(
            store.join("units.tsv"),
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
        )
        .unwrap();
        Self { _home: home, store }
    }

    fn unit(&self, id: &str, track: &str, scope: &str, fields: &str) {
        use std::io::Write;
        let brief = self.store.join(format!("{id}.brief"));
        fs::write(
            &brief,
            format!("GOAL build\nSCOPE {scope}\nVERIFY echo ok\n{fields}"),
        )
        .unwrap();
        writeln!(
            fs::OpenOptions::new()
                .append(true)
                .open(self.store.join("units.tsv"))
                .unwrap(),
            "{id}\t{track}\tpending\t\t\t\t{}",
            brief.display()
        )
        .unwrap();
    }

    fn record(&self, id: &str, kind: &str, exit_code: i32) {
        orch::append_evidence(
            &self.store,
            id,
            &orch::Evidence {
                kind: kind.into(),
                command: if kind == "run" {
                    "terra"
                } else {
                    "chronos:reviewer"
                }
                .into(),
                exit_code,
                commit: "tree:1".into(),
                ts: "t".into(),
            },
        )
        .unwrap();
    }

    fn verify(&self, id: &str, accept: bool) {
        self.record(id, "run", 0);
        self.record(id, "verify", 0);
        if accept {
            self.record(id, "accept", 0);
        }
        self.record(id, "review", 0);
    }

    fn ready(&self, free: usize) -> Vec<String> {
        dag::ready_units(&self.store, free).unwrap()
    }

    fn repo(&self) -> PathBuf {
        let repo = self._home.path().join("repo");
        fs::create_dir(&repo).unwrap();
        let result = axiom::base::proc::cmd("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        repo
    }

    fn claim(&self, unit: &str, track: &str, scope: &str) {
        fs::write(self.store.join("claims.tsv"), format!(
            "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\n{unit}\ta1\t{scope}\tt\t{track}\tdemo\t0\t\n"
        )).unwrap();
    }
}

#[test]
fn unit_ready_when_only_input_unit_verified() {
    let f = Fixture::new(&[("a", "a/", "none"), ("b", "b/", "a")]);
    f.unit("a1", "a", "a/first", "");
    f.unit("a2", "a", "a/second", "");
    f.unit("b1", "b", "b/first", "DEPENDS a1\n");
    f.unit("b2", "b", "b/second", "");
    f.verify("a1", false);
    f.claim("a2", "a", "a/second");
    assert_eq!(
        f.ready(2),
        ["b1"],
        "only explicit input verified; legacy edge still waits"
    );
    assert_eq!(
        dag::unit_inputs(&f.store, "b1").unwrap(),
        ["a1"],
        "explicit unit narrows its module edge"
    );
    f.record("a1", "review", 1);
    assert!(
        f.ready(2).is_empty(),
        "a failed re-review withdraws the dependant"
    );
}

#[test]
fn claim_uses_the_ready_units_own_inputs() {
    let f = Fixture::new(&[("a", "a/", "none"), ("b", "b/", "a")]);
    f.unit("a1", "a", "a/first", "");
    f.unit("a2", "a", "a/second", "");
    f.unit("b1", "b", "b/first", "DEPENDS a1\n");
    f.verify("a1", false);
    f.claim("a2", "a", "a/second");
    let repo = f.repo();
    let offer = f.schedule(&["schedule", "next", "--timeout", "0"]);
    let ready = f.schedule(&["ready"]);
    assert_eq!(offer["units_ready"], json!(["b1"]));
    let result = orch::begin_unit(&f.store, "b1", "worker", &repo, false);
    assert!(
        matches!(&result, Ok(orch::Begin::Run { .. })),
        "the real claim must accept the offered b1: {:?}", result.as_ref().err()
    );
    let Ok(orch::Begin::Run { attempt_id, .. }) = result else {
        unreachable!();
    };
    assert_eq!(ready["ready"], offer["units_ready"], "ready agrees with the offer");
    assert_eq!(
        orch::begin_unit(&f.store, "b1", "worker", &repo, false).err().unwrap().kind,
        "already_running",
        "the same offer cannot start a second attempt"
    );
    orch::release_claim(&f.store, "b1", &attempt_id).unwrap();
}

#[test]
fn claim_rechecks_a_withdrawn_offer() {
    let f = Fixture::new(&[("a", "a/", "none"), ("b", "b/", "none")]);
    f.unit("a1", "a", "a/first", "");
    f.unit("b1", "b", "b/first", "DEPENDS a1\n");
    f.verify("a1", false);
    let repo = f.repo();
    assert_eq!(f.schedule(&["schedule", "next", "--timeout", "0"])["units_ready"], json!(["b1"]));
    f.record("a1", "review", 1);
    let result = orch::begin_unit(&f.store, "b1", "worker", &repo, false);
    assert!(
        matches!(&result, Err(err) if err.kind == "not_ready" && err.message.contains("a1")),
        "the real claim must reject b1 after a1 loses verification: {:?}", result.as_ref().err()
    );
    assert!(!f.store.join("checkpoints/b1.json").exists());
    let claims = f.store.join("claims.tsv");
    assert!(!claims.exists() || !fs::read_to_string(claims).unwrap().contains("b1\t"));
    assert!(!f.store.join("receipts/attempts.jsonl").exists());
    f.verify("a1", false);
    let orch::Begin::Run { attempt_id, .. } =
        orch::begin_unit(&f.store, "b1", "worker", &repo, false).unwrap()
    else {
        panic!("restoring verification must allow a fresh claim");
    };
    orch::release_claim(&f.store, "b1", &attempt_id).unwrap();
}

#[test]
fn ready_reports_unit_dependencies_and_project_holds() {
    let f = Fixture::new(&[("a", "a/", "none"), ("b", "b/", "none")]);
    f.unit("a1", "a", "a/first", "");
    f.unit("b1", "b", "b/first", "DEPENDS a1\n");
    let ready = f.schedule(&["ready"]);
    assert_eq!(ready["ready"], json!(["a1"]));
    assert!(ready["waiting"].as_array().unwrap().iter()
        .any(|row| row["unit"] == "b1" && row["next"].as_str().is_some_and(|s| s.starts_with("wait a1"))),
        "ready must report waiting units by their unit dependencies: {ready}");

    orch::events::append_event(&f.store, "interjection_classified", None, None,
        json!({"id":"ij-1", "kind":"pause_batch"})).unwrap();
    let next = f.schedule(&["schedule", "next", "--timeout", "0"]);
    let ready = f.schedule(&["ready"]);
    assert_eq!(next["held"], "interjection ij-1 paused");
    assert_eq!(ready["ready"], next["units_ready"], "both commands must honor the same project hold");
}

#[test]
fn composed_scheduler_observes_pause_and_resume() {
    let f = Fixture::new(&[("a", "src/", "none")]);
    f.unit("a1", "a", "src/lib", "");
    let next = || f.schedule(&["schedule", "next", "--timeout", "0"]);
    assert_eq!(next()["start"], json!(["a"]));
    orch::events::append_event(&f.store, "interjection_classified", None, None,
        json!({"id": "ij-1", "kind": "pause_batch"})).unwrap();
    let paused = next();
    assert_eq!(paused["held"], "interjection ij-1 paused",
        "the real scheduler must query the installed pause provider");
    assert_eq!(paused["running"], json!(["a"]));
    assert_eq!(paused["start"], json!([]));
    assert_eq!(paused["units_ready"], json!([]));
    assert_eq!(f.schedule(&["ready"])["waiting"][0]["next"], "hold interjection ij-1 paused");
    let claim = f.cli(&["schedule", "claim", "a"]);
    assert!(!claim.status.success());
    assert!(String::from_utf8_lossy(&claim.stderr).contains("interjection ij-1 paused"));
    orch::events::append_event(&f.store, "interjection_applied", None, None,
        json!({"id": "ij-1"})).unwrap();
    assert_eq!(next()["units_ready"], json!(["a1"]));
}

#[test]
fn unit_ready_when_own_inputs_verified() {
    let f = Fixture::new(&[]);
    f.unit("out", "main", "out", "DEPENDS input\n");
    f.unit("input", "main", "input", "");
    assert_eq!(
        f.ready(2),
        ["input"],
        "explicit inputs also gate a wish without a map"
    );
    f.verify("input", false);
    assert_eq!(f.ready(2), ["out"], "own input verification unlocks work");
}

#[test]
fn twenty_wide_dag_returns_twenty_ready() {
    let f = Fixture::new(&[
        ("scaffold", "types/", "none"),
        ("feature", "impl/", "scaffold"),
    ]);
    f.unit("types", "scaffold", "types/lib", "");
    f.unit("extra", "scaffold", "types/extra", "");
    for n in 0..20 {
        f.unit(
            &format!("u{n}"),
            "feature",
            &format!("impl/{n}"),
            "DEPENDS types\n",
        );
    }
    f.verify("types", true);
    f.claim("extra", "scaffold", "types/extra");
    assert_eq!(
        f.ready(48).len(),
        20,
        "twenty ready units fill a 48-slot pool beyond the module barrier"
    );
    assert_eq!(
        f.ready(2),
        ["u0", "u1"],
        "two slots can serve the same module"
    );
}

#[test]
fn critical_path_wins_before_map_order_and_conflicting_scope() {
    let f = Fixture::new(&[("m", "src/", "none")]);
    f.unit("short", "m", "src/shared/", "");
    f.unit("long", "m", "src/shared/main", "");
    f.unit("leaf", "m", "src/leaf", "DEPENDS long\n");
    assert_eq!(
        f.ready(2),
        ["long"],
        "longest chain wins; overlapping work never shares a wave"
    );
}

#[test]
fn critical_path_ties_follow_map_before_registration() {
    let f = Fixture::new(&[("a", "a/", "none"), ("b", "b/", "none")]);
    f.unit("b1", "b", "b/one", "");
    f.unit("a1", "a", "a/one", "");
    assert_eq!(f.ready(1), ["a1"], "map order breaks equal critical paths");
}

#[test]
fn feature_units_wait_for_scaffold_accept() {
    let f = Fixture::new(&[
        ("scaffold", "types/", "none"),
        ("feature", "feature/", "scaffold"),
    ]);
    f.unit("types", "scaffold", "types/lib", "KIND scaffold\n");
    f.unit("f", "feature", "feature/lib", "DEPENDS types\n");
    f.verify("types", false);
    assert!(
        f.ready(4).is_empty(),
        "scaffold review without ACCEPT is insufficient"
    );
    f.record("types", "accept", 0);
    assert_eq!(f.ready(4), ["f"], "scaffold ACCEPT unlocks the feature");
}

#[test]
fn modules_depending_only_on_scaffold_ready_in_parallel() {
    let f = Fixture::new(&[
        ("scaffold", "api/", "none"),
        ("x", "x/", "scaffold"),
        ("y", "y/", "scaffold"),
    ]);
    f.unit("types", "scaffold", "api/lib", "KIND scaffold\n");
    f.unit("other", "scaffold", "api/other", "");
    f.unit("x1", "x", "x/lib", "DEPENDS types\n");
    f.unit("y1", "y", "y/lib", "DEPENDS types\n");
    f.verify("types", true);
    f.claim("other", "scaffold", "api/other");
    assert_eq!(
        f.ready(2),
        ["x1", "y1"],
        "all verified scaffold dependants start together"
    );
}

#[test]
fn removal_units_run_before_build_units_on_same_paths() {
    let f = Fixture::new(&[("m", "src/", "none")]);
    f.unit("cleanup", "m", "src/x", "KIND cleanup\n");
    f.unit("build", "m", "src/x", "KIND reshape\n");
    f.unit("remove", "m", "src/x", "KIND remove\n");
    assert_eq!(
        f.ready(3),
        ["remove"],
        "subtraction precedes construction on overlapping paths"
    );
    f.verify("remove", false);
    assert_eq!(
        f.ready(3),
        ["build"],
        "construction precedes cleanup on overlapping paths"
    );
    f.verify("build", false);
    assert_eq!(f.ready(3), ["cleanup"], "cleanup follows construction");
}

#[test]
fn scaffold_and_removal_units_ordered_before_features() {
    let f = Fixture::new(&[("scaffold", "api/", "none"), ("m", "src/", "scaffold")]);
    f.unit("types", "scaffold", "api/lib", "KIND scaffold\n");
    f.unit("feature", "m", "src/x", "DEPENDS types\n");
    f.unit("remove", "m", "src/x", "DEPENDS types\nKIND remove\n");
    assert_eq!(
        f.ready(3),
        ["types"],
        "scaffold goes before declared dependants"
    );
    f.verify("types", true);
    assert_eq!(
        f.ready(3),
        ["remove"],
        "after scaffold the removal goes before feature work"
    );
}

#[test]
fn independent_modules_all_start_one_failing() {
    let f = Fixture::new(&[
        ("a", "src/a", "none"),
        ("b", "src/b", "none"),
        ("c", "src/c", "none"),
    ]);
    f.unit("a1", "a", "src/a", "");
    f.unit("b1", "b", "src/b", "");
    f.unit("c1", "c", "src/c", "");
    let reply = |cursor| {
        serde_json::to_value(scheduler::next(&f.store, cursor, Duration::ZERO).unwrap()).unwrap()
    };
    let initial = reply(None);
    assert_eq!(
        initial["units_ready"],
        json!(["a1", "b1", "c1"]),
        "disjoint modules fan out in the first reply"
    );
    f.record("a1", "run", 1);
    f.record("a1", "run", 1);
    f.verify("b1", true);
    let next = reply(initial["cursor"].as_u64());
    assert_eq!(
        next["units_ready"],
        json!(["c1"]),
        "a failed peer does not prevent unrelated readiness"
    );
    f.verify("c1", true);
    assert_eq!(
        reply(next["cursor"].as_u64())["verified"],
        json!(["b", "c"]),
        "independent peers finish even when one fails"
    );
}

#[test]
fn independent_modules_start_in_parallel_one_failing() {
    let f = Fixture::new(&[("a", "a/", "none"), ("b", "b/", "none")]);
    f.unit("fail", "a", "a/lib", "");
    f.unit("pass", "b", "b/lib", "");
    assert_eq!(
        f.ready(2),
        ["fail", "pass"],
        "initial dispatch needs no global pilot"
    );
    f.record("fail", "run", 1);
    f.record("fail", "run", 1);
    let next =
        serde_json::to_value(scheduler::next(&f.store, None, Duration::ZERO).unwrap()).unwrap();
    assert_eq!(
        next["units_ready"],
        json!(["pass"]),
        "one failure does not stop independent dispatch"
    );
}

#[test]
fn codex_slots_depend_on_base_instead_of_council() {
    let slots = include_str!("../src/codex/slots.rs");
    assert!(!slots.contains("council::"), "R2-3 #8: slot parsing has no council dependency");
}

#[test]
fn riskiest_unknown_first_among_equal_critical_path() {
    axiom::install_arena_records().unwrap();
    #[path = "common/arena.rs"]
    mod arena_fixture;
    let f = Fixture::new(&[("m", "src/", "none"), ("n", "lib/", "none")]);
    let map_path = f.store.join("modules.md");
    let map = fs::read_to_string(&map_path).unwrap().replace(
        "## n", "ROUTING\n  default sol/high standard ordinary\n  explore astra/xhigh novel unknown\n## n",
    );
    fs::write(map_path, format!("{map}ROUTING\n  default astra/xhigh prior_failure retry\n")).unwrap();
    f.unit("ordinary", "m", "src/plain", "");
    f.unit("explore", "m", "src/new", "RISK trivial\n");
    let arena = arena_fixture::closed_arena(&f.store, "explore", "explore", "design",
        &[("opus", "alternative one"), ("claude-fable-5-2", "alternative two")], &[]);
    assert!(arena.status.success(), "closed explore arena: {arena:?}");
    f.unit("retry", "n", "lib/retry", "");
    f.unit("root", "m", "src/root", "");
    f.unit("leaf", "m", "src/leaf", "DEPENDS root\n");
    let next = f.schedule(&["schedule", "next", "--timeout", "0"]);
    assert_eq!(next["units_ready"], json!(["root", "explore", "retry", "ordinary"]),
        "critical path wins first, then the unit route or the module default supplies risk");
}

#[test]
fn checkpointed_goal_holds_implementation_until_approval() {
    axiom::cli::compose::compose();
    let f = Fixture::new(&[("feature", "src/", "none"), ("interfaces", "api/", "none")]);
    let map_path = f.store.join("modules.md");
    let map = fs::read_to_string(&map_path).unwrap()
        .replace("## interfaces\n", "## interfaces\nKIND scaffold\n");
    fs::write(&map_path, &map).unwrap();
    let goal = f.store.join("goal.json");
    fs::write(&goal, r#"{"wish":"Build a library","design_checkpoint":"requested"}"#).unwrap();
    let next = || f.schedule(&["schedule", "next", "--timeout", "0"]);
    let first = next();
    assert_eq!(first["start"], json!(["interfaces"]),
        "the map-declared scaffold alone is claimed before any units are registered");
    f.unit("build", "feature", "src/lib", "");
    f.unit("types", "interfaces", "api/types", "");
    assert_eq!(next()["units_ready"], json!(["types"]));
    assert_eq!(f.schedule(&["ready"])["ready"], json!(["types"]));
    assert_eq!(f.ready(1), ["types"], "held work cannot consume the last ready slot");
    let attempt = f.cli(&["schedule", "claim", "feature"]);
    let diagnostic = format!("{}{}", String::from_utf8_lossy(&attempt.stdout), String::from_utf8_lossy(&attempt.stderr));
    assert!(!attempt.status.success() && diagnostic.contains("checkpoint"), "{diagnostic}");

    let approval = json!({"kind":"design_checkpoint","approved":true,"approved_by":"user",
        "map_sha256":axiom::seams::sha256_hex(map.as_bytes())});
    let checkpoint = f.store.join("checkpoint.json");
    fs::write(&checkpoint, approval.to_string()).unwrap();
    assert_eq!(next()["units_ready"], json!(["build", "types"]), "a matching signature releases the feature");
    fs::write(&map_path, format!("{map}\n")).unwrap();
    let stale = next();
    assert_eq!(stale["units_ready"], json!(["types"]), "an edit withdraws the previous approval");
    assert_eq!(stale["start"], json!(["interfaces"]), "replaying an older claim cannot bypass a changed map");
    let result = orch::begin_unit(&f.store, "build", "worker", &f.repo(), false);
    assert!(matches!(&result, Err(e) if e.kind == "checkpoint_required"),
        "an expired approval cannot start a real attempt: {:?}", result.as_ref().err());
    assert!(!f.store.join("checkpoints/build.json").exists());
    fs::write(goal, r#"{"wish":"Build a library"}"#).unwrap();
    assert_eq!(next()["units_ready"], json!(["build", "types"]), "ordinary wishes need no approval");
}

#[test]
fn checkpoint_does_not_exempt_a_feature_named_scaffold() {
    let f = Fixture::new(&[("scaffold", "src/", "none"), ("interfaces", "api/", "none")]);
    let map_path = f.store.join("modules.md");
    let map = fs::read_to_string(&map_path).unwrap()
        .replace("## interfaces\n", "## interfaces\nKIND scaffold\n");
    fs::write(&map_path, map).unwrap();
    fs::write(f.store.join("goal.json"), r#"{"design_checkpoint":"requested"}"#).unwrap();
    let next = f.schedule(&["schedule", "next", "--timeout", "0"]);
    assert_eq!(next["start"], json!(["interfaces"]),
        "the old scaffold name grants no exemption when the map declares a different scaffold");
}

#[test]
fn race_rule_declared_before_spawn_is_applied() {
    let f = Fixture::new(&[("m", "src/", "none")]);
    let brief = "RACE first_pass 2\nRACE_ARM fake-one high\nRACE_ARM fake-two max\n";
    f.unit("compare", "m", "src/a", brief);
    f.unit("ordinary", "m", "src/b", "CONTEXT\nRACE best_of 3\n");
    let next = || f.schedule(&["schedule", "next", "--timeout", "0"]);
    let offered = next();
    let offer = &offered["race_offers"][0];
    assert_eq!(offer["unit"], "compare", "the real scheduler must emit the declared race offer");
    assert_eq!(offered["race_offers"].as_array().unwrap().len(), 1);
    assert_eq!(offered["units_ready"], json!(["compare", "ordinary"]));
    assert_eq!(offer["rule"], "first_pass");
    let path = f.store.join("compare.brief");
    let original = fs::read_to_string(&path).unwrap();
    assert_eq!(offer["brief_sha256"], axiom::seams::sha256_hex(original.as_bytes()));
    assert_eq!(offer["arms"], json!([
        {"model": "fake-one", "effort": "high"},
        {"model": "fake-two", "effort": "max"}
    ]));
    let edited = original.replace("first_pass", "rank_all").replace("fake-one", "fake-other");
    fs::write(&path, &edited).unwrap();
    let refreshed = next();
    let new_offer = &refreshed["race_offers"][0];
    assert_eq!(new_offer["rule"], "rank_all");
    assert_eq!(new_offer["arms"][0]["model"], "fake-other");
    assert_ne!(new_offer["brief_sha256"], offer["brief_sha256"], "a consumer can detect that its issued offer no longer matches the brief");
    assert_eq!(new_offer["brief_sha256"], axiom::seams::sha256_hex(edited.as_bytes()));
}

#[test]
fn invalid_race_arm_count_fails_closed() {
    let f = Fixture::new(&[("m", "src/", "none")]);
    f.unit("compare", "m", "src/a", "RACE best_of 18446744073709551615\nRACE_ARM fake-one high\n");
    let result = orch::begin_unit(&f.store, "compare", "worker", &f.repo(), false);
    assert!(matches!(&result, Err(e) if e.message.contains("RACE")),
        "a declared race must supply a route for every arm");
    assert!(!f.store.join("checkpoints/compare.json").exists());
    let output = f.cli(&["schedule", "next", "--timeout", "0"]);
    assert!(output.status.success(), "a malformed RACE must not fail the whole schedule");
    let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["units_ready"], json!([]));
    assert!(reply.get("race_offers").is_none());
    assert!(orch::events::read_events(&f.store, 0).unwrap().iter()
        .all(|e| e.kind != orch::events::MODULE_CLAIMED),
        "an invalid race offer must fail before recording a module claim");
}

#[test]
fn broken_briefs_are_isolated_in_ready() {
    let f = broken_brief_fixture();
    let output = f.cli(&["ready"]);
    assert!(output.status.success(), "bad briefs must not fail orch ready for independent units");
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["ready"], json!(["a1", "b1", "c1"]));
    for (unit, reason) in [
        ("unreadable", "brief_unreadable"),
        ("invalid", "brief_invalid"),
        ("bad-race", "race_invalid"),
    ] {
        assert!(value["waiting"].as_array().unwrap().iter().any(|entry|
            entry["unit"] == unit && entry["next"].as_str().is_some_and(|next| next.contains(reason))),
            "{unit} needs the waiting reason {reason}: {value}");
    }
    assert!(value["waiting"].as_array().unwrap().iter().any(|entry|
        entry["unit"] == "dependent" && entry["next"] == "wait invalid"));
}

#[test]
fn broken_briefs_are_isolated_in_schedule_and_reported_once() {
    let f = broken_brief_fixture();
    let args = ["schedule", "next", "--timeout", "0"];
    let output = f.cli(&args);
    assert!(output.status.success(), "bad briefs must not abort schedule next for healthy units");
    let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["units_ready"], json!(["a1", "b1", "c1"]));
    assert_eq!(reply["start"], json!(["a", "b", "c"]));
    f.schedule(&args);
    let history = orch::events::read_events(&f.store, 0).unwrap();
    let rejected: Vec<_> = history.iter().filter(|e| e.kind == "unit_brief_rejected").collect();
    assert_eq!(rejected.len(), 3, "repeated polls must report each unchanged brief failure once");
    for (unit, reason) in [
        ("unreadable", "brief_unreadable"),
        ("invalid", "brief_invalid"),
        ("bad-race", "race_invalid"),
    ] {
        assert!(rejected.iter().any(|e| e.unit.as_deref() == Some(unit) && e.data["reason"] == reason));
    }
    fs::write(f.store.join("unreadable.brief"), "GOAL repaired\nSCOPE broken/one\nVERIFY echo ok\n").unwrap();
    let repaired = f.schedule(&args);
    assert_eq!(repaired["units_ready"], json!(["unreadable", "a1", "b1", "c1"]));
    assert_eq!(repaired["start"], json!(["broken", "a", "b", "c"]));
}

#[test]
fn broken_briefs_do_not_stop_authoritative_claims_of_independent_units() {
    let f = broken_brief_fixture();
    let repo = f.repo();
    let result = orch::begin_unit(&f.store, "a1", "worker", &repo, false);
    assert!(matches!(&result, Ok(orch::Begin::Run { .. })),
        "the real claim must ignore unrelated brief failures: {:?}", result.as_ref().err());
    let Ok(orch::Begin::Run { attempt_id, .. }) = result else { unreachable!() };
    orch::release_claim(&f.store, "a1", &attempt_id).unwrap();
    let result = orch::begin_unit(&f.store, "dependent", "worker", &repo, false);
    assert!(matches!(&result, Err(e) if e.kind == "not_ready" && e.message.contains("invalid")),
        "a bad input must still block its dependent: {:?}", result.as_ref().err());
    assert!(!f.store.join("checkpoints/dependent.json").exists());
    assert_eq!(dag::unit_inputs(&f.store, "a1").unwrap(), Vec::<String>::new());
    assert!(dag::unit_inputs(&f.store, "invalid").is_err());
}

fn broken_brief_fixture() -> Fixture {
    let f = Fixture::new(&[
        ("broken", "broken/", "none"),
        ("a", "a/", "none"),
        ("b", "b/", "none"),
        ("c", "c/", "none"),
    ]);
    f.unit("unreadable", "broken", "broken/one", "");
    f.unit("invalid", "broken", "broken/two", "");
    f.unit("bad-race", "broken", "broken/three", "RACE rank_all 2\nRACE_ARM fake-one high\n");
    fs::remove_file(f.store.join("unreadable.brief")).unwrap();
    fs::write(f.store.join("invalid.brief"), "VERIFY echo ok\n").unwrap();
    f.unit("a1", "a", "a/lib", "");
    f.unit("b1", "b", "b/lib", "");
    f.unit("c1", "c", "c/lib", "");
    f.unit("dependent", "c", "c/dependent", "DEPENDS invalid\n");
    f
}

#[test]
fn scheduler_has_no_upper_layer_imports() {
    let root = common::repo_root();
    for file in ["src/orch/lifecycle/scheduler.rs", "src/orch/dag.rs"] {
        let text = fs::read_to_string(root.join(file)).unwrap();
        for target in ["engine", "playbook"] {
            assert!(!text.contains(&format!("{target}::")),
                "{file} must receive {target} through a composition port");
        }
    }
}

#[test]
fn released_module_units_wait_for_explicit_reclaim() {
    let f = Fixture::new(&[("a", "a/", "none"), ("b", "b/", "none")]);
    f.unit("a1", "a", "a/lib", "");
    f.unit("b1", "b", "b/lib", "");
    let next = || f.schedule(&["schedule", "next", "--timeout", "0"]);
    assert_eq!(next()["start"], json!(["a", "b"]));
    f.schedule(&["schedule", "release", "a", "--reason", "dispatcher failed"]);
    let stuck = next();
    assert_eq!(stuck["stuck"][0]["module"], "a");
    assert_eq!(stuck["units_ready"], json!(["b1"]),
        "a failed dispatcher stays released on the unit scheduling path");
    assert_eq!(f.ready(1), ["b1"]);
    let repo = f.repo();
    let result = orch::begin_unit(&f.store, "a1", "worker", &repo, false);
    assert!(matches!(&result, Err(e) if e.kind == "not_ready" && e.message.contains("released")),
        "the real claim must also block a released module: {:?}", result.as_ref().err());
    assert!(!f.store.join("checkpoints/a1.json").exists());
    f.schedule(&["schedule", "claim", "a"]);
    assert_eq!(next()["units_ready"], json!(["a1", "b1"]));
    let orch::Begin::Run { attempt_id, .. } = orch::begin_unit(&f.store, "a1", "worker", &repo, false).unwrap() else {
        panic!("explicit reclaim must allow a new attempt");
    };
    orch::release_claim(&f.store, "a1", &attempt_id).unwrap();
}

#[test]
fn release_closes_activities_after_an_interrupted_release() {
    let f = Fixture::new(&[("a", "a/", "none")]);
    f.schedule(&["schedule", "next", "--timeout", "0"]);
    orch::events::activity_start(&f.store, "a", "dispatcher", "brief").unwrap();
    orch::events::append_event(&f.store, orch::events::MODULE_RELEASED, Some("a"), None,
        json!({"reason":"interrupted","ready":true})).unwrap();
    let release = || f.cli(&["schedule", "release", "a", "--reason", "interrupted"]);
    let recovered = release();
    assert!(recovered.status.success(), "replaying a released module must finish cancelling its activities: {}",
        String::from_utf8_lossy(&recovered.stderr));
    assert!(orch::events::open_activities(&f.store).unwrap().is_empty());
    let events = orch::events::read_events(&f.store, 0).unwrap();
    assert_eq!(events.iter().filter(|e| e.kind == orch::events::MODULE_RELEASED).count(), 1);
    assert_eq!(events.iter().filter(|e| e.kind == orch::events::ACTIVITY_FINISH).count(), 1);
    assert!(!release().status.success(), "a completed release still reports not_claimed");
}
