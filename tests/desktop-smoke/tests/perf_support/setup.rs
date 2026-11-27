use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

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
