use axiom::{goal, hook};
use serde_json::{json, Value};
use std::{path::Path, fs};

const ORCH: &str = "mcp__plugin_chronos_bridge__orch";

fn session() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    goal::open(home.path(), "s", "wish", None).unwrap();
    goal::set_mode(home.path(), "s", "change").unwrap();
    home
}

fn call(home: &Path, agent: bool, tool: &str, input: Value) -> Value {
    let mut e = json!({"hook_event_name":"PreToolUse","session_id":"s","cwd":home,
        "tool_name":tool,"tool_input":input});
    if agent {
        e["agent_id"] = json!("a");
        e["agent_type"] = json!("chronos:dispatcher");
    }
    hook::handle(&e, Some(home), false).unwrap_or_default()["hookSpecificOutput"].clone()
}

fn denied(out: Value, reason: &str) {
    assert_eq!(out["permissionDecision"], "deny", "expected denial: {reason}");
    assert!(out["permissionDecisionReason"].as_str().unwrap_or_default().contains(reason),
        "expected reason containing {reason:?}: {out}");
}

#[test]
fn status_only_message_to_running_worker_denied() {
    let h = session();
    denied(call(h.path(), false, "SendMessage", json!({"to":"worker","message":"Any updates?"})), "status-only");
    denied(call(h.path(), false, "Task", json!({"resume":"worker","prompt":"Are you done?"})), "status-only");
    assert!(call(h.path(), false, "SendMessage", json!({"to":"worker","message":"Also cover the empty-input case."})).is_null());
}

#[test]
fn dispatcher_sleep_loop_denied() {
    let h = session();
    for (tool, command) in [("Bash", "while true; do sleep 60; done"), ("PowerShell", "Start-Sleep -Seconds 60")] {
        denied(call(h.path(), true, tool, json!({"command":command})), "poll");
    }
}

#[test]
fn repeated_schedule_poll_denied() {
    let h = session();
    for args in [json!(["schedule","next","--cursor","2"]), json!(["status"])] {
        assert!(call(h.path(), false, ORCH, json!({"args":args})).is_null(), "first snapshot is allowed");
        denied(call(h.path(), false, ORCH, json!({"args":args})), "poll");
    }
    assert!(call(h.path(), false, ORCH, json!({"args":["schedule","next","--cursor","3"]})).is_null(), "a fresh cursor is allowed");
}

#[test]
fn background_command_without_wakeup_denied() {
    let h = session();
    for input in [json!({"command":"git status","run_in_background":true}), json!({"command":"git status &"})] {
        denied(call(h.path(), true, "Bash", input), "wake-up");
    }
}

#[test]
fn dispatcher_sed_on_store_brief_denied() {
    let h = session();
    for command in ["sed -i s/old/new/ orchestrate/demo/briefs/a.md", "cat > orchestrate/demo/briefs/a.md <<EOF\nnew\nEOF"] {
        denied(call(h.path(), true, "Bash", json!({"command":command})), "read-only Bash");
    }
    assert!(call(h.path(), true, "Bash", json!({"command":"git status --short"})).is_null());
}

#[test]
fn dispatcher_edit_of_project_file_denied() {
    let h = session();
    for (tool,key) in [("Write","file_path"),("Edit","file_path"),("NotebookEdit","notebook_path")] {
        let mut input = json!({});
        input[key] = json!("../project/file");
        denied(call(h.path(), true, tool, input), "briefs");
    }
}

#[test]
fn direct_write_to_store_and_decision_log_denied() {
    let h = session();
    for path in ["orchestrate/demo/modules.md", "orchestrate/demo/w-123/decisions.tsv"] {
        denied(call(h.path(), false, "Edit", json!({"file_path":path})), "through orch");
    }
}

#[test]
fn dispatcher_force_push_denied_without_approval() {
    let h = session();
    denied(call(h.path(), true, "Bash", json!({"command":"git push --force-with-lease origin topic"})), "approval");
}

#[test]
fn approach_question_refused_with_prototype_route() {
    let h = session();
    denied(call(h.path(), false, "AskUserQuestion", json!({"class":"approach","questions":[{}]})), "prototype");
    assert!(!goal::load(h.path(), "s").unwrap().unwrap().asked);
}

#[test]
fn hook_module_at_most_1000_lines() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hook/mod.rs");
    let lines = fs::read_to_string(path).unwrap().lines().count();
    assert!(lines <= 1000, "hook/mod.rs exceeds 1000 lines: {lines}");
}

#[test]
fn every_prompt_under_cap() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = fs::read_to_string(root.join("tests/fixtures/pstack_prompt_caps.json"));
    assert!(data.is_ok(), "per-prompt cap fixture missing");
    let mut caps: std::collections::BTreeMap<String, usize> = serde_json::from_str(&data.unwrap()).unwrap();
    for &(path, text) in axiom::engine::FILES {
        if path == "DISPATCH.md" || (path.ends_with(".md") && (path.starts_with("agents/") || path.starts_with("roles/")))
            || (!path.starts_with("pstack/") && path.ends_with("/SKILL.md")) {
            let cap = caps.remove(path).unwrap_or_else(|| panic!("missing cap for {path}"));
            assert!(text.replace("\r\n", "\n").len() <= cap, "prompt exceeds cap: {path}");
        }
    }
    assert!(caps.is_empty(), "caps name uninstalled prompts: {caps:?}");
}
