use axiom::orch;
use std::{fs, path::Path, sync::Barrier};

fn call(store: &Path, args: &[&str]) -> orch::Output {
    orch::run(store, &args.iter().map(|arg| (*arg).into()).collect::<Vec<_>>(), false, true)
}

const MAP: &str = "## first\nPURPOSE x\nPATHS src/a\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n\n## second\nPURPOSE y\nPATHS src/b\nDEPENDS first\nCONTRACT y\nACCEPT test `echo ok`\n";

#[test]
fn map_amend_inserts_into_target_module() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    fs::write(store.join("modules.md"), MAP).unwrap();
    let amendment = store.join("amendment");
    fs::write(&amendment, "Refine the contract.\n  Preserve the prior clause.").unwrap();
    let out = call(store, &["map", "amend", "first", "--text", amendment.to_str().unwrap()]);
    assert_eq!(out.exit_code, 0, "map amendment must succeed: {}", out.stderr);
    let actual = fs::read_to_string(store.join("modules.md")).unwrap();
    assert!(actual.contains("\nAMENDMENT Refine the contract.\n  Preserve the prior clause.\n\n## second\n"), "amendment must be in the first module: {actual}");
}

#[test]
fn map_amend_refuses_invalid_map_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    let broken = MAP.replace("DEPENDS first", "DEPENDS nonexistent");
    fs::write(store.join("modules.md"), &broken).unwrap();
    let amendment = store.join("amendment");
    fs::write(&amendment, "Clarify the check.").unwrap();
    let out = call(store, &["map", "amend", "first", "--text", amendment.to_str().unwrap()]);
    assert!(out.exit_code != 0 && format!("{}{}", out.stdout, out.stderr).contains("nonexistent"), "map lint must name the missing dependency: {out:?}");
    assert_eq!(fs::read_to_string(store.join("modules.md")).unwrap(), broken);
}

#[test]
fn shared_store_sources_fit_the_size_limit() {
    for (file, text) in [("store.rs", include_str!("../src/orch/store.rs")), ("lifecycle.rs", include_str!("../src/orch/lifecycle.rs"))] {
        assert!(text.lines().count() <= 1000, "{file} must have at most 1,000 lines");
    }
}

#[test]
fn sixteen_thread_appends_lose_no_event() {
    let dir = tempfile::tempdir().unwrap();
    let barrier = Barrier::new(16);
    std::thread::scope(|s| {
        for n in 0..16 {
            let dir = &dir;
            let barrier = &barrier;
            s.spawn(move || {
                barrier.wait();
                axiom::base::events::append_event(dir.path(), "test", None, None, serde_json::json!(n)).unwrap();
            });
        }
    });
    let rows = axiom::base::events::read_events(dir.path(), 0).unwrap();
    assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), (1..=16).collect::<Vec<_>>());
    let mut payloads = rows.iter().map(|r| r.data.as_u64().unwrap()).collect::<Vec<_>>();
    payloads.sort_unstable();
    assert_eq!(payloads, (0..16).collect::<Vec<_>>());
}

#[test]
fn orch_does_not_import_bridge_or_goal() {
    let summary = include_str!("../src/orch/summary.rs");
    let store = include_str!("../src/orch/store.rs");
    assert!(!summary.contains("crate::bridge") && !store.contains("crate::goal"), "bridge tests and Goal data belong outside the orch upward edges");
}

#[test]
fn orch_dispatch_has_no_upper_layer_dependencies() {
    let commands = include_str!("../src/orch/commands.rs");
    for edge in ["crate::laya", "crate::engine::policy", "crate::setup"] {
        assert!(!commands.contains(edge), "CLI composition owns {edge}");
    }
}

#[test]
fn progress_is_a_replayable_attempt_event() {
    use axiom::base::events::*;
    let t = tempfile::tempdir().unwrap();
    let p = Progress { kind: ProgressKind::MatrixEnd, unit:"a".into(), attempt:Some("a-1".into()), detail:serde_json::json!({"case":"finished"}) };
    append_progress(t.path(), &p).unwrap();
    let rows = read_events(t.path(), 0).unwrap();
    assert_eq!(rows.len(), 1, "progress must append an event readable by watch");
    let row = &rows[0];
    assert_eq!(row.unit.as_deref(), Some("a"));
    assert_eq!(row.kind, MATRIX_END);
    assert_eq!(row.data["attempt"], "a-1");
    assert_eq!(row.data["detail"], p.detail);
}

