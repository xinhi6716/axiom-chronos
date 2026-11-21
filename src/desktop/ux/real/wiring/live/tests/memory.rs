use super::*;

#[test]
fn memory_can_be_listed_corrected_and_deleted() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    assert_eq!(
        read_memory(&home).unwrap(),
        vec![],
        "an empty home has no memory"
    );
    assert!(
        !home.join("memory").exists(),
        "looking must not create the database"
    );
    let (first, second) = memory_entries(&home);
    rig.engine.handle(Command::Memory(read_memory(&home)));
    assert_eq!(rig.engine.memory.len(), 2);
    assert!(!rig.engine.memory[0].stale);
    let untouched =
        |engine: &Engine, id: i64| engine.memory.iter().find(|m| m.id == id).unwrap().clone();
    let before = untouched(&rig.engine, first);
    assert_eq!(before.wish.as_ref(), "wish", "the wish it came from");
    assert!(
        !before.confirmed.is_empty(),
        "an entry never confirmed again was confirmed when recorded"
    );
    assert!(!before.corrected);

    rig.engine
        .handle(Command::CorrectMemory(first, "the right text".into()));
    assert!(untouched(&rig.engine, first).corrected);
    assert!(
        !untouched(&rig.engine, second).corrected,
        "only the corrected entry is marked"
    );
    let reread = read_memory(&home).unwrap();
    let after = reread.iter().find(|m| m.id == first).unwrap();
    assert!(after.corrected, "the store records the correction");
    assert_ne!(
        after.confirmed, before.confirmed,
        "a correction is a fresh confirmation"
    );
    let body = |engine: &Engine, id: i64| {
        engine
            .memory
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.body.clone())
    };
    assert_eq!(body(&rig.engine, first).as_deref(), Some("the right text"));
    let stored = read_memory(&home).unwrap();
    assert_eq!(
        stored.iter().find(|m| m.id == first).unwrap().body.as_ref(),
        "the right text"
    );

    rig.engine.handle(Command::DeleteMemory(second));
    assert!(body(&rig.engine, second).is_none());
    assert_eq!(read_memory(&home).unwrap().len(), 1);
    assert!(rig.failures().is_empty());

    rig.engine.handle(Command::DeleteMemory(second));
    assert_eq!(rig.failures()[0].0, Action::DeleteMemory);
    assert_eq!(
        rig.engine.memory.len(),
        1,
        "a failed delete changes nothing"
    );
}

#[test]
fn an_unchanged_snapshot_is_not_sent_again() {
    let mut rig = rig();
    goal_file(&rig.engine.home.clone(), "s1", base_goal("blocked"));
    rig.engine.tick();
    assert!(rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::Runs { .. })));
    rig.engine.tick();
    assert!(!rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::Runs { .. })));
}

#[test]
fn a_session_that_ends_before_recording_a_goal_is_reported_and_removed() {
    let mut rig = rig();
    rig.engine.hosted.insert(
        "pending-1".into(),
        Hosted::new(true, "w".into(), PathBuf::new()),
    );
    let mut key = "pending-1".to_owned();
    rig.engine.on_event(&mut key, Event::Exited { code: 1 });
    rig.engine.tick();
    assert!(rig.engine.hosted.is_empty());
    let failures = rig.failures();
    assert_eq!(failures[0].0, Action::StartWish);
    assert!(failures[0].2.contains("code 1"), "{}", failures[0].2);
}

#[test]
fn briefs_give_their_goal_line_in_both_layouts() {
    assert_eq!(goal_line("GOAL   do it\nSCOPE x").as_deref(), Some("do it"));
    assert_eq!(
        goal_line("intro\nGOAL\n\n  do it\nSCOPE x").as_deref(),
        Some("do it")
    );
    assert_eq!(goal_line("GOAL\nSCOPE x"), None);
    assert_eq!(goal_line("GOALS are nice"), None);
    assert_eq!(goal_line(""), None);
}

fn module(id: &str) -> Module {
    Module {
        id: id.into(),
        purpose: "p".into(),
        depends: vec![],
        units: vec![],
        contract: None,
    }
}

fn goal(id: &str, title: &str, modules: &[&str]) -> app::GoalView {
    app::GoalView {
        id: id.into(),
        title: title.into(),
        modules: modules.iter().map(|m| (*m).into()).collect(),
    }
}

#[test]
fn goals_point_at_the_modules_that_deliver_them() {
    let modules = [module("m1"), module("m2"), module("loose")];
    let goals = goal_items(
        &[
            goal("G1", "Render pages", &["m2", "m1"]),
            goal("G2", "Docs", &[]),
        ],
        &modules,
    );
    assert_eq!(goals.len(), 2);
    assert_eq!(goals[0].id.as_ref(), "G1");
    assert_eq!(goals[0].title.as_ref(), "Render pages");
    assert_eq!(
        goals[0].modules,
        vec![1, 0],
        "indices into the run's modules, in the plan's order"
    );
    assert!(
        goals[1].modules.is_empty(),
        "a goal no module serves stays listed and unserved"
    );
}

#[test]
fn a_module_the_run_does_not_have_is_dropped_not_invented() {
    let goals = goal_items(&[goal("G1", "x", &["m1", "ghost"])], &[module("m1")]);
    assert_eq!(goals[0].modules, vec![0]);
    assert!(
        goal_items(&[], &[module("m1")]).is_empty(),
        "no plan items, no goals"
    );
}

