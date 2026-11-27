use crate::{perf_support::workload, release_support};
use serde_json::{json, Value};
use std::{fs, path::Path};

pub const PERF: &str = "tests/desktop-smoke/perf";
const RECORD: &str = "tests/desktop-smoke/perf/workload.json";

pub fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = axiom::base::proc::cmd("git")
        .current_dir(repo)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(out.stdout)
}

pub fn valid_seed(seed: u64) -> bool {
    !matches!(seed, 0 | workload::REGRESSION_SEED | 7919)
}

fn read(path: &Path) -> Result<(Vec<u8>, Value), String> {
    let bytes = fs::read(path).map_err(|e| format!("workload.json: {e}"))?;
    let doc = serde_json::from_slice(&bytes).map_err(|e| format!("workload.json: {e}"))?;
    Ok((bytes, doc))
}

pub fn validate(
    repo: &Path,
    dir: &Path,
    commit: &str,
    rows: u64,
    value: &Value,
) -> Result<(), String> {
    if !value.is_object() {
        return Err("missing workload".into());
    }
    if value["rows"].as_u64() != Some(rows) {
        return Err(format!("workload rows differ from large_rows ({rows})"));
    }
    if !value["seed"].as_u64().is_some_and(valid_seed) {
        return Err("workload seed is missing or burned".into());
    }
    let hash = value["sha256"].as_str().unwrap_or("");
    if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("invalid workload sha256".into());
    }
    let (bytes, record) = read(&dir.join("workload.json"))?;
    if record["sha256"] != value["sha256"] {
        return Err("workload sha256 differs from workload.json".into());
    }
    if record != *value {
        return Err("workload differs from workload.json".into());
    }
    if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("invalid workload evidence commit".into());
    }
    if git(repo, &["cat-file", "blob", &format!("{commit}:{RECORD}")]).as_deref()
        != Ok(bytes.as_slice())
    {
        return Err("workload.json is not tracked byte for byte at evidence commit".into());
    }
    let draw_head = record["head"].as_str().unwrap_or("");
    if !matches!(draw_head.len(), 40 | 64)
        || !draw_head.bytes().all(|c| c.is_ascii_hexdigit())
        || draw_head == commit
        || git(repo, &["merge-base", "--is-ancestor", draw_head, commit]).is_err()
    {
        return Err("workload record must predate measurement commit".into());
    }
    Ok(())
}

pub fn committed(repo: &Path, rows: u64) -> Result<Value, String> {
    let dir = repo.join(PERF);
    let (_, doc) = read(&dir.join("workload.json"))?;
    if !git(repo, &["status", "--porcelain=v1", "--", RECORD])?.is_empty() {
        return Err("workload.json is dirty or untracked".into());
    }
    validate(repo, &dir, &release_support::commit(repo), rows, &doc)?;
    if doc["source_id"].as_str() != Some(release_support::source_id(repo)?.as_str()) {
        return Err("workload source_id differs".into());
    }
    Ok(doc)
}

pub fn record(
    repo: &Path,
    output: &Path,
    seed: u64,
    supersedes: Option<&str>,
) -> Result<(), String> {
    if !valid_seed(seed) {
        return Err("seed is zero or burned".into());
    }
    let path = repo.join(RECORD);
    if path.exists() && path == output {
        let (_, prev) = read(&path)?;
        if prev["seed"].as_u64() == Some(seed) {
            return Err("seed is already recorded".into());
        }
        let old = git(repo, &["log", "-1", "--format=%H", "--", RECORD])?;
        let old = std::str::from_utf8(&old).map_err(|e| e.to_string())?.trim();
        if old.is_empty()
            || supersedes != Some(old)
            || !git(repo, &["status", "--porcelain=v1", "--", RECORD])?.is_empty()
        {
            return Err(
                "workload.json exists; supply the clean record's commit to supersede".into(),
            );
        }
    }
    let temp = release_support::isolated_home();
    let w = workload::workload(temp.path(), workload::HELDOUT_ROWS, seed);
    let doc = json!({"rows":w.rows,"seed":w.seed,"sha256":w.sha256,
        "drawn_at":axiom::base::now_iso(),"head":release_support::commit(repo),
        "source_id":release_support::source_id(repo)?});
    let parent = output.parent().ok_or("workload output has no parent")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut file, &doc).map_err(|e| e.to_string())?;
    file.persist(output).map_err(|e| e.to_string())?;
    Ok(())
}
