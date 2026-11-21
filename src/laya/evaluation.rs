use super::{curate, ort, router, shadow, Candidate, RoutingComparison};
use crate::base::{self, Failure, Res};
use serde::{de::DeserializeOwned, Deserialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{self, BufRead, BufReader},
    path::Path,
};

#[derive(Deserialize)]
struct Observation {
    #[serde(flatten)]
    decision: router::DecisionRecord,
    candidate: Option<Candidate>,
}

struct Outcomes(Vec<curate::Outcome>);

impl curate::OutcomeSource for Outcomes {
    fn name(&self) -> String {
        "verified_outcomes".into()
    }

    fn outcomes(&self) -> Res<Vec<curate::Outcome>> {
        Ok(self.0.clone())
    }
}

fn read_receipts<T: DeserializeOwned>(dir: &Path, name: &str) -> Res<Vec<T>> {
    let file = match File::open(dir.join(name)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Failure::new("io", format!("{name}: {e}"))),
    };
    let mut reader = BufReader::new(file);
    let mut rows = Vec::new();
    let mut line = Vec::new();
    let mut number = 0_u64;
    loop {
        line.clear();
        if reader
            .read_until(b'\n', &mut line)
            .map_err(|e| Failure::new("io", format!("{name}: {e}")))?
            == 0
        {
            return Ok(rows);
        }
        number = number.checked_add(1).ok_or_else(|| {
            Failure::new("invalid_receipt", format!("{name}: line count overflow"))
        })?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        rows.push(serde_json::from_slice(&line).map_err(|_| {
            Failure::new(
                "invalid_receipt",
                format!("{name}:{number}: malformed receipt"),
            )
        })?);
    }
}

fn snapshot(home: &Path) -> Res<(Vec<Observation>, Outcomes)> {
    router::with_config_lock(home, || {
        let dir = base::laya_dir(home);
        let observed = read_receipts::<Observation>(&dir, "decisions.jsonl")?;
        let mut kinds = HashMap::new();
        for row in &observed {
            if row.decision.schema != 1
                || row.decision.id.is_empty()
                || kinds.insert(row.decision.id.as_str(), row.decision.kind).is_some()
            {
                return Err(Failure::new(
                    "invalid_receipt",
                    "decisions.jsonl: invalid schema or duplicate decision identity",
                ));
            }
            if row.candidate.as_ref().is_some_and(|candidate| {
                !super::is_digest(&candidate.model_hash)
                    || !super::is_digest(&candidate.calibration_sha256)
            }) {
                return Err(Failure::new(
                    "invalid_receipt",
                    "decisions.jsonl: invalid candidate identity",
                ));
            }
        }
        let mut latest = BTreeMap::<String, curate::Outcome>::new();
        for row in read_receipts::<curate::Outcome>(&dir, "outcomes.jsonl")? {
            if row.record_id.is_empty()
                || !row.is_verified()
                || kinds.get(row.record_id.as_str())
                    .is_some_and(|kind| !kind.labels().contains(&row.label.as_str()))
            {
                return Err(Failure::new(
                    "invalid_receipt",
                    "outcomes.jsonl: invalid verified outcome for the linked decision kind",
                ));
            }
            if let Some(old) = latest.get(&row.record_id) {
                if old.ts_ms == row.ts_ms && old.label != row.label {
                    return Err(Failure::new(
                        "invalid_receipt",
                        "outcomes.jsonl: conflicting verified labels",
                    ));
                }
                if old.ts_ms >= row.ts_ms {
                    continue;
                }
            }
            latest.insert(row.record_id.clone(), row);
        }
        Ok((observed, Outcomes(latest.into_values().collect())))
    })
}

fn routing_comparison(
    records: &[router::DecisionRecord],
    rows: &[curate::Row],
    model_version: &str,
) -> Option<RoutingComparison> {
    let routing = router::DecisionKind::Routing;
    let mut labels: HashMap<_, _> = rows
        .iter()
        .filter(|row| row.meta.kind == routing)
        .filter_map(|row| {
            Some((
                row.meta.record.as_str(),
                row.expected[routing.as_str()].as_str()?,
            ))
        })
        .collect();
    let mut comparison = RoutingComparison::default();
    let mut answered = false;
    for record in records
        .iter()
        .filter(|r| r.kind == routing && r.mode == "shadow" && r.executed == "claude")
    {
        let Some(actual) = labels.remove(record.id.as_str()) else {
            continue;
        };
        if !routing.labels().contains(&record.claude.as_str()) {
            continue;
        }
        comparison.samples += 1;
        comparison.current_matches += usize::from(record.claude == actual);
        let predicted = record
            .laya
            .as_ref()
            .filter(|side| side.model_version == model_version)
            .map(|side| &side.prediction)
            .filter(|p| p.abstain == super::infer::Abstain::Answer)
            .and_then(|p| p.labels.get(p.top))
            .filter(|label| routing.labels().contains(&label.as_str()));
        answered |= predicted.is_some();
        comparison.laya_matches += usize::from(predicted.is_some_and(|label| label == actual));
    }
    answered.then_some(comparison)
}

pub(super) fn acceptance(
    home: &Path,
    thresholds: &shadow::Thresholds,
    thresholds_sha256: String,
) -> Res<(
    shadow::EvalReport,
    Option<RoutingComparison>,
    Option<Candidate>,
)> {
    let config = router::read_config(home)?;
    let dir = super::model_dir(home, &config);
    let (model, model_hash) = ort::verify_dir_with_hash(&dir)?;
    let calibration = super::calibration_path(&dir, &config);
    let candidate = match std::fs::metadata(&calibration) {
        Ok(_) => {
            let (cal, calibration_sha256) = super::infer::read_calibration(&calibration)?;
            if cal.model_version != model.model_version {
                return Err(Failure::new(
                    "laya_version_mismatch",
                    "calibration and model versions differ",
                ));
            }
            Some(Candidate {
                model_hash: model_hash.clone(),
                calibration_sha256,
            })
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && config.calibration.is_none() => None,
        Err(e) => return Err(Failure::new("io", format!("calibration: {e}"))),
    };
    let (observations, outcomes) = snapshot(home)?;
    let records: Vec<_> = observations
        .into_iter()
        .filter(|row| candidate.is_none() || row.candidate == candidate)
        .map(|row| row.decision)
        .collect();
    let data = curate::curate(&records, &[&outcomes], &curate::CurateSpec::new(0))?;
    let rows = &data.splits[&curate::Split::Acceptance];
    let ids: HashSet<_> = rows.iter().map(|row| row.meta.record.as_str()).collect();
    let records: Vec<_> = records
        .into_iter()
        .filter(|row| ids.contains(row.id.as_str()))
        .collect();
    let comparison = routing_comparison(&records, rows, &model.model_version);
    let report = shadow::EvalReport {
        model_hash,
        split: "acceptance".into(),
        thresholds_sha256,
        metrics: shadow::metrics(&records, &outcomes.0, thresholds.ece_bins),
        ts_ms: base::clock::now_ms(Some(&base::laya_dir(home)))?,
    };
    Ok((report, comparison, candidate))
}
