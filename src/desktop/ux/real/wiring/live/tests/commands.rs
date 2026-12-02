use super::*;

#[test]
fn evolve_preview_limits_issues_and_preserves_details() {
    let problems = (0..12)
        .map(|i| digest::Problem {
            id: format!("issue-{i}"),
            title: format!("Issue {i}"),
            family: "test".into(),
            count: i,
            cost_usd: Some(i as f64),
            unpriced: 0,
            snapshot: false,
            metric: digest::Metric {
                value: 0.0,
                samples: 1,
            },
            sources: vec![],
        })
        .collect();
    let digest = Digest {
        now_ms: 10,
        since_days: 7,
        start_ms: 0,
        problems,
        gaps: vec![evolve::Gap {
            family: "f".into(),
            location: "here".into(),
            reason: "missing".into(),
        }],
        sources: vec![],
        cost: vec![],
        comparisons: vec![],
        estimate: digest::Estimate {
            median_usd: None,
            samples: 3,
            unpriced_runs: 1,
            method: "median".into(),
        },
    };
    let repo = PathBuf::from("repo");
    let preview = evolve_preview(&digest, Some(repo.clone()));
    assert_eq!(preview.issues.len(), 10);
    assert_eq!(preview.issues[0].id.as_ref(), "issue-0");
    assert_eq!(preview.issues[9].id.as_ref(), "issue-9");
    assert_eq!(preview.more_issues, 2);
    assert_eq!((preview.estimate_usd, preview.estimate_samples), (None, 3));
    assert_eq!(
        preview.gaps[0],
        EvolveGap {
            family: "f".into(),
            location: "here".into(),
            reason: "missing".into()
        }
    );
    assert_eq!(preview.repo, Some(repo));
    assert_eq!(preview.text.as_ref(), digest::render(&digest));
}

#[test]
fn evolve_check_is_read_only_and_populates_state() {
    let mut rig = rig();
    let record = evolve::history::RunRecord {
        id: "old-run".into(),
        started_ms: 42,
        repo: "repo".into(),
        base_commit: "abc".into(),
        branch: "evolve/old".into(),
        since_days: 7,
        start_ms: 0,
        end_ms: 42,
        problems: vec![],
        metrics: vec![],
        state: "ended".into(),
        session: None,
        goal_status: None,
        exit_code: Some(0),
        error: None,
    };
    evolve::history::save(rig._dir.path(), &record).unwrap();
    fn listing(path: &Path, root: &Path, entries: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            entries.push(path.strip_prefix(root).unwrap().to_path_buf());
            if path.is_dir() {
                listing(&path, root, entries);
            }
        }
    }
    let mut before = vec![];
    listing(rig._dir.path(), rig._dir.path(), &mut before);
    before.sort();
    let mut state = state_with(vec![]);
    state.evolve.checking = true;
    rig.engine.handle(Command::EvolveCheck);
    let reply = rig
        ._receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("check completes");
    rig.engine.handle(reply);
    apply(&mut state, rig.updates());
    assert!(!state.evolve.checking);
    assert!(state.evolve.error.is_none(), "{:?}", state.evolve.error);
    assert!(state.evolve.preview.is_some());
    assert_eq!(state.evolve.runs.len(), 1);
    assert_eq!(state.evolve.runs[0].id.as_ref(), "old-run");
    assert_eq!(state.evolve.runs[0].verdict, Verdict::Unknown);
    let mut after = vec![];
    listing(rig._dir.path(), rig._dir.path(), &mut after);
    after.sort();
    assert_eq!(before, after);
}

#[test]
fn evolve_start_rejects_non_repo_and_guards_duplicate() {
    let mut rig = rig();
    let mut state = state_with(vec![]);
    state.evolve.starting = true;
    rig.engine
        .handle(Command::EvolveStart(rig._dir.path().to_path_buf()));
    rig.engine
        .handle(Command::EvolveStart(rig._dir.path().to_path_buf()));
    apply(&mut state, rig.updates());
    assert!(state.evolve.starting);
    assert_eq!(state.evolve.error.as_ref().unwrap().kind.as_ref(), "busy");
    state.evolve.error = None;
    let reply = rig
        ._receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("start completes");
    rig.engine.handle(reply);
    apply(&mut state, rig.updates());
    assert!(!state.evolve.starting);
    assert_eq!(
        state.evolve.error.as_ref().unwrap().kind.as_ref(),
        "not_git_repo"
    );
    assert!(state.evolve.outcome.is_none());
}

