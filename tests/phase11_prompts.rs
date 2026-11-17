use axiom::{goal, hook};
use serde_json::{json, Value};

#[test]
fn dispatcher_background_requires_an_engine_claim() {
    let home = tempfile::tempdir().unwrap();
    goal::open(home.path(), "s", "wish", None).unwrap();
    goal::set_mode(home.path(), "s", "change").unwrap();
    let mut event = json!({"hook_event_name":"PreToolUse","session_id":"s","tool_name":"Agent",
        "tool_input":{"subagent_type":"chronos:dispatcher","prompt":"Decide the next action.","run_in_background":true}});
    let output = |event: &Value| hook::handle(event, Some(home.path()), false).unwrap()["hookSpecificOutput"].clone();
    assert_eq!(output(&event)["permissionDecision"], "deny");
    event["tool_input"]["run_in_background"] = json!(false);
    assert_eq!(output(&event)["permissionDecision"], "allow");
}
