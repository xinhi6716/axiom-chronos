use super::ResearchSeams;

#[test]
fn no_curl_test_starts_while_another_curl_test_body_runs() {
    use std::{sync::mpsc, time::Duration};
    let body = super::curl_test_body();
    let (entered, observed) = mpsc::channel();
    let other = std::thread::spawn(move || {
        let other = super::curl_test_body();
        drop(super::hold_curl(&other));
        entered.send(()).unwrap();
    });
    drop(super::hold_curl(&body));
    let inside_window = observed.recv_timeout(Duration::from_millis(300));
    drop(body);
    other.join().unwrap();
    assert!(
        inside_window.is_err(),
        "another CURL_ENV test took CURL_ENV while this test's body was still running"
    );
}

#[test]
fn production_seams_install_paper_without_vault() {
    let body = super::curl_test_body();
    let mut guard = super::hold_curl(&body);
    let executable = std::env::current_exe().unwrap();
    guard.replace(Some(std::ffi::OsStr::new(
        &serde_json::to_string(&[executable]).unwrap(),
    )));
    let tmp = tempfile::tempdir().unwrap();
    let seams = ResearchSeams::production(tmp.path());
    assert_eq!(seams.snapshot_consumer.unwrap().name(), "paper");
    assert!(seams.vault.is_none());
}

#[test]
fn production_seams_skip_paper_when_curl_config_is_invalid() {
    let body = super::curl_test_body();
    let mut guard = super::hold_curl(&body);
    guard.replace(Some(std::ffi::OsStr::new("invalid-json")));
    let tmp = tempfile::tempdir().unwrap();
    let seams = ResearchSeams::production(tmp.path());
    assert!(seams.snapshot_consumer.is_none());
    assert!(seams.vault.is_none());
}

#[test]
fn production_seams_skip_paper_when_curl_command_is_missing() {
    let body = super::curl_test_body();
    let mut guard = super::hold_curl(&body);
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("nonexistent-curl-executable");
    guard.replace(Some(std::ffi::OsStr::new(
        &serde_json::to_string(&[missing]).unwrap(),
    )));
    let seams = ResearchSeams::production(tmp.path());
    assert!(seams.snapshot_consumer.is_none());
    assert!(seams.vault.is_none());
}
