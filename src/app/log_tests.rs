//! A log that a live writer may hold is measured itself on every poll while it changes, and only
//! every `RECHECK` once it has long been quiet with its listing showing it as measured
//! (AM-2026-12-02-252: interrupted and blocked wishes were measured on every engine tick).
use super::log::{refresh, BUDGET, RECHECK};
use crate::base::listing::take_test_stats;
use std::{
    collections::HashMap,
    io::Write,
    path::Path,
    time::{Duration, Instant, SystemTime},
};

const INIT: &[u8] = b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s0\"}\n";

/// A closed log of an open wish, last changed an hour ago.
fn quiet_log(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("20261109-100000-wish.jsonl");
    let mut file = std::fs::File::create(&path).unwrap();
    file.write_all(INIT).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
    path
}

/// The length each poll at `at` gives the log, with every log's session open.
fn poll(states: &mut HashMap<std::path::PathBuf, super::log::State>, dir: &Path, at: Instant) -> u64 {
    let mut warnings = Vec::new();
    let runs = refresh(states, dir, &|_| false, &|_| true, BUDGET, &mut warnings, at);
    assert!(warnings.is_empty(), "{warnings:?}");
    runs[0].bytes
}

#[test]
fn a_quiet_log_is_measured_again_only_after_a_recheck() {
    let dir = tempfile::tempdir().unwrap();
    quiet_log(dir.path());
    let (mut states, start) = (HashMap::new(), Instant::now());
    take_test_stats();
    poll(&mut states, dir.path(), start);
    assert_eq!(take_test_stats(), 1, "a log not yet measured is measured");
    poll(&mut states, dir.path(), start + Duration::from_secs(1));
    assert_eq!(take_test_stats(), 0, "a quiet log whose listing shows it as measured is not measured again at once");
    poll(&mut states, dir.path(), start + RECHECK);
    assert_eq!(take_test_stats(), 1, "a quiet log is measured again after a recheck");
}

#[test]
fn a_quiet_log_that_grows_under_its_open_writer_is_seen_within_a_recheck() {
    let dir = tempfile::tempdir().unwrap();
    let path = quiet_log(dir.path());
    let mut writer = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    let (mut states, start) = (HashMap::new(), Instant::now());
    let before = poll(&mut states, dir.path(), start);
    writer.write_all(b"{\"type\":\"result\",\"total_cost_usd\":0.1}\n").unwrap();
    let after = poll(&mut states, dir.path(), start + RECHECK);
    assert!(after > before, "the quiet log grew from {before} to {after} bytes under its open writer");
    drop(writer);
}
