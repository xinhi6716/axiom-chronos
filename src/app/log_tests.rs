//! A log is measured itself only while a writer holds it: NTFS lists a held log as a reader last
//! saw it until the writer closes it, and any other log changes only by being created, renamed,
//! removed or closed, which its listing shows. A log that has been quiet for long is not measured
//! again on a slower clock (AM-2026-12-02-256 (2)).
use super::log::{refresh, BUDGET};
use crate::base::listing::take_test_stats;
use std::{collections::HashMap, io::Write, path::Path};

const INIT: &[u8] = b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s0\"}\n";
const RESULT: &[u8] = b"{\"type\":\"result\",\"total_cost_usd\":0.1}\n";

/// A log whose writer has closed it, written just now.
fn closed_log(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("20261109-100000-wish.jsonl");
    std::fs::File::create(&path).unwrap().write_all(INIT).unwrap();
    path
}

/// The length a poll gives the log.
fn poll(states: &mut HashMap<std::path::PathBuf, super::log::State>, dir: &Path) -> u64 {
    let mut warnings = Vec::new();
    let runs = refresh(states, dir, &|_| false, BUDGET, &mut warnings, &mut false);
    assert!(warnings.is_empty(), "{warnings:?}");
    runs[0].bytes
}

#[test]
fn a_log_no_writer_holds_is_measured_once_and_again_only_when_its_listing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = closed_log(dir.path());
    let mut states = HashMap::new();
    take_test_stats();
    poll(&mut states, dir.path());
    assert_eq!(take_test_stats(), 1, "a log first seen is asked whether a writer holds it");
    poll(&mut states, dir.path());
    poll(&mut states, dir.path());
    assert_eq!(take_test_stats(), 0, "a log no writer holds is not measured again while its listing is unchanged");
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(RESULT).unwrap();
    let bytes = poll(&mut states, dir.path());
    assert_eq!(bytes, (INIT.len() + RESULT.len()) as u64, "a log written and closed again is seen");
    assert_eq!(take_test_stats(), 1, "a log whose listing changed is asked again");
}

#[test]
fn a_log_that_grows_under_its_open_writer_is_seen_on_the_next_poll() {
    let dir = tempfile::tempdir().unwrap();
    let path = closed_log(dir.path());
    let mut writer = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    let mut states = HashMap::new();
    let before = poll(&mut states, dir.path());
    writer.write_all(RESULT).unwrap();
    let after = poll(&mut states, dir.path());
    assert!(after > before, "the log grew from {before} to {after} bytes under its open writer");
    drop(writer);
}
