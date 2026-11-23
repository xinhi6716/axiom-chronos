use super::ResearchSeams;

#[test]
fn production_seams_install_paper_without_vault() {
    let mut guard = super::hold_curl_for_test();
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
    let mut guard = super::hold_curl_for_test();
    guard.replace(Some(std::ffi::OsStr::new("invalid-json")));
    let tmp = tempfile::tempdir().unwrap();
    let seams = ResearchSeams::production(tmp.path());
    assert!(seams.snapshot_consumer.is_none());
    assert!(seams.vault.is_none());
}

#[test]
fn production_seams_skip_paper_when_curl_command_is_missing() {
    let mut guard = super::hold_curl_for_test();
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("nonexistent-curl-executable");
    guard.replace(Some(std::ffi::OsStr::new(
        &serde_json::to_string(&[missing]).unwrap(),
    )));
    let seams = ResearchSeams::production(tmp.path());
    assert!(seams.snapshot_consumer.is_none());
    assert!(seams.vault.is_none());
}
