use super::*;
use serde_json::{json, Value};
use std::fs;

const WISH: &str = "w-1234567890123-abcdef";

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
fn setup() -> (tests::Rig, AppState) {
    let mut rig = tests::rig();
    // Keep unrelated quota, ledger and memory workers from launching processes in these tests.
    rig.engine.quota_busy = true;
    rig.engine.ledger_busy = true;
    rig.engine.memory_busy = true;
    let mut state = tests::state_with(vec![]);
    state.ux = Default::default();
    (rig, state)
}
fn goal(home: &Path, session: &str) {
    write(&home.join("goals").join(format!("{session}.json")), &json!({
        "wish":"Build it", "wish_id":WISH, "project":"proj", "status":"active", "amendments":["Keep it small"]
    }).to_string());
}
fn log(home: &Path, session: &str, time: &str, complete: bool, extra: &[Value]) {
    let mut values = vec![json!({"type":"system","subtype":"init","session_id":session})];
    values.extend_from_slice(extra);
    let mut model = json!({"inputTokens":1,"outputTokens":3,"cacheReadInputTokens":2,"cacheCreationInputTokens":0,"costUSD":0.5});
    if !complete {
        model.as_object_mut().unwrap().remove("outputTokens");
    }
    values.push(
        json!({"type":"result","total_cost_usd":0.5,"modelUsage":{"claude-sonnet-5-5":model}}),
    );
    write(
        &home
            .join("logs")
            .join(format!("20261109-{time}-wish.jsonl")),
        &values.iter().map(|v| format!("{v}\n")).collect::<String>(),
    );
}
fn poll(rig: &mut tests::Rig, state: &mut AppState) {
    rig.engine.tick();
    apply(state, rig.updates());
}

#[test]
fn feed_records_new_events_once_in_projection_order() {
    tests::isolated_probe(
        concat!(
            module_path!(),
            "::feed_records_new_events_once_in_projection_order"
        ),
        |home| {
            let log = home.join("events-perf.jsonl");
            let output = log.clone();
            pools_refresh::with_app(move |cx| {
                crate::desktop::perf::install(log, Instant::now(), cx);
                feed_recording_probe();
                crate::desktop::perf::event_received(u64::MAX);
            });
            let mut events = Vec::new();
            assert!(
                tests::wait_until(|| {
                    events = fs::read_to_string(&output)
                        .unwrap_or_default()
                        .lines()
                        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                        .filter(|row| row["t"] == "event")
                        .filter_map(|row| row["seq"].as_u64())
                        .collect();
                    events.last() == Some(&u64::MAX)
                }),
                "the recorder must receive the end-of-probe event"
            );
            events.pop();
            assert_eq!(
                events,
                [1, 2, 3, 5, 6],
                "the live feed must record each newly applied sequence once in order"
            );
        },
        |_| {},
    );
}

fn feed_recording_probe() {
    feed::RECEIVED.with(|r| r.borrow_mut().clear());
    let (mut rig, mut state) = setup();
    let home = rig._dir.path().to_path_buf();
    goal(&home, "s1");
    log(&home, "s1", "100000", true, &[]);
    let path = home
        .join("orchestrate/proj")
        .join(WISH)
        .join("events.jsonl");
    let event = |seq| {
        format!(
            "{}\n",
            json!({"seq":seq,"ts":"","ts_ms":seq,"kind":"heartbeat","wish":WISH,"module":null,"unit":null,"data":{}})
        )
    };
    write(&path, &(event(1) + &event(2)));
    poll(&mut rig, &mut state);
    feed::RECEIVED.with(|r| assert_eq!(&*r.borrow(), &[1, 2]));
    poll(&mut rig, &mut state);
    feed::RECEIVED.with(|r| assert_eq!(&*r.borrow(), &[1, 2]));
    write(
        &path,
        &(event(1) + &event(2) + &event(3) + &event(2) + &event(3)),
    );
    poll(&mut rig, &mut state);
    feed::RECEIVED.with(|r| assert_eq!(&*r.borrow(), &[1, 2, 3]));
    write(&path, &(event(5) + &event(4) + &event(5) + &event(6)));
    poll(&mut rig, &mut state);
    feed::RECEIVED.with(|r| assert_eq!(&*r.borrow(), &[1, 2, 3, 5, 6]));
    assert_eq!(rig.engine.ux_feed.last_seq("s1"), Some(6));
}

