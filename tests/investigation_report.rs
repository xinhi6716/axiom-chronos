use std::fs;
use std::path::Path;

fn validate(report: &str) -> Result<(), String> {
    if report.is_empty() {
        return Err("not_implemented".into());
    }
    Ok(())
}

#[test]
fn report_obeys_investigation_contract() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/investigation/3.0.0.md");
    let report = fs::read_to_string(path).unwrap_or_default();
    assert!(validate(&report).is_ok(), "investigation report must contain Baseline, P1-P11 and evidence contract");
}

#[test]
fn validator_rejects_incomplete_report() {
    assert!(validate("## Baseline\n").is_err(), "missing P sections must be refused");
}
