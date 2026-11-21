use super::*;
use serde_json::json;
use std::{fs, prelude::v1::test};

mod background;
mod board;
mod commands;
mod memory;
mod projection;
mod quota;
mod usage;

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
    };
    map_wish(wish, &sources, &mut HashMap::new())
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