#[test]
fn disk_poll_populates_activity_notices_council_and_amendments_without_replay() {
    let (mut rig, mut state) = setup();
    let home = rig._dir.path();
    goal(home, "s1");
    log(
        home,
        "s1",
        "100000",
        true,
        &[
            json!({"type":"chronos","subtype":"max_turns","turn_limit":12}),
            json!({"type":"council","subtype":"member_degraded","member":"fable","phase":"A","round":1,"status":"quota","reason":"limit"}),
            json!({"error":{"kind":"outside_scope"},"unit":"u1","outside_scope":["other.rs"]}),
        ],
    );
    let store = home.join("orchestrate/proj").join(WISH);
    write(
        &store.join("events.jsonl"),
        &format!(
            "{}\n",
            json!({"seq":1,"ts":"2026-01-01T00:00:00Z","ts_ms":1234,"kind":"activity_start","wish":WISH,"module":"m","unit":null,"data":{"activity":"a","actor":"core","phase":"brief"}})
        ),
    );
    write(&store.join("astra/council.json"), &json!({"key":"k","question":"q","members":[{"name":"astra","model":"m","family":"f","status":"ok","tokens":0,"usd":0.1}],"rounds":[{"phase":"A","n":2,"positions":[]}],"claims":[],"cost":{"usd":0.1,"cap_usd":5.0,"cut":[]},"degraded":false}).to_string());
    poll(&mut rig, &mut state);
    assert_eq!(state.ux.activity["s1"].last_activity_ms, Some(1234));
    assert_eq!(state.ux.activity["s1"].open.len(), 1);
    assert_eq!(state.ux.notices["s1"].len(), 3);
    assert_eq!(state.ux.council["s1"].round, 2);
    assert_eq!(state.ux.amendments["s1"][0].as_ref(), "Keep it small");
    assert_eq!(state.ux.wish_ids["s1"].as_ref(), WISH);
    poll(&mut rig, &mut state);
    assert_eq!(state.ux.activity["s1"].last_activity_ms, Some(1234));
    assert_eq!(state.ux.activity["s1"].last_seq, 1);
    assert_eq!(state.ux.notices["s1"].len(), 3);
    assert_eq!(state.ux.usage_sessions.len(), 1);
}

#[test]
fn resumed_sessions_share_wish_and_missing_figures_are_incomplete() {
    let (mut rig, mut state) = setup();
    let home = rig._dir.path();
    goal(home, "s1");
    goal(home, "s2");
    log(home, "s1", "100000", true, &[]);
    log(home, "s2", "110000", false, &[]);
    poll(&mut rig, &mut state);
    let sessions = &state.ux.usage_sessions;
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().all(|s| s.wish.as_ref() == WISH));
    assert!(
        sessions
            .iter()
            .find(|s| s.session.as_ref() == "s1")
            .unwrap()
            .complete
    );
    assert!(
        !sessions
            .iter()
            .find(|s| s.session.as_ref() == "s2")
            .unwrap()
            .complete
    );
    let grouped = crate::desktop::usage::wish_scope::aggregate(sessions, Some(WISH));
    assert_eq!(grouped.sessions, 2);
    assert!(grouped.incomplete);
    poll(&mut rig, &mut state);
    assert_eq!(state.ux.usage_sessions.len(), 2);

    let before: Vec<_> = state
        .ux
        .usage_sessions
        .iter()
        .map(|s| s.session.clone())
        .collect();
    let mut snapshot = rig.engine.snapshot.clone().unwrap();
    snapshot.wishes.reverse();
    let rows = rig
        .engine
        .ux_feed
        .poll(&snapshot, &rig.engine.hosted, &rig.engine.ledgers, &mut Default::default(), true)
        .0;
    apply(&mut state, vec![Update::Ux(rows)]);
    assert_eq!(
        state
            .ux
            .usage_sessions
            .iter()
            .map(|s| s.session.clone())
            .collect::<Vec<_>>(),
        before
    );
    snapshot.wishes.retain(|w| w.session != before[0].as_ref());
    let rows = rig
        .engine
        .ux_feed
        .poll(&snapshot, &rig.engine.hosted, &rig.engine.ledgers, &mut Default::default(), true)
        .0;
    apply(&mut state, vec![Update::Ux(rows)]);
    assert_eq!(state.ux.usage_sessions.len(), 1);
    assert_eq!(state.ux.usage_sessions[0].session, before[1]);
    snapshot.wishes.clear();
    let rows = rig
        .engine
        .ux_feed
        .poll(&snapshot, &rig.engine.hosted, &rig.engine.ledgers, &mut Default::default(), true)
        .0;
    apply(&mut state, vec![Update::Ux(rows)]);
    assert!(state.ux.usage_sessions.is_empty());
}

