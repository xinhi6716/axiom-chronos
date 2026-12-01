#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;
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
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const CORE_ID: &str = "12345678-1234-1234-1234-123456789abc";

fn output_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let g = goal::open(&home, CORE_ID, "inspect output", tmp.path().to_str()).unwrap();
    let store = axiom::orch::store_for_goal(&home, &g).unwrap();
    fs::create_dir_all(&store).unwrap();
    (tmp, home, store)
}

/// Ends a fixture wish inconclusive with the write-up a project wish's inconclusive close needs.
fn end_inconclusive(home: &Path, store: &Path) {
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::write(store.join("reports/attempt.txt"), "fixture ended").unwrap();
    goal::set_status(home, CORE_ID, "inconclusive", Some("Tried: fixture ended\nEvidence: reports/attempt.txt")).unwrap();
}

fn emit_wish(home: &Path, repo: &Path, events: &[serde_json::Value]) -> std::process::Output {
    let fake = r#"
import json, os, sys
sys.stdin.readline()
print(json.dumps({'type':'system', 'subtype':'init', 'session_id':os.environ['CORE_ID']}))
for event in json.loads(os.environ['CORE_EVENTS']):
    print(json.dumps(event))
"#;
    cli(home, repo, fake)
        .args(["wish", "fixture"])
        .env("CORE_ID", CORE_ID)
        .env("CORE_EVENTS", serde_json::to_string(events).unwrap())
        .output()
        .unwrap()
}

#[test]
fn applied_unslop_lints_only_the_next_owner_output() {
    use axiom::engine::interjections::{self, Links};
    use serde_json::json;
    let (tmp, home, store) = output_fixture();
    let id = interjections::submit(&home, CORE_ID, "apply unslop")
        .unwrap()
        .unwrap()
        .0;
    interjections::classify(&home, CORE_ID, "amend").unwrap();
    interjections::apply(
        &home,
        CORE_ID,
        &id,
        Links {
            plan_revision: None,
            units: vec![],
            scope: vec![],
        },
    )
    .unwrap();
    end_inconclusive(&home, &store);
    let reply = "Great question! The deployment passed.";
    let events = [
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Agent","input":{"subagent_type":"chronos:narrator"}}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":reply}]}}),
        json!({"type":"result","result":"Great question! A later result."}),
    ];
    let out = emit_wish(&home, tmp.path(), &events);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rows: Vec<_> = axiom::orch::events::read_events(&store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "owner_output_linted")
        .collect();
    assert_eq!(
        rows.len(),
        1,
        "one applied unslop request lints exactly the next owner output"
    );
    assert_eq!(
        rows[0].data["sha256"],
        axiom::seams::sha256_hex(reply.as_bytes())
    );
    assert!(rows[0].data["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["rule"] == "22" && h["line"] == 1));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("unslop"),
        "the owner sees the lint finding"
    );
}

