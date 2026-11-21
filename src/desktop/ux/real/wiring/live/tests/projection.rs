use super::*;
use crate::desktop::ux::real::wiring::live::mapping::note_of;

#[test]
fn live_backend_enqueues_evolve_only_for_explicit_commands() {
    let (commands, receiver) = mpsc::channel();
    let (_done, finished) = mpsc::channel();
    let backend = LiveBackend {
        commands,
        background: Arc::new(crate::desktop::ux::seams::FakeBackground::new(true)),
        finished: Mutex::new(finished),
    };
    let repo = PathBuf::from("chosen-repo");

    Backend::evolve_check(&backend).unwrap();
    Backend::evolve_start(&backend, &repo).unwrap();
    assert!(matches!(receiver.try_recv(), Ok(Command::EvolveCheck)));
    assert!(matches!(receiver.try_recv(), Ok(Command::EvolveStart(path)) if path == repo));
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));

    backend
        .start_wish(WishRequest {
            cwd: PathBuf::from("project"),
            wish: "wish".into(),
            creative: false,
            max_turns: None,
            advanced_research: false,
            council_budgets: None,
            codex_max_parallel: None,
        })
        .unwrap();
    backend.refresh().unwrap();
    backend.follow("session").unwrap();
    backend.recheck().unwrap();
    backend.interject("session", "note").unwrap();
    backend.stop("session").unwrap();
    backend.resume("session", None).unwrap();
    assert!(matches!(receiver.try_recv(), Ok(Command::Start(_))));
    assert!(matches!(receiver.try_recv(), Ok(Command::Refresh)));
    assert!(matches!(receiver.try_recv(), Ok(Command::Follow(_))));
    assert!(matches!(receiver.try_recv(), Ok(Command::Recheck)));
    assert!(matches!(receiver.try_recv(), Ok(Command::Interject { .. })));
    assert!(matches!(receiver.try_recv(), Ok(Command::Stop(_))));
    assert!(matches!(receiver.try_recv(), Ok(Command::Resume { .. })));
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
}

#[test]
fn the_wish_is_shown_without_its_wrapper_markup_and_stays_as_stored() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path());
    let raw = "<pasted_content id=\"a0d5\"> 工作目錄在：[E:/x] 做完整測試 </pasted_content>";
    goal_file(
        dir.path(),
        "s1",
        json!({"wish":raw,"status":"active","project":"proj","cwd":"E:/codex/proj"}),
    );
    let run = map_one(dir.path(), None, SystemTime::now());
    assert_eq!(run.wish.as_ref(), "工作目錄在：[E:/x] 做完整測試");
    let stored = std::fs::read_to_string(dir.path().join("goals").join("s1.json")).unwrap();
    assert!(
        stored.contains("pasted_content"),
        "the file on disk is untouched"
    );
}

#[test]
fn ledger_warnings_for_one_file_map_to_one_note() {
    let read = |instance: &str, reads, largest_bytes| Warning::LargeFileRead {
        agent_type: "chronos:reviewer".into(),
        instance: instance.into(),
        path: "p/schema.json".into(),
        reads,
        largest_bytes,
    };
    let notes = group_notes(
        [read("a", 1, 10), read("b", 1, 30), read("c", 3, 20)]
            .iter()
            .map(note_of),
    );
    assert_eq!(
        notes,
        vec![Note::FileReads {
            agent: "chronos:reviewer".into(),
            path: "p/schema.json".into(),
            reads: 5,
            largest: 30
        }]
    );
}

#[test]
fn a_snapshot_maps_to_modules_units_stages_and_needs() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path());
    goal_file(
        dir.path(),
        "s1",
        json!({"wish":"render","status":"blocked","note":"Need a key\nProvide STAGING_DSN","project":"proj","cwd":"E:\\codex\\proj"}),
    );
    let run = map_one(dir.path(), None, SystemTime::now());

    assert_eq!(run.session.as_ref(), "s1");
    assert_eq!(run.project.as_ref(), "proj");
    assert_eq!(run.status, RunStatus::Blocked);
    assert!(!run.hosted);
    assert_eq!(run.needs.len(), 1);
    assert_eq!(run.needs[0].kind, NeedKind::Blocked);
    assert_eq!(run.needs[0].title.as_ref(), "Need a key");
    assert_eq!(run.needs[0].note.as_ref(), "Provide STAGING_DSN");
    assert_eq!(run.decisions.len(), 1);
    assert!(
        run.goals.is_empty(),
        "a store with no plan-final.md has no goals to show"
    );

    let names: Vec<&str> = run.stages.iter().map(|s| s.name.as_ref()).collect();
    assert_eq!(
        names,
        [
            "Astra",
            "Critic",
            "Architect",
            "Build",
            "Full test",
            "Memory",
            "Report"
        ]
    );

    let ids: Vec<&str> = run.modules.iter().map(|m| m.id.as_ref()).collect();
    assert_eq!(
        ids,
        ["m1", "m2", "loose"],
        "a unit outside the map still has a module"
    );
    assert_eq!(run.modules[1].depends, vec![0]);
    assert_eq!(run.modules[2].purpose.as_ref(), "loose");
    match run.modules[0].contract.as_ref().unwrap() {
        TextSource::Inline(text) => {
            assert!(text.contains("a stays stable"));
            assert!(text.contains("pytest tests/a.py"));
        }
        other => panic!("{other:?}"),
    }

    let unit = |id: &str| run.units.iter().find(|u| u.id.as_ref() == id).unwrap();
    assert_eq!(unit("a1").title.as_ref(), "Render every page");
    assert_eq!(unit("b1").title.as_ref(), "Split the table");
    assert_eq!(unit("z1").title.as_ref(), "z1", "no brief means the id");
    assert_eq!(unit("a1").module, 0);
    assert_eq!(unit("b1").module, 1);
    assert_eq!(unit("z1").module, 2);
    for (m, module) in run.modules.iter().enumerate() {
        for &u in &module.units {
            assert_eq!(run.units[u].module, m, "module and unit indices agree");
        }
    }
    assert_eq!(unit("a1").state, UnitState::Verified);
    assert_eq!(unit("b1").state, UnitState::Pending);
    assert_eq!(unit("z1").state, UnitState::Built);
    assert_eq!(unit("a1").attempts, 1);
}