#[test]
fn renamed_session_preserves_ux_data() {
    let (mut rig, mut state) = setup();
    let home = rig._dir.path().to_path_buf();
    goal(&home, "s1");
    log(
        &home,
        "s1",
        "100000",
        true,
        &[json!({"type":"chronos","subtype":"max_turns"})],
    );
    let store = home.join("orchestrate/proj").join(WISH);
    write(
        &store.join("events.jsonl"),
        &format!(
            "{}\n",
            json!({"seq":1,"ts":"","ts_ms":1234,"kind":"activity_start","wish":WISH,"module":"m","unit":null,"data":{"activity":"a","actor":"core","phase":"brief"}})
        ),
    );
    write(
        &store.join("astra/council-events.jsonl"),
        &format!(
            "{}\n",
            json!({"type":"council","subtype":"turn_start","member":"fable","phase":"A","round":1})
        ),
    );
    poll(&mut rig, &mut state);
    rig.engine.renamed.push(("s1".into(), "s2".into()));
    rig.engine.publish();
    assert_eq!(rig.engine.ux_feed.last_seq("s1"), None);
    assert_eq!(rig.engine.ux_feed.last_seq("s2"), Some(1));
    apply(&mut state, rig.updates());
    assert_eq!(state.ux.activity["s2"].last_seen_ms, Some(1234));
    assert_eq!(state.ux.notices["s2"].len(), 1);
    assert_eq!(state.ux.council["s2"].round, 1);
    assert_eq!(state.ux.amendments["s2"][0].as_ref(), "Keep it small");
    assert_eq!(state.ux.wish_ids["s2"].as_ref(), WISH);
    assert_eq!(state.ux.usage_sessions[0].session.as_ref(), "s2");
    assert!(!state.ux.activity.contains_key("s1"));
    fs::remove_file(home.join("goals/s1.json")).unwrap();
    goal(&home, "s2");
    log(
        &home,
        "s2",
        "100000",
        true,
        &[json!({"type":"chronos","subtype":"max_turns"})],
    );
    poll(&mut rig, &mut state);
    assert_eq!(rig.engine.ux_feed.last_seq("s2"), Some(1));
    assert_eq!(state.ux.activity["s2"].last_activity_ms, Some(1234));
    assert_eq!(state.ux.activity["s2"].last_seq, 1);
}

#[test]
fn oversized_events_are_skipped_until_the_file_fits() {
    let (mut rig, mut state) = setup();
    let home = rig._dir.path();
    goal(home, "s1");
    log(
        home,
        "s1",
        "100000",
        true,
        &[json!({"type":"chronos","subtype":"max_turns"})],
    );
    let path = home
        .join("orchestrate/proj")
        .join(WISH)
        .join("events.jsonl");
    let event = format!(
        "{}\n",
        json!({"seq":1,"ts":"","ts_ms":1234,"kind":"activity_start","wish":WISH,"module":"m","unit":null,"data":{"activity":"a","actor":"core","phase":"brief"}})
    );
    write(&path, &(event.clone() + &"x".repeat(4 << 20)));
    poll(&mut rig, &mut state);
    assert_eq!(rig.engine.ux_feed.last_seq("s1"), Some(0));
    assert!(!state.ux.activity.contains_key("s1"));
    assert_eq!(state.ux.notices["s1"].len(), 1);
    write(&path, &event);
    poll(&mut rig, &mut state);
    assert_eq!(state.ux.activity["s1"].last_seq, 1);
    assert_eq!(state.ux.activity["s1"].last_activity_ms, Some(1234));
}

