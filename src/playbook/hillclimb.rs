use super::records::{ensure, jsonl, nonempty, read, record, required, under, Unit};
use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Lower,
    Higher,
}

impl Direction {
    fn improves(&self, after: f64, before: f64) -> bool {
        match self {
            Self::Lower => after < before,
            Self::Higher => after > before,
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Config {
    metric: String,
    direction: Direction,
    target: f64,
    min_attempts: usize,
    baseline: f64,
    harness: BTreeMap<String, String>,
}

#[derive(PartialEq, Eq)]
pub(super) enum Stage {
    Freeze,
    Iterate,
    Dispatch,
    Close,
}

fn verify_digest(frozen: &str, current: &str) -> Res<()> {
    ensure(
        frozen == current,
        "predicate_changed",
        "the hillclimb predicate or harness manifest differs from the original freeze",
    )
}

fn publish_freeze(path: &Path, digest: &str) -> Res<()> {
    let io_error = |e: io::Error| Failure::new("playbook_io", format!("{}: {e}", path.display()));
    let staged = path.with_extension(format!("{}.tmp", crate::base::unique()));
    crate::base::atomic_write(&staged, digest.as_bytes()).map_err(io_error)?;
    let published = fs::hard_link(&staged, path);
    let _ = fs::remove_file(staged);
    match published {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            verify_digest(&fs::read_to_string(path).map_err(io_error)?, digest)
        }
        Err(e) => Err(io_error(e)),
    }
}

#[derive(Deserialize)]
pub(super) struct Hypothesis {
    mechanism: String,
    prediction: String,
}

impl Hypothesis {
    fn check(&self, grounding: &str) -> Res<()> {
        let location = self.mechanism.trim();
        ensure(
            nonempty(location)
                && nonempty(&self.prediction)
                && grounding.match_indices(location).any(|(start, _)| {
                    let boundary = |c: char| c.is_alphanumeric() || matches!(c, '_' | ':' | '/');
                    !grounding[..start].chars().next_back().is_some_and(boundary)
                        && !grounding[start + location.len()..]
                            .chars()
                            .next()
                            .is_some_and(boundary)
                }),
            "ungrounded_hypothesis",
            "hypothesis must predict an effect of a location in grounding/how.md",
        )
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Kept,
    Reverted,
}

#[derive(Deserialize)]
struct Attempt {
    id: String,
    hypothesis: Hypothesis,
    after: f64,
    regression_passed: bool,
    outcome: Outcome,
    #[serde(default)]
    simplification_proof: String,
    #[serde(default)]
    change: String,
}

#[derive(Deserialize)]
struct Marginal {
    verdict: String,
    adjudicated_by: String,
    reason: String,
}

pub(super) struct Summary {
    config: Config,
    final_value: f64,
    count: usize,
    kept: Vec<String>,
}

impl Summary {
    pub fn fields(&self) -> BTreeMap<&'static str, String> {
        let percent = if self.config.baseline != 0.0 {
            format!(
                "{:+.2}%",
                (self.final_value - self.config.baseline) / self.config.baseline.abs() * 100.0
            )
        } else if self.final_value == 0.0 {
            "0.00%".into()
        } else {
            "undefined (zero baseline)".into()
        };
        BTreeMap::from([
            ("metric", self.config.metric.clone()),
            ("target", self.config.target.to_string()),
            ("baseline", self.config.baseline.to_string()),
            ("final", self.final_value.to_string()),
            ("percent_delta", percent),
            (
                "kept_vs_reverted",
                format!(
                    "{} kept, {} reverted",
                    self.kept.len(),
                    self.count - self.kept.len()
                ),
            ),
            (
                "accepted_fixes",
                if self.kept.is_empty() {
                    "None".into()
                } else {
                    self.kept.join("\n")
                },
            ),
        ])
    }
}

pub(super) fn audit(store: &Path, unit: &Unit, stage: Stage) -> Res<Summary> {
    let config: Config = required(store, "hillclimb.json", "hillclimb_config_required")?;
    let bytes = serde_json::to_vec(&config)
        .map_err(|e| Failure::new("invalid_hillclimb_config", e.to_string()))?;
    let digest = format!("{:x}", Sha256::digest(bytes));
    let path = store.join("hillclimb-frozen.sha256");
    let frozen = read(&path)?;
    match &frozen {
        Some(expected) => verify_digest(expected, &digest)?,
        None => ensure(
            stage == Stage::Freeze,
            "predicate_not_frozen",
            "freeze the hillclimb configuration before starting the loop",
        )?,
    }
    ensure(
        nonempty(&config.metric) && config.min_attempts > 0 && !config.harness.is_empty(),
        "invalid_hillclimb_config",
        "fix a metric, direction, target, positive attempt floor and harness manifest",
    )?;
    for (file, expected) in &config.harness {
        let actual = under(store, file)
            .and_then(|p| fs::File::open(p).ok())
            .and_then(|mut f| {
                let mut hash = Sha256::new();
                io::copy(&mut f, &mut hash).ok()?;
                Some(format!("{:x}", hash.finalize()))
            });
        ensure(
            actual.as_ref() == Some(expected),
            "harness_changed",
            format!("frozen harness file missing or changed: {file}"),
        )?;
    }
    let grounding = read(&store.join("grounding/how.md"))?
        .filter(|s| nonempty(s))
        .ok_or_else(|| {
            Failure::new(
                "grounding_required",
                "hillclimb requires a grounded workload and architecture",
            )
        })?;
    let rows: Vec<Attempt> = jsonl(store, "attempts.jsonl")?;
    if frozen.is_none() {
        ensure(
            rows.is_empty(),
            "predicate_not_frozen",
            "existing attempts require the configuration frozen before the first attempt",
        )?;
        publish_freeze(&path, &digest)?;
    }
    let mut seen = BTreeSet::new();
    let mut final_value = config.baseline;
    let mut kept = Vec::new();
    for row in &rows {
        ensure(
            nonempty(&row.id) && seen.insert(&row.id),
            "invalid_attempt",
            "each completed attempt must have a unique id",
        )?;
        row.hypothesis.check(&grounding)?;
        let can_keep = row.regression_passed
            && (config.direction.improves(row.after, final_value)
                || (row.after == final_value
                    && under(store, &row.simplification_proof)
                        .is_some_and(|p| super::records::present(&p))));
        match (&row.outcome, can_keep) {
            (Outcome::Kept, false) => {
                return Err(Failure::new(
                    "revert_required",
                    format!("revert attempt {} before continuing", row.id),
                ))
            }
            (Outcome::Kept, true) => {
                final_value = row.after;
                kept.push(if nonempty(&row.change) {
                    row.change.clone()
                } else {
                    row.id.clone()
                });
            }
            (Outcome::Reverted, _) => {}
        }
    }
    if stage == Stage::Dispatch {
        unit.hypothesis
            .as_ref()
            .ok_or_else(|| {
                Failure::new(
                    "ungrounded_hypothesis",
                    "record one grounded hypothesis before dispatch",
                )
            })?
            .check(&grounding)?;
    }
    if stage == Stage::Close {
        ensure(
            rows.len() >= config.min_attempts,
            "attempt_floor",
            format!(
                "{} attempts recorded; at least {} required",
                rows.len(),
                config.min_attempts
            ),
        )?;
        if config.direction.improves(config.target, final_value) {
            let ruling: Option<Marginal> = record(store, "marginal.json")?;
            ensure(
                ruling.is_some_and(|r| {
                    r.verdict == "marginal" && nonempty(&r.adjudicated_by) && nonempty(&r.reason)
                }),
                "target_not_met",
                "below target: need an adjudicated marginal ruling, not a relaxed predicate",
            )?;
        }
    }
    Ok(Summary {
        config,
        final_value,
        count: rows.len(),
        kept,
    })
}
