use super::{json_bytes, BINS, SEED};
use crate::{
    base::Res,
    laya::{digest, is_digest, model_version_sha256, Candidate},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufRead, BufReader},
    path::Path,
};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Partition {
    Fit,
    CalibrationTest,
    RoutingAcceptance,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Assignment {
    pub(super) pair: String,
    pub(super) partition: Partition,
    pub(super) scored: bool,
}

#[derive(Deserialize, Serialize)]
pub(super) struct WeightTraining {
    pub(super) status: String,
    pub(super) reason: String,
}

#[derive(Deserialize, Serialize)]
pub(in crate::laya) struct CalibrationReport {
    pub(super) seed: u64,
    pub(super) assignment_sha256: String,
    pub(super) assignments: Vec<Assignment>,
    pub(super) batch_sha256: String,
    pub(super) model_version_sha256: Option<String>,
    pub(super) candidate: Option<Candidate>,
    pub(super) dataset_sha256: String,
    pub(super) dataset_path: String,
    pub(super) pairs_total: usize,
    pub(super) calibration_pairs: usize,
    pub(super) heldout_pairs: usize,
    pub(super) routing_acceptance_pairs: usize,
    pub(super) calibration_scored: usize,
    pub(super) heldout_scored: usize,
    pub(super) ece_bins: usize,
    pub(super) temperature: Option<f64>,
    pub(super) temperature_at_grid_edge: Option<bool>,
    pub(super) ece_before: Option<f64>,
    pub(super) ece_after: Option<f64>,
    pub(super) weight_training: WeightTraining,
}

pub(super) fn assignment_digest(assignments: &[Assignment]) -> Res<String> {
    Ok(digest(&json_bytes(&(SEED, assignments))?))
}

pub(super) fn batch_digest(dataset: &str, assignment: &str) -> Res<String> {
    Ok(digest(&json_bytes(&(dataset, assignment))?))
}

pub(super) fn dataset_path(sha256: &str) -> String {
    format!("datasets/{sha256}/dataset.jsonl")
}

impl CalibrationReport {
    pub(in crate::laya) fn improved(
        &self,
        out: &Path,
        candidate: &Candidate,
        version: &str,
        temperature: f64,
    ) -> bool {
        self.candidate.as_ref() == Some(candidate)
            && self.model_version_sha256.as_ref() == Some(&model_version_sha256(version))
            && self.ece_bins == BINS
            && self.temperature == Some(temperature)
            && temperature > f64::exp(-4.0)
            && temperature < f64::exp(4.0)
            && self.temperature_at_grid_edge == Some(false)
            && self.ece_before.zip(self.ece_after).is_some_and(|(before, after)| {
                (0.0..=1.0).contains(&before) && (0.0..before).contains(&after)
            })
            && self.valid_batch(out)
    }

    fn valid_batch(&self, out: &Path) -> bool {
        if self.seed != SEED
            || self.assignments.len() != self.pairs_total
            || !is_digest(&self.dataset_sha256)
            || self.dataset_path != dataset_path(&self.dataset_sha256)
        {
            return false;
        }

        let mut pairs = [0; 3];
        let mut scored = [0; 3];
        for row in &self.assignments {
            if !is_digest(&row.pair) {
                return false;
            }
            let index = row.partition as usize;
            pairs[index] += 1;
            scored[index] += usize::from(row.scored);
        }
        pairs == [self.calibration_pairs, self.heldout_pairs, self.routing_acceptance_pairs]
            && scored == [self.calibration_scored, self.heldout_scored, 0]
            && self.calibration_scored > 0
            && self.heldout_scored > 0
            && assignment_digest(&self.assignments).is_ok_and(|hash| hash == self.assignment_sha256)
            && batch_digest(&self.dataset_sha256, &self.assignment_sha256)
                .is_ok_and(|hash| hash == self.batch_sha256)
            && self.verify_dataset(&out.join(&self.dataset_path)).unwrap_or(false)
    }

    fn verify_dataset(&self, path: &Path) -> io::Result<bool> {
        let mut file = BufReader::new(File::open(path)?);
        let mut hash = Sha256::new();
        let mut line = Vec::new();
        for _ in &self.assignments {
            line.clear();
            if file.read_until(b'\n', &mut line)? == 0
                || serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&line).is_err()
            {
                return Ok(false);
            }
            hash.update(&line);
        }
        Ok(file.fill_buf()?.is_empty() && format!("{:x}", hash.finalize()) == self.dataset_sha256)
    }
}
