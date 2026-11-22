use super::*;
use std::sync::atomic::AtomicUsize;

#[derive(Default)]
struct BoardFake {
    luna: AtomicUsize,
    haiku: AtomicUsize,
    active: AtomicUsize,
    maximum: AtomicUsize,
    fail_luna: bool,
    fail_haiku: bool,
    unknown_usage: bool,
    delay: bool,
}
impl BoardFake {
    fn call(&self, luna: bool) -> Res<(String, crate::board::TokenUse)> {
        let count = if luna { &self.luna } else { &self.haiku };
        count.fetch_add(1, Ordering::SeqCst);
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.maximum.fetch_max(active, Ordering::SeqCst);
        if self.delay {
            std::thread::sleep(Duration::from_millis(40));
        }
        self.active.fetch_sub(1, Ordering::SeqCst);
        if (luna && self.fail_luna) || (!luna && self.fail_haiku) {
            return Err(Failure::new("fake", "model failed"));
        }
        Ok((
            "RECENT: finished work\nNEXT: unknown".into(),
            crate::board::TokenUse {
                input: (!self.unknown_usage).then_some(12),
                output: (!self.unknown_usage).then_some(3),
            },
        ))
    }
}
impl crate::board::Model for BoardFake {
    fn luna(&self, _: &str, _: Instant, _: &AtomicBool) -> Res<(String, crate::board::TokenUse)> {
        self.call(true)
    }
    fn haiku(&self, _: &str, _: Instant, _: &AtomicBool) -> Res<(String, crate::board::TokenUse)> {
        self.call(false)
    }
}
fn board_run(id: &str) -> Run {
    early_run(id, &Hosted::new(false, "wish".into(), PathBuf::new()))
}
fn board_event(run: &mut Run, text: &str) {
    run.log.push(LogLine {
        time: "now".into(),
        source: "test".into(),
        text: text.to_owned().into(),
        level: LogLevel::Info,
    });
}
fn board_reply(rig: &Rig) -> Command {
    rig._receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("board reply")
}
fn board_start(
    rig: &mut Rig,
    fake: Arc<BoardFake>,
    runs: Vec<Run>,
    choice: crate::board::Choice,
    now: Instant,
) {
    rig.engine.board_model = Some(fake);
    rig.engine.sent = Some(runs);
    rig.engine.set_board(choice, crate::board::Lang::En, now);
}
fn board_finish(rig: &mut Rig, now: Instant) {
    match board_reply(rig) {
        Command::BoardDone {
            session,
            revision,
            result,
            real_call,
        } => rig
            .engine
            .board_done(session, revision, result, real_call, now),
        _ => panic!("unexpected reply"),
    }
}

struct BlockingBoard {
    started: mpsc::Sender<()>,
}
impl crate::board::Model for BlockingBoard {
    fn luna(
        &self,
        _: &str,
        _: Instant,
        cancel: &AtomicBool,
    ) -> Res<(String, crate::board::TokenUse)> {
        self.started.send(()).unwrap();
        while !cancel.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        Err(Failure::new("cancelled", "cancelled"))
    }
    fn haiku(&self, _: &str, _: Instant, _: &AtomicBool) -> Res<(String, crate::board::TokenUse)> {
        panic!("unexpected fallback")
    }
}
fn start_blocking_board(rig: &mut Rig) -> Arc<AtomicBool> {
    let (started, wait) = mpsc::channel();
    rig.engine.board_model = Some(Arc::new(BlockingBoard { started }));
    rig.engine.sent = Some(vec![board_run("a")]);
    rig.engine.set_board(
        crate::board::Choice::Luna,
        crate::board::Lang::En,
        Instant::now(),
    );
    wait.recv_timeout(Duration::from_secs(5))
        .expect("board model did not start");
    rig.engine.board_cancel.clone()
}

#[test]
fn board_off_cancels_in_flight_and_replaces_flag() {
    let mut rig = rig();
    let flag = start_blocking_board(&mut rig);
    rig.engine.set_board(
        crate::board::Choice::Off,
        crate::board::Lang::En,
        Instant::now(),
    );
    assert!(flag.load(Ordering::Acquire));
    assert!(!Arc::ptr_eq(&flag, &rig.engine.board_cancel));
    assert!(!rig.engine.board_cancel.load(Ordering::Acquire));
    assert_eq!(rig.engine.board_entries["a"].status, BoardStatus::Off);
    let reply = board_reply(&rig);
    rig.engine.handle(reply);
    assert_eq!(rig.engine.board_entries["a"].status, BoardStatus::Off);
}