#[test]
fn session_receipt_preserves_missing_and_overflowing_usage() {
    use serde_json::json;
    let (tmp, home, store) = output_fixture();
    end_inconclusive(&home, &store);
    let events = [
        json!({"type":"result","result":"unpriced","usage":{"output_tokens":7}}),
        json!({"type":"result","result":"overflow","total_cost_usd":0.5,"modelUsage":{
            "a":{"inputTokens":u64::MAX,"outputTokens":1},"b":{"inputTokens":1,"outputTokens":2}}}),
    ];
    let out = emit_wish(&home, tmp.path(), &events);
    assert!(
        out.status.success(),
        "out-of-range provider totals must leave the session running: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rows: Vec<_> = axiom::orch::events::read_events(&store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "role_spend" && e.data["role"] == "core")
        .collect();
    assert_eq!(
        rows.len(),
        2,
        "an unpriced result still has a usage receipt"
    );
    assert!(rows[0].data["usd"].is_null() && rows[0].data["input_tokens"].is_null());
    assert_eq!(rows[0].data["output_tokens"], 7);
    assert!(rows[1].data["input_tokens"].is_null());
    assert_eq!(rows[1].data["output_tokens"], 3);
    assert_eq!(rows[1].data["usd"], 0.5);
}

#[test]
fn renderer_keeps_unreported_cost_and_tokens_unknown() {
    use axiom::session::{Renderer, BRIDGE};
    use serde_json::json;
    let mut renderer = Renderer::new();
    let mut out = Vec::new();
    renderer.event(&json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":format!("{BRIDGE}codex_run"),"input":{"role":"sol"}}]}}), &mut out);
    renderer.event(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":r#"{"usage":{"outputTokens":0}}"#}]}}), &mut out);
    renderer.event(
        &json!({"type":"result","result":"ok","modelUsage":{"core":{}}}),
        &mut out,
    );
    out.clear();
    renderer.summary(&mut out);
    let summary = String::from_utf8(out).unwrap();
    assert!(
        summary.contains("unknown in (unknown cached) / 0 out") && !summary.contains("$0.00"),
        "the summary distinguishes absent usage from measured zero: {summary}"
    );
}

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
        .env_remove("AXIOM_DATA_HOME")
        .env("CLAUDE_PLUGIN_DATA", home)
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
    fs::create_dir_all(home.join("goals")).unwrap();
    let goal_lock = axiom::orch::lock_store(&home.join("goals")).unwrap();
    let child = cli(
        &home,
        &tree,
        r#"
import json, os, pathlib, sqlite3, sys
home = pathlib.Path(os.environ.get('AXIOM_DATA_HOME') or os.environ['CLAUDE_PLUGIN_DATA'])
with sqlite3.connect(home / 'storage' / 'ledger.sqlite3') as db:
    owner = db.execute("SELECT project, wish FROM ledger_entries WHERE class='worktree'").fetchone()
if '--version' in sys.argv:
    (home / 'observed-version.json').write_text(json.dumps(owner))
    print('fixture 1.0.0')
    sys.exit(0)
session = sys.argv[sys.argv.index('--session-id') + 1] if '--session-id' in sys.argv else None
(home / 'observed.json').write_text(json.dumps([owner, session]))
sys.stdin.readline()
print(json.dumps({'type':'result','subtype':'success','result':'finished'}))
"#,
    )
    .args(["wish", "repair checkout"])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while !home.join("observed.json").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(goal_lock);
    let out = child.wait_with_output().unwrap();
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
        "the CLI sees wish ownership before reading stdin"
    );
    let g = goal::load(&home, seen[1].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(seen[0][1].as_str(), g.wish_id.as_deref());
    let probe: serde_json::Value =
        serde_json::from_slice(&fs::read(home.join("observed-version.json")).unwrap()).unwrap();
    assert_eq!(probe, seen[0], "the version probe also sees the persisted wish owner");
    assert_eq!(g.wish, "repair checkout");
    let entry = ledger.get(&tree).unwrap().unwrap();
    assert_eq!(entry.id, prior.id);
    assert_eq!(entry.meta["marker"], "retained");
}

#[test]
fn switched_wish_resumes_with_its_own_linked_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let tree = linked_worktree(tmp.path());
    let session = CORE_ID;
    let old = goal::open(&home, session, "original wish", tree.to_str()).unwrap();
    let old_owner = Owner {
        project: old.project.clone().unwrap(),
        wish: old.wish_id.clone(),
    };
    storage::worktree::register(&home, &tree, &old_owner).unwrap().unwrap();
    fs::write(tree.join("uncommitted.txt"), "keep this with the old wish").unwrap();
    let interjections = axiom::engine::interjections::submit(&home, session, "a separate wish");
    assert!(interjections.unwrap().is_some());
    let switch = || axiom::engine::interjections::classify(&home, session, "new_task");
    let ledger = Ledger::open(&home).unwrap();
    #[cfg(windows)]
    let staged = {
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(home.join("goals").join(format!("{session}.json")))
            .unwrap();
        assert!(switch().is_err(), "Windows prevents publication while the goal is locked");
        let staged = ledger.entries().unwrap().into_iter().find(|entry| {
            entry.class == Class::Worktree && entry.owner.wish != old_owner.wish
        });
        drop(held);
        staged
    };
    let switched = switch().unwrap();
    let out = cli(
        &home,
        &tree,
        r#"
import json, os, pathlib, sqlite3, sys
if '--version' in sys.argv:
    print('fixture 1.0.0')
    sys.exit(0)
home = pathlib.Path(os.environ.get('AXIOM_DATA_HOME') or os.environ['CLAUDE_PLUGIN_DATA'])
with sqlite3.connect(home / 'storage' / 'ledger.sqlite3') as db:
    owners = db.execute("SELECT wish FROM ledger_entries WHERE class='worktree'").fetchall()
(home / 'switched.json').write_text(json.dumps([os.getcwd(), owners]))
sys.stdin.readline()
print(json.dumps({'type':'result','subtype':'success','result':'finished'}))
"#,
    )
    .args(["wish", "--resume", session, "continue the new wish"])
    .output()
    .unwrap();
    assert!(
        out.status.success(),
        "the real resume command starts the new wish after a linked-worktree switch: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let observed: serde_json::Value =
        serde_json::from_slice(&fs::read(home.join("switched.json")).unwrap()).unwrap();
    let next = Path::new(observed[0].as_str().unwrap());
    assert_eq!(
        storage::ledger::normalize(next),
        storage::ledger::normalize(Path::new(switched.cwd.as_deref().unwrap()))
    );
    assert_ne!(next, tree);
    assert!(!next.join("uncommitted.txt").exists());
    assert_eq!(
        fs::read_to_string(tree.join("uncommitted.txt")).unwrap(),
        "keep this with the old wish"
    );
    let expected = Owner {
        project: old_owner.project.clone(),
        wish: switched.wish_id.clone(),
    };
    assert_eq!(ledger.get(&tree).unwrap().unwrap().owner, old_owner);
    let new_entry = ledger.get(next).unwrap().unwrap();
    assert_eq!(new_entry.owner, expected);
    #[cfg(windows)]
    assert_eq!(
        staged.map(|entry| entry.id),
        Some(new_entry.id),
        "retry reuses the checkout registered before the failed publication"
    );
    assert!(observed[1].as_array().unwrap().contains(&serde_json::json!([switched.wish_id])));
}

#[test]
fn live_new_task_moves_the_first_followup_to_the_new_checkout() {
    live_new_task(false);
}

#[test]
fn background_result_before_new_task_preserves_unfinished_turn_usage() {
    live_new_task(true);
}

fn live_new_task(background: bool) {
    use serde_json::Value;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let tree = linked_worktree(tmp.path());
    let prompt = "new task: investigate a separate checkout";
    let mut child = cli(
        &home,
        &tree,
        r#"
import json, os, pathlib, re, subprocess, sys, time

def emit(event):
    print(json.dumps(event), flush=True)

def axiom(command, request):
    reply = subprocess.run([os.environ['AXIOM_BIN'], command], input=json.dumps(request) + '\n',
                           text=True, capture_output=True, check=True,
                           creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
    return json.loads(reply.stdout)

if '--version' in sys.argv:
    print('fixture 1.0.0')
    sys.exit(0)
home = pathlib.Path(os.environ['CLAUDE_PLUGIN_DATA'])
started = home / 'started.json'
background = os.environ['FAKE_BACKGROUND'] == '1'
prompt = json.loads(sys.stdin.readline())['message']['content'][0]['text']
if not started.exists():
    session = sys.argv[sys.argv.index('--session-id') + 1]
    goal = home / 'goals' / (session + '.json')
    original = json.loads(goal.read_text())
    started.write_text(json.dumps({'session': session, 'project': original['project'], 'wish': original['wish_id']}))
    axiom('hook', {'hook_event_name':'UserPromptSubmit', 'session_id':session,
                   'cwd':os.getcwd(), 'prompt':prompt})
    emit({'type':'system','subtype':'init','session_id':session,'model':'sonnet'})
    if background:
        for task in ('completed-task', 'still-running-task'):
            emit({'type':'system','subtype':'task_started','task_id':task,'is_backgrounded':True})
    emit({'type':'result','subtype':'success','result':'first turn settled',
          'total_cost_usd':0.25,'usage':{'input_tokens':12,'output_tokens':7}})
    owner_prompt = None
    continued = background
    while owner_prompt is None or not continued:
        message = json.loads(sys.stdin.readline())
        if message['type'] == 'control_request':
            emit({'type':'control_response','response':{'subtype':'success','request_id':message['request_id']}})
            continue
        text = message['message']['content'][0]['text']
        if text.startswith('<chronos-continue/>'):
            continued = True
        else:
            owner_prompt = text
    if background:
        emit({'type':'system','subtype':'task_notification','task_id':'completed-task','status':'completed'})
        emit({'type':'result','subtype':'success','result':'background completed',
              'origin':{'kind':'task-notification'},'total_cost_usd':0.375,
              'usage':{'input_tokens':6,'output_tokens':4}})
        events = home / 'orchestrate' / original['project'] / original['wish_id'] / 'events.jsonl'
        while True:
            try:
                lines = events.read_text(encoding='utf-8').splitlines()
            except FileNotFoundError:
                lines = []
            for line in lines:
                try:
                    event = json.loads(line)
                except ValueError:
                    continue
                if event['kind'] == 'role_spend' and event['data'].get('usd') == 0.125:
                    break
            else:
                time.sleep(0.025)
                continue
            break
    reply = axiom('hook', {'hook_event_name':'UserPromptSubmit', 'session_id':session,
                           'cwd':os.getcwd(), 'prompt':owner_prompt})
    context = reply['hookSpecificOutput']['additionalContext']
    if not (owner_prompt.startswith('new task:') and re.search(r'\bnew_task\b', context)):
        raise RuntimeError('the hook did not offer a new task classification: ' + context)
    (home / 'offered-new-task').touch()
    reply = axiom('bridge', {'jsonrpc':'2.0','id':1,'method':'tools/call','params':{
        'name':'goal','arguments':{'session':session,'classify':'new_task'}}})
    if reply['result']['isError']:
        raise RuntimeError(str(reply))
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    prompt = json.loads(line)['message']['content'][0]['text']
(home / 'first-followup.json').write_text(json.dumps({'cwd':os.getcwd(),'prompt':prompt}))
emit({'type':'result','subtype':'success','result':'finished','total_cost_usd':0.5,
      'usage':{'input_tokens':2,'output_tokens':3}})
"#,
    )
    .env("FAKE_BACKGROUND", if background { "1" } else { "0" })
    .args(["wish", "original wish"])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    writeln!(child.stdin.take().unwrap(), "{prompt}").unwrap();

    let started = home.join("started.json");
    let deadline = Instant::now() + Duration::from_secs(120);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = base::proc::kill_pid_tree(child.id());
            let out = child.wait_with_output().unwrap();
            panic!("fixture stalled (initial wish read: {}): {}", started.exists(), String::from_utf8_lossy(&out.stderr));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        home.join("offered-new-task").exists(),
        "the normal owner hook offers the separate task for classification: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let original: Value = serde_json::from_slice(&fs::read(started).unwrap()).unwrap();
    let session = original["session"].as_str().unwrap();
    let switched = goal::load(&home, session).unwrap().unwrap();
    assert_eq!(switched.wish, prompt);
    let followup: Option<Value> = fs::read(home.join("first-followup.json"))
        .ok()
        .map(|bytes| serde_json::from_slice(&bytes).unwrap());
    let normalize = |v: &str| storage::ledger::normalize(Path::new(v));
    assert_eq!(
        followup.as_ref().and_then(|v| v["cwd"].as_str()).map(normalize),
        switched.cwd.as_deref().map(normalize),
        "the first action after classifying new_task runs in the new checkout: {followup:?}; {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(followup.unwrap()["prompt"].to_string().contains(prompt));
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let old_store = axiom::orch::wish_store(
        &home,
        original["project"].as_str().unwrap(),
        original["wish"].as_str(),
    ).unwrap();
    let new_store = axiom::orch::store_for_goal(&home, &switched).unwrap();
    let core_receipts = |store: &Path| {
        axiom::orch::events::read_events(store, 0).unwrap().into_iter()
            .filter(|e| e.kind == "role_spend" && e.data["role"] == "core")
            .map(|e| e.data)
            .collect::<Vec<_>>()
    };
    let old = core_receipts(&old_store);
    assert!(old.first().is_some_and(|row| {
        row["usd"] == 0.25 && row["input_tokens"] == 12 && row["output_tokens"] == 7
    }), "the previous wish retains its settled spend: {old:?}");
    if background {
        assert!(old.get(1).is_some_and(|row| {
            row["usd"] == 0.125 && row["input_tokens"] == 6 && row["output_tokens"] == 4
                && row["usage_unknown"] == false
        }), "the previous wish settles the background result before classification: {old:?}");
    }
    assert!(old.len() == 2 + usize::from(background) && old.last().is_some_and(|row| {
        row["usage_unknown"] == true && row["usd"].is_null()
            && row["input_tokens"].is_null() && row["output_tokens"].is_null()
    }),
        "the previous wish records unknown spend when the last turn has no result: {old:?}");
    let new = core_receipts(&new_store);
    assert!(new.len() == 1 && new[0]["usd"] == 0.5 && new[0]["usage_unknown"] == false,
        "the replacement result belongs to the new wish: {new:?}");
}

#[test]
fn fresh_worktree_wish_survives_a_process_spawn_error() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let tree = linked_worktree(tmp.path());
    let output = cli(&home, &tree, "raise AssertionError('must not run')")
        .env("AXIOM_CLAUDE_CMD", serde_json::json!([tmp.path().join("absent.exe")]).to_string())
        .args(["wish", "resume after a spawn failure"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "launch surfaces the failed spawn");
    let sessions: Vec<_> = fs::read_dir(home.join("goals"))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    assert_eq!(sessions.len(), 1, "a failed spawn leaves one resumable wish");
    let session = sessions[0].file_stem().unwrap().to_str().unwrap();
    let goal = goal::load(&home, session).unwrap().unwrap();
    assert_eq!(goal.reason.as_deref(), Some("interrupted"));
    assert!(goal.note.unwrap().contains(session));
    let ledger = Ledger::open(&home).unwrap();
    assert_eq!(ledger.get(&tree).unwrap().unwrap().owner.wish, goal.wish_id);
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
        "import os, pathlib; (pathlib.Path(os.environ.get('AXIOM_DATA_HOME') or os.environ['CLAUDE_PLUGIN_DATA']) / 'started').touch()",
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
