//! A per-tick work report over a mixed home as the idle probe seeds it (AM-2026-12-02-258 (1)):
//! done, blocked, waiting and active wishes, every second one with a store holding reports, astra
//! and briefs, every eighth done log archived. The first tick reads the home and publishes it;
//! the ticks after it are the probe's window from ready.
use super::*;
use std::collections::BTreeMap;

/// `n` wishes as the idle probe's mixed home has them, with wish ids a store can be found by (the
/// probe's own end in "mixed0", which is not one, so the probe shows no store).
fn mixed(home: &Path, n: usize) {
    let statuses = ["done", "blocked", "waiting", "active"];
    for i in 0..n {
        let (session, wish, status) = (format!("s{i}"), format!("w-{i:013}-{i:06x}"), statuses[i % 4]);
        goal_file(home, &session, json!({"wish":format!("Mixed wish {i}"),"wish_id":wish,"project":"proj","status":status}));
        let log = home.join("logs").join(format!("20261202-100000-wish-{i}.jsonl"));
        let text = format!("{}\n", json!({"type":"system","subtype":"init","session_id":session}));
        if status == "done" && i % 8 == 0 {
            use std::io::Write as _;
            fs::create_dir_all(log.parent().unwrap()).unwrap();
            let mut gz = flate2::write::GzEncoder::new(fs::File::create(log.with_extension("jsonl.gz")).unwrap(), flate2::Compression::default());
            gz.write_all(text.as_bytes()).unwrap();
            gz.finish().unwrap();
        } else {
            write(&log, &text);
        }
        if i % 2 == 0 {
            let store = home.join("orchestrate/proj").join(&wish);
            write(&store.join("reports/u1.md"), "report\n");
            write(&store.join("astra/plan.json"), "{}");
            write(&store.join("briefs/u1.md"), "GOAL: mixed probe unit\n");
        }
    }
}

/// Stamps every file of the goals, logs and stores under `home` as last written at `at`, as one
/// write of the whole home: a wish's goal, log and store, written a moment apart, settle at one
/// moment, so no tick falls between them to read the wish again for each.
fn written_at(home: &Path, at: SystemTime) {
    fn stamp(dir: &Path, at: SystemTime) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => stamp(&path, at),
                false => fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap(),
            }
        }
    }
    ["goals", "logs", "orchestrate"].iter().map(|root| home.join(root)).filter(|root| root.is_dir()).for_each(|root| stamp(&root, at));
}

type Work = BTreeMap<&'static str, usize>;

/// Everything counted since the last call: the work by kind, the files read, looked at and
/// opened, the directories listed, and the runs and feed rows sent to the screen.
fn counted(rig: &Rig) -> Work {
    let mut work = take_wish_work();
    work.insert("file read", take_wish_reads());
    work.insert("file looked at", take_wish_stats());
    work.insert("file opened", take_wish_opens());
    work.insert("directory listed", take_wish_listings().len());
    for update in rig.updates() {
        match update {
            Update::Runs { runs, .. } => *work.entry("run sent").or_default() += runs.len(),
            Update::Ux(rows) => *work.entry("row sent").or_default() += rows.len(),
            Update::UxChanged(rows, _) => *work.entry("row sent").or_default() += rows.len(),
            _ => {}
        }
    }
    work.retain(|_, count| *count > 0);
    work
}

/// What the first tick, which reads and shows `n` mixed wishes, did, and what each tick of the
/// five seconds after it did. The engine ticks every second while a run is open, as some of
/// these are. `settled` lets the files settle before the first tick.
fn report(n: usize, settled: bool) -> (Work, Vec<Work>) {
    let mut rig = rig();
    mixed(&rig.engine.home.clone(), n);
    written_at(&rig.engine.home, SystemTime::now());
    if settled {
        std::thread::sleep(settle() + Duration::from_millis(500));
    }
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    counted(&rig);
    rig.engine.tick();
    let first = counted(&rig);
    let ticks = (0..5)
        .map(|_| {
            std::thread::sleep(ACTIVE_POLL);
            rig.engine.tick();
            counted(&rig)
        })
        .collect();
    println!("{n} wishes{}: first tick {first:?}, then {ticks:?}", if settled { ", settled" } else { "" });
    (first, ticks)
}