#[test]
fn oversized_log_is_read_over_polls_and_yields_a_later_notice() {
    use std::io::Write;
    let (mut rig, mut state) = setup();
    let home = rig._dir.path().to_path_buf();
    goal(&home, "s1");
    log(&home, "s1", "100000", true, &[]);
    let path = home.join("logs/20261109-100000-wish.jsonl");
    poll(&mut rig, &mut state);
    let before = rig.engine.ux_feed.log_offset(&path).unwrap();
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(&vec![b'x'; (4 << 20) + 10]).unwrap();
    file.write_all(b"\n{\"type\":\"chronos\",\"subtype\":\"max_turns\"}\n")
        .unwrap();
    // A log no writer held when it was last seen changes only by being closed again, which its
    // listing and a change notice show (AM-2026-12-02-256 (2)): a run's own writer holds its log
    // from creating it, and nothing opens a finished log to write to it again.
    drop(file);
    poll(&mut rig, &mut state);
    assert_eq!(
        rig.engine.ux_feed.log_offset(&path),
        Some(before + (4 << 20))
    );
    assert!(state.ux.notices["s1"].is_empty());
    poll(&mut rig, &mut state);
    assert_eq!(state.ux.notices["s1"].len(), 1);
    assert_eq!(state.ux.notices["s1"][0].key, "max_turns");
}

#[test]
fn hosted_notices_include_sessions_with_and_without_a_wish() {
    let (mut rig, mut state) = setup();
    goal(rig._dir.path(), "s1");
    for session in ["s1", "early"] {
        let mut hosted = Hosted::new(false, "wish".into(), rig._dir.path().into());
        hosted.say(
            "host",
            json!({"type":"chronos","subtype":"max_turns","turn_limit":12}).to_string(),
            LogLevel::Info,
        );
        rig.engine.hosted.insert(session.into(), hosted);
    }
    poll(&mut rig, &mut state);
    for session in ["s1", "early"] {
        assert_eq!(state.ux.notices[session].len(), 1);
        assert_eq!(state.ux.notices[session][0].key, "max_turns");
    }
    assert!(state
        .ux
        .usage_sessions
        .iter()
        .all(|s| s.session.as_ref() != "early"));
}

#[test]
fn the_first_module_claim_seen_by_a_disk_poll_makes_the_launch_due_with_the_map_s_facts() {
    let (mut rig, mut state) = setup();
    let home = rig._dir.path();
    goal(home, "s1");
    log(home, "s1", "100000", true, &[]);
    let store = home.join("orchestrate/proj").join(WISH);
    let event = |seq: u64, kind: &str, module: &str| json!({"seq":seq,"ts":"2026-01-01T00:00:00Z","ts_ms":1000 + seq,"kind":kind,"wish":WISH,"module":module,"unit":null,"data":{"activity":"a","actor":"core","phase":"brief"}}).to_string();
    write(&store.join("events.jsonl"), &format!("{}\n", event(1, "activity_start", "astra")));
    poll(&mut rig, &mut state);
    assert!(!state.ux.launches.is_due("s1"), "still planning: no module claimed");
    write(&store.join("modules.md"), "## core\nPURPOSE the core\nKIND scaffold\nPATHS src/core/\nDEPENDS none\nCONTRACT c\nACCEPT test, `cargo test`\n");
    write(&store.join("claims.tsv"), "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\nu1\ta1\tsrc\t1\tcore\tw\t7\t\n");
    write(&store.join("events.jsonl"), &format!("{}\n{}\n", event(1, "activity_start", "astra"), event(2, "module_claimed", "core")));
    poll(&mut rig, &mut state);
    assert!(state.ux.launches.is_due("s1"), "the map is accepted and work begins");
    let facts = state.ux.launches.facts("s1").expect("facts read with the claim");
    assert_eq!(facts.module("core").and_then(|m| m.kind.as_deref()), Some("scaffold"));
    assert_eq!(facts.workers, Some(1));
}

