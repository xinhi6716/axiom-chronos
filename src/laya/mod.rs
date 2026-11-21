pub mod ort;
pub mod tokenizer;
pub mod infer;
pub mod router;
pub mod curate;
pub mod train;
pub mod shadow;
pub mod pipeline;
mod distill;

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

#[derive(Deserialize)]
struct CalibrationEvidence {
    model_version_sha256: String,
    heldout_scored: usize,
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
    model_hash: String,
    split: String,
    routing_comparison: RoutingComparison,
}

fn evidence<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn acceptance_path(home: &Path, model_hash: &str) -> PathBuf {
    laya_dir(home)
        .join("eval")
        .join(format!("{model_hash}-acceptance.json"))
}

fn model_version_sha256(version: &str) -> String {
    format!("{:x}", Sha256::digest(version.as_bytes()))
}

fn require_promotion_evidence(home: &Path, config: &router::RouterConfig) -> Res<String> {
    let model_dir = config
        .model_dir
        .clone()
        .unwrap_or_else(|| laya_dir(home).join("model"));
    let version_digest = ort::read_manifest(&model_dir)
        .ok()
        .map(|manifest| model_version_sha256(&manifest.model_version));
    let model_hash = ort::sha256_file(&model_dir.join("axiom-laya.json")).ok();
    let calibration_path = laya_dir(home).join("distill").join("calibration.json");
    let calibration = evidence::<CalibrationEvidence>(&calibration_path);
    let improved = calibration.as_ref().is_some_and(|row| {
        version_digest.as_ref() == Some(&row.model_version_sha256)
            && row.heldout_scored > 0
            && !row.temperature_at_grid_edge
            && (0.0..=1.0).contains(&row.ece_before)
            && (0.0..row.ece_before).contains(&row.ece_after)
    });
    let comparable = model_hash.as_ref().is_some_and(|hash| {
        evidence::<RoutingEvidence>(&acceptance_path(home, hash)).is_some_and(|row| {
            let counts = row.routing_comparison;
            row.model_hash == *hash
                && row.split == "acceptance"
                && counts.samples > 0
                && counts.laya_matches <= counts.samples
                && counts.current_matches <= counts.laya_matches
        })
    });
    let mut missing = Vec::new();
    if !improved {
        missing.push("laya/distill/calibration.json showing improved test-set ECE for the configured model");
    }
    if !comparable {
        missing.push("a held-out routing comparison from laya eval --split acceptance showing Laya at least matches current routing on realized outcomes");
    }
    match model_hash {
        Some(hash) if missing.is_empty() => Ok(hash),
        _ => Err(Failure::new(
            "laya_pd3_refused",
            format!("provide valid evidence for {}", missing.join(" and ")),
        )),
    }
}
