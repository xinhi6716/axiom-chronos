use super::{ece, json_bytes, Example, ROUTING};
use crate::{
    base::{Failure, Res},
    laya::{infer, ort, router, Candidate},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::Path,
};

pub(super) struct SourceModel<'a> {
    pub(super) version: &'a str,
    pub(super) hashes: &'a BTreeSet<Option<&'a str>>,
}

pub(super) fn matches_all(hashes: &BTreeSet<Option<&str>>, candidate: &Candidate) -> bool {
    hashes.len() == 1 && hashes.contains(&Some(candidate.model_hash.as_str()))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    config: &router::RouterConfig,
    model_dir: &Path,
    current: &Path,
    source: &SourceModel<'_>,
    temperature: f64,
    test: &[Example],
    refuse: &impl Fn(&str) -> Failure,
) -> Res<(Candidate, Vec<u8>)> {
    let (model, model_hash) = ort::verify_dir_with_hash(model_dir)
        .map_err(|_| refuse("cannot verify the local model artifacts"))?;
    if model.model_version != source.version {
        return Err(refuse(
            "prediction model version differs from the local model",
        ));
    }
    if source
        .hashes
        .iter()
        .any(|hash| hash.is_some_and(|hash| hash != model_hash))
    {
        return Err(refuse(
            "prediction model manifest differs from the local model",
        ));
    }
    let exists = match fs::metadata(current) {
        Ok(_) => true,
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(_) => return Err(refuse("cannot inspect the current calibration")),
    };
    let mut calibration = if config.calibration.is_some() || exists {
        infer::load_calibration(current)
            .map_err(|_| refuse("cannot load the current calibration"))?
    } else {
        infer::Calibration {
            format: 1,
            model_version: model.model_version.clone(),
            types: BTreeMap::new(),
        }
    };
    if calibration.model_version != source.version {
        return Err(refuse(
            "current calibration belongs to a different model version",
        ));
    }
    let labels: Vec<String> = ROUTING.labels().iter().map(|s| (*s).to_owned()).collect();
    let existing = calibration
        .types
        .get(ROUTING.as_str())
        .filter(|row| row.labels == labels);
    if let Some(installed) = existing.and_then(|row| ece(test, row.temperature)) {
        if ece(test, temperature).is_none_or(|new| new >= installed) {
            return Err(refuse(&format!(
                "test ECE did not improve over installed ECE {installed:.12}"
            )));
        }
    }
    let abstain_below = existing.map_or(0.0, |row| row.abstain_below);
    calibration.types.insert(
        ROUTING.as_str().into(),
        infer::TypeCalibration {
            labels,
            temperature,
            abstain_below,
            fitted_on: "dev".into(),
        },
    );
    let bytes = json_bytes(&calibration)?;
    Ok((
        Candidate {
            model_hash,
            calibration_sha256: crate::laya::digest(&bytes),
        },
        bytes,
    ))
}

pub(super) fn existing_candidate(
    model_dir: &Path,
    path: &Path,
    version: &str,
    temperature: f64,
) -> Option<Candidate> {
    let (calibration, calibration_sha256) = infer::read_calibration(path).ok()?;
    let routing = calibration.types.get(ROUTING.as_str())?;
    let (model, model_hash) = ort::manifest_with_hash(model_dir).ok()?;
    (calibration.model_version == version
        && model.model_version == version
        && routing.temperature == temperature
        && routing.labels == ROUTING.labels())
    .then_some(Candidate {
        model_hash,
        calibration_sha256,
    })
}
