mod common;

use axiom::orch::{self, dag, lifecycle::scheduler};
use serde_json::json;
use std::{fs, path::PathBuf, time::Duration};

struct Fixture {
    _home: tempfile::TempDir,
    store: PathBuf,
}

impl Fixture {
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
