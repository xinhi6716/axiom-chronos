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

/// The logs a ledger for `session` finds, or none when it finds no records.
fn logs_of(locations: &Locations, session: &str) -> usize {
    locate(locations, Some(session)).map_or(0, |(_, run)| run.logs.len())
}

/// A run's process creates its log, writes its provenance line and holds the log until the run
/// ends; NTFS lists a held file as a reader last saw it, so its listing stays as it was when the
/// first ledger read it although the init line comes after (AM-2026-12-02-256 (1)).
#[cfg(windows)]
#[test]
fn a_held_log_identified_before_its_init_line_is_identified_once_the_line_is_written() {
    use std::io::Write;
    let (_dir, locations) = home_of(2);
    let path = locations.home.join("logs").join("20261109-100099-wish.jsonl");
    let mut writer = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
    writer.write_all(b"{\"type\":\"provenance\"}\n").unwrap();
    writer.set_modified(SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
    // A reader's close shows the provenance line in the listing, as the ledger's own read would.
    drop(std::fs::File::open(&path).unwrap());
    assert_eq!(logs_of(&locations, "s9"), 0, "before its init line the log names no session");
    let init = json!({"type":"system","subtype":"init","session_id":"s9","cwd":"E:\\p9"});
    writer.write_all(format!("{init}\n").as_bytes()).unwrap();
    assert_eq!(
        logs_of(&locations, "s9"),
        1,
        "the held log identified before its init line is the session's once its writer adds the line"
    );
}

/// A log that could not be read, as when another program holds it, is read again by the next
/// ledger although its listing shows no change (AM-2026-12-02-256 (1)).
#[test]
fn a_log_that_could_not_be_read_is_identified_by_the_next_ledger() {
    let (_dir, locations) = home_of(2);
    let path = locations.home.join("logs").join("20261109-100001-wish.jsonl");
    let Some(denied) = deny_reads(&path) else { return };
    assert_eq!(logs_of(&locations, "s1"), 0, "a log that cannot be read is not the session's");
    drop(denied);
    assert_eq!(logs_of(&locations, "s1"), 1, "the log unreadable for the last ledger is the session's once it can be read");
}

/// Keeps others from reading `path` until it drops, as a virus scan or a sync client may; `None`
/// where reads cannot be denied (a unix test run as root).
fn deny_reads(path: &Path) -> Option<impl Drop> {
    struct Denied {
        _held: Option<std::fs::File>,
        #[cfg(unix)]
        path: PathBuf,
    }
    impl Drop for Denied {
        fn drop(&mut self) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o644));
            }
        }
    }
    #[cfg(windows)]
    let denied = {
        use std::os::windows::fs::OpenOptionsExt;
        // Shares writing and deleting (FILE_SHARE_WRITE | FILE_SHARE_DELETE), not reading.
        let held = std::fs::OpenOptions::new().read(true).share_mode(2 | 4).open(path).unwrap();
        Denied { _held: Some(held) }
    };
    #[cfg(unix)]
    let denied = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0)).unwrap();
        Denied { _held: None, path: path.to_path_buf() }
    };
    std::fs::read(path).is_err().then_some(denied)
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
