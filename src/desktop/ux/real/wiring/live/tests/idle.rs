//! An idle engine tick reads only what changed (AM-2026-12-02-252): with many open wishes on
//! disk and nothing changing, idle CPU grew with the number of wishes because every tick read
//! each wish's goal, log, store and memory again.
use super::*;
use std::io::Write as _;

const WISHES: [&str; 6] = [
    "w-1762682400000-a00000",
    "w-1762682400000-a00001",
    "w-1762682400000-a00002",
    "w-1762682400000-a00003",
    "w-1762682400000-a00004",
    "w-1762682400000-a00005",
];
const STATUSES: [&str; 6] = ["active", "active", "active", "active", "done", "blocked"];

fn log_text(session: &str) -> String {
    [
        json!({"type":"system","subtype":"init","session_id":session,"cwd":"E:\\codex\\proj"}),
        json!({"type":"result","total_cost_usd":0.1}),
    ]
    .iter()
    .map(|line| format!("{line}\n"))
    .collect()
}

/// Open, finished and blocked wishes; two with a store, the finished one with an archived log,
/// and memory recorded for their project.
fn idle_home(home: &Path) {
    for (i, (wish, status)) in WISHES.iter().zip(STATUSES).enumerate() {
        let session = format!("s{i}");
        goal_file(
            home,
            &session,
            json!({"wish":format!("wish {i}"),"wish_id":wish,"project":"proj","status":status,"cwd":"E:\\codex\\proj"}),
        );
        let log = home.join("logs").join(format!("20261109-10000{i}-wish.jsonl"));
        if status == "done" {
            fs::create_dir_all(log.parent().unwrap()).unwrap();
            let file = fs::File::create(log.with_extension("jsonl.gz")).unwrap();
            let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            gz.write_all(log_text(&session).as_bytes()).unwrap();
            gz.finish().unwrap();
        } else {
            write(&log, &log_text(&session));
        }
    }
    for wish in &WISHES[..2] {
        let store = home.join("orchestrate").join("proj").join(wish);
        write(&store.join("modules.md"), MAP);
        write(&store.join("units.tsv"), &format!("{UNITS}a1\tm1\tbuilt\t\t\t\t\n"));
        write(
            &store.join("reports/a1.evidence.tsv"),
            &format!("{EVIDENCE}run\tcodex gpt-6\t0\tc1\t2026-11-09T10:00:00.000Z\n"),
        );
        write(&store.join("decisions.md"), "Chose the smaller cache\n");
        write(&store.join("astra/council.json"), "{}");
        let event = json!({"seq":1,"ts":"2026-11-09T10:00:00.000Z","ts_ms":1_762_682_400_000_i64,
            "kind":"activity_start","wish":wish,"module":"m1","unit":null,
            "data":{"activity":"a","actor":"core","phase":"brief"}});
        write(&store.join("events.jsonl"), &format!("{event}
"));
    }
    memory_entries(home);
}

/// Every file under `dir` last changed at `to`.
fn backdate(dir: &Path, to: SystemTime) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            backdate(&entry.path(), to);
        } else {
            let file = fs::File::options().write(true).open(entry.path()).unwrap();
            file.set_modified(to).unwrap();
        }
    }
}

#[test]
fn an_idle_tick_reads_none_of_the_files_of_unchanged_wishes() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    idle_home(&home);
    backdate(&home, SystemTime::now() - Duration::from_secs(3600));
    // No rate limits to read: the quota helper fails at once and starts nothing.
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    // The memory list opens the database on its own thread and on its own cadence.
    rig.engine.memory_busy = true;
    rig.engine.tick();
    assert!(take_wish_reads() > 0, "the first tick reads the wishes");
    let shown = rig.engine.snapshot.as_ref().map(|s| s.wishes.len());
    assert_eq!(shown, Some(WISHES.len()), "every wish is shown");
    // The first tick writes to the home itself (the graph is read through a read-write
    // connection to memory.db), and a file read within the file-time resolution of its last
    // change is read again until that change has settled. The home is idle once it has.
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    take_wish_reads();
    for _ in 0..3 {
        rig.engine.tick();
    }
    let reads = take_wish_reads();
    let snapshot = rig.engine.snapshot.as_ref().unwrap();
    assert_eq!(snapshot.wishes.len(), WISHES.len(), "every wish is still shown");
    let done = snapshot.wishes.iter().find(|w| w.session == "s4").unwrap();
    assert_eq!(
        (done.runs[0].bytes, done.runs[0].summary.as_ref().and_then(|s| s.total_cost_usd)),
        (log_text("s4").len() as u64, Some(0.1)),
        "the archived log still shows its length and result"
    );
    assert_eq!(
        reads,
        0,
        "three idle ticks over {} unchanged wishes read their files {reads} times",
        WISHES.len()
    );
}