#[test]
fn shutdown_cancels_board_before_closing_codex() {
    let mut rig = rig();
    let flag = start_blocking_board(&mut rig);
    let checked = Arc::new(AtomicBool::new(false));
    let (observed_flag, observed_check) = (flag.clone(), checked.clone());
    *rig.engine.codex.on_close.lock().unwrap() = Some(Box::new(move || {
        assert!(
            observed_flag.load(Ordering::Acquire),
            "closed before cancellation"
        );
        observed_check.store(true, Ordering::Release);
    }));
    rig.engine.shutdown();
    assert!(checked.load(Ordering::Acquire));
    assert!(rig.engine.codex.server().is_err());
    board_reply(&rig);
}

#[test]
fn board_worker_failure_does_not_leave_a_flight() {
    struct Panics;
    impl crate::board::Model for Panics {
        fn luna(
            &self,
            _: &str,
            _: Instant,
            _: &AtomicBool,
        ) -> Res<(String, crate::board::TokenUse)> {
            panic!("model panic")
        }
        fn haiku(
            &self,
            _: &str,
            _: Instant,
            _: &AtomicBool,
        ) -> Res<(String, crate::board::TokenUse)> {
            panic!("model panic")
        }
    }
    let mut rig = rig();
    rig.engine.board_model = Some(Arc::new(Panics));
    rig.engine.sent = Some(vec![board_run("a")]);
    let now = Instant::now();
    rig.engine
        .set_board(crate::board::Choice::Luna, crate::board::Lang::En, now);
    board_finish(&mut rig, now);
    assert!(!rig.engine.board_flights.contains_key("a"));
    assert!(matches!(
        rig.engine.board_entries["a"].status,
        BoardStatus::Failed(_)
    ));

    let (sender, receiver) = mpsc::channel();
    drop(receiver);
    rig.engine.board_worker = Some(sender);
    rig.engine.sent = Some(vec![board_run("b")]);
    rig.engine.observe_board(now);
    assert!(!rig.engine.board_flights.contains_key("b"));
    assert!(matches!(
        rig.engine.board_entries["b"].status,
        BoardStatus::Failed(_)
    ));
}

#[test]
fn board_missing_run_is_forgotten_and_can_be_scheduled_again() {
    let mut rig = rig();
    let now = Instant::now();
    rig.engine.board_choice = crate::board::Choice::Luna;
    rig.engine.board_scheduler.observe("a", 1, now);
    rig.engine.board_due(now);
    rig.engine.board_scheduler.observe("a", 1, now);
    assert_eq!(
        rig.engine.board_scheduler.due(now),
        vec![("a".to_string(), 1)]
    );
}

#[test]
fn cancelled_and_stale_board_results_restore_old_text() {
    for kind in ["cancelled", "off", "stale"] {
        let mut rig = rig();
        let old = BoardText {
            recent: "old".into(),
            next: None,
            written_unix: 1,
        };
        rig.engine.board_entries.insert(
            "a".into(),
            BoardEntry {
                text: Some(old.clone()),
                status: BoardStatus::Idle,
            },
        );
        let now = Instant::now();
        board_start(
            &mut rig,
            Arc::new(BoardFake::default()),
            vec![board_run("a")],
            crate::board::Choice::Luna,
            now,
        );
        let reply = board_reply(&rig);
        let revision = rig.engine.board_flights["a"];
        rig.updates();
        if kind == "stale" {
            board_event(&mut rig.engine.sent.as_mut().unwrap()[0], "new event");
            rig.engine.observe_board(now);
            rig.engine.handle(reply);
        } else {
            rig.engine.board_done(
                "a".into(),
                revision,
                Err(Failure::new(kind, "cancelled")),
                false,
                now,
            );
        }
        let updates = rig.updates();
        assert!(updates.iter().any(|u| matches!(u, Update::Board { entry, .. } if entry.status == BoardStatus::Idle && entry.text == Some(old.clone()))), "{kind}");
    }
}

#[test]
fn wake_chooses_the_earlier_deadline() {
    let now = Instant::now();
    let poll = now + Duration::from_secs(10);
    assert_eq!(
        next_wake(now, poll, Some(now + Duration::from_secs(3))),
        Duration::from_secs(3)
    );
    assert_eq!(
        next_wake(now, poll, Some(now + Duration::from_secs(30))),
        Duration::from_secs(10)
    );
    assert_eq!(next_wake(now, poll, None), Duration::from_secs(10));
}

