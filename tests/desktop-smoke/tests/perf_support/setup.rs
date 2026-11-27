use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn executable(repo: &Path, requested: Option<&Path>, _target: Option<&Path>) -> Result<PathBuf, String> {
    let path = requested.filter(|p| p.is_file()).map(Path::to_path_buf)
        .unwrap_or_else(|| repo.join("target/release/chronos.exe"));
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("release executable missing: {}", path.display()))
    }
}

pub fn ready(text: &str) -> bool {
    text.split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|v| v["t"] == "interactive")
}

pub fn check_watch(_name: &str, _check: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    Ok(())
}

pub fn phase_dir(repo: &Path, _phase: &str) -> PathBuf {
    repo.join(super::workload_record::PERF)
}

pub fn run(dir: &Path, operation: impl FnOnce(&Path)) {
    operation(dir);
}

