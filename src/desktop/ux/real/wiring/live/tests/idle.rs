//! An idle engine tick reads only what changed (AM-2026-12-02-252): with many open wishes on
//! disk and nothing changing, idle CPU grew with the number of wishes because every tick read
//! each wish's goal, log, store and memory again.
use super::*;
use crate::desktop::ux::real::wiring::live::quota::RateSource;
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

/// No rate limits to read: the quota helper answers at once and starts nothing.
struct NoRates;
impl RateSource for NoRates {
    fn read(&self) -> Res<Value> {
        Err(Failure::new("not_installed", "no codex in tests"))
    }
    fn generation(&self) -> u64 {
        0
    }
    fn events(&self) -> Res<mpsc::Receiver<Value>> {
        Err(Failure::new("not_installed", "no codex in tests"))
    }
}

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
            let file = fs::File::create(crate::storage::archive::archived_path(&log)).unwrap();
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
        crate::base::events::append_event(
            &store,
            "activity_start",
            Some("m1"),
            None,
            json!({"activity":"a","actor":"core","phase":"brief"}),
        )
        .unwrap();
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
    rig.engine.rate_source = Arc::new(NoRates);
    // The memory list opens the database on its own thread and on its own cadence.
    rig.engine.memory_busy = true;
    rig.engine.tick();
    assert!(crate::app::take_test_reads() > 0, "the first tick reads the wishes");
    let shown = rig.engine.snapshot.as_ref().map(|s| s.wishes.len());
    assert_eq!(shown, Some(WISHES.len()), "every wish is shown");
    for _ in 0..3 {
        rig.engine.tick();
    }
    let reads = crate::app::take_test_reads();
    let shown = rig.engine.snapshot.as_ref().map(|s| s.wishes.len());
    assert_eq!(shown, Some(WISHES.len()), "every wish is still shown");
    assert_eq!(
        reads,
        0,
        "three idle ticks over {} unchanged wishes read their files {reads} times",
        WISHES.len()
    );
}