#[test]
fn board_settings_only_send_on_first_or_changed_value() {
    use crate::board::{Choice, Lang};
    let mut prior = None;
    assert!(board_settings_changed(&mut prior, (Choice::Luna, Lang::En)));
    assert!(!board_settings_changed(
        &mut prior,
        (Choice::Luna, Lang::En)
    ));
    assert!(board_settings_changed(
        &mut prior,
        (Choice::Haiku, Lang::En)
    ));
    assert!(board_settings_changed(
        &mut prior,
        (Choice::Haiku, Lang::ZhTw)
    ));
}

#[test]
fn board_revision_and_engine_gap_require_new_events() {
    let mut rig = rig();
    let fake = Arc::new(BoardFake::default());
    let now = Instant::now();
    board_start(
        &mut rig,
        fake.clone(),
        vec![board_run("a")],
        crate::board::Choice::Luna,
        now,
    );
    board_finish(&mut rig, now);
    rig.updates();
    rig.engine.observe_board(now + Duration::from_secs(119));
    assert!(rig._receiver.try_recv().is_err());
    board_event(&mut rig.engine.sent.as_mut().unwrap()[0], "new");
    rig.engine.observe_board(now + Duration::from_secs(119));
    assert!(rig._receiver.try_recv().is_err());
    assert!(rig.updates().is_empty());
    rig.engine.board_due(now + Duration::from_secs(120));
    board_finish(&mut rig, now + Duration::from_secs(120));
    assert_eq!(fake.luna.load(Ordering::SeqCst), 2);
    rig.updates();
    rig.engine.observe_board(now + Duration::from_secs(500));
    assert!(rig._receiver.try_recv().is_err());
    assert!(rig.updates().is_empty());
}

#[test]
fn board_cache_hit_sends_entry_without_spend() {
    let mut rig = rig();
    let fake = Arc::new(BoardFake::default());
    let now = Instant::now();
    board_start(
        &mut rig,
        fake.clone(),
        vec![board_run("a")],
        crate::board::Choice::Luna,
        now,
    );
    board_finish(&mut rig, now);
    assert!(rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::BoardSpent(_))));
    // Session is intentionally excluded from the input cache key.
    rig.engine.sent = Some(vec![board_run("b")]);
    rig.engine.observe_board(now);
    board_finish(&mut rig, now);
    let updates = rig.updates();
    assert!(updates.iter().any(|u| matches!(u, Update::Board { session, entry } if session == "b" && entry.status == BoardStatus::Idle)));
    assert!(!updates.iter().any(|u| matches!(u, Update::BoardSpent(_))));
    assert_eq!(fake.luna.load(Ordering::SeqCst), 1);
}

#[test]
fn board_off_never_builds_and_reenable_is_immediate() {
    let mut rig = rig();
    let now = Instant::now();
    rig.engine.sent = Some(vec![board_run("a")]);
    rig.engine.observe_board(now);
    assert!(rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::Board { entry, .. } if entry.status == BoardStatus::Off)));
    assert!(rig.engine.board_worker.is_none());
    assert!(!rig.engine.codex.created());
    let fake = Arc::new(BoardFake::default());
    rig.engine.board_model = Some(fake.clone());
    rig.engine
        .set_board(crate::board::Choice::Haiku, crate::board::Lang::En, now);
    board_finish(&mut rig, now);
    assert_eq!(fake.luna.load(Ordering::SeqCst), 0);
    assert_eq!(fake.haiku.load(Ordering::SeqCst), 1);
    rig.engine
        .set_board(crate::board::Choice::Off, crate::board::Lang::En, now);
    assert!(rig.updates().iter().any(|u| matches!(u, Update::Board { entry, .. } if entry.status == BoardStatus::Off && entry.text.is_some())));
    assert!(!rig.engine.codex.created());
}