/// Composing the runs reads no unit's brief again and looks for no verdict again while the store
/// is unchanged: not a brief without a GOAL line, not a brief that is missing, not a verdict.
#[test]
fn an_idle_tick_reads_no_brief_and_looks_for_no_verdict_again() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    goal_file(
        &home,
        "s0",
        json!({"wish":"w","wish_id":WISHES[0],"project":"proj","status":"done","cwd":"E:\\codex\\proj"}),
    );
    let store = home.join("orchestrate").join("proj").join(WISHES[0]);
    let missing = home.join("elsewhere").join("b1.md");
    write(&store.join("modules.md"), MAP);
    write(
        &store.join("units.tsv"),
        &format!("{UNITS}a1\tm1\tbuilt\t\t\t\t\nb1\tm1\tpending\t\t\t\t{}\n", missing.display()),
    );
    write(&store.join("briefs/a1.md"), "SCOPE   src/a/\n\nVERIFY  pytest\n");
    write(&store.join("reports/a1.verdict.json"), "{\"verdict\":\"pass\"}");
    backdate(&home, SystemTime::now() - Duration::from_secs(3600));
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    rig.engine.tick();
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    let (_, _) = (take_wish_reads(), take_wish_stats());
    for _ in 0..3 {
        rig.engine.tick();
    }
    let (reads, stats) = (take_wish_reads(), take_wish_stats());
    let units = &rig.engine.sent.as_ref().unwrap()[0].units;
    assert_eq!(units.len(), 2, "both units are shown");
    assert!(units[0].files.review.is_some(), "the verdict is shown as the unit's review");
    assert_eq!(
        (reads, stats),
        (0, 0),
        "three idle ticks over an unchanged store read its briefs {reads} times and looked for its verdicts {stats} times"
    );
}

/// The poller and the feed of one tick share its directory listings: no store directory is
/// listed twice in a tick. The first tick is the one that lists them: an idle tick after it lists
/// none (AM-2026-12-02-256 (3)).
#[test]
fn an_idle_tick_lists_no_directory_twice() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    idle_home(&home);
    backdate(&home, SystemTime::now() - Duration::from_secs(3600));
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    take_wish_listings();
    rig.engine.tick();
    let listed = take_wish_listings();
    let mut seen = HashSet::new();
    let twice: Vec<&PathBuf> = listed.iter().filter(|dir| !seen.insert(*dir)).collect();
    assert!(!listed.is_empty(), "the tick lists the stores");
    assert!(twice.is_empty(), "one idle tick listed {} directories, {} of them again: {twice:?}", listed.len(), twice.len());
}

/// The logs of wishes not done are measured themselves, as a live writer may hold them open, but
/// not on every tick once they have been quiet for long and their listing shows them as measured:
/// interrupted, blocked and failed launches stay open on disk for good.
#[test]
fn idle_ticks_measure_no_log_that_has_long_been_quiet() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    idle_home(&home);
    backdate(&home, SystemTime::now() - Duration::from_secs(3600));
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    rig.engine.tick();
    assert!(take_wish_stats() > 0, "the first tick measures the logs of the wishes not done");
    for _ in 0..3 {
        rig.engine.tick();
    }
    let stats = take_wish_stats();
    assert_eq!(
        stats,
        0,
        "three idle ticks measured the logs of {} wishes quiet for an hour {stats} times",
        WISHES.len()
    );
}

/// Ticks the engine over `home` once, then again once what the first tick read and wrote has
/// settled, and leaves the counters at zero.
fn settled_rig(home_of: impl FnOnce(&Path)) -> Rig {
    let mut rig = rig();
    home_of(&rig.engine.home.clone());
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    rig.engine.tick();
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    let _ = (take_wish_reads(), take_wish_stats(), take_wish_opens(), take_wish_listings());
    rig
}

/// A log is measured on a tick only while a writer may hold it: wishes written just now (not an
/// hour ago) whose writers are gone, open or not, cost no look at their logs (AM-2026-12-02-256 (2)).
#[test]
fn idle_ticks_measure_no_log_whose_writer_is_gone_however_fresh() {
    let mut rig = settled_rig(idle_home);
    for _ in 0..3 {
        rig.engine.tick();
    }
    let stats = take_wish_stats();
    assert_eq!(
        stats,
        0,
        "three idle ticks measured the fresh logs of {} wishes whose writers are gone {stats} times",
        WISHES.len()
    );
}

