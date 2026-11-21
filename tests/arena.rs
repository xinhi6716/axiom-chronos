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
