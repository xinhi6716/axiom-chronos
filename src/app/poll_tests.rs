//! The engine's poll reads a wish's files again only when something shows they may have changed
//! (AM-2026-12-02-256 (3)). Whatever a poll could not finish, or could not read, is read again by
//! the polls after it, though nothing on disk shows a change.
use super::{Poller, Snapshot};
use std::path::Path;

const WISH: &str = "w-1762682400000-a00000";

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// One open wish of project `proj` whose store holds one unit, and its log, written just now.
fn open_wish(home: &Path, log: &str) {
    write(&home.join("goals/s0.json"), &format!(r#"{{"wish":"w","wish_id":"{WISH}","project":"proj","status":"active"}}"#));
    write(&home.join("logs/20261109-100000-wish.jsonl"), log);
    let store = home.join("orchestrate/proj").join(WISH);
    write(&store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na1\tm1\tbuilt\t\t\t\t\n");
}

/// Waits until what was just written has settled, so that only a change shown, or a read left to
/// do, can make a poll read it again.
fn settle() {
    std::thread::sleep(crate::base::read_view::SETTLE + std::time::Duration::from_millis(500));
}

fn init() -> String {
    format!("{}\n", serde_json::json!({"type":"system","subtype":"init","session_id":"s0"}))
}

/// Polls `times` times, a moment apart, and gives what the last poll shows.
fn polls(poller: &mut Poller, snapshot: &mut Option<Snapshot>, times: usize) {
    for _ in 0..times {
        poller.refresh(snapshot);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A deep scan reads at most its budget a poll; the polls after it go on until a log no writer
/// holds is read whole, though nothing on disk changes meanwhile.
#[test]
fn a_deep_scan_of_a_log_no_writer_holds_goes_on_until_the_log_is_read_whole() {
    let home = tempfile::tempdir().unwrap();
    let assistant = serde_json::json!({"type":"assistant","message":{"model":"claude-opus-5-5","content":[]}});
    let mut log = init();
    for _ in 0..40 {
        log.push_str(&format!("{assistant}\n"));
    }
    log.push_str("{\"type\":\"result\",\"total_cost_usd\":0.1}\n");
    open_wish(home.path(), &log);
    settle();
    let mut poller = Poller::with_budget(home.path(), 256);
    let mut snapshot = None;
    polls(&mut poller, &mut snapshot, log.len() / 256 + 5);
    let scan = snapshot.as_ref().and_then(|s| s.wishes[0].runs.first()?.scan.clone()).expect("the open wish's log is scanned");
    assert!(scan.complete, "the deep scan of a log no writer holds stopped at {} of {} bytes", scan.scanned, log.len());
}

/// Keeps others from listing `dir` until the handle drops, as a backup or a virus scan may.
#[cfg(windows)]
fn deny_listing(dir: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    // Shares writing and deleting (FILE_SHARE_WRITE | FILE_SHARE_DELETE), not reading.
    let held = std::fs::OpenOptions::new().read(true).share_mode(2 | 4).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(dir).unwrap();
    assert!(std::fs::read_dir(dir).is_err(), "the fixture must deny listing {}", dir.display());
    held
}

/// What the polls show once `dir` can be listed again, after the first poll could not list it.
#[cfg(windows)]
fn shown_after_listing_failed(dir: &str) -> Snapshot {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    let held = deny_listing(&home.path().join(dir));
    polls(&mut poller, &mut snapshot, 1);
    drop(held);
    polls(&mut poller, &mut snapshot, 5);
    snapshot.unwrap()
}

#[cfg(windows)]
#[test]
fn goals_that_could_not_be_listed_are_listed_again() {
    let shown = shown_after_listing_failed("goals");
    assert_eq!(shown.wishes.len(), 1, "the goals unlisted on an earlier poll are shown once they can be listed: {:?}", shown.warnings);
}

#[cfg(windows)]
#[test]
fn logs_that_could_not_be_listed_are_listed_again() {
    let shown = shown_after_listing_failed("logs");
    assert_eq!(shown.wishes[0].runs.len(), 1, "the logs unlisted on an earlier poll are shown once they can be listed: {:?}", shown.warnings);
}

#[cfg(windows)]
#[test]
fn a_store_whose_project_could_not_be_listed_is_listed_again() {
    let shown = shown_after_listing_failed("orchestrate/proj");
    assert_eq!(shown.wishes[0].units.len(), 1, "the store unlisted on an earlier poll is shown once it can be listed: {:?}", shown.warnings);
}

/// A directory that keeps failing to list is warned of and recorded once, then listed again now
/// and then by itself rather than by reading the whole home on every poll (AM-2026-12-02-257 (5)).
#[cfg(windows)]
#[test]
fn a_directory_that_keeps_failing_to_list_is_warned_of_once_and_tried_again_by_itself() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    let project = home.path().join("orchestrate/proj");
    let _held = deny_listing(&project);
    polls(&mut poller, &mut snapshot, 1);
    crate::base::listing::take_test_listings();
    polls(&mut poller, &mut snapshot, 8);
    let listed = crate::base::listing::take_test_listings();
    let whole = listed.iter().filter(|dir| **dir == home.path().join("goals")).count();
    let tried = listed.iter().filter(|dir| **dir == project).count();
    assert_eq!(whole, 0, "eight polls read the whole home {whole} times while orchestrate/proj could not be listed");
    assert!((1..8).contains(&tried), "orchestrate/proj was tried {tried} times in eight polls");
    let warned = snapshot.unwrap().warnings;
    assert!(warned.iter().any(|warning| warning.contains("proj")), "the directory that cannot be listed is warned of: {warned:?}");
    let rescans = poller.take_rescans();
    assert_eq!(rescans.iter().filter(|event| event.contains("proj")).count(), 1, "it is recorded once: {rescans:?}");
}

/// Polls until a poll reads nothing, as the notices of the poller's own listings may come late.
#[cfg(windows)]
fn idle(poller: &mut Poller, snapshot: &mut Option<Snapshot>) {
    let idle = (0..50).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        !poller.refresh(snapshot)
    });
    assert!(idle, "an idle poll reads nothing");
    poller.take_rescans();
}

/// Writes `n` files under `dir`.
#[cfg(windows)]
fn churn(dir: &Path, n: usize) {
    std::fs::create_dir_all(dir).unwrap();
    for i in 0..n {
        std::fs::write(dir.join(format!("generated-file-{i:04}.rs")), "fn main() {}\n").unwrap();
    }
}

/// A build in the home's build cache, or an edit or checkout in a writer's worktree inside a
/// store, touches nothing the wishes show: it makes no poll read the home, and loses no notices.
#[cfg(windows)]
#[test]
fn builds_and_worktrees_in_the_home_cost_no_poll_and_no_rescan() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    let worktree = home.path().join("orchestrate/proj").join(WISH).join("writer-worktrees/u1");
    std::fs::create_dir_all(&worktree).unwrap();
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    churn(&home.path().join("build-cache/r14/debug/deps"), 1000);
    churn(&worktree.join("src"), 1000);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let polled = (0..5).filter(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        poller.refresh(&mut snapshot)
    });
    let polled = polled.count();
    let rescans = poller.take_rescans();
    assert_eq!((polled, rescans.len()), (0, 0), "2000 files written in the build cache and a writer's worktree made {polled} polls read the home and {rescans:?}");
}

