//! An idle tick lists and reads only what a change notice, a live writer or memory.db shows
//! changed, so wishes nobody works on cost nothing per tick, stores and all (AM-2026-12-02-256 (3)).
//! Files are written just now, not an hour ago.
use super::*;
use std::io::Write as _;

/// What the ticks since the last call cost: reads, looks at single files, attempts to open files,
/// and directories listed.
fn cost() -> (usize, usize, usize, usize) {
    (take_wish_reads(), take_wish_stats(), take_wish_opens(), take_wish_listings().len())
}

fn quiet_rig(home_of: impl FnOnce(&Path)) -> Rig {
    let mut rig = rig();
    home_of(&rig.engine.home.clone());
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    rig.engine.tick();
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    cost();
    rig
}

/// `n` wishes nobody works on, done, blocked, waiting or open with their process gone, each with a
/// store holding reports, astra and briefs, every second one with its log archived.
fn finished_wishes(home: &Path, n: usize) {
    let statuses = ["done", "blocked", "waiting", "active"];
    for i in 0..n {
        let (session, wish) = (format!("s{i}"), format!("w-1762682400000-b{i:05}"));
        goal_file(home, &session, json!({"wish":format!("wish {i}"),"wish_id":wish,"project":"proj","status":statuses[i % 4],"cwd":"E:\\codex\\proj"}));
        let log = home.join("logs").join(format!("20261109-1000{i:02}-wish.jsonl"));
        let text = format!("{}\n", json!({"type":"system","subtype":"init","session_id":session,"cwd":"E:\\codex\\proj"}));
        if i % 2 == 1 {
            fs::create_dir_all(log.parent().unwrap()).unwrap();
            let mut gz = flate2::write::GzEncoder::new(fs::File::create(log.with_extension("jsonl.gz")).unwrap(), flate2::Compression::default());
            gz.write_all(text.as_bytes()).unwrap();
            gz.finish().unwrap();
        } else {
            write(&log, &text);
        }
        let store = home.join("orchestrate").join("proj").join(&wish);
        write(&store.join("modules.md"), MAP);
        write(&store.join("units.tsv"), &format!("{UNITS}a1\tm1\tbuilt\t\t\t\t\n"));
        write(&store.join("briefs/a1.md"), "GOAL    Render every page\n");
        write(&store.join("reports/a1.evidence.tsv"), &format!("{EVIDENCE}run\tcodex gpt-6\t0\tc1\t2026-11-09T10:00:00.000Z\n"));
        write(&store.join("astra/plan.json"), "{}");
        write(&store.join("decisions.md"), "Chose the smaller cache\n");
    }
}