fn total(ticks: &[Work]) -> Work {
    let mut sum = Work::new();
    for (kind, count) in ticks.iter().flatten() {
        *sum.entry(kind).or_default() += count;
    }
    sum
}

/// The work of watching each directory a listing shows: starting its watch once, and listing the
/// directory once more as the watch starts.
const WATCHING: [&str; 4] = ["watch followed", "watch taken", "directory listed", "listed entry"];

/// Over a home whose files have settled, the ticks after the home is shown do no work for a wish
/// beside 32 mixed wishes or 8: starting the watches of the directories shown lists each once
/// more, and builds, reads, composes and sends nothing again (AM-2026-12-02-258 (1)).
#[cfg(windows)]
#[test]
fn ticks_after_a_settled_home_is_shown_do_no_work_per_mixed_wish() {
    let after = |n| {
        let mut work = total(&report(n, true).1);
        work.retain(|kind, _| !WATCHING.contains(kind));
        work
    };
    let (few, many) = (after(8), after(32));
    assert_eq!((&few, &many), (&Work::new(), &Work::new()), "the five seconds after a settled home was shown did, besides watching, {few:?} beside 8 mixed wishes and {many:?} beside 32");
}

/// Over a home written just now, each file read before it settled is read once more after it has,
/// not on every poll until then: each wish is built, composed and fed at most once more, nothing
/// is sent that shows the same, and once the files have settled a tick does nothing for a wish.
#[cfg(windows)]
#[test]
fn ticks_after_a_home_written_just_now_is_shown_read_each_wish_at_most_once_more() {
    let n = 32;
    let (first, ticks) = report(n, false);
    let window = total(&ticks);
    for kind in ["wish built", "run composed", "feed row"] {
        let done = window.get(kind).copied().unwrap_or(0);
        assert!(done <= n, "the five seconds after {n} wishes written just now were shown did {kind} {done} times: {window:?}");
    }
    let (read, first_read) = (window.get("file read").copied().unwrap_or(0), first["file read"]);
    assert!(read <= first_read, "the files the first tick read {first_read} times were read {read} times more: {window:?}");
    assert!(!window.contains_key("run sent") && !window.contains_key("row sent"), "what showed the same was sent again: {window:?}");
    let last = total(&ticks[3..]);
    assert!(last.keys().all(|kind| WATCHING.contains(kind)), "ticks after the files settled still did {last:?}");
}

/// The runs and feed rows sent over three ticks while one writer adds a line to its log before
/// each, moving its cost, beside `n` mixed wishes nobody works on, shown and settled.
fn sent_beside_a_live_writer(n: usize) -> Work {
    use std::io::Write as _;
    let mut rig = rig();
    let home = rig.engine.home.clone();
    mixed(&home, n);
    goal_file(&home, "live", json!({"wish":"live wish","project":"proj","status":"active"}));
    let path = home.join("logs/20261202-110000-wish.jsonl");
    let mut writer = fs::File::create(&path).unwrap();
    writer.write_all(format!("{}\n", json!({"type":"system","subtype":"init","session_id":"live"})).as_bytes()).unwrap();
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    rig.engine.tick();
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    rig.engine.tick();
    counted(&rig);
    // Each line moves the run's cost, which its run and its feed row show.
    for turn in 1..=3 {
        writer.write_all(format!("{}\n", json!({"type":"result","total_cost_usd":0.25 * f64::from(turn),"num_turns":turn})).as_bytes()).unwrap();
        rig.engine.tick();
    }
    let mut work = counted(&rig);
    work.retain(|kind, _| ["run sent", "row sent"].contains(kind));
    work
}

/// With one live writer, each tick sends its run and its feed row, not every wish's: as many runs
/// and rows beside 32 mixed wishes as beside 8 (AM-2026-12-02-258 (2)).
#[cfg(windows)]
#[test]
fn a_live_writer_sends_its_own_run_and_row_not_every_wishs() {
    let (few, many) = (sent_beside_a_live_writer(8), sent_beside_a_live_writer(32));
    assert_eq!(many, few, "three ticks with one live writer sent {few:?} beside 8 mixed wishes and {many:?} beside 32");
    assert!(few.get("run sent").is_some_and(|sent| *sent > 0), "the live writer's run is sent: {few:?}");
}