#[test]
fn a_stored_plan_reaches_the_run_as_goals() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    write(
        &store.join("modules.md"),
        &MAP.replace(
            "PURPOSE    core things",
            "PURPOSE    core things
SERVES     G1",
        )
        .replace(
            "PURPOSE    second",
            "PURPOSE    second
SERVES     G2",
        ),
    );
    write(
        &store.join("astra/plan-final.md"),
        "# Plan

### G1 Render every page

### G2 Split the table
",
    );
    goal_file(dir.path(), "s1", base_goal("active"));
    let run = map_one(dir.path(), None, SystemTime::now());
    let shown: Vec<(&str, &str, Vec<usize>)> = run
        .goals
        .iter()
        .map(|g| (g.id.as_ref(), g.title.as_ref(), g.modules.clone()))
        .collect();
    assert_eq!(
        shown,
        [
            ("G1", "Render every page", vec![0]),
            ("G2", "Split the table", vec![1])
        ]
    );
}

/// A worker with a real thread whose engine owns a sentinel that reports when it is dropped.
struct DropFlag(mpsc::Sender<&'static str>);
impl Drop for DropFlag {
    fn drop(&mut self) {
        let _ = self.0.send("engine dropped");
    }
}

#[test]
fn shutdown_reaches_the_worker_and_waits_until_it_has_dropped_what_it_owned() {
    diagnostic_probe(
        concat!(
            module_path!(),
            "::shutdown_reaches_the_worker_and_waits_until_it_has_dropped_what_it_owned"
        ),
        shutdown_probe,
    );
}

fn shutdown_probe(home: &Path) {
    let (home, projects) = (home.to_path_buf(), home.join("projects"));
    let (dropped, seen) = mpsc::channel();
    let flag = DropFlag(dropped);
    let config_home = home.clone();
    let config = Box::new(move || {
        let _ = &flag;
        Config {
            claude: Err(Failure::new("not_installed", "no claude in tests")),
            home: config_home.clone(),
            bin: PathBuf::new(),
            clock: session::Clock::system(),
        }
    });
    let (commands, receiver) = mpsc::channel();
    let inbox = Inbox::default();
    let engine = Engine::new(home, projects, config, commands.clone(), inbox.clone());
    let background = Arc::new(crate::desktop::ux::seams::FakeBackground::new(true));
    let backend = launch(engine, commands, receiver, background);
    assert!(
        wait_until(|| inbox
            .lock()
            .updates
            .iter()
            .any(|update| matches!(update, Update::Checks(_)))),
        "the launched worker publishes its diagnostic result"
    );
    backend.shutdown(Duration::from_secs(30));
    assert_eq!(
        seen.try_recv(),
        Ok("engine dropped"),
        "shutdown returned before the worker had dropped its engine and hosted wishes"
    );
    assert!(inbox.lock().closed, "the screen is told the worker is gone");
    backend.shutdown(Duration::from_secs(30));
    assert!(backend.refresh().is_err(), "nothing listens any more");
}

#[test]
fn a_stale_source_is_noticed_while_the_database_is_unchanged() {
    use sha2::{Digest, Sha256};
    let mut rig = rig();
    let home = rig.engine.home.clone();
    let project = rig._dir.path().join("src-project");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("a.txt"), "one").unwrap();
    crate::compose_graph();
    Memory::open(&home).unwrap();
    let db = rusqlite::Connection::open(home.join("memory/memory.db")).unwrap();
    let files =
        json!([{"path":"a.txt","sha256":format!("{:x}", Sha256::digest(b"one"))}]).to_string();
    db.execute(
            "INSERT INTO entries (project, unit, title, summary, body, symbols, wish, files, project_dir, created) VALUES ('proj', 'u1', 't', 's', 'b', '', 'w', ?, ?, 1000.0)",
            [files, project.display().to_string()],
        )
        .unwrap();
    drop(db);
    let listed = |rig: &mut Rig| {
        rig.engine.schedule_memory();
        match rig._receiver.recv_timeout(Duration::from_secs(30)) {
            Ok(Command::Memory(result)) => {
                rig.engine.memory_busy = false;
                result.unwrap()
            }
            _ => panic!("the memory list was not read"),
        }
    };
    assert!(!listed(&mut rig)[0].stale);
    let db_stamp = fs::metadata(home.join("memory/memory.db"))
        .unwrap()
        .modified()
        .unwrap();
    fs::write(project.join("a.txt"), "changed").unwrap();
    assert_eq!(
        fs::metadata(home.join("memory/memory.db"))
            .unwrap()
            .modified()
            .unwrap(),
        db_stamp,
        "the database is untouched"
    );

    rig.engine.schedule_memory();
    assert!(!rig.engine.memory_busy, "not read again on every poll");
    rig.engine.memory_read = Some(Instant::now() - MEMORY_EVERY - Duration::from_secs(1));
    assert!(
        listed(&mut rig)[0].stale,
        "the changed source is noticed on the next cadence"
    );
}

#[test]
fn memory_times_read_as_dates_and_unknown_times_stay_blank() {
    assert!(
        confirmed_text(1_793_767_800.0).contains(", "),
        "{}",
        confirmed_text(1_793_767_800.0)
    );
    assert_eq!(confirmed_text(0.0), "");
    assert_eq!(confirmed_text(f64::NAN), "");
}

#[test]
fn dates_and_durations_read_naturally() {
    assert_eq!(started_text("20261103-051500"), "Nov 3, 05:15");
    assert_eq!(started_text("bad"), "");
    assert_eq!(elapsed_text(30).as_ref(), "<1 m");
    assert_eq!(elapsed_text(61).as_ref(), "1 m");
    assert_eq!(elapsed_text(4 * 3600 + 36 * 60).as_ref(), "4 h 36 m");
}
