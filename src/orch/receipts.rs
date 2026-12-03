use crate::base::{self, locks, Failure, Res};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, OpenOptions},
    io::{ErrorKind, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RunRecord {
    pub unit: String,
    pub attempt: String,
    pub started_ms: i64,
    pub ended_ms: i64,
    pub status: String,
}
fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}
fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("invalid_argument", message)
}
fn read_rows<T: DeserializeOwned>(
    path: &Path,
    bytes: std::io::Result<Vec<u8>>,
) -> Res<(Vec<T>, usize, bool)> {
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok((Vec::new(), 0, true)),
        Err(e) => return Err(io(e)),
    };
    let mut rows = Vec::new();
    let mut offset = 0;
    let mut newline = true;
    for (index, line) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
        let terminated = line.ends_with(b"\n");
        if matches!(line, b"\n" | b"\r\n") {
            offset += line.len();
            newline = true;
            continue;
        }
        match serde_json::from_slice(line) {
            Ok(row) => rows.push(row),
            Err(_) if !terminated => break,
            Err(e) => return Err(invalid(format!("{}:{}: {e}", path.display(), index + 1))),
        }
        offset += line.len();
        newline = terminated;
    }
    Ok((rows, offset, newline))
}

fn append_row<T: Serialize>(path: &Path, record: &T, offset: usize, newline: bool) -> Res<()> {
    let mut line = Vec::new();
    if !newline {
        line.push(b'\n');
    }
    serde_json::to_writer(&mut line, record).map_err(|e| invalid(e.to_string()))?;
    line.push(b'\n');
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io)?;
    if file.metadata().map_err(io)?.len() != offset as u64 {
        file.set_len(offset as u64).map_err(io)?;
    }
    file.seek(SeekFrom::End(0)).map_err(io)?;
    file.write_all(&line).map_err(io)?;
    file.sync_data().map_err(io)
}