#[test]
fn evolve_start_panic_clears_starting_and_allows_retry() {
    let mut rig = rig();
    rig.engine.evolve_job = Arc::new(|_, _, _| panic!("injected evolve panic"));
    let mut state = state_with(vec![]);
    state.evolve.starting = true;
    let repo = rig._dir.path().to_path_buf();
    rig.engine.handle(Command::EvolveStart(repo.clone()));
    let reply = rig
        ._receiver
        .recv_timeout(Duration::from_secs(3))
        .expect("panicked start replies");
    rig.engine.handle(reply);
    apply(&mut state, rig.updates());
    assert!(!state.evolve.starting);
    assert_eq!(
        state.evolve.error.as_ref().unwrap().kind.as_ref(),
        "engine_stopped"
    );

    rig.engine.evolve_job =
        Arc::new(|_, _, _| Err(Failure::new("test_reply", "retry reached job")));
    state.evolve.starting = true;
    state.evolve.error = None;
    rig.engine.handle(Command::EvolveStart(repo));
    apply(&mut state, rig.updates());
    assert!(state.evolve.error.is_none(), "retry must not be busy");
    let reply = rig
        ._receiver
        .recv_timeout(Duration::from_secs(3))
        .expect("retry replies");
    rig.engine.handle(reply);
    apply(&mut state, rig.updates());
    assert!(!state.evolve.starting);
    assert_eq!(
        state.evolve.error.as_ref().unwrap().kind.as_ref(),
        "test_reply"
    );
}

#[test]
fn a_wish_that_cannot_start_shows_the_error_and_leaves_no_run_behind() {
    let mut rig = rig();
    rig.engine.handle(Command::Start(WishRequest {
        cwd: rig._dir.path().join("missing"),
        wish: "x".into(),
        creative: false,
        max_turns: None,
        advanced_research: false,
        council_budgets: None,
        codex_max_parallel: None,
    }));
    let updates = rig.updates();
    let provisional = updates.iter().find_map(|u| match u {
        Update::Runs { runs, open, .. } => Some((runs.clone(), open.clone())),
        _ => None,
    });
    let (runs, open) = provisional.expect("the run appears before the process is started");
    assert_eq!(runs[0].session.as_ref(), "pending-1");
    assert_eq!(runs[0].status, RunStatus::Active);
    assert_eq!(runs[0].usage.total_usd, None);
    assert_eq!(open.as_deref(), Some("pending-1"));
    assert!(updates.iter().any(|u| matches!(
        u,
        Update::Failed {
            action: Action::StartWish,
            ..
        }
    )));
    assert!(rig.engine.compose().is_empty());
}

#[test]
fn a_failed_start_keeps_the_wish_exactly_as_typed() {
    let mut rig = rig();
    let wish = "<attachment>fix <my-widget></attachment> now";
    rig.engine.handle(Command::Start(WishRequest {
        cwd: rig._dir.path().join("missing"),
        wish: wish.into(),
        creative: false,
        max_turns: None,
        advanced_research: false,
        council_budgets: None,
        codex_max_parallel: None,
    }));
    let message = rig
        .updates()
        .into_iter()
        .find_map(|u| match u {
            Update::Failed {
                action: Action::StartWish,
                message,
                ..
            } => Some(message),
            _ => None,
        })
        .expect("the failure is reported");
    assert!(
        message.ends_with(&format!("Your wish: {wish}")),
        "{message}"
    );
}

#[test]
fn the_provisional_run_takes_the_real_id_on_started() {
    let mut rig = rig();
    rig.engine.hosted.insert(
        "pending-1".into(),
        Hosted::new(true, "wish".into(), PathBuf::from("E:\\p\\proj")),
    );
    rig.engine.open = Some("pending-1".into());
    let mut key = "pending-1".to_owned();
    rig.engine.on_event(
        &mut key,
        Event::Started {
            session: "real".into(),
        },
    );
    assert_eq!(key, "real");
    rig.engine.publish();
    let (runs, renamed, open) = rig
        .updates()
        .into_iter()
        .find_map(|u| match u {
            Update::Runs {
                runs,
                renamed,
                open,
                ..
            } => Some((runs, renamed, open)),
            _ => None,
        })
        .unwrap();
    assert_eq!(runs[0].session.as_ref(), "real");
    assert_eq!(runs[0].project.as_ref(), "proj");
    assert!(runs[0].hosted);
    assert_eq!(renamed, vec![("pending-1".to_owned(), "real".to_owned())]);
    assert_eq!(open.as_deref(), Some("real"));
    assert_eq!(rig.engine.resolve("pending-1"), "real");
}