#[test]
fn board_fallback_and_missing_usage_are_reported_once() {
    let mut rig = rig();
    let fake = Arc::new(BoardFake {
        fail_luna: true,
        unknown_usage: true,
        ..Default::default()
    });
    let now = Instant::now();
    board_start(
        &mut rig,
        fake.clone(),
        vec![board_run("a")],
        crate::board::Choice::Luna,
        now,
    );
    match board_reply(&rig) {
        Command::BoardDone {
            session,
            revision,
            result,
            real_call,
        } => {
            let summary = result.as_ref().unwrap();
            assert_eq!(summary.provider, crate::board::Provider::Haiku);
            assert_eq!(summary.tokens, crate::board::TokenUse::default());
            rig.engine
                .board_done(session, revision, result, real_call, now);
        }
        _ => panic!("unexpected reply"),
    }
    assert_eq!(fake.luna.load(Ordering::SeqCst), 1);
    assert_eq!(fake.haiku.load(Ordering::SeqCst), 1);
    let mut state = state_with(vec![]);
    let spent = apply(&mut state, rig.updates());
    assert_eq!(spent, vec![crate::board::TokenUse::default()]);
    assert_eq!(state.board["a"].text.as_ref().unwrap().next, None);
}

#[test]
fn board_failure_keeps_old_text_without_spend() {
    let mut rig = rig();
    let fake = Arc::new(BoardFake {
        fail_luna: true,
        fail_haiku: true,
        ..Default::default()
    });
    let old = BoardText {
        recent: "old".into(),
        next: None,
        written_unix: 1,
    };
    rig.engine.board_entries.insert(
        "a".into(),
        BoardEntry {
            text: Some(old.clone()),
            status: BoardStatus::Idle,
        },
    );
    let now = Instant::now();
    board_start(
        &mut rig,
        fake,
        vec![board_run("a")],
        crate::board::Choice::Luna,
        now,
    );
    board_finish(&mut rig, now);
    let mut state = state_with(vec![]);
    assert!(apply(&mut state, rig.updates()).is_empty());
    assert_eq!(state.board["a"].text, Some(old));
    assert_eq!(
        state.board["a"].status,
        BoardStatus::Failed("model failed".into())
    );
}

#[test]
fn board_stale_and_done_replies_are_dropped() {
    let mut rig = rig();
    let fake = Arc::new(BoardFake::default());
    let now = Instant::now();
    board_start(
        &mut rig,
        fake,
        vec![board_run("a")],
        crate::board::Choice::Luna,
        now,
    );
    let reply = board_reply(&rig);
    rig.updates();
    board_event(&mut rig.engine.sent.as_mut().unwrap()[0], "changed");
    rig.engine.observe_board(now);
    match reply {
        Command::BoardDone {
            session,
            revision,
            result,
            real_call,
        } => rig
            .engine
            .board_done(session, revision, result, real_call, now),
        _ => panic!("unexpected reply"),
    }
    assert!(rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::Board { entry, .. } if entry.status == BoardStatus::Idle)));
    rig.engine.board_due(now + Duration::from_secs(120));
    let reply = board_reply(&rig);
    rig.updates();
    rig.engine.sent.as_mut().unwrap()[0].status = RunStatus::Done;
    rig.engine.observe_board(now + Duration::from_secs(120));
    rig.engine.handle(reply);
    assert!(rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::Board { entry, .. } if entry.status == BoardStatus::Idle)));
    assert!(rig.engine.board_known.is_empty());
}

#[test]
fn board_jobs_are_serial_and_cancelled_old_reply_cannot_consume_new_flight() {
    let mut rig = rig();
    let fake = Arc::new(BoardFake {
        delay: true,
        ..Default::default()
    });
    let now = Instant::now();
    let mut b = board_run("b");
    board_event(&mut b, "different");
    board_start(
        &mut rig,
        fake.clone(),
        vec![board_run("a"), b],
        crate::board::Choice::Luna,
        now,
    );
    let first = board_reply(&rig);
    let second = board_reply(&rig);
    rig.engine.handle(first);
    rig.engine.handle(second);
    assert_eq!(fake.maximum.load(Ordering::SeqCst), 1);
    assert_eq!(fake.luna.load(Ordering::SeqCst), 2);
    rig.engine.sent = Some(vec![board_run("a")]);
    rig.engine
        .set_board(crate::board::Choice::Off, crate::board::Lang::En, now);
    rig.engine
        .set_board(crate::board::Choice::Luna, crate::board::Lang::En, now);
    let new_revision = rig.engine.board_flights["a"];
    rig.engine.board_done(
        "a".into(),
        new_revision.wrapping_sub(1),
        Err(Failure::new("cancelled", "old")),
        false,
        now,
    );
    assert_eq!(rig.engine.board_flights.get("a"), Some(&new_revision));
    assert_eq!(rig.engine.board_entries["a"].status, BoardStatus::Writing);
    board_finish(&mut rig, now);
    assert_eq!(rig.engine.board_entries["a"].status, BoardStatus::Idle);
}

