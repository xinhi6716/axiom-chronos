use super::*;
use crate::desktop::ux::real::wiring::live::quota::RateSource;

fn quota_window(
    kind: crate::usage::quota::WindowKind,
    used: f32,
    at: i64,
) -> crate::usage::quota::Window {
    crate::usage::quota::Window {
        kind,
        used,
        resets_at: None,
        observed_at: at,
        status: None,
    }
}

fn event_quota(used: f32, at: i64) -> ProviderQuota {
    ProviderQuota {
        present: [false; 2],
        observed_at: None,
        five_hour: Some(quota_window(
            crate::usage::quota::WindowKind::FiveHour,
            used,
            at,
        )),
        weekly: None,
    }
}

#[test]
fn claude_event_deduplicates_and_rejects_older_windows() {
    let mut rig = rig();
    let mut key = "s".to_owned();
    rig.engine.hosted.insert(
        key.clone(),
        Hosted::new(false, String::new(), PathBuf::new()),
    );
    rig.engine
        .on_event(&mut key, Event::RateLimit(event_quota(0.4, 20)));
    rig.engine
        .on_event(&mut key, Event::RateLimit(event_quota(0.4, 20)));
    rig.engine
        .on_event(&mut key, Event::RateLimit(event_quota(0.9, 19)));
    let updates = rig.updates();
    let quotas: Vec<_> = updates
        .iter()
        .filter_map(|u| match u {
            Update::Quota(q) => Some(q),
            _ => None,
        })
        .collect();
    assert_eq!(quotas.len(), 1);
    assert_eq!(quotas[0].claude.five_hour.as_ref().unwrap().used, 0.4);
    let mut state = state_with(vec![]);
    apply(&mut state, updates);
    assert_eq!(state.quota.claude.five_hour.unwrap().used, 0.4);
    assert!(state.feeds.quota.loaded && state.feeds.quota.error.is_none());
}

#[test]
fn snapshot_and_live_claude_quotas_both_reach_ui() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    goal_file(
        &home,
        "s1",
        json!({"wish":"x", "status":"done", "amendments":[]}),
    );
    let line = json!({"type":"rate_limit_event", "rate_limit_info":{"unifiedWindows":{"seven_day":{"utilization":0.2,"resetsAt":1,"status":"allowed"}}}});
    write(
        &home.join("logs/20261110-120000-wish-1.jsonl"),
        &format!(
            "{}\n{}\n{}\n",
            json!({"type":"system","subtype":"init","session_id":"s1"}),
            json!({"type":"user","timestamp":"2026-11-10T13:17:08Z"}),
            line
        ),
    );
    rig.engine.poller.follow("s1");
    rig.engine.tick();
    assert!(rig.updates().iter().any(
        |u| matches!(u, Update::Quota(q) if q.claude.weekly.as_ref().is_some_and(|w| w.used == 0.2))
    ));
    let mut key = "s1".to_string();
    rig.engine.hosted.insert(
        key.clone(),
        Hosted::new(false, String::new(), PathBuf::new()),
    );
    rig.engine
        .on_event(&mut key, Event::RateLimit(event_quota(0.7, 1_800_000_000)));
    assert!(rig.updates().iter().any(|u| matches!(u, Update::Quota(q) if q.claude.five_hour.as_ref().is_some_and(|w| w.used == 0.7) && q.claude.weekly.is_some())));
}

struct FakeRateSource {
    generation: std::sync::atomic::AtomicU64,
    reads: std::sync::atomic::AtomicUsize,
    answers: Mutex<std::collections::VecDeque<Res<Value>>>,
    events: Mutex<Option<mpsc::Receiver<Value>>>,
}
impl RateSource for FakeRateSource {
    fn read(&self) -> Res<Value> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(json!({})))
    }
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }
    fn events(&self) -> Res<mpsc::Receiver<Value>> {
        Ok(self.events.lock().unwrap().take().unwrap())
    }
}
fn fake_source(
    rig: &mut Rig,
    answers: Vec<Res<Value>>,
) -> (Arc<FakeRateSource>, mpsc::Sender<Value>) {
    let (tx, rx) = mpsc::channel();
    let source = Arc::new(FakeRateSource {
        generation: std::sync::atomic::AtomicU64::new(1),
        reads: std::sync::atomic::AtomicUsize::new(0),
        answers: Mutex::new(answers.into()),
        events: Mutex::new(Some(rx)),
    });
    rig.engine.rate_source = source.clone();
    (source, tx)
}
fn receive_quota_command(rig: &mut Rig) {
    let command = rig
        ._receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("quota helper did not answer");
    rig.engine.handle(command);
}