pub fn record_run(store: &Path, record: &RunRecord) -> Res<()> {
    let _guard = locks::lock_runs(store, "record_run")?;
    let path = store.join("receipts/runs.jsonl");
    crate::storage::archive::restore(&path).map_err(io)?;
    let (_, offset, newline) = read_rows::<RunRecord>(&path, crate::storage::archive::read(&path))?;
    append_row(&path, record, offset, newline)
}
pub fn read_runs(store: &Path) -> Res<Vec<RunRecord>> {
    let path = store.join("receipts/runs.jsonl");
    Ok(read_rows(&path, crate::storage::archive::read(&path))?.0)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Concurrency {
    pub mean: f64,
    pub peak: u64,
    pub cap: u64,
    pub window_ms: i64,
}
pub fn concurrency(runs: &[RunRecord], window: (i64, i64), cap: u64) -> Concurrency {
    let length = window.1.saturating_sub(window.0).max(0);
    let mut result = Concurrency {
        mean: 0.0,
        peak: 0,
        cap,
        window_ms: length,
    };
    if length == 0 {
        return result;
    }
    let mut changes = Vec::new();
    let mut area = 0_i128;
    for run in runs {
        let start = run.started_ms.max(window.0);
        let end = run.ended_ms.min(window.1);
        if end > start {
            area += i128::from(end) - i128::from(start);
            changes.push((start, 1_i64));
            changes.push((end, -1_i64));
        }
    }
    changes.sort_unstable(); // ends precede starts at equal timestamps
    let mut current = 0_i64;
    for (_, change) in changes {
        current += change;
        result.peak = result.peak.max(current as u64);
    }
    result.mean = area as f64 / length as f64;
    result
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UnitClock {
    pub unit: String,
    pub first_ms: i64,
    pub verified_ms: i64,
    pub wall_ms: i64,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Receipts {
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub total_ms: i64,
    pub verified_units: usize,
    pub per_unit_ms: Option<f64>,
    pub units: Vec<UnitClock>,
    pub concurrency: Concurrency,
    pub runs: usize,
    #[serde(default)]
    pub attempts: Value,
    #[serde(default)]
    pub attempt_usage: Value,
}

// Parse the UTC millisecond timestamps emitted by base::now_iso.
pub(crate) use crate::base::parse_timestamp;

fn accept_tracks(store: &Path) -> Res<HashSet<String>> {
    let path = store.join("modules.md");
    match crate::base::read_view::read_to_string(&path) {
        Ok(text) => {
            #[cfg(test)]
            super::evidence::read_count::map();
            let map = super::parse_map(&text).map_err(invalid)?;
            Ok(map.modules.into_iter().map(|module| module.id).collect())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(HashSet::new()),
        Err(e) => Err(io(e)),
    }
}

pub fn compute(store: &Path, cap: u64) -> Res<Receipts> {
    let all = super::read_units(store)?;
    let runs = read_runs(store)?;
    let standing: Vec<_> = all.iter().filter(|u| u.superseded_by().is_none()).collect();
    let tracks = if standing.is_empty() { HashSet::new() } else { accept_tracks(store)? };
    let mut first_by_id = HashMap::new();
    for unit in &all {
        first_by_id.entry(unit.id.as_str()).or_insert(unit);
    }
    let mut verified = Vec::new();
    let mut unverified_modules = HashSet::new();
    for &unit in &standing {
        let rows = super::evidence(store, &unit.id)?;
        let needs_accept = tracks.contains(&first_by_id[unit.id.as_str()].track);
        if super::derive_unit_state(store, &unit.id, &rows, needs_accept) == "verified" {
            let ts = &rows.last().expect("verified requires evidence").ts;
            let time = parse_timestamp(ts)
                .ok_or_else(|| invalid(format!("invalid evidence timestamp: {ts}")))?;
            verified.push((unit, time));
        } else {
            unverified_modules.insert(unit.track.as_str());
        }
    }
    let n = verified.len();
    let mut units = Vec::new();
    for (unit, time) in &verified {
        let first = runs
            .iter()
            .filter(|r| {
                all.iter().any(|u| {
                    u.id == r.unit
                        && super::standing_unit(&all, u)
                            .is_some_and(|standing| standing.id == unit.id)
                })
            })
            .map(|r| r.started_ms)
            .min();
        if let Some(first) = first {
            units.push(UnitClock {
                unit: unit.id.clone(),
                first_ms: first,
                verified_ms: *time,
                wall_ms: time.saturating_sub(first),
            });
        }
    }
    let (start, end) = if runs.is_empty() {
        (0, 0)
    } else {
        let start = runs.iter().map(|r| r.started_ms).min().unwrap();
        let end = runs
            .iter()
            .map(|r| r.ended_ms)
            .chain(verified.iter().map(|(_, t)| *t))
            .max()
            .unwrap()
            .max(start);
        (start, end)
    };
    let total = end.saturating_sub(start);
    let attempts = super::attempts::read_latest(store)?;
    let mut verified_modules = HashSet::new();
    if !attempts.is_empty() && !verified.is_empty() {
        verified_modules = verified
            .iter()
            .map(|(unit, _)| unit.track.as_str())
            .filter(|track| !unverified_modules.contains(track))
            .collect();
        if !verified_modules.is_empty() {
            let mut claimed_units = HashSet::new();
            for claim in super::read_claims(store)? {
                verified_modules.remove(claim.module.as_str());
                claimed_units.insert(claim.unit);
            }
            for unit in &all {
                if claimed_units.contains(&unit.id) {
                    verified_modules.remove(unit.track.as_str());
                }
            }
            for unit in standing {
                if verified_modules.contains(unit.track.as_str())
                    && (unit.brief.is_empty()
                        || !fs::read_to_string(&first_by_id[unit.id.as_str()].brief)
                            .is_ok_and(|text| super::parse_brief(&text).is_ok()))
                {
                    verified_modules.remove(unit.track.as_str());
                }
            }
        }
    }
    let attempt_usage = base::metering::attempt_summary(attempts.iter().map(|row| {
        let usage = row.usage.as_ref().map(|u| &u.common);
        (
            row.claim.attempt_id.as_str(),
            row.claim.model.as_str(),
            row.module
                .as_deref()
                .filter(|m| verified_modules.contains(m)),
            usage.and_then(|u| u.input_cached),
            usage.and_then(|u| u.input_uncached),
            usage.and_then(|u| u.output),
            usage.and_then(|u| u.usd),
        )
    }));
    Ok(Receipts {
        window_start_ms: start,
        window_end_ms: end,
        total_ms: total,
        verified_units: n,
        per_unit_ms: (n > 0).then(|| total as f64 / n as f64),
        units,
        concurrency: concurrency(&runs, (start, end), cap),
        runs: runs.len(),
        attempts: serde_json::to_value(attempts).map_err(|e| invalid(e.to_string()))?,
        attempt_usage,
    })
}
pub fn write_receipts(store: &Path, cap: u64) -> Res<PathBuf> {
    let receipts = compute(store, cap)?;
    let path = store.join("receipts.json");
    let data = serde_json::to_vec_pretty(&receipts).map_err(|e| invalid(e.to_string()))?;
    base::atomic_write(&path, &data).map_err(io)?;
    Ok(path)
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RoutingReceipt {
    pub unit: String,
    pub attempt: String,
    pub tier: Option<String>,
    pub effort: Option<String>,
    pub risk: Option<String>,
    pub model_assigned: String,
    pub model_used: Option<String>,
    pub rule: String,
    pub reason: String,
    pub settings_version: Option<String>,
}
pub fn record_routing(store: &Path, record: &RoutingReceipt) -> Res<()> {
    let _guard = locks::lock_routing(store, "record_routing")?;
    let path = store.join("receipts/routing.jsonl");
    let (_, offset, newline) = read_rows::<RoutingReceipt>(&path, fs::read(&path))?;
    append_row(&path, record, offset, newline)
}
pub fn read_routing(store: &Path) -> Res<Vec<RoutingReceipt>> {
    let path = store.join("receipts/routing.jsonl");
    Ok(read_rows(&path, fs::read(&path))?.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orch::{attempts, evidence::read_count};
    use std::fmt::Write as _;

    #[test]
    fn receipts_read_shared_store_data_once_for_150_units() {
        let home = tempfile::tempdir().unwrap();
        let store = home.path();
        fs::create_dir(store.join("reports")).unwrap();
        let brief = store.join("brief.md");
        fs::write(&brief, "GOAL fixture\nSCOPE src/fixture.rs\nVERIFY echo ok\n").unwrap();
        fs::write(
            store.join("modules.md"),
            "## measured\nPURPOSE fixture\nPATHS src/\nDEPENDS none\nCONTRACT verify the fixture\nACCEPT check `echo ok`\n",
        )
        .unwrap();
        let mut units = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
        for n in 0..150 {
            let id = format!("u{n:03}");
            writeln!(units, "{id}\tmeasured\tpending\t\t\t\t{}", brief.display()).unwrap();
            fs::write(
                store.join(format!("reports/{id}.evidence.tsv")),
                concat!(
                    "kind\tcommand\texit_code\tcommit\tts\n",
                    "run\tgpt-worker\t0\tfixture\t2026-11-01T00:00:00.000Z\n",
                    "verify\tcheck\t0\tfixture\t2026-11-01T00:00:01.000Z\n",
                    "accept\tcheck\t0\tfixture\t2026-11-01T00:00:02.000Z\n",
                    "review\tclaude-reviewer\t0\tfixture\t2026-11-01T00:00:03.000Z\n",
                ),
            )
            .unwrap();
        }
        fs::write(store.join("units.tsv"), units).unwrap();
        attempts::open(
            store,
            &attempts::AttemptOpen {
                unit: Some("u000".into()),
                attempt_id: "period-1".into(),
                stage: "codex".into(),
                role: "worker".into(),
                model: "gpt-6.1-terra".into(),
                effort: "high".into(),
                reason: "fixture".into(),
                claimed_ms: 1,
            },
        )
        .unwrap();
        attempts::settle(
            store,
            "period-1",
            attempts::AttemptEnd::Completed,
            &attempts::Usage {
                input_cached: Some(1),
                input_uncached: Some(2),
                output: Some(3),
                ..Default::default()
            },
        )
        .unwrap();
        read_count::take();
        let receipt = compute(store, 4).unwrap();
        assert_eq!(receipt.verified_units, 150, "the scan must retain every verified unit");
        assert_eq!(
            receipt.attempt_usage["by_verified_module"]["measured"]["codex"]["gpt-6.1-terra"]["output"],
            3,
            "the report must retain usage attribution for a verified module",
        );
        assert_eq!(
            read_count::take(),
            (150, 1),
            "receipts must read each unit's evidence and the shared module map only once",
        );
    }
}
