#[path = "session/render_cases.rs"]
mod render_cases;
#[path = "session/run_cases.rs"]
mod run_cases;

#[path = "common/mod.rs"]
mod common;

use axiom::{
    base, goal,
    storage::{self, Class, Ledger, Owner},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn linked_worktree(dir: &Path) -> PathBuf {
    let main = dir.join("main");
    let tree = dir.join("writer");
    fs::create_dir(&main).unwrap();
    for args in [
        vec!["init", "-q"],
        vec![
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "user.name=Test",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base",
        ],
        vec!["worktree", "add", "-q", "--detach", tree.to_str().unwrap()],
    ] {
        let out = base::proc::cmd("git")
            .current_dir(&main)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    tree
}

fn cli(home: &Path, cwd: &Path, fake: &str) -> Command {
    let disk = home.join("disk.json");
    fs::create_dir_all(home).unwrap();
    fs::write(&disk, r#"{"free_bytes":1099511627776}"#).unwrap();
    let mut command = base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
    command
        .current_dir(cwd)
        .env("AXIOM_HOME", home)
        .env("AXIOM_DATA_HOME", home)
        .env("AXIOM_FAKE_DISK", disk)
        .env(
            "AXIOM_CLAUDE_CMD",
            serde_json::json!([common::python(), "-I", "-c", fake]).to_string(),
        )
        .env("AXIOM_CODEX_CMD", r#"["unused-fake-codex"]"#)
        .env("AXIOM_AGY_CMD", r#"["unused-fake-agy"]"#);
    command
}

#[test]
fn fresh_wish_owns_worktree_before_first_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let tree = linked_worktree(tmp.path());
    let ledger = Ledger::open(&home).unwrap();
    let prior = ledger
        .register(
            &tree,
            Class::Worktree,
            &Owner {
                project: storage::SYSTEM_PROJECT.into(),
                wish: None,
            },
            serde_json::json!({"marker": "retained"}),
        )
        .unwrap();
    let out = cli(
        &home,
        &tree,
        r#"
import json, os, pathlib, sqlite3, sys
home = pathlib.Path(os.environ['AXIOM_DATA_HOME'])
sys.stdin.readline()
with sqlite3.connect(home / 'storage' / 'ledger.sqlite3') as db:
    owner = db.execute("SELECT project, wish FROM ledger_entries WHERE class='worktree'").fetchone()
session = sys.argv[sys.argv.index('--session-id') + 1] if '--session-id' in sys.argv else None
(home / 'observed.json').write_text(json.dumps([owner, session]))
print(json.dumps({'type':'result','subtype':'success','result':'finished'}))
"#,
    )
    .args(["wish", "repair checkout"])
    .output()
    .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seen: serde_json::Value =
        serde_json::from_slice(&fs::read(home.join("observed.json")).unwrap()).unwrap();
    assert_eq!(
        seen[0][0],
        base::slug_for_dir(&tree),
        "the first prompt already owns the worktree under the wish project"
    );
    let g = goal::load(&home, seen[1].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(seen[0][1].as_str(), g.wish_id.as_deref());
    assert_eq!(g.wish, "repair checkout");
    let entry = ledger.get(&tree).unwrap().unwrap();
    assert_eq!(entry.id, prior.id);
    assert_eq!(entry.meta["marker"], "retained");
}

#[test]
fn managed_launch_takes_over_system_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let tree = linked_worktree(tmp.path());
    let g = goal::open(&home, "core", "unpack", tree.to_str()).unwrap();
    let ledger = Ledger::open(&home).unwrap();
    ledger
        .register(
            &tree,
            Class::Worktree,
            &Owner {
                project: storage::SYSTEM_PROJECT.into(),
                wish: None,
            },
            serde_json::json!({}),
        )
        .unwrap();
    let out = cli(&home, &tree, "pass")
        .args([
            "launch",
            "--kind",
            "unpack",
            "--session",
            "core",
            "--need",
            "1",
            "--register",
            &format!("{}=worktree", tree.display()),
            "--",
            &common::python(),
            "-I",
            "-c",
            "pass",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "managed launch takes over the system entry before spawning: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let owner = ledger.get(&tree).unwrap().unwrap().owner;
    assert_eq!(owner.project, g.project.unwrap());
    assert_eq!(owner.wish, g.wish_id);
}

#[test]
fn resumed_wish_refuses_foreign_worktree_before_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let tree = linked_worktree(tmp.path());
    let session = "12345678-1234-1234-1234-123456789abc";
    goal::open(&home, session, "resume me", tree.to_str()).unwrap();
    let foreign = Owner {
        project: "another".into(),
        wish: Some("w-0000000000001-000001".into()),
    };
    Ledger::open(&home)
        .unwrap()
        .register(&tree, Class::Worktree, &foreign, serde_json::json!({}))
        .unwrap();
    let out = cli(
        &home,
        &tree,
        "import os, pathlib; (pathlib.Path(os.environ['AXIOM_DATA_HOME']) / 'started').touch()",
    )
    .args(["wish", "--resume", session])
    .output()
    .unwrap();
    assert!(
        !home.join("started").exists()
            && String::from_utf8_lossy(&out.stderr).contains("ownership conflict"),
        "a foreign worktree refuses the wish before its fake CLI starts: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        Ledger::open(&home)
            .unwrap()
            .get(&tree)
            .unwrap()
            .unwrap()
            .owner,
        foreign
    );
}

#[test]
fn batch_launch_without_pilot_record_refused() {
    use axiom::{
        base::Res,
        goal,
        session::launch::{launch, LaunchSpec},
        storage::preflight::{Kind, Probe},
    };
    use std::path::Path;
    struct Plenty;
    impl Probe for Plenty {
        fn volume(&self, _: &Path) -> Res<String> {
            Ok("test".into())
        }
        fn free_bytes(&self, _: &Path) -> Res<u64> {
            Ok(u64::MAX)
        }
    }
    let home = tempfile::tempdir().unwrap();
    goal::open(home.path(), "s", "batch", home.path().to_str()).unwrap();
    let spec = LaunchSpec {
        kind: Kind::Batch,
        session: Some("s".into()),
        cwd: home.path().into(),
        argv: vec![home
            .path()
            .join("nonexistent-command")
            .display()
            .to_string()],
        need_bytes: Some(1),
        marker_file: None,
        progress_file: None,
        register: vec![],
    };
    let result = launch(home.path(), &Plenty, &spec);
    assert!(
        matches!(result, Err(e) if e.kind == "pilot_required"),
        "a detached batch needs a clean engine-recorded pilot before spawn"
    );
}
