use axiom::{
    base::proc,
    engine::arena::{self, ArenaSpec},
};
use std::fs;

#[test]
fn partitioned_task_refused_with_swarm_route() {
    let root = tempfile::tempdir().unwrap();
    let task = root.path().join("task.json");
    fs::write(
        &task,
        r#"{"brief":"Review each area","slices":["engine","desktop"]}"#,
    )
    .unwrap();
    let rubric = root.path().join("rubric.json");
    fs::write(&rubric, r#"["correctness"]"#).unwrap();
    let spec = ArenaSpec {
        id: "coverage".into(),
        kind: "design".into(),
        task,
        rubric,
        runners: vec!["opus".into()],
        incumbent: None,
        references: None,
    };
    let err = arena::start(root.path(), &spec).unwrap_err();
    assert!(
        err.message.contains("unit DAG"),
        "partition routes to the unit DAG: {err}"
    );
    assert!(!root.path().join("arena").exists());
}

#[test]
fn open_space_prototype_requires_references_before_arms() {
    let root = tempfile::tempdir().unwrap();
    let task = root.path().join("task.json");
    fs::write(&task, r#"{"brief":"Explore navigation","open_space":true}"#).unwrap();
    let rubric = root.path().join("rubric.json");
    fs::write(&rubric, r#"["legibility"]"#).unwrap();
    let spec = ArenaSpec {
        id: "open-space".into(),
        kind: "prototype".into(),
        task,
        rubric,
        runners: vec!["opus".into()],
        incumbent: None,
        references: None,
    };
    let err = arena::start(root.path(), &spec).unwrap_err();
    assert!(
        err.message.contains("references"),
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
    let out = proc::cmd(env!("CARGO_BIN_EXE_axiom"))
        .args([
            "orch", "arena", "start", "--kind", "map", "--kind", "design",
        ])
        .env("ORCH_STORE", root.path())
        .env("AXIOM_HOME", root.path())
        .env_remove("AXIOM_DATA_HOME")
        .env_remove("AXIOM_CONFIG_HOME")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("duplicate --kind"),
        "composed CLI rejects duplicate flags: {stderr}"
    );
}