#[test]
fn board_revision_tracks_facts_but_not_time_or_cost() {
    let mut run = board_run("a");
    let original = board_revision(&run, 0, 0);
    run.elapsed = Some("1 h".into());
    run.usage.total_usd = Some(42.0);
    assert_eq!(original, board_revision(&run, 0, 0));
    run.status = RunStatus::Blocked;
    assert_ne!(original, board_revision(&run, 0, 0));
    let changed = board_revision(&run, 0, 0);
    board_event(&mut run, "progress");
    assert_ne!(changed, board_revision(&run, 0, 0));
}

#[test]
fn board_reappearing_session_does_not_accept_its_old_reply() {
    let mut rig = rig();
    let fake = Arc::new(BoardFake {
        delay: true,
        ..Default::default()
    });
    let now = Instant::now();
    board_start(
        &mut rig,
        fake,
        vec![board_run("a")],
        crate::board::Choice::Luna,
        now,
    );
    let old_revision = rig.engine.board_flights["a"];
    rig.engine.sent = Some(vec![]);
    rig.engine.observe_board(now);
    rig.engine.sent = Some(vec![board_run("a")]);
    rig.engine.observe_board(now);
    let new_revision = rig.engine.board_flights["a"];
    assert_ne!(old_revision, new_revision);
    let old_reply = board_reply(&rig);
    rig.engine.handle(old_reply);
    assert_eq!(rig.engine.board_flights.get("a"), Some(&new_revision));
    board_finish(&mut rig, now);
    assert_eq!(rig.engine.board_entries["a"].status, BoardStatus::Idle);
}

#[test]
fn board_setting_changes_alone_do_not_start_another_job() {
    let mut rig = rig();
    let fake = Arc::new(BoardFake::default());
    let now = Instant::now();
    board_start(
        &mut rig,
        fake.clone(),
        vec![board_run("a")],
        crate::board::Choice::Luna,
        now,
    );
    board_finish(&mut rig, now);
    rig.updates();
    rig.engine.set_board(
        crate::board::Choice::Haiku,
        crate::board::Lang::ZhTw,
        now + Duration::from_secs(200),
    );
    rig.engine.observe_board(now + Duration::from_secs(200));
    assert!(rig._receiver.try_recv().is_err());
    assert!(rig.updates().is_empty());
    board_event(&mut rig.engine.sent.as_mut().unwrap()[0], "new");
    rig.engine.observe_board(now + Duration::from_secs(200));
    board_finish(&mut rig, now + Duration::from_secs(200));
    assert_eq!(fake.luna.load(Ordering::SeqCst), 1);
    assert_eq!(fake.haiku.load(Ordering::SeqCst), 1);
}

#[test]
fn board_old_reply_after_off_does_not_finish_new_flight() {
    let mut rig = rig();
    let fake = Arc::new(BoardFake {
        delay: true,
        ..Default::default()
    });
    let now = Instant::now();
    board_start(
        &mut rig,
        fake,
        vec![board_run("a")],
        crate::board::Choice::Luna,
        now,
    );
    rig.engine
        .set_board(crate::board::Choice::Off, crate::board::Lang::En, now);
    rig.engine
        .set_board(crate::board::Choice::Luna, crate::board::Lang::En, now);
    let revision = rig.engine.board_flights["a"];
    let old_reply = board_reply(&rig);
    rig.engine.handle(old_reply);
    assert_eq!(rig.engine.board_flights.get("a"), Some(&revision));
    board_finish(&mut rig, now);
    assert_eq!(rig.engine.board_entries["a"].status, BoardStatus::Idle);
}

#[test]
fn board_settings_mapping_covers_choices_and_languages() {
    use crate::desktop::{i18n::Lang, settings::BoardChoice};
    assert_eq!(
        map_board_settings(BoardChoice::Luna, Lang::ZhTw),
        (crate::board::Choice::Luna, crate::board::Lang::ZhTw)
    );
    assert_eq!(
        map_board_settings(BoardChoice::Haiku, Lang::En),
        (crate::board::Choice::Haiku, crate::board::Lang::En)
    );
    assert_eq!(
        map_board_settings(BoardChoice::Off, Lang::En),
        (crate::board::Choice::Off, crate::board::Lang::En)
    );
}
