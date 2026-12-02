#![cfg(windows)]

use axiom::{goal, hook, orch};
use serde_json::json;
use std::{fs, path::Path};

#[test]
fn dispatcher_brief_obeys_the_store_boundary_for_each_home_spelling() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("MixedHome");
    let g = goal::open(&home, "s", "wish", Some("demo")).unwrap();
    goal::set_mode(&home, "s", "change").unwrap();
    let store = orch::store_for_goal(&home, &g).unwrap();
    fs::create_dir_all(store.join("briefs")).unwrap();
    let brief = store.join("briefs/u.md");
    let state = store.join("units.tsv");
    let call = |home: &Path, file: &Path| {
        hook::handle(
            &json!({
                "hook_event_name":"PreToolUse","session_id":"s","agent_id":"a",
                "agent_type":"chronos:dispatcher","tool_name":"Write",
                "tool_input":{"file_path":file,"content":"GOAL test\nSCOPE src/lib.rs\nVERIFY echo ok\n"}
            }),
            Some(home),
            true,
        )
    };
    let native = home.to_str().unwrap();
    let forward = native.replace('\\', "/");
    let mixed = format!("{}/mixedhome", root.path().display());
    let verbatim = fs::canonicalize(&home).unwrap();
    for spelling in [
        home.as_path(),
        Path::new(&forward),
        Path::new(&mixed),
        &verbatim,
    ] {
        assert!(
            call(spelling, &brief).is_none(),
            "own brief allowed for {}",
            spelling.display()
        );
        assert_eq!(
            call(spelling, &state).unwrap()["hookSpecificOutput"]["permissionDecision"],
            "deny"
        );
    }
}
