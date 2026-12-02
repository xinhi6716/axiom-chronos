use super::*;
use serde_json::json;
use std::{fs, prelude::v1::test};

mod background;
mod board;
mod commands;
mod frames;
mod graph;
mod idle;
mod labels;
mod memory;
mod notices;
mod projection;
mod quota;
mod usage;
mod work;

pub(in crate::desktop) fn isolated_probe(
    name: &str,
    run: impl FnOnce(&Path),
    verify: impl FnOnce(&Path),
) {
    const PROBE_HOME: &str = "AXIOM_LIVE_TEST_PROBE_HOME";
    if let Some(home) = std::env::var_os(PROBE_HOME) {
        run(Path::new(&home));
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let python = std::env::var("AXIOM_TEST_PYTHON")
        .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into());
    let cli = home.path().join("doctor_cli.py");
    fs::write(
        &cli,
        r#"from pathlib import Path
import sys

tool, *args = sys.argv[1:]
record = Path(__file__).parent
if tool == "claude" and args == ["plugin", "list", "--json"]:
    (record / "claude-plugins").touch()
    print("[]")
elif args == ["--version"]:
    (record / f"{tool}-version").touch()
    print({"claude": "2.1.281 (Claude Code)", "codex": "codex-cli 0.128.0"}.get(tool, "test"))
else:
    sys.exit(2)
"#,
    )
    .unwrap();
    let fake_cli = |tool: &str| serde_json::json!([python, "-I", cli, tool]).to_string();
    let test = name.split_once("::").unwrap().1;
    let output = crate::base::proc::cmd(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(PROBE_HOME, home.path())
        .env("AXIOM_HOME", home.path())
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env("CLAUDE_CONFIG_DIR", home.path().join("claude"))
        .env("AXIOM_CLAUDE_CMD", fake_cli("claude"))
        .env("AXIOM_CODEX_CMD", fake_cli("codex"))
        .env("AXIOM_AGY_CMD", fake_cli("agy"))
        .env("AXIOM_PWSH_CMD", fake_cli("pwsh"))
        .env("AXIOM_WSL_CMD", fake_cli("wsl"))
        .env_remove("AXIOM_DATA_HOME")
        .env_remove("CLAUDE_PLUGIN_DATA")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "isolated test {test} must pass: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    verify(home.path());
}

pub(in crate::desktop) fn diagnostic_probe(name: &str, run: impl FnOnce(&Path)) {
    isolated_probe(name, run, |home| {
        assert!(
            ["claude-version", "claude-plugins", "codex-version"]
                .iter()
                .all(|name| home.join(name).is_file()),
            "the diagnostic worker must invoke the per-test fake CLIs"
        );
    });
}

pub(super) fn wait_until(mut ready: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if ready() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The reads of wish files counted on this thread since the last call.
pub(super) fn take_wish_reads() -> usize {
    crate::base::listing::take_test_reads()
}

/// The directories listed for wishes on this thread since the last call, in order.
pub(super) fn take_wish_listings() -> Vec<PathBuf> {
    crate::base::listing::take_test_listings()
}

/// The looks at single wish files' metadata counted on this thread since the last call.
pub(super) fn take_wish_stats() -> usize {
    crate::base::listing::take_test_stats()
}

/// The attempts to open wish files counted on this thread since the last call.
pub(super) fn take_wish_opens() -> usize {
    crate::base::listing::take_test_opens()
}

/// The work done for wishes on this thread since the last call, by kind.
pub(super) fn take_wish_work() -> std::collections::BTreeMap<&'static str, usize> {
    crate::base::listing::take_test_work()
}

/// How long after a file's last change what was read from it is trusted.
pub(super) fn settle() -> Duration {
    crate::base::read_view::SETTLE
}

/// Keeps others from reading a file until it drops, as a virus scan or a sync client holding the
/// file may; the file's directory listing still shows it as it was.
pub(super) struct ReadsDenied {
    _held: Option<fs::File>,
    #[cfg(unix)]
    path: PathBuf,
}

pub(super) fn deny_reads(path: &Path) -> ReadsDenied {
    #[cfg(windows)]
    let denied = {
        use std::os::windows::fs::OpenOptionsExt;
        // Shares writing and deleting (FILE_SHARE_WRITE | FILE_SHARE_DELETE), not reading.
        let held = fs::OpenOptions::new().read(true).share_mode(2 | 4).open(path).unwrap();
        ReadsDenied { _held: Some(held) }
    };
    #[cfg(unix)]
    let denied = {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0)).unwrap();
        ReadsDenied { _held: None, path: path.to_path_buf() }
    };
    assert!(fs::read(path).is_err(), "the fixture must deny reads of {}", path.display());
    denied
}

impl Drop for ReadsDenied {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o644));
        }
    }
}

pub(super) fn allow_test_wish_storage(home: &Path) {
    fs::create_dir_all(home.join("storage")).unwrap();
    fs::write(
        home.join("storage/policy.json"),
        r#"{"reserve_bytes": 0, "estimates": {"wish": 1}}"#,
    )
    .unwrap();
}

