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
