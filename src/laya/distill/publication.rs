use super::{invalid, io, json_bytes, CalibrationReport};
use crate::{
    base::{self, events, locks, Failure, Res},
    laya::Candidate,
};
use serde_json::json;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub(super) fn candidate_path(home: &Path, candidate: &Candidate) -> Res<PathBuf> {
    let dir = base::laya_dir(home).join("distill");
    fs::create_dir_all(&dir).map_err(io)?;
    Ok(fs::canonicalize(dir)
        .map_err(io)?
        .join(format!("{}.json", candidate.calibration_sha256)))
}

pub(super) fn write_candidate(path: &Path, bytes: &[u8]) -> Res<()> {
    match fs::read(path) {
        Ok(saved) if saved == bytes => Ok(()),
        Ok(_) => Err(invalid(
            "existing content-addressed artifact has different bytes",
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => base::atomic_write(path, bytes).map_err(io),
        Err(e) => Err(io(e)),
    }
}

fn regular_or_missing(path: &Path) -> Res<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(invalid("distillation output must be a regular file")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(e)),
    }
}

pub(super) fn publish(out: &Path, report: &CalibrationReport, dataset: &[u8]) -> Res<()> {
    let rank = locks::Rank::Routing;
    let _guard = locks::file(
        &out.join(".distill.lock"),
        rank,
        "publish Laya distillation",
        rank.deadline(),
    )?;
    let report_path = out.join("calibration.json");
    let export_path = out.join("dataset.jsonl");
    regular_or_missing(&report_path)?;
    regular_or_missing(&export_path)?;
    let previous = match fs::read(&report_path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(io(e)),
    };
    let version = out.join(&report.dataset_path);
    write_candidate(&version, dataset)?;

    base::atomic_write(&report_path, &json_bytes(report)?).map_err(io)?;
    if let Err(e) = base::atomic_write(&export_path, dataset) {
        let restored = match previous {
            Some(bytes) => base::atomic_write(&report_path, &bytes),
            None => fs::remove_file(&report_path),
        };
        restored.map_err(|rollback| {
            Failure::new(
                "io",
                format!(
                    "dataset export failed: {e}; restoring the previous report failed: {rollback}"
                ),
            )
        })?;
        return Err(io(e));
    }
    Ok(())
}

pub(super) fn handoff(home: &Path, report: &CalibrationReport) -> Res<()> {
    const UNIT: &str = "laya-weight-training";
    const THRESHOLD: usize = 100;
    if report.heldout_pairs < THRESHOLD {
        return Ok(());
    }
    match events::append_if(
        &base::laya_dir(home),
        "tool_gap",
        Some("laya-distill"),
        Some(UNIT),
        json!({
            "unit": UNIT,
            "check": "pd3_owner_decision",
            "missing_tool": "laya_onnx_weight_training",
            "heldout_pairs": report.heldout_pairs,
            "threshold": THRESHOLD,
            "pairs_total": report.pairs_total,
            "assignment_sha256": report.assignment_sha256,
        }),
        |rows| {
            if rows.iter().any(|row| {
                row.kind == "tool_gap"
                    && row.module.as_deref() == Some("laya-distill")
                    && row.unit.as_deref() == Some(UNIT)
            }) {
                return Err(Failure::new(
                    "laya_handoff_exists",
                    "PD3 training handoff already recorded",
                ));
            }
            Ok(())
        },
    ) {
        Ok(_) => Ok(()),
        Err(e) if e.kind == "laya_handoff_exists" => Ok(()),
        Err(e) => Err(e),
    }
}
