use axiom::{base::events, goal, hook, orch};
use serde_json::{json, Value};
use std::fs;

#[test]
fn dispatcher_background_requires_an_engine_claim() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let opened = goal::open(home.path(), "s", "wish", repo.path().to_str()).unwrap();
    goal::set_mode(home.path(), "s", "change").unwrap();
    let store = orch::store_for_goal(home.path(), &opened).unwrap();
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("modules.md"), "## fixture\nPURPOSE test\nPATHS .\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n").unwrap();

    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();

    let mut event = json!({"hook_event_name":"PreToolUse","session_id":"s","tool_name":"Agent",
        "tool_input":{"subagent_type":"chronos:dispatcher","prompt":"Work on module fixture.","run_in_background":true}});
    let output = |event: &Value| hook::handle(event, Some(home.path()), false).unwrap()["hookSpecificOutput"].clone();
    let denied = output(&event);
    assert_eq!(denied["permissionDecision"], "deny");
    assert!(denied["permissionDecisionReason"].as_str().unwrap().contains("foreground"));

    event["tool_input"]["run_in_background"] = json!(false);
    assert_eq!(output(&event)["permissionDecision"], "allow");

    events::append_event(&store, events::MODULE_CLAIMED, Some("fixture"), None, json!({})).unwrap();
    event["tool_input"]["run_in_background"] = json!(true);
    let allowed = output(&event);
    assert_eq!(
        allowed["permissionDecision"], "allow",
        "a named module with an engine claim can dispatch in the background: {allowed}"
    );
}
