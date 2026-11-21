pub mod ort;
pub mod tokenizer;
pub mod infer;
pub mod router;
pub mod curate;
pub mod train;
pub mod shadow;
pub mod pipeline;
mod distill;
mod evaluation;

use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[track_caller]
pub fn home_from_env() -> crate::base::Res<PathBuf> {
    crate::base::data_home()
}

pub use crate::base::laya_dir;
pub(crate) use distill::install_receipt_reader;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
struct Candidate {
    model_hash: String,
    calibration_sha256: String,
}

#[derive(Deserialize)]
struct CalibrationEvidence {
    candidate: Candidate,
    model_version_sha256: String,
    dataset_sha256: String,
    dataset_path: String,
    seed: u64,
    assignment_sha256: String,
    pairs_total: usize,
    calibration_pairs: usize,
    heldout_pairs: usize,
    calibration_scored: usize,
    heldout_scored: usize,
    ece_bins: usize,
    temperature: f64,
    temperature_at_grid_edge: bool,
    ece_before: f64,
    ece_after: f64,
}

#[derive(Serialize, Deserialize, Default)]
struct RoutingComparison {
    samples: usize,
    laya_matches: usize,
    current_matches: usize,
}

#[derive(Deserialize)]
struct RoutingEvidence {
    #[serde(flatten)]
    report: shadow::EvalReport,
    candidate: Candidate,
    routing_comparison: RoutingComparison,
}

fn evidence<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

impl Candidate {
    fn filename(&self) -> String {
        format!("{}-{}-acceptance.json", self.model_hash, self.calibration_sha256)
    }

    fn report_dir(home: &Path) -> PathBuf {
        laya_dir(home).join("eval/candidates")
    }
}

fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn model_version_sha256(version: &str) -> String {
    digest(version.as_bytes())
}

fn model_dir(home: &Path, config: &router::RouterConfig) -> PathBuf {
    config.model_dir.clone().unwrap_or_else(|| laya_dir(home).join("model"))
}

fn calibration_path(model_dir: &Path, config: &router::RouterConfig) -> PathBuf {
    config.calibration.clone().unwrap_or_else(|| model_dir.join("calibration.json"))
}

impl CalibrationEvidence {
    fn improved(&self, out: &Path, candidate: &Candidate, version: &str, temperature: f64) -> bool {
        self.candidate == *candidate
            && self.model_version_sha256 == model_version_sha256(version)
            && self.seed == distill::SEED
            && is_digest(&self.assignment_sha256)
            && self.calibration_pairs.checked_add(self.heldout_pairs) == Some(self.pairs_total)
            && self.calibration_scored > 0
            && self.calibration_scored <= self.calibration_pairs
            && self.heldout_scored > 0
            && self.heldout_scored <= self.heldout_pairs
            && self.ece_bins == distill::BINS
            && self.temperature == temperature
            && self.temperature > f64::exp(-4.0)
            && self.temperature < f64::exp(4.0)
            && !self.temperature_at_grid_edge
            && (0.0..=1.0).contains(&self.ece_before)
            && (0.0..self.ece_before).contains(&self.ece_after)
            && is_digest(&self.dataset_sha256)
            && self.dataset_path == format!("datasets/{}.jsonl", self.dataset_sha256)
            && ort::sha256_file(&out.join(&self.dataset_path)).is_ok_and(|hash| hash == self.dataset_sha256)
    }
}

fn is_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn require_promotion_evidence(home: &Path, config: &router::RouterConfig) -> Res<RoutingEvidence> {
    let dir = model_dir(home, config);
    let installed = (|| {
        let (model, model_hash) = ort::verify_dir_with_hash(&dir).ok()?;
        let (calibration, calibration_sha256) = infer::read_calibration(&calibration_path(&dir, config)).ok()?;
        if calibration.model_version != model.model_version {
            return None;
        }
        let routing = calibration.types.get(router::DecisionKind::Routing.as_str())?;
        if routing.labels != router::DecisionKind::Routing.labels() {
            return None;
        }
        Some((Candidate { model_hash, calibration_sha256 }, model.model_version, routing.temperature))
    })();
    let out = laya_dir(home).join("distill");
    let improved = installed.as_ref().is_some_and(|(candidate, version, temperature)| {
        evidence::<CalibrationEvidence>(&out.join("calibration.json"))
            .is_some_and(|row| row.improved(&out, candidate, version, *temperature))
    });
    let comparable = installed.as_ref().and_then(|(candidate, _, _)| {
        evidence::<RoutingEvidence>(&Candidate::report_dir(home).join(candidate.filename()))
            .filter(|row| {
                let counts = &row.routing_comparison;
                row.candidate == *candidate
                    && row.report.model_hash == candidate.model_hash
                    && row.report.split == "acceptance"
                    && counts.samples > 0
                    && counts.laya_matches <= counts.samples
                    && counts.current_matches <= counts.laya_matches
            })
    });
    let mut missing = Vec::new();
    if !improved {
        missing.push("laya/distill/calibration.json showing improved test-set ECE for the configured model");
    }
    if comparable.is_none() {
        missing.push("a held-out routing comparison from laya eval --split acceptance showing Laya at least matches current routing on realized outcomes");
    }
    match comparable {
        Some(row) if improved => Ok(row),
        _ => Err(Failure::new(
            "laya_pd3_refused",
            format!("provide valid evidence for {}", missing.join(" and ")),
        )),
    }
}