#[test]
fn a_wish_first_read_while_already_at_work_is_not_due() {
    let (mut rig, mut state) = setup();
    let home = rig._dir.path();
    goal(home, "s1");
    log(home, "s1", "100000", true, &[]);
    let store = home.join("orchestrate/proj").join(WISH);
    write(&store.join("events.jsonl"), &format!("{}\n", json!({"seq":1,"ts":"2026-01-01T00:00:00Z","ts_ms":1,"kind":"module_claimed","wish":WISH,"module":"core","unit":null,"data":{}})));
    poll(&mut rig, &mut state);
    assert!(!state.ux.launches.is_due("s1"), "it began before the app watched it; the replay stays on offer");
}

/// AM-2026-12-01-246 F5: an empty batch after an empty batch changes nothing on screen, so it must
/// not wake the UI (each push notifies AppState and redraws the whole window).
#[test]
fn an_idle_tick_with_nothing_new_does_not_wake_the_ui() {
    let (mut rig, _) = setup();
    rig.engine.tick();
    let pushed = rig.inbox.lock().pushed;
    rig.engine.tick();
    assert_eq!(rig.inbox.lock().pushed, pushed, "an idle tick with nothing new woke the UI");
}

/// A finished wish reads the same on every idle tick. A batch with no new events that equals the
/// last one pushed changes nothing on screen, so it must not wake the UI either; a change to what
/// the wish shows still reaches the UI on its tick (review of r14/idle-d).
#[test]
fn an_idle_tick_over_an_unchanged_wish_does_not_wake_the_ui() {
    let (mut rig, mut state) = setup();
    let home = rig._dir.path().to_path_buf();
    let finished = |amendments: &[&str]| {
        write(&home.join("goals/s1.json"), &json!({
            "wish":"Build it", "wish_id":WISH, "project":"proj", "status":"done", "amendments":amendments
        }).to_string());
    };
    finished(&["Keep it small"]);
    log(&home, "s1", "100000", true, &[]);
    write(
        &home.join("orchestrate/proj").join(WISH).join("events.jsonl"),
        &format!("{}\n", json!({"seq":1,"ts":"","ts_ms":1,"kind":"heartbeat","wish":WISH,"module":null,"unit":null,"data":{}})),
    );
    poll(&mut rig, &mut state);
    assert!(state.ux.activity.contains_key("s1"), "the wish and its events must reach the UI");
    let pushed = rig.inbox.lock().pushed;
    rig.engine.tick();
    assert!(
        !rig.updates().iter().any(|update| matches!(update, Update::Ux(_) | Update::UxChanged(..))),
        "a second tick over an unchanged wish woke the UI"
    );
    // Any update wakes the UI and redraws the whole window, not only a feed batch.
    assert_eq!(rig.inbox.lock().pushed, pushed, "a second tick over an unchanged wish woke the UI with another update");
    finished(&["Keep it small", "Add a test"]);
    poll(&mut rig, &mut state);
    assert_eq!(
        state.ux.amendments.get("s1").map(Vec::len),
        Some(2),
        "a change to what the wish shows must still reach the UI on its tick"
    );
}

#[test]
fn a_wish_found_or_gone_after_idle_ticks_still_reaches_the_ui() {
    let (mut rig, mut state) = setup();
    let home = rig._dir.path().to_path_buf();
    poll(&mut rig, &mut state);
    poll(&mut rig, &mut state);
    goal(&home, "s1");
    poll(&mut rig, &mut state);
    assert!(
        state.ux.usage_sessions.iter().any(|u| u.session.as_ref() == "s1"),
        "a wish found after idle ticks must reach the UI"
    );
    fs::remove_file(home.join("goals/s1.json")).unwrap();
    poll(&mut rig, &mut state);
    assert!(
        state.ux.usage_sessions.is_empty(),
        "the first empty batch after a wish left must still reach the UI"
    );
}

