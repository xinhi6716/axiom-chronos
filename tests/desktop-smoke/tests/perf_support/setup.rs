use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// The chronos.exe that F3 measures, from cargo's report to the F3 script (AXIOM_PERF_EXE).
/// f3-run.sh builds it once and records source_id before and after the measured timeline. The measurement
/// itself never runs cargo, because a cargo process inside that timeline voids the run as not quiet
/// (AM-2026-11-28-232). The running-process identity check in App still compares the live image to this file.
pub fn measured_executable(repo: &Path, requested: Option<&Path>, target: Option<&Path>) -> Result<PathBuf, String> {
    let requested = requested.ok_or("AXIOM_PERF_EXE must be cargo's reported executable")?;
    crate::release_support::evidence_exe(repo, Some(requested), |_| script_built(requested, target))
}

fn script_built(requested: &Path, target: Option<&Path>) -> Result<PathBuf, String> {
    let release = target
        .ok_or("CARGO_TARGET_DIR is required")?
        .join("release")
        .canonicalize()
        .map_err(|e| format!("canonical release directory: {e}"))?;
    let exe = requested
        .canonicalize()
        .map_err(|e| format!("canonical AXIOM_PERF_EXE: {e}"))?;
    if exe.parent() != Some(release.as_path())
        || !exe.is_file()
        || !exe.file_name().is_some_and(|s| s.eq_ignore_ascii_case("chronos.exe"))
    {
        return Err("AXIOM_PERF_EXE must be chronos.exe under CARGO_TARGET_DIR/release".into());
    }
    Ok(exe)
}

pub fn ready(text: &str) -> bool {
    let mut first = None;
    for record in text
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        match record["t"].as_str() {
            Some("first_frame") if first.is_none() => first = record["since_start_us"].as_u64(),
            Some("content_ready") => {
                return first
                    .zip(record["since_start_us"].as_u64())
                    .is_some_and(|(first, ready)| ready >= first)
            }
            _ => {}
        }
    }
    false
}

pub fn check_watch(name: &str, check: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    check().map_err(|error| format!("{name}: {error}"))
}

pub fn phase_dir(repo: &Path, phase: &str) -> PathBuf {
    let final_dir = repo.join(super::workload_record::PERF);
    match phase {
        "before" => final_dir.with_file_name("perf-before"),
        "final" => final_dir,
        _ => panic!("unknown performance phase {phase}"),
    }
}

pub fn run(dir: &Path, operation: impl FnOnce(&Path)) {
    let parent = dir.parent().expect("evidence directory needs parent");
    let stage = tempfile::Builder::new()
        .prefix(".perf-stage-")
        .tempdir_in(parent)
        .expect("create sibling evidence staging directory");
    let record = dir.join("workload.json");
    if record.is_file() {
        fs::copy(record, stage.path().join("workload.json")).expect("stage workload record");
    }
    operation(stage.path());
    let backup = tempfile::Builder::new()
        .prefix(".perf-backup-")
        .tempdir_in(parent)
        .expect("create evidence backup directory");
    let previous = backup.path().join("previous");
    let had_previous = dir.exists();
    if had_previous {
        fs::rename(dir, &previous).expect("move previous evidence to backup");
    }
    if let Err(error) = fs::rename(stage.path(), dir) {
        if had_previous {
            if let Err(restore) = fs::rename(&previous, dir) {
                let location = backup.keep();
                panic!(
                    "publish evidence: {error}; restore from {}: {restore}",
                    location.display()
                );
            }
        }
        panic!("publish evidence: {error}");
    }
}