/// A checkout in a writer's worktree inside a store, however large and fast, loses no notices:
/// none of it reaches a notice buffer the wishes' notices pass through, even a small one
/// (AM-2026-12-02-257 (7)).
#[cfg(windows)]
#[test]
fn a_burst_in_a_writers_worktree_overflows_no_watch() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    let worktree = home.path().join("orchestrate/proj").join(WISH).join("writer-worktrees/u1");
    std::fs::create_dir_all(&worktree).unwrap();
    settle();
    let mut poller = Poller::new(home.path());
    poller.watch_with_buffer(1024);
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    std::thread::scope(|scope| {
        for writer in 0..4 {
            let dir = worktree.join(format!("src{writer}"));
            scope.spawn(move || churn(&dir, 1000));
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    let polled = (0..5).filter(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        poller.refresh(&mut snapshot)
    });
    let polled = polled.count();
    let rescans = poller.take_rescans();
    assert_eq!((polled, rescans.len()), (0, 0), "4000 files written at once in a writer's worktree made {polled} polls read the home and {rescans:?}");
}

/// A home whose goals, logs and stores are made after the poller first looked is watched once
/// they are there: the wish written into them is shown, its run and its store with it.
#[cfg(windows)]
#[test]
fn goals_logs_and_stores_made_after_the_first_poll_are_shown() {
    let home = tempfile::tempdir().unwrap();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    open_wish(home.path(), &init());
    let shown = |snapshot: &Option<Snapshot>| snapshot.as_ref().and_then(|s| s.wishes.first()).map(|w| (w.runs.len(), w.units.len()));
    for _ in 0..50 {
        poller.refresh(&mut snapshot);
        if shown(&snapshot) == Some((1, 1)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(shown(&snapshot), Some((1, 1)), "the wish written after the first poll is shown with its run and its unit");
}

/// Polls until `shown` holds of the snapshot, as a change notice may come a moment after a write.
#[cfg(windows)]
fn poll_until(poller: &mut Poller, snapshot: &mut Option<Snapshot>, shown: impl Fn(&Snapshot) -> bool) -> bool {
    (0..50).any(|_| {
        poller.refresh(snapshot);
        std::thread::sleep(std::time::Duration::from_millis(100));
        snapshot.as_ref().is_some_and(&shown)
    })
}

/// memory.db with its entries table and one entry for each of `wishes`.
fn memory_db(home: &Path, wishes: &[&str]) -> rusqlite::Connection {
    let db = home.join("memory/memory.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch("CREATE TABLE entries (id INTEGER PRIMARY KEY, project TEXT, unit TEXT, title TEXT, created REAL, wish TEXT)").unwrap();
    for wish in wishes {
        remember(&conn, wish, "kept before");
    }
    conn
}

fn remember(conn: &rusqlite::Connection, wish: &str, title: &str) {
    conn.execute("INSERT INTO entries (project, unit, title, created, wish) VALUES ('proj', 'u1', ?1, 1762682400, ?2)", [title, wish]).unwrap();
}

/// A write to memory.db reads again only what reads memory.db, each wish's memory entries, and
/// builds again only the wishes whose entries changed; it reads no goal, log or store again
/// (AM-2026-12-02-257 (2)).
#[cfg(windows)]
#[test]
fn a_memory_db_write_builds_again_only_the_wishes_whose_entries_changed() {
    let home = tempfile::tempdir().unwrap();
    for i in 0..4 {
        write(&home.path().join(format!("goals/s{i}.json")), &format!(r#"{{"wish":"wish {i}","project":"proj","status":"done"}}"#));
    }
    let conn = memory_db(home.path(), &["wish 0"]);
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    crate::base::listing::take_test_listings();
    crate::base::listing::take_test_work();
    remember(&conn, "wish 1", "written just now");
    let shown = |s: &Snapshot| s.wishes.iter().any(|w| w.session == "s1" && w.memory.iter().any(|entry| entry.title == "written just now"));
    assert!(poll_until(&mut poller, &mut snapshot, shown), "the entry written to memory.db is shown with its wish");
    let listed = crate::base::listing::take_test_listings();
    let work = crate::base::listing::take_test_work();
    assert!(listed.is_empty(), "a write to memory.db listed {listed:?}");
    assert_eq!(work.get("wish built"), Some(&1), "a write to memory.db for one wish did {work:?}");
}

/// Goals written, changed and removed after the first poll are shown as they are, each by a poll
/// that builds only the wishes they concern: a new wish, a status that makes its log read deep,
/// one that asks for the user, and a wish gone.
#[cfg(windows)]
#[test]
fn goals_written_changed_and_removed_after_the_first_poll_are_shown_as_they_are() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    write(&home.path().join("logs/20261109-110000-wish.jsonl"), &format!("{}\n", serde_json::json!({"type":"system","subtype":"init","session_id":"s1"})));
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    let wish = |snapshot: &Snapshot, session: &str| snapshot.wishes.iter().find(|w| w.session == session).cloned();
    write(&home.path().join("goals/s1.json"), r#"{"wish":"second","project":"proj","status":"done"}"#);
    assert!(poll_until(&mut poller, &mut snapshot, |s| wish(s, "s1").is_some_and(|w| w.runs.len() == 1 && w.runs[0].scan.is_none())), "a goal written after the first poll is shown with its log, not read deep while done");
    write(&home.path().join("goals/s1.json"), r#"{"wish":"second","project":"proj","status":"active"}"#);
    assert!(poll_until(&mut poller, &mut snapshot, |s| wish(s, "s1").is_some_and(|w| w.runs[0].scan.is_some())), "the log of a goal opened again is read deep");
    write(&home.path().join("goals/s0.json"), &format!(r#"{{"wish":"w","wish_id":"{WISH}","project":"proj","status":"blocked","note":"needs a key"}}"#));
    assert!(poll_until(&mut poller, &mut snapshot, |s| s.needs_you.iter().any(|a| a.session == "s0" && a.note == "needs a key")), "a goal that turned blocked asks for the user");
    std::fs::remove_file(home.path().join("goals/s1.json")).unwrap();
    assert!(poll_until(&mut poller, &mut snapshot, |s| wish(s, "s1").is_none() && s.wishes.len() == 1), "a goal removed is no longer shown");
    assert_eq!(snapshot.unwrap().wishes[0].units.len(), 1, "the wish left keeps its store");
}

/// A store renamed away, and another made at its path, is watched anew: a write in the new one is
/// shown, though the old one's watch followed it away (review of AM-2026-12-02-257 (7)).
#[cfg(windows)]
#[test]
fn a_store_made_where_another_was_renamed_away_is_watched_anew() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    let store = home.path().join("orchestrate/proj").join(WISH);
    std::fs::rename(&store, store.with_file_name(format!("{WISH}-old"))).unwrap();
    let units = |state: &str| format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na1\tm1\t{state}\t\t\t\t\n");
    write(&store.join("units.tsv"), &units("built"));
    idle(&mut poller, &mut snapshot);
    write(&store.join("units.tsv"), &units("merged"));
    let state = |s: &Snapshot| s.wishes.first().and_then(|w| w.units.first()).map(|u| u.state.clone());
    let shown = poll_until(&mut poller, &mut snapshot, |s| state(s).as_deref() == Some("merged"));
    assert!(shown, "a write in the store made where another was renamed away showed {:?}", snapshot.as_ref().map(state));
}

/// A home whose goals or logs cannot be listed for a while keeps showing the wishes and runs it
/// showed, and warns of it, rather than showing none until the listing is tried again, which may
/// be many polls after it could be listed (review of AM-2026-12-02-257 (5)).
#[cfg(windows)]
#[test]
fn wishes_shown_stay_shown_while_their_goals_or_logs_cannot_be_listed() {
    for dir in ["goals", "logs"] {
        let home = tempfile::tempdir().unwrap();
        open_wish(home.path(), &init());
        settle();
        let mut poller = Poller::new(home.path());
        let mut snapshot = None;
        polls(&mut poller, &mut snapshot, 2);
        // A file where the directory was cannot be listed.
        let listed = home.path().join(dir);
        std::fs::rename(&listed, home.path().join(format!("{dir}-away"))).unwrap();
        std::fs::write(&listed, "").unwrap();
        poller.rescan();
        polls(&mut poller, &mut snapshot, 1);
        let shown = snapshot.as_ref().unwrap();
        let wishes = (shown.wishes.len(), shown.wishes.first().map(|wish| wish.runs.len()));
        assert_eq!(wishes, (1, Some(1)), "while {dir} could not be listed the home showed (wishes, runs) {wishes:?}");
        assert!(shown.warnings.iter().any(|warning| warning.starts_with(dir)), "{dir} that cannot be listed is warned of: {:?}", shown.warnings);
    }
}

/// A root the engine cannot watch (here the logs, which another program holds) is tried again
/// on a backoff and recorded once: no poll reads the whole home or starts the stores' watches
/// again for it every time (AM-2026-12-02-258 (4)).
#[cfg(windows)]
#[test]
fn a_root_that_cannot_be_watched_is_tried_again_on_a_backoff_not_on_every_poll() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    let goals = home.path().join("goals");
    let _held = deny_listing(&home.path().join("logs"));
    polls(&mut poller, &mut snapshot, 2);
    crate::base::listing::take_test_listings();
    crate::base::listing::take_test_work();
    polls(&mut poller, &mut snapshot, 8);
    let whole = crate::base::listing::take_test_listings().iter().filter(|dir| **dir == goals).count();
    let followed = crate::base::listing::take_test_work().get("watch followed").copied().unwrap_or(0);
    assert!(whole <= 4 && followed == 0, "eight polls read the whole home {whole} times and started {followed} store watches again while the logs could not be watched");
    let rescans = poller.take_rescans();
    let watch = rescans.iter().filter(|event| event.contains("cannot watch")).count();
    assert_eq!(watch, 1, "the logs that cannot be watched are recorded once: {rescans:?}");
}

/// While the engine watches a store, its reports, astra and briefs and its project, the engine's
/// own moves and removals under them still succeed (AM-2026-12-02-258 (5)): retention's
/// tombstone rename of a unit's scratch directory, the report cleanup's removal of a unit's
/// deleted files, a file replaced in reports, and the removal of a store and of its project.
#[cfg(windows)]
#[test]
fn the_engines_own_moves_and_removals_succeed_under_the_watches() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    let project = home.path().join("orchestrate/proj");
    let store = project.join(WISH);
    for dir in ["reports", "astra", "briefs"] {
        write(&store.join(dir).join("u1.md"), "kept\n");
    }
    let (storage_home, owner) = crate::orch::store::storage_context(&store).unwrap();
    let scratch = store.join("scratch/a1/attempt-1");
    crate::storage::ensure_dir(&storage_home, &scratch, crate::storage::Class::Scratch, &owner).unwrap();
    write(&scratch.join("out.txt"), "scratch\n");
    write(&store.join("reports/a1.deleted/src/gone.rs"), "fn gone() {}\n");
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    let retained = crate::storage::retention::remove_scratch(&storage_home, &scratch, &owner, "unit_ended", false);
    assert_eq!(retained.outcome, "done", "retention could not remove a unit's scratch under the watches");
    assert!(!scratch.exists(), "the scratch retention removed is gone");
    std::fs::remove_dir_all(store.join("reports/a1.deleted")).expect("the report cleanup could not remove a unit's deleted files under the watches");
    crate::base::atomic_write(&store.join("reports/u1.md"), b"replaced\n").expect("a report could not be replaced under the watches");
    std::fs::remove_dir_all(&store).expect("a store could not be removed under the watches");
    std::fs::remove_dir_all(&project).expect("a project could not be removed under the watches");
    assert!(!project.exists(), "the project removed is gone");
}

/// Runs git in `dir`, as the engine does, with an identity for commits.
#[cfg(windows)]
fn git(dir: &Path, args: &[&str]) {
    let identity = ["-c", "user.name=chronos", "-c", "user.email=chronos@example.invalid", "-c", "commit.gpgsign=false"];
    let out = crate::base::proc::cmd("git").args(identity).args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// While the desktop runs, a store it watches cannot be renamed, as the release notes say
/// (AM-2026-12-02-260 (2)); every path by which the engine itself moves or removes something
/// under the stores still succeeds: retention, which renames only scratch, build-cache and
/// engine-copy entries to their tombstones (here a unit's scratch in the store and the build cache
/// in its writer's worktree; engine copies lie outside the stores), the report cleanup, which
/// removes and writes entries inside reports, and a writer's worktree removed beside the watched
/// directories.
#[cfg(windows)]
#[test]
fn the_engine_paths_under_a_watched_store_succeed_though_the_store_cannot_be_renamed() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    let store = home.path().join("orchestrate/proj").join(WISH);
    for dir in ["reports", "astra", "briefs"] {
        write(&store.join(dir).join("a1.md"), "kept\n");
    }
    write(&store.join("reports/a1.deleted/src/gone.rs"), "fn gone() {}\n");
    let (storage_home, owner) = crate::orch::store::storage_context(&store).unwrap();
    let scratch = store.join("scratch/a1");
    crate::storage::ensure_dir(&storage_home, &scratch, crate::storage::Class::Scratch, &owner).unwrap();
    write(&scratch.join("out.txt"), "scratch\n");
    let repo = home.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    let worktree = store.join("writer-worktrees/a1");
    git(&repo, &["worktree", "add", "-q", "-b", "w/a1", worktree.to_str().unwrap()]);
    let cache = worktree.join("target");
    write(&cache.join("debug/a1.rlib"), "built\n");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let merged = serde_json::json!({"worktree_state": "merged", "state_since_ms": now});
    crate::storage::Ledger::open(&storage_home).unwrap().register(&cache, crate::storage::Class::BuildCache, &owner, merged).unwrap();
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    let renamed = std::fs::rename(&store, store.with_file_name(format!("{WISH}-moved")));
    assert!(renamed.is_err(), "the store was renamed, so its reports, astra and briefs were not held by watches and nothing here ran under them");
    let policy = crate::storage::Policy::default();
    let later = now + 8 * 86_400_000;
    let plan = crate::storage::retention::plan(&storage_home, &policy, crate::storage::retention::Mode::Routine, later, "test").unwrap();
    let outcome = crate::storage::retention::execute(&storage_home, &plan, later, &std::sync::atomic::AtomicBool::new(false)).unwrap();
    let done: Vec<(String, String)> = outcome.records.iter().map(|record| (record.path.clone(), record.outcome.clone())).collect();
    assert!(done.len() == 2 && done.iter().all(|(_, outcome)| outcome == "done"), "retention under the watches gave {done:?}");
    assert!(!scratch.exists() && !cache.exists(), "the scratch and the build cache retention removed are gone");
    std::fs::remove_dir_all(store.join("reports/a1.deleted")).expect("the report cleanup could not remove a unit's deleted files under the watches");
    crate::base::atomic_write(&store.join("reports/a1.json"), b"{}\n").expect("a report could not be written under the watches");
    git(&repo, &["worktree", "remove", "--", worktree.to_str().unwrap()]);
    assert!(!worktree.exists(), "the writer's worktree removed is gone");
}

/// A goal and a store read before their files settled are read once more after they have, not
/// on every poll until then, and their wish is built again then only (AM-2026-12-02-258 (1)): a
/// home written just before the engine started costs one more read of each, not one per poll.
/// Only Windows gives change notices; elsewhere every poll reads the whole home.
#[cfg(windows)]
#[test]
fn files_read_before_they_settled_are_read_once_more_after_they_have() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    poller.refresh(&mut snapshot);
    crate::base::listing::take_test_reads();
    crate::base::listing::take_test_work();
    polls(&mut poller, &mut snapshot, 5);
    let (reads, work) = (crate::base::listing::take_test_reads(), crate::base::listing::take_test_work());
    let built = work.get("wish built").copied().unwrap_or(0);
    assert_eq!((reads, built), (0, 0), "five polls while the files settled read {reads} files and built the wish {built} times");
    settle();
    polls(&mut poller, &mut snapshot, 3);
    let (reads, work) = (crate::base::listing::take_test_reads(), crate::base::listing::take_test_work());
    let built = work.get("wish built").copied().unwrap_or(0);
    assert_eq!((reads, built), (2, 1), "three polls after the files settled read {reads} files and built the wish {built} times, not the goal and the store once each");
}

/// The stats three idle polls make over one open wish and `done` finished ones on a file system
/// that cannot name the processes holding a file.
#[cfg(windows)]
fn stats_where_holders_cannot_be_named(done: usize) -> usize {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    for i in 0..done {
        write(&home.path().join(format!("goals/d{i}.json")), r#"{"wish":"w","project":"proj","status":"done"}"#);
        let line = serde_json::json!({"type":"system","subtype":"init","session_id":format!("d{i}")});
        write(&home.path().join(format!("logs/20261109-1001{i:02}-wish.jsonl")), &format!("{line}\n"));
    }
    settle();
    crate::storage::archive::cannot_name_holders(true);
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    crate::base::listing::take_test_stats();
    polls(&mut poller, &mut snapshot, 3);
    let stats = crate::base::listing::take_test_stats();
    crate::storage::archive::cannot_name_holders(false);
    stats
}

/// Where the file system cannot name a log's holders, every log may be held; only an open wish's
/// is measured on every poll, so the polls cost the same beside 8 finished wishes as beside 2
/// (AM-2026-12-02-258 (6)).
#[cfg(windows)]
#[test]
fn logs_that_may_be_held_are_measured_each_poll_only_while_their_wish_is_open() {
    let (few, many) = (stats_where_holders_cannot_be_named(2), stats_where_holders_cannot_be_named(8));
    assert_eq!(many, few, "three idle polls looked at logs {few} times beside 2 finished wishes and {many} times beside 8");
    assert!(few > 0, "the open wish's log, which may be held, is measured on every poll");
}

/// A store's units at `state`.
fn units(state: &str) -> String {
    format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na1\tm1\t{state}\t\t\t\t\n")
}

/// The state of the first unit shown.
fn unit_state(snapshot: &Snapshot) -> Option<String> {
    snapshot.wishes.first().and_then(|wish| wish.units.first()).map(|unit| unit.state.clone())
}

/// A store renamed away and made again while its project's watch lost its notices is watched
/// anew: the loss forgets every listing under the project, so a write in the new store is shown
/// though the old store's watch followed it away (AM-2026-12-02-258 (8)).
#[cfg(windows)]
#[test]
fn a_store_replaced_while_its_projects_notices_were_lost_is_watched_anew() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    settle();
    let mut poller = Poller::new(home.path());
    poller.watch_with_buffer(64);
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    let store = home.path().join("orchestrate/proj").join(WISH);
    // The rename's two notices overflow the project's 64-byte buffer.
    std::fs::rename(&store, store.with_file_name(format!("{WISH}-old"))).unwrap();
    write(&store.join("units.tsv"), &units("built"));
    idle(&mut poller, &mut snapshot);
    write(&store.join("units.tsv"), &units("merged"));
    let shown = poll_until(&mut poller, &mut snapshot, |s| unit_state(s).as_deref() == Some("merged"));
    assert!(shown, "a write in the store made again while its project's notices were lost showed {:?}", snapshot.as_ref().map(unit_state));
}

/// The goals renamed away and made again, as a sync tool restoring them does, are watched anew:
/// a goal written into the new directory is shown, though the old directory's watch followed it
/// away (AM-2026-12-02-258 (8)).
#[cfg(windows)]
#[test]
fn goals_renamed_away_and_made_again_are_watched_anew() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    idle(&mut poller, &mut snapshot);
    let goals = home.path().join("goals");
    std::fs::rename(&goals, home.path().join("goals-restored")).unwrap();
    write(&goals.join("s0.json"), &format!(r#"{{"wish":"w","wish_id":"{WISH}","project":"proj","status":"active"}}"#));
    idle(&mut poller, &mut snapshot);
    write(&goals.join("s1.json"), r#"{"wish":"later","project":"proj","status":"active"}"#);
    let shown = poll_until(&mut poller, &mut snapshot, |s| s.wishes.iter().any(|wish| wish.session == "s1"));
    assert!(shown, "a goal written into goals made again after the old was renamed away was not shown");
}

/// A directory under the stores that can be listed but not watched (a share with notices off) is
/// recorded once and listed again on a backoff: no poll forgets the listings under it, starts its
/// watch again or builds its wish again for it, and a write in it is still shown (review of
/// AM-2026-12-02-258 (4)).
#[cfg(windows)]
#[test]
fn a_store_that_can_be_listed_but_not_watched_is_tried_again_on_a_backoff_not_on_every_poll() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    settle();
    let store = home.path().join("orchestrate/proj").join(WISH);
    crate::base::watch::Watch::cannot_watch(&store);
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    polls(&mut poller, &mut snapshot, 3);
    crate::base::listing::take_test_work();
    polls(&mut poller, &mut snapshot, 8);
    let work = crate::base::listing::take_test_work();
    let count = |kind: &str| work.get(kind).copied().unwrap_or(0);
    let (followed, built) = (count("watch followed"), count("wish built"));
    assert_eq!((followed, built), (0, 0), "eight polls started {followed} watches again and built the wish {built} times while its store could not be watched");
    let rescans = poller.take_rescans();
    let unwatched = rescans.iter().filter(|event| event.contains("cannot watch")).count();
    assert_eq!(unwatched, 1, "the store that cannot be watched is recorded once: {rescans:?}");
    write(&store.join("units.tsv"), &units("merged"));
    let shown = poll_until(&mut poller, &mut snapshot, |s| unit_state(s).as_deref() == Some("merged"));
    assert!(shown, "a write in the store that cannot be watched showed {:?}", snapshot.as_ref().map(unit_state));
}

/// Whether the first unit of the wish of `session` shows a report, and how many units it shows.
fn report_and_units(snapshot: &Snapshot, session: &str) -> (bool, Option<usize>) {
    let wish = snapshot.wishes.iter().find(|wish| wish.session == session);
    let report = wish.and_then(|wish| wish.units.first()).is_some_and(|unit| unit.report.is_some());
    (report, wish.map(|wish| wish.units.len()))
}

/// On a share with notices off, the stores' root and every directory under it can be listed but
/// not watched. A project and a store's reports made after the first poll are shown by the next
/// try of the watches that cannot start, which lists again what was kept as missing
/// (AM-2026-12-02-260 (1)).
#[cfg(windows)]
#[test]
fn a_project_and_reports_made_where_nothing_can_be_watched_are_shown_by_the_next_try() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    let later = "w-1762682400001-b00000";
    write(&home.path().join("goals/s1.json"), &format!(r#"{{"wish":"later","wish_id":"{later}","project":"later","status":"active"}}"#));
    let stores = home.path().join("orchestrate");
    let (store, made) = (stores.join("proj").join(WISH), stores.join("later").join(later));
    for dir in [&stores, &stores.join("proj"), &store, &store.join("reports"), &stores.join("later"), &made] {
        crate::base::watch::Watch::cannot_watch(dir);
    }
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    // The first poll, and the first try of the stores' root and of the store's watch.
    polls(&mut poller, &mut snapshot, 3);
    write(&store.join("reports/a1.md"), "report\n");
    write(&made.join("units.tsv"), &units("built"));
    // The next try of the stores' root, then of the store's watch.
    polls(&mut poller, &mut snapshot, 2);
    let shown = snapshot.unwrap();
    let (report, units) = (report_and_units(&shown, "s0").0, report_and_units(&shown, "s1").1);
    assert_eq!((report, units), (true, Some(1)), "by the next try the report made in the store showed {report} and the project made after the first poll showed units {units:?}");
}

/// A goal with no wish id keeps its store at its project's directory, which the stores' root's
/// listing shows. Where that root cannot be watched, such a store made after the first poll is
/// shown by the root's next try, which lists the root again (AM-2026-12-02-260 (1)).
#[cfg(windows)]
#[test]
fn a_store_without_a_wish_id_made_where_the_stores_cannot_be_watched_is_shown_by_the_next_try() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    write(&home.path().join("goals/s1.json"), r#"{"wish":"older","project":"old","status":"active"}"#);
    let stores = home.path().join("orchestrate");
    crate::base::watch::Watch::cannot_watch(&stores);
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    // The first poll, and the first try of the stores' root.
    polls(&mut poller, &mut snapshot, 3);
    write(&stores.join("old/units.tsv"), &units("built"));
    // The next try of the stores' root.
    polls(&mut poller, &mut snapshot, 1);
    let units = report_and_units(snapshot.as_ref().unwrap(), "s1").1;
    assert_eq!(units, Some(1), "by the next try of the stores' root the store made at project old showed units {units:?}");
}

/// A store's reports made after the store was first listed and before its watch started are
/// shown: the watch, as it starts, lists its directory again, and a directory that came forgets
/// what was kept as missing there (review of AM-2026-12-02-258 (1), AM-2026-12-02-260 (1)).
#[cfg(windows)]
#[test]
fn reports_made_before_their_stores_watch_started_are_shown() {
    let home = tempfile::tempdir().unwrap();
    open_wish(home.path(), &init());
    settle();
    let mut poller = Poller::new(home.path());
    let mut snapshot = None;
    polls(&mut poller, &mut snapshot, 1);
    write(&home.path().join("orchestrate/proj").join(WISH).join("reports/a1.md"), "report\n");
    let shown = poll_until(&mut poller, &mut snapshot, |s| report_and_units(s, "s0").0);
    assert!(shown, "the report made before the store's watch started was not shown");
}