#[test]
fn a_model_session_finishing_logs_no_success_and_changes_no_status() {
    let mut rig = rig();
    rig.engine
        .hosted
        .insert("s".into(), Hosted::new(false, "w".into(), PathBuf::new()));
    let mut key = "s".to_owned();
    rig.engine.on_event(
        &mut key,
        Event::Result {
            text: "all good".into(),
            is_error: false,
        },
    );
    let entry = &rig.engine.hosted["s"];
    assert_eq!(entry.log[0].level, LogLevel::Info);
    assert!(!entry.log[0].text.contains("all good"));
    assert!(entry.ended_at.is_none());
}

#[test]
fn a_limit_wait_and_a_failure_are_recorded() {
    let mut rig = rig();
    rig.engine
        .hosted
        .insert("s".into(), Hosted::new(false, "w".into(), PathBuf::new()));
    let mut key = "s".to_owned();
    rig.engine.on_event(
        &mut key,
        Event::Waiting {
            until: 1_800_000_000,
        },
    );
    assert_eq!(rig.engine.hosted["s"].limit_until, Some(1_800_000_000));
    rig.engine.on_event(
        &mut key,
        Event::Started {
            session: "s".into(),
        },
    );
    assert_eq!(
        rig.engine.hosted["s"].limit_until, None,
        "the wish came back from its wait"
    );
    rig.engine
        .on_event(&mut key, Event::Failed(Failure::new("io", "pipe closed")));
    assert!(rig.engine.hosted["s"].ended_at.is_some());
    assert_eq!(
        rig.failures(),
        vec![(
            Action::Session,
            Some("s".to_owned()),
            "pipe closed".to_owned()
        )]
    );
}

#[test]
fn commands_for_a_run_this_app_does_not_hold_report_an_error() {
    let mut rig = rig();
    rig.engine.handle(Command::Interject {
        session: "gone".into(),
        text: "hello".into(),
    });
    rig.engine.handle(Command::Stop("gone".into()));
    let actions: Vec<Action> = rig.failures().into_iter().map(|f| f.0).collect();
    assert_eq!(actions, [Action::Interject, Action::Stop]);
}

#[test]
fn resume_failures_reach_the_screen() {
    let mut rig = rig();
    rig.engine.handle(Command::Resume {
        session: "missing".into(),
        note: Some("go".into()),
    });
    let failures = rig.failures();
    assert_eq!(failures[0].0, Action::Resume);
    assert!(failures[0].2.contains("missing"), "{}", failures[0].2);
    assert!(
        rig.engine.hosted.is_empty(),
        "no goal was reopened, so nothing is held"
    );
}

/// The control bar logs a message, or a resume reply, before the engine answers; one the engine
/// refuses leaves the screen's log at the next publish, though every run composed again reads as
/// it did, so none is sent as changed (review of AM-2026-12-02-258 (2)).
#[test]
fn a_refused_message_leaves_the_screens_log() {
    let refused = [
        Command::Interject { session: "s".into(), text: "hello".into() },
        Command::Resume { session: "s".into(), note: Some("hello".into()) },
    ];
    for command in refused {
        let mut rig = rig();
        rig.engine.hosted.insert("s".into(), Hosted::new(false, "w".into(), PathBuf::from("proj")));
        rig.engine.publish();
        let mut state = state_with(vec![]);
        apply(&mut state, rig.updates());
        let log = |state: &AppState| state.runs.iter().find(|run| run.session.as_ref() == "s").map(|run| run.log.clone());
        let before = log(&state).expect("the run is shown");
        let you = LogLine { time: "10:00".into(), source: "You".into(), text: "hello".into(), level: LogLevel::Info };
        state.runs.iter_mut().find(|run| run.session.as_ref() == "s").unwrap().log.push(you);
        rig.engine.handle(command);
        rig.engine.publish();
        apply(&mut state, rig.updates());
        assert_eq!(log(&state), Some(before), "the refused message stayed in the screen's log");
    }
}
