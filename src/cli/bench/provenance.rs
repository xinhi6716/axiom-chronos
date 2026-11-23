use super::{
    measure::measurement_id,
    scorer::verified_units,
    stats::{finite_number, sha256_hex},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

pub fn scoring_fingerprint(data: &Value) -> Option<[&str; 2]> {
    let digest = |name| {
        data["script"]["scoring_inputs"][name]["sha256"]
            .as_str()
            .filter(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
    };
    Some([digest("scorer")?, digest("tariff")?])
}

pub fn alternating_runs(base: &Value, change: &Value) -> Vec<String> {
    let mut reasons = Vec::new();
    if scoring_fingerprint(base).is_none()
        || scoring_fingerprint(base) != scoring_fingerprint(change)
    {
        reasons.push("both sides need the same registered scorer and tariff digests".into());
    }
    let base_runs = base["runs"].as_array();
    let change_runs = change["runs"].as_array();
    let mut ids = BTreeSet::new();
    let mut previous_finish = None;
    let ordered = base_runs.zip(change_runs).is_some_and(|(a, b)| {
        a.len() >= 5
            && a.len() == b.len()
            && a.iter()
                .zip(b)
                .flat_map(|(base, change)| [base, change])
                .all(|run| {
                    let start = finite_number(run.get("started_at"));
                    let finish = finite_number(run.get("finished_at"));
                    let valid = start.zip(finish).is_some_and(|(s, f)| {
                        s > 0.0 && f > s && previous_finish.is_none_or(|end| end <= s)
                    });
                    previous_finish = finish;
                    valid
                })
    });
    if !ordered {
        reasons.push("at least five alternating A/B repeats must be proven by nonoverlapping per-run timestamps".into());
    }
    if !base_runs.zip(change_runs).is_some_and(|(a, b)| {
        a.iter().chain(b).all(|run| {
            run["measurement_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && ids.insert(id))
        })
    }) {
        reasons.push("baseline and after must contain distinct measurements".into());
    }
    reasons
}

pub fn validate_unit_sources(
    result: &Value,
    result_path: &Path,
    root: &Path,
) -> Result<(), String> {
    let parent = result_path
        .parent()
        .ok_or("results artifact has no parent")?;
    let read_path = |p: PathBuf| -> Result<PathBuf, String> {
        let resolved = fs::canonicalize(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        if !resolved.starts_with(root) {
            return Err(format!("evidence outside root: {}", resolved.display()));
        }
        Ok(resolved)
    };
    let read = |p: PathBuf| {
        let p = read_path(p)?;
        fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))
    };
    for run in result["runs"]
        .as_array()
        .ok_or("missing measurement runs")?
    {
        let artifacts = run["artifacts"].as_str().ok_or("missing run artifacts")?;
        let run_dir = read_path(parent.join(artifacts))?;
        let run_name = run_dir
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("missing run directory name")?;
        let registration_path = run_dir.parent().ok_or("missing registration directory")?;
        let bytes = read(registration_path.join("registration.json"))?;
        let digest = sha256_hex(&bytes);
        let registration: Value =
            serde_json::from_slice(&bytes).map_err(|e| format!("invalid registration: {e}"))?;
        if run["registration_sha256"] != json!(digest)
            || run["measurement_id"] != json!(measurement_id(&digest, run_name))
            || registration["claim"] != result["claim"]
            || registration["script"] != result["script"]
            || registration["method"]["scenario"] != result["method"]["scenario"]
            || registration["source"]["command"]
                .as_array()
                .is_none_or(Vec::is_empty)
        {
            return Err(format!(
                "measurement source does not match registration for {artifacts}"
            ));
        }
        for (name, file) in [("scorer", "scorer.py"), ("tariff", "tariff.json")] {
            let bytes = read(registration_path.join("scoring-inputs").join(file))?;
            if json!(sha256_hex(&bytes)) != registration["script"]["scoring_inputs"][name]["sha256"]
            {
                return Err(format!(
                    "{name} digest differs from registration for {artifacts}"
                ));
            }
        }
        let units = read_path(run_dir.join("home/orchestrate/bench/units.tsv"))?;
        if json!(verified_units(&units)?) != run["verified_units"] {
            return Err(format!("verified units differ from store for {artifacts}"));
        }
        let score: Value = serde_json::from_slice(&read(run_dir.join("score.json"))?)
            .map_err(|e| format!("invalid score for {artifacts}: {e}"))?;
        if score != run["score"] {
            return Err(format!("score differs from measurement for {artifacts}"));
        }
    }
    Ok(())
}