#[test]
#[cfg(debug_assertions)]
fn recursive_store_rank_panics_before_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let first = orch::lock_store(dir.path()).unwrap();
    assert!(std::panic::catch_unwind(|| orch::lock_store(dir.path()).is_err()).is_err(), "a recursive store acquisition must trip the debug rank guard");
    drop(first);
    assert!(orch::lock_store(dir.path()).is_ok());
}

#[test]
fn child_refusal_has_the_rank_error_kind() {
    let dir = tempfile::tempdir().unwrap();
    let err = orch::with_lock(dir.path(),false,|| axiom::base::proc::run_shell("echo should-not-run", dir.path(), std::time::Duration::from_secs(1))).err();
    assert_eq!(err.map(|e| e.kind),Some("child_under_lock".into()));
}

#[test]
fn production_review_packs_pass_through_proof_gate() {
    for file in [include_str!("../src/orch/commands.rs"),include_str!("../src/orch/lifecycle.rs"),include_str!("../src/orch/lifecycle/core/matrix.rs")] {
        assert!(!file.contains("review_pack("), "owned review-pack paths must use the gated reviewer_start hook");
    }
}

#[test]
fn default_fulltest_uses_platform_runner() {
    let dir = tempfile::tempdir().unwrap();
    let args = ["fulltest", "--repo", dir.path().to_str().unwrap()];
    let explicit = call(dir.path(), &[args[0],args[1],args[2],"--platform",std::env::consts::OS]);
    let implicit = call(dir.path(), &args);
    assert_eq!((implicit.exit_code,implicit.stderr),(explicit.exit_code,explicit.stderr), "implicit platform must reach the same validation runner");
}

#[test]
#[cfg(debug_assertions)]
fn rank_guard_catches_reversed_orders_and_spawn_guard_blocks_children() {
    use axiom::base::locks::{child_allowed, Held, Rank};
    use std::time::{Duration, Instant};

    let pairs = [
        (Rank::Events, Rank::Store),
        (Rank::Runs, Rank::Events),
        (Rank::Routing, Rank::Runs),
        (Rank::Claims, Rank::Store),
        (Rank::Claims, Rank::Events),
        (Rank::Claims, Rank::Runs),
        (Rank::Claims, Rank::Routing),
        (Rank::Events, Rank::Events),
        (Rank::Claims, Rank::Claims),
    ];
    for (outer, inner) in pairs {
        let deadline = Instant::now() + Duration::from_secs(1);
        let guard = Held::enter(outer, deadline).unwrap();
        let reversed = std::panic::catch_unwind(|| Held::enter(inner, deadline).is_ok());
        assert!(
            reversed.is_err(),
            "acquiring {inner:?} while holding {outer:?} must trip the debug rank guard"
        );
        drop(guard);
        assert!(
            child_allowed().is_ok(),
            "rank stack must be clean after dropping {outer:?}"
        );
    }

    let dir = tempfile::tempdir().unwrap();
    for rank in [Rank::Store, Rank::Events, Rank::Runs, Rank::Routing, Rank::Claims] {
        let guard = Held::enter(rank, Instant::now() + Duration::from_secs(1)).unwrap();
        let checked = axiom::base::proc::checked_cmd("git").err();
        assert_eq!(
            checked.as_ref().map(|e| e.kind.as_str()),
            Some("child_under_lock"),
            "checked_cmd under {rank:?} must return child_under_lock: {checked:?}"
        );
        let shell = axiom::base::proc::run_shell("echo blocked", dir.path(), Duration::from_secs(1)).err();
        assert_eq!(
            shell.as_ref().map(|e| e.kind.as_str()),
            Some("child_under_lock"),
            "run_shell under {rank:?} must return child_under_lock: {shell:?}"
        );
        drop(guard);
    }
    let allowed = axiom::base::proc::checked_cmd("git");
    assert!(
        allowed.is_ok(),
        "checked_cmd with no rank held must succeed: {:?}",
        allowed.err()
    );
    assert!(
        !include_str!("../src/orch/lifecycle.rs").contains("base::proc::cmd(\"git\")"),
        "lifecycle git calls must go through checked_cmd so moving dirty under store fails T9"
    );
}