#[test]
fn reported_live_sessions_and_open_agents_are_counted_without_completed_or_missing_models() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    goal_file(
        home,
        "s1",
        json!({"wish":"x","status":"active","amendments":[]}),
    );
    let path = home.join("logs/20261110-120000-wish-1.jsonl");
    let events = [
        json!({"type":"system","subtype":"init","session_id":"s1","model":"claude-opus-5"}),
        json!({"type":"assistant","message":{"model":"claude-opus-5","content":[{"type":"tool_use","id":"tool-a","name":"Agent","input":{}}]}}),
        json!({"type":"assistant","agent_id":"agent-a","parent_tool_use_id":"tool-a","message":{"model":"claude-sonnet-5-5","content":[]}}),
    ];
    write(
        &path,
        &events
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    );
    let mut poller = Poller::new(home);
    let snapshot = poller.poll();
    let mut run = crate::desktop::demo::sample_run();
    run.session = "s1".into();
    run.status = RunStatus::Active;
    let counts = snapshot_models(&snapshot, &[run.clone()]);
    assert_eq!(
        counts
            .iter()
            .map(|m| (m.model.as_str(), m.count))
            .collect::<Vec<_>>(),
        vec![("claude-opus-5", 1), ("claude-sonnet-5-5", 1)]
    );
    run.status = RunStatus::Interrupted;
    assert!(snapshot_models(&snapshot, &[run.clone()]).is_empty());
    run.status = RunStatus::Active;
    let end = json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool-a","content":"done"}]}});
    write(
        &path,
        &format!(
            "{}\n{end}\n",
            events
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        ),
    );
    let snapshot = poller.poll();
    assert_eq!(snapshot_models(&snapshot, &[run.clone()]).len(), 1);
    write(
        &path,
        &format!(
            "{}\n{}\n",
            events[0],
            json!({"type":"result","is_error":false})
        ),
    );
    assert!(snapshot_models(&poller.poll(), &[run]).is_empty());
}

#[test]
fn live_counts_publish_only_when_observations_change() {
    let mut rig = rig();
    let member = crate::council::running::Member::start(&rig.engine.home, "argon").unwrap();
    rig.engine.publish();
    assert!(rig.updates().iter().any(|u|matches!(u,Update::LiveModels(m) if m.len()==1 && m[0].provider==ModelProvider::Gemini && m[0].count==1)));
    rig.engine.publish();
    assert!(!rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::LiveModels(_))));
    drop(member);
    rig.engine.publish();
    assert!(rig
        .updates()
        .iter()
        .any(|u| matches!(u,Update::LiveModels(m) if m.is_empty())));
    rig.engine.publish();
    assert!(!rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::LiveModels(_))));
}

#[test]
fn slots_refresh_only_when_the_existing_quota_read_is_due() {
    let mut rig = rig();
    let (_source, _events) = fake_source(
        &mut rig,
        vec![
            Err(Failure::new("test", "offline")),
            Err(Failure::new("test", "offline")),
            Err(Failure::new("test", "offline")),
        ],
    );
    let folder = rig.engine.home.join("codex-slots");
    fs::create_dir_all(&folder).unwrap();
    let f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(folder.join("0.lock"))
        .unwrap();
    f.lock().unwrap();
    rig.engine.schedule_quota(false);
    assert!(!rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::CodexSlots(_))));
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    let mut state = state_with(vec![]);
    apply(&mut state, rig.updates());
    assert_eq!(state.codex_slots, Some(1));
    drop(f);
    rig.engine.schedule_quota(false);
    assert!(!rig
        .updates()
        .iter()
        .any(|u| matches!(u, Update::CodexSlots(_))));
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    apply(&mut state, rig.updates());
    assert_eq!(state.codex_slots, Some(0));
    fs::remove_file(folder.join("0.lock")).unwrap();
    fs::remove_dir(&folder).unwrap();
    fs::write(&folder, "file").unwrap();
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    apply(&mut state, rig.updates());
    assert_eq!(state.codex_slots, None);
    rig.engine.shutdown();
}

#[test]
fn claude_merge_does_not_clear_codex_error_or_dedupe() {
    let mut rig = rig();
    let mut state = state_with(vec![]);
    let failed = || Err(Failure::new("bad", "read failed"));
    let (_source, _events) = fake_source(&mut rig, vec![failed(), failed()]);
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    apply(&mut state, rig.updates());
    rig.engine
        .merge_quota(Provider::Claude, event_quota(0.4, 20));
    apply(&mut state, rig.updates());
    assert!(state.feeds.quota.loaded);
    assert_eq!(
        state.feeds.quota.error.as_ref().unwrap().0.as_ref(),
        "read failed"
    );
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    assert!(!rig.updates().iter().any(|u| matches!(
        u,
        Update::Feed {
            kind: FeedKind::Quota,
            ..
        }
    )));
    rig.engine.shutdown();
}

