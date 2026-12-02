use axiom::{base::proc, engine::arena};
use std::{fs, path::Path, process::Command};

fn command(home: &Path) -> Command {
    let mut cmd = proc::cmd(env!("CARGO_BIN_EXE_axiom"));
    cmd.args(["orch", "arena"])
        .current_dir(home)
        .env("ORCH_STORE", home)
        .env("AXIOM_HOME", home)
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env_remove("AXIOM_DATA_HOME")
        .env_remove("AXIOM_CONFIG_HOME")
        .env_remove("CLAUDE_PLUGIN_DATA")
        .env("AXIOM_CLAUDE_CMD", home.join("absent-claude"))
        .env("AXIOM_AGY_CMD", home.join("absent-agy"))
        .env("AXIOM_CODEX_CMD", home.join("absent-codex"));
    cmd
}

fn refusal(home: &Path, kind: &str, task: &str) -> String {
    fs::write(home.join("task.json"), task).unwrap();
    fs::write(home.join("rubric.json"), r#"["correctness","clarity","depth"]"#).unwrap();
    let out = command(home)
        .args(["start", "--id", "case", "--kind", kind, "--task", "task.json",
            "--rubric", "rubric.json", "--runners", "opus"])
        .output().unwrap();
    assert!(!out.status.success(), "invalid request must fail at the CLI");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn partitioned_task_refused_with_swarm_route() {
    let root = tempfile::tempdir().unwrap();
    let err = refusal(root.path(), "design",
        r#"{"brief":"Review each area","slices":["engine","desktop"]}"#,
    );
    assert!(
        err.contains("unit DAG"),
        "partition routes to the unit DAG: {err}"
    );
    assert!(!root.path().join("arena").exists());
}

#[test]
fn open_space_prototype_requires_references_before_arms() {
    let root = tempfile::tempdir().unwrap();
    let err = refusal(root.path(), "prototype", r#"{"brief":"Explore navigation","open_space":true}"#);
    assert!(
        err.contains("references"),
        "open space requires references: {err}"
    );
    assert!(!root.path().join("arena").exists());
}

#[test]
fn invalid_id_and_io_fail_closed() {
    let root = tempfile::tempdir().unwrap();
    let invalid = arena::record(root.path(), "../escape");
    assert!(invalid.is_err(), "reject scope traversal");
    fs::write(root.path().join("arena"), "not a directory").unwrap();
    assert!(
        arena::record(root.path(), "safe").is_err(),
        "record must surface IO errors"
    );
}

#[test]
fn close_without_synthesis_refused() {
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("missing.json");
    let err = arena::close(root.path(), "case", &missing).unwrap_err();
    assert!(
        err.message.contains("synthesis"),
        "close requires a readable synthesis: {err}"
    );
}

#[test]
fn cli_rejects_duplicate_flags() {
    let root = tempfile::tempdir().unwrap();
    let out = command(root.path())
        .args(["start", "--kind", "map", "--kind", "design"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("duplicate --kind"),
        "composed CLI rejects duplicate flags: {stderr}"
    );
}

#[cfg(windows)]
#[test]
fn native_arena_reads_only_its_own_packet() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let sibling = home.join("arena/map/candidate-99/secret.txt");
    fs::create_dir_all(sibling.parent().unwrap()).unwrap();
    fs::write(&sibling, "other arm").unwrap();
    fs::create_dir(home.join("settings")).unwrap();
    fs::write(home.join("settings/models.json"), r#"{"version":1,"models":{"core":{"planning":"opus"},"architect_runners":["opus","gpt-6.2-astra"],"cross_judge_pool":[]}}"#).unwrap();
    fs::write(home.join("task.json"), r#"{"brief":"declared fixture"}"#).unwrap();
    fs::write(home.join("rubric.json"), r#"["correctness","clarity","depth"]"#).unwrap();
    let script = home.join("arena_probe.py");
    let outside = serde_json::to_string(&sibling).unwrap();
    fs::write(&script, format!("outside = {outside}\n{}", include_str!("fixtures/arena_packet.py"))).unwrap();
    let python = std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| "python".into());
    let provider = serde_json::json!([python, "-I", script]).to_string();
    let out = command(home).env("AXIOM_CLAUDE_CMD", &provider).env("AXIOM_CODEX_CMD", &provider)
        .args(["start", "--kind", "map", "--task", "task.json", "--rubric", "rubric.json"])
        .output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let run: serde_json::Value = serde_json::from_slice(&fs::read(home.join("arena/map/ready.json")).unwrap()).unwrap();
    let arms = run["candidates"].as_array().unwrap();
    assert_eq!(arms.len(), 2);
    for arm in arms {
        assert_eq!(arm["status"], "submitted", "isolated arm must read its input and be denied the sibling: {arm}");
    }
}

#[cfg(windows)]
#[test]
fn claude_arm_records_empty_read_results() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let script = home.join("claude-probe.py");
    fs::write(&script, r#"
import json, sys
sys.stdin.read()
for message in [
    {'type': 'assistant', 'message': {'content': [{'type': 'tool_use', 'id': 'read-1', 'name': 'Read'}]}},
    {'type': 'user', 'message': {'content': [{'type': 'tool_result', 'tool_use_id': 'read-1', 'content': []}]}},
    {'type': 'result', 'result': json.dumps({'artifact': 'A design', 'rationale': 'A reason', 'red_flags': 'none'})},
]:
    print(json.dumps(message), flush=True)
"#).unwrap();
    fs::write(home.join("task.json"), r#"{"brief":"Read the packet"}"#).unwrap();
    fs::write(home.join("rubric.json"), r#"["correctness","clarity","depth"]"#).unwrap();
    let python = std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| "python".into());
    let provider = serde_json::json!([python, "-I", script]).to_string();
    let out = command(home).env("AXIOM_CLAUDE_CMD", provider)
        .args(["start", "--id", "empty-read", "--kind", "design", "--task", "task.json", "--rubric", "rubric.json", "--runners", "opus"])
        .output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let attempt: serde_json::Value = serde_json::from_slice(&fs::read(home.join("arena/empty-read/candidate-0/attempt-0.json")).unwrap()).unwrap();
    assert_eq!(attempt["status"], "error", "a well-formed answer cannot cover for empty reads: {attempt}");
    assert_eq!(attempt["error"]["message"], "Claude read tools returned empty results for every request");
}