const EVIDENCE: &str = "kind\tcommand\texit_code\tcommit\tts\n";
const UNITS: &str = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n";
const MAP: &str = "# Map\n\n## m1\nPURPOSE    core things\nPATHS      src/a/\nDEPENDS    none\nCONTRACT   a stays stable\nACCEPT     tests/a.py `pytest tests/a.py`\n\n## m2\nPURPOSE    second\nPATHS      src/b/\nDEPENDS    m1\nCONTRACT   b\nACCEPT     tests/b.py `pytest tests/b.py`\n\nFULL TEST  `pytest`\n";

pub(super) fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub(super) fn goal_file(home: &Path, session: &str, value: Value) {
    write(
        &home.join("goals").join(format!("{session}.json")),
        &value.to_string(),
    );
}

/// A project whose map has m1 and m2, and one unit outside the map.
pub(super) fn store(home: &Path) -> PathBuf {
    let store = home.join("orchestrate").join("proj");
    write(&store.join("modules.md"), MAP);
    write(
        &store.join("briefs/a1.md"),
        "GOAL    Render every page\n\nSCOPE   src/a/\n\nVERIFY  pytest\n",
    );
    write(
        &store.join("briefs/b1.md"),
        "GOAL\nSplit the table\n\nSCOPE\nsrc/b/\n\nVERIFY\npytest\n",
    );
    write(
        &store.join("units.tsv"),
        &format!(
            "{UNITS}b1\tm2\tpending\t\t\t\t\na1\tm1\tverified\t\t\t\t\nz1\tloose\tbuilt\t\t\t\t\n"
        ),
    );
    write(
        &store.join("reports/a1.evidence.tsv"),
        &format!("{EVIDENCE}run\tcodex gpt-6\t0\tc1\t2026-11-09T10:00:00.000Z\nverify\tpytest\t0\tc1\t2026-11-09T10:01:00.000Z\naccept\tpytest\t0\tc1\t2026-11-09T10:02:00.000Z\nreview\tclaude-opus-5-5\t0\tc1\t2026-11-09T10:03:00.000Z\n"),
    );
    write(&store.join("decisions.md"), "Chose the smaller cache\n");
    store
}

pub(super) fn base_goal(status: &str) -> Value {
    json!({"wish":"[no-architect] render pages","status":status,"project":"proj","cwd":"E:\\codex\\proj"})
}

pub(super) fn map_one(home: &Path, hosted: Option<HostedView<'_>>, now: SystemTime) -> Run {
    let snapshot = Poller::new(home).poll();
    let wish = &snapshot.wishes[0];
    let sources = Sources {
        needs: &snapshot.needs_you,
        warnings: &snapshot.warnings,
        hosted,
        ledger: None,
        now,
        turns: Default::default(),
    };
    map_wish(wish, &sources, &mut Default::default())
}

pub(super) fn sample(session: &'static str, units: &[&'static str]) -> Run {
    let mut run = crate::desktop::demo::sample_run();
    run.session = session.into();
    run.modules = vec![Module {
        id: "m".into(),
        purpose: "p".into(),
        depends: vec![],
        units: (0..units.len()).collect(),
        contract: None,
    }];
    let template = run.units[0].clone();
    run.units = units
        .iter()
        .map(|id| Unit {
            id: (*id).into(),
            ..template.clone()
        })
        .collect();
    run
}

pub(super) fn state_with(runs: Vec<Run>) -> AppState {
    let mut state = crate::desktop::demo::state();
    state.runs = runs;
    state.current = None;
    state.selection = Selection::None;
    state
}

pub(super) struct Rig {
    pub(super) _dir: tempfile::TempDir,
    pub(super) engine: Engine,
    pub(super) inbox: Inbox,
    pub(super) _receiver: mpsc::Receiver<Command>,
}

pub(super) fn rig() -> Rig {
    crate::compose_graph();
    let dir = tempfile::tempdir().unwrap();
    let (home, projects) = (dir.path().to_path_buf(), dir.path().join("projects"));
    let config_home = home.clone();
    let config = Box::new(move || Config {
        claude: Err(Failure::new("not_installed", "no claude in tests")),
        home: config_home.clone(),
        bin: PathBuf::new(),
        clock: session::Clock::system(),
    });
    let (commands, receiver) = mpsc::channel();
    let inbox = Inbox::default();
    let engine = Engine::new(home, projects, config, commands, inbox.clone());
    Rig {
        _dir: dir,
        engine,
        inbox,
        _receiver: receiver,
    }
}

impl Rig {
    pub(super) fn updates(&self) -> Vec<Update> {
        std::mem::take(&mut self.inbox.lock().updates)
    }

    fn failures(&self) -> Vec<(Action, Option<String>, String)> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                Update::Failed {
                    action,
                    session,
                    message,
                } => Some((action, session, message)),
                _ => None,
            })
            .collect()
    }
}

pub(super) fn memory_entries(home: &Path) -> (i64, i64) {
    crate::compose_graph();
    Memory::open(home).unwrap();
    let db = rusqlite::Connection::open(home.join("memory/memory.db")).unwrap();
    let insert = |title: &str| {
        db.execute(
            "INSERT INTO entries (project, unit, title, summary, body, symbols, wish, files, project_dir, created) VALUES ('proj', 'u1', ?, 'summary', 'first body', '', 'wish', '[]', '/nowhere', 1000.0)",
            [title],
        )
        .unwrap();
        db.last_insert_rowid()
    };
    (insert("one"), insert("two"))
}