#[test]
fn missing_codex_is_a_feed_error_not_an_action_failure() {
    let mut rig = rig();
    let missing = crate::base::resolve_command(
        "AXIOM_TEST_MISSING_CODEX_CMD_7F19",
        "axiom-test-missing-codex-7f19",
    );
    assert!(missing.is_err());
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(missing);
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    let updates = rig.updates();
    assert!(updates.iter().any(|u| matches!(u, Update::Feed { kind: FeedKind::Quota, error: Some(e) } if e.contains("axiom-test-missing-codex-7f19"))));
    assert!(!updates.iter().any(|u| matches!(u, Update::Failed { .. })));
    rig.engine.shutdown();
    assert!(rig.engine.codex.server().is_err());
}

#[test]
fn events_ignore_login_notifications() {
    let mut rig = rig();
    let (_source, events) = fake_source(&mut rig, vec![]);
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    events.send(json!({"method":"account/login/completed", "params":{"rateLimits":{"primary":{"usedPercent":90}}}})).unwrap();
    events
        .send(json!({"method":"account/rateLimits/updated", "params":{}}))
        .unwrap();
    assert!(
        matches!(rig._receiver.recv_timeout(Duration::from_secs(5)).unwrap(), Command::CodexUpdate { params, .. } if params == json!({}))
    );
    assert!(rig._receiver.try_recv().is_err());
    rig.engine.shutdown();
}

#[test]
fn tick_with_active_run_starts_one_quota_read() {
    let mut rig = rig();
    let (source, _events) = fake_source(&mut rig, vec![]);
    rig.engine.hosted.insert(
        "active".into(),
        Hosted::new(false, "wish".into(), PathBuf::new()),
    );
    rig.engine.tick();
    assert!(rig
        .engine
        .sent
        .as_ref()
        .unwrap()
        .iter()
        .any(|r| r.status == RunStatus::Active));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let cmd = rig
            ._receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("quota read");
        if matches!(cmd, Command::CodexRead { .. }) {
            rig.engine.handle(cmd);
            break;
        }
        rig.engine.handle(cmd);
    }
    rig.engine.schedule_quota(false);
    assert_eq!(source.reads.load(Ordering::SeqCst), 1);
    assert!(!rig.engine.quota_busy);
    rig.engine.shutdown();
}

#[test]
fn reload_commands_invalidate_or_trigger_expected_work() {
    diagnostic_probe(
        concat!(
            module_path!(),
            "::reload_commands_invalidate_or_trigger_expected_work"
        ),
        |_| reload_commands_probe(),
    );
}

fn reload_commands_probe() {
    let mut rig = rig();
    rig.engine.ledgers.insert(
        "a".into(),
        LedgerEntry {
            ledger: None,
            activity: None,
            at: Instant::now(),
        },
    );
    assert!(!rig.engine.handle(Command::Reload(FeedKind::Usage)));
    assert!(rig.engine.ledgers.is_empty());
    assert!(!rig.engine.handle(Command::Reload(FeedKind::Checks)));
    assert!(matches!(
        rig._receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("checks completion"),
        Command::Checks(_)
    ));
    assert!(rig.engine.handle(Command::Reload(FeedKind::Runs)));
    let (_source, _events) = fake_source(&mut rig, vec![]);
    assert!(rig.engine.handle(Command::Reload(FeedKind::Quota)));
    receive_quota_command(&mut rig);
    rig.engine.shutdown();
}

#[test]
fn backend_sends_reload_and_restore_memory_commands() {
    let (commands, receiver) = mpsc::channel();
    let (_done, finished) = mpsc::channel();
    let backend = LiveBackend {
        commands,
        background: Arc::new(crate::desktop::ux::seams::FakeBackground::new(true)),
        finished: Mutex::new(finished),
    };
    let prior = MemoryPrior {
        body: "body".into(),
        summary: "summary".into(),
        corrected: Some(1.0),
        confirmed: 2.0,
    };
    backend.reload(FeedKind::Usage).unwrap();
    backend.restore_memory(42, &prior).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Command::Reload(FeedKind::Usage)
    ));
    assert!(
        matches!(receiver.try_recv().unwrap(), Command::RestoreMemory { id: 42, prior: p } if p.body == prior.body && p.summary == prior.summary && p.corrected == prior.corrected && p.confirmed == prior.confirmed)
    );
}