/// One open wish whose log its writer holds; the writer is returned.
fn live_wish(home: &Path) -> fs::File {
    goal_file(home, "live", json!({"wish":"live wish","project":"proj","status":"active","cwd":"E:\\codex\\proj"}));
    let path = home.join("logs").join("20261109-110000-wish.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut writer = fs::File::create(&path).unwrap();
    writer
        .write_all(format!("{}\n", json!({"type":"system","subtype":"init","session_id":"live","cwd":"E:\\codex\\proj"})).as_bytes())
        .unwrap();
    writer
}

#[test]
fn idle_ticks_list_and_read_nothing_of_wishes_written_just_now() {
    let mut rig = quiet_rig(|home| finished_wishes(home, 8));
    for _ in 0..3 {
        rig.engine.tick();
    }
    let (reads, stats, opens, listings) = cost();
    assert_eq!(
        (reads, stats, opens, listings),
        (0, 0, 0, 0),
        "three idle ticks over 8 unchanged wishes with stores read {reads} files, looked at {stats}, tried to open {opens} and listed {listings} directories"
    );
}

/// What three ticks cost while one writer adds a line to its log before each.
fn live_cost(finished: usize) -> (usize, usize, usize, usize) {
    let mut writer = None;
    let mut rig = quiet_rig(|home| {
        finished_wishes(home, finished);
        writer = Some(live_wish(home));
    });
    let writer = writer.as_mut().unwrap();
    for _ in 0..3 {
        writer.write_all(format!("{}\n", json!({"type":"assistant","message":{"model":"claude-opus-5-5","content":[]}})).as_bytes()).unwrap();
        rig.engine.tick();
    }
    cost()
}

#[cfg(windows)]
#[test]
fn per_tick_work_with_a_live_writer_does_not_grow_with_the_wishes_nobody_works_on() {
    let (few, many) = (live_cost(4), live_cost(16));
    assert_eq!(
        many, few,
        "three ticks with one live writer cost (reads, looks, opens, listings) {few:?} beside 4 finished wishes and {many:?} beside 16"
    );
}

/// Ticks until `shown` holds, as a change notice may come a moment after the write.
fn tick_until(rig: &mut Rig, shown: impl Fn(&Rig) -> bool) -> bool {
    for _ in 0..50 {
        rig.engine.tick();
        if shown(rig) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn unit(rig: &Rig) -> Option<&Unit> {
    rig.engine.sent.as_ref()?.iter().find(|run| run.session.as_ref() == "s0")?.units.first()
}

/// A write inside the reports, briefs or astra directory of a done store reaches the screen.
#[test]
fn writes_inside_a_done_store_are_shown() {
    let mut rig = quiet_rig(|home| finished_wishes(home, 1));
    let store = rig.engine.home.join("orchestrate/proj/w-1762682400000-b00000");
    assert!(unit(&rig).is_some_and(|unit| unit.files.review.is_none()), "no verdict yet");
    write(&store.join("reports/a1.verdict.json"), "{\"verdict\":\"pass\"}");
    assert!(tick_until(&mut rig, |rig| unit(rig).is_some_and(|unit| unit.files.review.is_some())), "a verdict written into reports/ is shown");
    write(&store.join("briefs/a1.md"), "GOAL    Split the table\n");
    assert!(tick_until(&mut rig, |rig| unit(rig).is_some_and(|unit| unit.title.as_ref() == "Split the table")), "a brief rewritten in briefs/ is shown");
    let council = |rig: &Rig| rig.engine.ux_feed.council(&store);
    let before = council(&rig);
    write(&store.join("astra/council-events.jsonl"), &format!("{}\n", json!({"type":"council","subtype":"turn_start","member":"fable","phase":"A","round":1})));
    assert!(tick_until(&mut rig, |rig| council(rig) != before), "a council event written into astra/ is shown");
}

/// Notices lost to an overflowing buffer make the next poll read every wish again, and the loss
/// is recorded.
#[cfg(windows)]
#[test]
fn notices_lost_to_an_overflow_are_recorded_and_the_home_read_again() {
    let mut rig = rig();
    finished_wishes(&rig.engine.home.clone(), 1);
    rig.engine.poller.watch_with_buffer(64);
    let mut snapshot = None;
    assert!(rig.engine.poller.refresh(&mut snapshot), "the first poll reads the home");
    std::thread::sleep(settle() + Duration::from_millis(500));
    // Listing a directory can bring a notice of its own, which a buffer this small cannot hold:
    // the home is idle once a poll reads nothing.
    let idle = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        !rig.engine.poller.refresh(&mut snapshot)
    });
    assert!(idle, "an idle poll reads nothing");
    rig.engine.poller.take_rescans();
    let store = rig.engine.home.join("orchestrate/proj/w-1762682400000-b00000");
    for i in 0..40 {
        write(&store.join(format!("reports/b{i}-with-a-long-name.evidence.tsv")), EVIDENCE);
    }
    write(&store.join("units.tsv"), &format!("{UNITS}a1\tm1\tverified\t\t\t\t\n"));
    let mut lost = Vec::new();
    for _ in 0..50 {
        rig.engine.poller.refresh(&mut snapshot);
        lost.extend(rig.engine.poller.take_rescans());
        let state = snapshot.as_ref().and_then(|s| s.wishes[0].units.first().map(|u| u.state.clone()));
        if !lost.is_empty() && state.as_deref() == Some("verified") {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("an overflow was not recorded ({lost:?}) or the home was not read again");
}