#[test]
fn a_unit_stored_as_verified_without_evidence_is_not_called_verified() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    write(
        &store.join("units.tsv"),
        &format!("{UNITS}b1\tm2\tverified\t\t\t\t\n"),
    );
    goal_file(dir.path(), "s1", base_goal("done"));
    let run = map_one(dir.path(), None, SystemTime::now());
    assert_eq!(run.units[0].state, UnitState::Built);
    assert_eq!(run.units[0].raw_state.as_ref(), "verified");
}

#[test]
fn a_finished_session_is_not_a_verified_change() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path());
    goal_file(dir.path(), "s1", base_goal("done"));
    let run = map_one(dir.path(), None, SystemTime::now());
    assert_eq!(run.status, RunStatus::Done);
    assert!(!run.verified_end());
    assert_eq!(run.status_label(), "Ended, needs attention");
}

#[test]
fn a_full_test_older_than_the_units_does_not_count_as_passed() {
    let stage = app::Stage {
        name: "full_test",
        status: app::Status::Done,
        detail: Some("exit 0 pytest; stale: units changed since".into()),
    };
    assert_eq!(stage_of(&stage).phase, Phase::Waiting);
    let fresh = app::Stage {
        detail: Some("exit 0 pytest".into()),
        ..stage
    };
    assert_eq!(stage_of(&fresh).phase, Phase::Done);
}

#[test]
fn a_skipped_stage_stays_skipped() {
    let stage = app::Stage {
        name: "architect",
        status: app::Status::Skipped,
        detail: None,
    };
    assert_eq!(stage_of(&stage).phase, Phase::Skipped);
}

#[test]
fn selection_follows_the_session_and_unit_when_the_order_changes() {
    let mut state = state_with(vec![
        sample("a", &["u1", "u2"]),
        sample("b", &["x", "y", "z"]),
    ]);
    state.current = Some(1);
    state.selection = Selection::Unit(2);
    state.replace_runs(
        vec![
            sample("c", &[]),
            sample("b", &["new", "x", "y", "z"]),
            sample("a", &[]),
        ],
        &[],
        None,
    );
    assert_eq!(state.current, Some(1));
    assert_eq!(state.run().unwrap().session.as_ref(), "b");
    assert_eq!(state.selection, Selection::Unit(3), "z moved from 2 to 3");

    state.replace_runs(vec![sample("b", &["z", "x"]), sample("a", &[])], &[], None);
    assert_eq!(state.current, Some(0));
    assert_eq!(state.selection, Selection::Unit(0));
}

#[test]
fn a_selected_module_follows_its_id_and_a_vanished_unit_clears() {
    let mut state = state_with(vec![sample("a", &["u1"])]);
    state.runs[0].modules.push(Module {
        id: "second".into(),
        purpose: "p".into(),
        depends: vec![],
        units: vec![],
        contract: None,
    });
    state.current = Some(0);
    state.selection = Selection::Module(1);
    let mut next = sample("a", &["u1"]);
    next.modules.insert(
        0,
        Module {
            id: "second".into(),
            purpose: "p".into(),
            depends: vec![],
            units: vec![],
            contract: None,
        },
    );
    state.replace_runs(vec![next], &[], None);
    assert_eq!(state.selection, Selection::Module(0));

    state.selection = Selection::Unit(0);
    state.replace_runs(vec![sample("a", &["other"])], &[], None);
    assert_eq!(state.selection, Selection::None);
}

#[test]
fn a_provisional_id_becoming_real_keeps_the_run_and_selection_open() {
    let mut state = state_with(vec![sample("pending-1", &["u1"])]);
    state.current = Some(0);
    state.selection = Selection::Unit(0);
    state.replace_runs(
        vec![sample("old", &[]), sample("real", &["u1"])],
        &[("pending-1".into(), "real".into())],
        None,
    );
    assert_eq!(state.current, Some(1));
    assert_eq!(state.selection, Selection::Unit(0));
    assert_eq!(
        state.renames.get("real").map(|s| s.as_ref()),
        Some("pending-1")
    );
}

#[test]
fn opening_a_new_run_moves_there_and_clears_the_selection() {
    let mut state = state_with(vec![sample("a", &["u1"])]);
    state.current = Some(0);
    state.selection = Selection::Unit(0);
    state.replace_runs(
        vec![sample("a", &["u1"]), sample("new", &["u1"])],
        &[],
        Some("new"),
    );
    assert_eq!(state.current, Some(1));
    assert_eq!(state.selection, Selection::None);
}

#[test]
fn with_nothing_open_a_live_hosted_run_is_chosen_and_a_vanished_one_falls_back() {
    let mut state = state_with(vec![]);
    let mut hosted = sample("here", &[]);
    hosted.status = RunStatus::Active;
    hosted.hosted = true;
    let mut other = sample("terminal", &[]);
    other.status = RunStatus::Done;
    other.hosted = false;
    state.replace_runs(vec![other.clone(), hosted], &[], None);
    assert_eq!(state.run().unwrap().session.as_ref(), "here");
    state.replace_runs(vec![other], &[], None);
    assert_eq!(state.run().unwrap().session.as_ref(), "terminal");
    state.replace_runs(vec![], &[], None);
    assert_eq!(state.current, None);
}