#[test]
fn generation_change_causes_exactly_one_extra_read() {
    let mut rig = rig();
    let (source, _events) = fake_source(&mut rig, vec![]);
    let mut run = sample("active", &[]);
    run.status = RunStatus::Active;
    rig.engine.sent = Some(vec![run]);
    rig.engine.schedule_quota(false);
    receive_quota_command(&mut rig);
    assert_eq!(source.reads.load(Ordering::SeqCst), 1);
    rig.engine.schedule_quota(false);
    assert!(!rig.engine.quota_busy);
    source.generation.store(2, Ordering::SeqCst);
    rig.engine.schedule_quota(false);
    receive_quota_command(&mut rig);
    rig.engine.schedule_quota(false);
    assert!(!rig.engine.quota_busy);
    assert_eq!(source.reads.load(Ordering::SeqCst), 2);
    rig.engine.shutdown();
}

#[test]
fn reload_during_read_runs_one_more_read_without_overlap() {
    let mut rig = rig();
    let (source, _events) = fake_source(&mut rig, vec![]);
    rig.engine.schedule_quota(true);
    assert!(rig.engine.quota_busy);
    rig.engine.handle(Command::Reload(FeedKind::Quota));
    rig.engine.handle(Command::Reload(FeedKind::Quota));
    assert!(rig.engine.quota_reload_pending);
    receive_quota_command(&mut rig);
    assert!(rig.engine.quota_busy);
    receive_quota_command(&mut rig);
    assert!(!rig.engine.quota_busy);
    assert_eq!(source.reads.load(Ordering::SeqCst), 2);
    rig.engine.shutdown();
    assert!(rig.engine.quota_stop.load(Ordering::Acquire));
}

#[test]
fn failed_read_preserves_windows_and_next_success_clears_feed_error() {
    let mut rig = rig();
    let good = json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":30}}});
    let (_source, _events) = fake_source(
        &mut rig,
        vec![
            Ok(good.clone()),
            Err(Failure::new("bad", "read failed")),
            Ok(good),
        ],
    );
    let mut state = state_with(vec![]);
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    apply(&mut state, rig.updates());
    let first = state.quota.clone();
    assert_eq!(first.codex.five_hour.as_ref().unwrap().used, 0.3);
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    let updates = rig.updates();
    assert!(!updates.iter().any(|u| matches!(u, Update::Failed { .. })));
    apply(&mut state, updates);
    assert_eq!(state.quota, first);
    assert_eq!(
        state.feeds.quota.error.as_ref().unwrap().0.as_ref(),
        "read failed"
    );
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    apply(&mut state, rig.updates());
    assert!(state.feeds.quota.error.is_none());
    assert_eq!(state.quota.codex.five_hour.as_ref().unwrap().used, 0.3);
    rig.engine.shutdown();
}

#[test]
fn codex_is_not_created_until_a_read_is_due() {
    let mut rig = rig();
    assert!(!rig.engine.codex.created());
    rig.engine.tick();
    assert!(!rig.engine.codex.created());
    let mut key = "s".to_owned();
    rig.engine.hosted.insert(
        key.clone(),
        Hosted::new(false, String::new(), PathBuf::new()),
    );
    rig.engine
        .on_event(&mut key, Event::RateLimit(event_quota(0.5, 10)));
    assert!(!rig.engine.codex.created());
}

#[test]
fn sparse_account_notification_updates_only_its_window() {
    let mut rig = rig();
    let (_source, events) = fake_source(
        &mut rig,
        vec![Ok(
            json!({"rateLimits":{"secondary":{"windowDurationMins":10080,"usedPercent":60}}}),
        )],
    );
    rig.engine.schedule_quota(true);
    receive_quota_command(&mut rig);
    let weekly = rig.engine.quotas.codex.weekly.clone();
    assert!(weekly.is_some());
    events.send(json!({"jsonrpc":"2.0","method":"account/rateLimits/updated","params":{"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":25}}}})).unwrap();
    receive_quota_command(&mut rig);
    assert_eq!(rig.engine.quotas.codex.weekly, weekly);
    assert_eq!(
        rig.engine.quotas.codex.five_hour.as_ref().unwrap().used,
        0.25
    );
    assert!(rig.updates().iter().any(|u| matches!(u, Update::Quota(q) if q.codex.weekly == weekly && q.codex.five_hour.as_ref().is_some_and(|w| w.used == 0.25))));
    rig.engine.shutdown();
}