/// An archived run log is told from the logs listing: the feed does not try to open its plain
/// path on every tick (AM-2026-12-02-256 (4)).
#[test]
fn idle_ticks_try_to_open_no_archived_log() {
    let mut rig = settled_rig(idle_home);
    for _ in 0..3 {
        rig.engine.tick();
    }
    let opens = take_wish_opens();
    assert_eq!(opens, 0, "three idle ticks tried to open the logs of unchanged wishes {opens} times");
}

/// The length the poll gives the first log of `session`.
fn log_bytes(rig: &mut Rig, session: &str) -> u64 {
    let snapshot = rig.engine.poller.poll();
    let wish = snapshot.wishes.iter().find(|w| w.session == session).unwrap();
    wish.runs[0].bytes
}

/// A goal that changes after it was kept is read again.
#[test]
fn a_kept_goal_that_changes_is_read_again() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    goal_file(&home, "s0", json!({"wish":"w","project":"proj","status":"active"}));
    backdate(&home, SystemTime::now() - Duration::from_secs(3600));
    assert_eq!(rig.engine.poller.poll().wishes[0].goal.status, "active");
    goal_file(&home, "s0", json!({"wish":"w","project":"proj","status":"done"}));
    let status = rig.engine.poller.poll().wishes[0].goal.status.clone();
    assert_eq!(status, "done", "the goal's new status is shown");
}

/// A goal that could not be read, as when another program holds it, is read again on the next
/// poll although its listing shows no change: a done goal is never written again.
#[test]
fn a_goal_that_could_not_be_read_is_read_again() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    goal_file(&home, "s0", json!({"wish":"w","project":"proj","status":"done"}));
    backdate(&home, SystemTime::now() - Duration::from_secs(3600));
    let held = deny_reads(&home.join("goals").join("s0.json"));
    let unread = rig.engine.poller.poll();
    assert!(unread.wishes.is_empty(), "a goal that cannot be read is not shown");
    drop(held);
    let shown = rig.engine.poller.poll().wishes.len();
    assert_eq!(shown, 1, "the goal unreadable on the last poll is shown once it can be read");
}

/// A store file that could not be read is read again on the next poll although no listing
/// shows a change.
#[test]
fn a_store_file_that_could_not_be_read_is_read_again() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    goal_file(
        &home,
        "s0",
        json!({"wish":"w","wish_id":WISHES[0],"project":"proj","status":"done","cwd":"E:\\codex\\proj"}),
    );
    let store = home.join("orchestrate").join("proj").join(WISHES[0]);
    write(&store.join("modules.md"), MAP);
    write(&store.join("units.tsv"), &format!("{UNITS}a1\tm1\tbuilt\t\t\t\t\n"));
    backdate(&home, SystemTime::now() - Duration::from_secs(3600));
    let held = deny_reads(&store.join("units.tsv"));
    let units = |rig: &mut Rig| rig.engine.poller.poll().wishes[0].units.len();
    assert_eq!(units(&mut rig), 0, "units that cannot be read are not shown");
    drop(held);
    assert_eq!(units(&mut rig), 1, "the units unreadable on the last poll are shown once they can be read");
}

/// A run's process holds its log open while it writes, and NTFS lists such a file as it was
/// when the writer opened it until the writer closes it. The log of a wish that is not done is
/// measured itself, so it is seen to grow; a done wish's log is seen once its writer closes it.
#[test]
fn a_log_growing_under_its_open_writer_is_seen() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    let line = |value: Value| format!("{value}
");
    let assistant = json!({"type":"assistant","message":{"model":"claude-opus-5-5","content":[]}});
    for (session, status) in [("s0", "active"), ("s1", "done")] {
        goal_file(&home, session, json!({"wish":"w","project":"proj","status":status}));
        let path = home.join("logs").join(format!("20261109-10000{}-wish.jsonl", &session[1..]));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut writer = fs::File::create(&path).unwrap();
        writer
            .write_all(line(json!({"type":"system","subtype":"init","session_id":session})).as_bytes())
            .unwrap();
        let before = log_bytes(&mut rig, session);
        writer.write_all(line(assistant.clone()).as_bytes()).unwrap();
        if status == "active" {
            let after = log_bytes(&mut rig, session);
            assert!(after > before, "the open wish's log grew from {before} to {after} bytes under its writer");
        }
        drop(writer);
        let after = log_bytes(&mut rig, session);
        assert!(after > before, "the {status} wish's log grew from {before} to {after} bytes once written");
    }
}