/// An idle tick pushes nothing now, yet the pool ledger and limits are still read every tick, so a
/// change made by another process reaches the strip.
#[test]
fn idle_ticks_still_read_the_pool_files() {
    let (mut rig, _) = setup();
    let home = rig._dir.path().to_path_buf();
    rig.engine.tick();
    let first = rig.updates().into_iter().find_map(|u| match u {
        Update::Pools(statuses) => Some(statuses),
        _ => None,
    });
    rig.engine.tick();
    write(&home.join("settings/pools.json"), r#"{"argon":{"token_limit":5000}}"#);
    rig.engine.tick();
    assert!(
        rig.updates().iter().any(|u| matches!(u, Update::Pools(statuses) if Some(statuses) != first.as_ref())),
        "an idle tick must still read the pool files"
    );
}

/// The strip's low-disk notice reads the disk when it is drawn, so a tick wakes the UI exactly when
/// that notice would read differently, and stays quiet while it reads the same.
#[test]
fn ticks_send_the_disk_only_when_the_low_disk_notice_changes() {
    use crate::desktop::ux::seams::{DiskSpace, FakeStorage};
    let (mut rig, mut state) = setup();
    let space = |free_bytes| DiskSpace { free_bytes, total_bytes: 512 << 30 };
    let storage = Arc::new(FakeStorage::new(vec![], Some(space(64 << 30))));
    rig.engine.disk = disk::DiskWatch::new(Some(storage.clone()));
    let quiet = |rig: &mut tests::Rig, free_bytes: u64, why: &str| {
        storage.set_space(space(free_bytes));
        let pushed = rig.inbox.lock().pushed;
        rig.engine.tick();
        assert_eq!(rig.inbox.lock().pushed, pushed, "{why}");
    };
    let reach = |rig: &mut tests::Rig, state: &mut AppState, free_bytes: u64, why: &str| {
        storage.set_space(space(free_bytes));
        poll(rig, state);
        assert_eq!(state.ux.disk, Some(space(free_bytes)), "{why}");
    };
    poll(&mut rig, &mut state);
    assert_eq!(state.ux.disk, Some(space(64 << 30)), "the first reading reaches the UI");
    quiet(&mut rig, 32 << 30, "free space that is not low woke the UI");
    reach(&mut rig, &mut state, 1 << 30, "the disk going low must reach the UI");
    reach(&mut rig, &mut state, 512 << 20, "a new amount on the notice must reach the UI");
    quiet(&mut rig, (512 << 20) + (1 << 10), "a reading with the same notice woke the UI");
    reach(&mut rig, &mut state, 64 << 30, "the notice going away must reach the UI");
}

/// A wish gone from disk leaves the usage shown through the push the engine makes, which sends
/// the rows made again and the wishes gone rather than every row (review of AM-2026-12-02-258 (2)).
#[cfg(windows)]
#[test]
fn a_wish_gone_from_disk_leaves_the_usage_the_engine_pushes() {
    let (mut rig, mut state) = setup();
    let home = rig._dir.path().to_path_buf();
    goal(&home, "s1");
    goal(&home, "s2");
    log(&home, "s1", "100000", true, &[]);
    log(&home, "s2", "110000", true, &[]);
    poll(&mut rig, &mut state);
    assert_eq!(state.ux.usage_sessions.len(), 2, "both wishes' usage is shown");
    fs::remove_file(home.join("goals/s1.json")).unwrap();
    let mut gone = Vec::new();
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        rig.engine.tick();
        let updates = rig.updates();
        assert!(!updates.iter().any(|update| matches!(update, Update::Ux(_))), "the engine pushed every row");
        gone.extend(updates.iter().filter_map(|update| match update {
            Update::UxChanged(_, gone) => Some(gone.clone()),
            _ => None,
        }).flatten());
        apply(&mut state, updates);
        if !gone.is_empty() {
            break;
        }
    }
    assert_eq!(gone, ["s1"], "the wish removed was not pushed as gone");
    let shown: Vec<String> = state.ux.usage_sessions.iter().map(|usage| usage.session.to_string()).collect();
    assert_eq!(shown, ["s2"], "the usage of the wish removed stayed shown");
}
