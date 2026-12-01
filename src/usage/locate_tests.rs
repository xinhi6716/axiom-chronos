//! The desktop asks for one session's ledger at a time, one per engine tick, while any open wish
//! has none (AM-2026-12-02-252). Each ledger must cost what that session has, not what the home has.
use super::*;
use serde_json::json;

/// Writes `text` to `path`, last changed an hour ago.
fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    let hour_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(hour_ago).unwrap();
}

/// A home with `n` sessions, each with a stream log and a goal, and no transcripts.
fn home_of(n: usize) -> (tempfile::TempDir, Locations) {
    let dir = tempfile::tempdir().unwrap();
    let locations = Locations {
        home: dir.path().join("home"),
        projects: dir.path().join("projects"),
    };
    for i in 0..n {
        let session = format!("s{i}");
        let init = json!({"type":"system","subtype":"init","session_id":session,"cwd":format!("E:\\p{i}")});
        let result = json!({"type":"result","total_cost_usd":0.1});
        write(
            &locations.home.join("logs").join(format!("20261109-1000{i:02}-wish.jsonl")),
            &format!("{init}\n{result}\n"),
        );
        write(
            &locations.home.join("goals").join(format!("{session}.json")),
            &json!({"wish":"w","status":"active"}).to_string(),
        );
    }
    (dir, locations)
}

/// A log that names no session, as a failed launch leaves with only its provenance line, is read
/// once while it stays unchanged, not again for every session's ledger.
#[test]
fn a_log_with_no_session_is_read_once() {
    let (_dir, locations) = home_of(6);
    write(
        &locations.home.join("logs").join("20261109-100099-wish.jsonl"),
        "{\"type\":\"provenance\"}\n",
    );
    ledger(&locations, Some("s0")).unwrap();
    take_test_reads();
    ledger(&locations, Some("s1")).unwrap();
    let (reads, _, _) = take_test_reads();
    assert_eq!(reads, 0, "the second session's ledger read {reads} unchanged logs with no session again");
}

/// A session's ledger finds its goal by its name rather than by listing every goal.
#[test]
fn a_session_ledger_lists_only_the_logs() {
    let (_dir, locations) = home_of(6);
    take_test_reads();
    let own = ledger(&locations, Some("s1")).unwrap();
    let (_, _, listings) = take_test_reads();
    assert_eq!(own.cwd.as_deref(), Some("E:\\p1"), "the ledger is the session's own");
    assert_eq!(listings, 1, "the session's ledger listed {listings} directories, not only the logs");
}

#[test]
fn a_session_ledger_rereads_no_unchanged_log_and_looks_only_for_its_own_transcript() {
    let (_dir, locations) = home_of(6);
    ledger(&locations, Some("s0")).unwrap();
    take_test_reads();
    let next = ledger(&locations, Some("s1")).unwrap();
    let (reads, lookups, _) = take_test_reads();
    assert_eq!(next.cwd.as_deref(), Some("E:\\p1"), "the ledger is the second session's own");
    assert_eq!(
        reads, 0,
        "the second session's ledger read {reads} unchanged logs again to find its own"
    );
    assert_eq!(
        lookups, 1,
        "the second session's ledger looked for {lookups} transcripts, not only its own"
    );
}
