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
