use super::*;
use crate::engine::{kinds, policy};
use std::io::{Error, ErrorKind};

const SESSION: &str = "12345678-1234-1234-1234-123456789abc";

fn fixture(dir: &tempfile::TempDir) -> (Config, PathBuf, PathBuf) {
    let home = dir.path().join("home");
    let record = dir.path().join("record.json");
    let goal = goal::open(&home, SESSION, "wish", Some(dir.path().to_str().unwrap())).unwrap();
    let store = orch::store_for_goal(&home, &goal).unwrap();
    std::fs::create_dir_all(&store).unwrap();
    let python = std::env::var("AXIOM_TEST_PYTHON")
        .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.to_string());
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fakes/fake_claude.py");
    let script = format!(
        "import os,runpy,sys; os.environ['FAKE_CLAUDE_RECORD']={}; os.environ['FAKE_CLAUDE_SCENARIO']='continue'; os.environ['FAKE_CLAUDE_SESSION']={}; sys.argv=[{}]+sys.argv[1:]; runpy.run_path(sys.argv[0],run_name='__main__')",
        json!(record.to_str().unwrap()), json!(SESSION), json!(fake.to_str().unwrap())
    );
    (
        Config {
            home,
            bin: dir.path().join("axiom"),
            claude: Ok(vec![python, "-I".into(), "-c".into(), script]),
            clock: Clock::system(),
        },
        store,
        record,
    )
}

#[test]
fn spent_core_budget_allows_launch_and_send() {
    let dir = tempfile::tempdir().unwrap();
    let (config, store, record) = fixture(&dir);
    policy::set(&store, "budget.core", "0.3").unwrap();
    budgets::record(&store, Role::Core, "test", Some(0.3), 0, 0, "test").unwrap();
    let spawned = spawn(&config, "wish", "start", dir.path(), None, Some(SESSION)).unwrap();
    send(
        spawned.writer.lock().unwrap().as_mut().unwrap(),
        "continue past budget",
    )
    .unwrap();
    spawned.writer.lock().unwrap().take();
    let _ = drive(
        spawned,
        &config,
        &mut Vec::new(),
        &AtomicBool::new(false),
        &mut |_| {},
    );
    let recorded: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    assert_eq!(recorded["messages"][1]["message"]["content"][0]["text"], "continue past budget");
    let events = orch::events::read_events(&store, 0).unwrap();
    assert!(
        events
            .iter()
            .filter(|e| e.kind == kinds::BUDGET_EXCEEDED)
            .count()
            == 1
    );
}

#[test]
fn core_result_spend_is_delta_and_no_budget_allows_continue() {
    let dir = tempfile::tempdir().unwrap();
    let (config, store, record) = fixture(&dir);
    let spawned = spawn(&config, "wish", "start", dir.path(), None, Some(SESSION)).unwrap();
    let mut out = Vec::new();
    assert_eq!(
        drive(
            spawned,
            &config,
            &mut out,
            &AtomicBool::new(false),
            &mut |_| {}
        )
        .unwrap(),
        0
    );
    let recorded: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    assert_eq!(recorded["messages"].as_array().unwrap().len(), 2);
    let events = orch::events::read_events(&store, 0).unwrap();
    let spend: Vec<_> = events
        .iter()
        .filter(|e| e.kind == kinds::ROLE_SPEND)
        .collect();
    assert_eq!(spend.len(), 2);
    assert_eq!(spend[0].data["role"], "core");
    assert_eq!(spend[0].data["call"], "session");
    assert!((spend[0].data["usd"].as_f64().unwrap() - 0.3).abs() < 1e-9);
    assert!((spend[1].data["usd"].as_f64().unwrap() - 0.2).abs() < 1e-9);
    assert!(!events.iter().any(|e| e.kind == kinds::BUDGET_EXCEEDED));
}

#[test]
fn contended_core_spend_keeps_the_result_and_settles_on_the_next_boundary() {
    use super::output::settle_result;
    let dir = tempfile::tempdir().unwrap();
    let (_, store, _) = fixture(&dir);
    let lock = std::fs::File::create(store.join("events.lock")).unwrap();
    lock.lock().unwrap();
    let pending = AtomicUsize::new(2);
    let mut cost = 0.0;
    let first = json!({"type":"result","total_cost_usd":0.3,"usage":{"input_tokens":17}});
    let result = base::locks::with_test_tick(Duration::from_millis(2), || {
        settle_result(Some(&store), &first, "test", &mut cost, &pending)
    });
    assert!(result.is_ok(), "a busy events lock must not stop the wish: {result:?}");
    assert_eq!(pending.load(Ordering::Relaxed), 1);
    lock.unlock().unwrap();
    let second = json!({"type":"result","total_cost_usd":0.5,"usage":{"input_tokens":23}});
    settle_result(Some(&store), &second, "test", &mut cost, &pending).unwrap();
    let spend: Vec<_> = orch::events::read_events(&store, 0).unwrap().into_iter()
        .filter(|e| e.kind == kinds::ROLE_SPEND).collect();
    assert_eq!(spend.len(), 2, "the pending receipt must be settled exactly once");
    assert_eq!(spend[0].data["input_tokens"], 17);
    assert_eq!(spend[1].data["input_tokens"], 23);
    assert!((spend[0].data["usd"].as_f64().unwrap() - 0.3).abs() < 1e-9);
    assert!((spend[1].data["usd"].as_f64().unwrap() - 0.2).abs() < 1e-9);
}

#[test]
fn core_budget_allows_metered_automatic_continuation() {
    let dir = tempfile::tempdir().unwrap();
    let (config, store, record) = fixture(&dir);
    policy::set(&store, "budget.core", "0.3").unwrap();
    let spawned = spawn(&config, "wish", "start", dir.path(), None, Some(SESSION)).unwrap();
    let mut out = Vec::new();
    drive(
        spawned,
        &config,
        &mut out,
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    let recorded: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    assert_eq!(recorded["messages"].as_array().unwrap().len(), 2);
    assert!((budgets::spent(&store, Role::Core).unwrap().usd - 0.5).abs() < 1e-9);
}

#[test]
fn a_closing_reader_is_not_a_failure_but_other_errors_are() {
    assert!(pipe_closed(&Error::from(ErrorKind::BrokenPipe)));
    assert!(!pipe_closed(&Error::from(ErrorKind::PermissionDenied)));
    assert!(!pipe_closed(&Error::other("disk full")));
    #[cfg(windows)]
    {
        assert!(pipe_closed(&Error::from_raw_os_error(232)));
        assert!(pipe_closed(&Error::from_raw_os_error(109)));
        assert!(!pipe_closed(&Error::from_raw_os_error(5)));
    }
}
