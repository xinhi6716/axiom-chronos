use super::{infer, ort, router};
use crate::base::{self, Failure, Res};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const SEED: u64 = 42;
const BINS: usize = 10;
const ROUTING: router::DecisionKind = router::DecisionKind::Routing;

fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("laya_distill_invalid", message)
}

fn json_bytes(value: &impl Serialize) -> Res<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| invalid("cannot serialize distillation data"))
}

fn hash(value: &impl Serialize) -> Res<[u8; 32]> {
    Ok(Sha256::digest(json_bytes(value)?).into())
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Tier {
    Terra,
    Sol,
    Astra,
    #[serde(other)]
    Unknown,
}

impl Tier {
    fn known(self) -> Option<Self> {
        (self != Self::Unknown).then_some(self)
    }
}

#[derive(Default, Clone, Debug, Deserialize, PartialEq)]
struct RawFeatures {
    brief_tokens: Option<u64>,
    risk: Option<String>,
    area: Option<String>,
    scope_size: Option<u64>,
}

#[derive(Serialize)]
struct Features {
    brief_tokens: Option<u64>,
    risk: Option<&'static str>,
    area: Option<&'static str>,
    scope_size: Option<u64>,
}

fn allow(value: Option<&str>, list: &[&'static str]) -> Option<&'static str> {
    list.iter().copied().find(|item| Some(*item) == value)
}

impl From<RawFeatures> for Features {
    fn from(raw: RawFeatures) -> Self {
        Self {
            brief_tokens: raw.brief_tokens,
            risk: allow(
                raw.risk.as_deref(),
                &[
                    "trivial",
                    "standard",
                    "state_machine",
                    "concurrency",
                    "migration",
                    "parser",
                    "security",
                    "privacy",
                    "cross_module",
                    "prior_failure",
                    "novel",
                ],
            ),
            area: allow(
                raw.area.as_deref(),
                &[
                    "parser",
                    "engine",
                    "storage",
                    "desktop",
                    "ui",
                    "cli",
                    "bridge",
                    "service",
                    "routing",
                    "laya",
                    "docs",
                    "tests",
                    "performance",
                    "security",
                    "privacy",
                    "infra",
                    "migration",
                    "concurrency",
                    "other",
                ],
            ),
            scope_size: raw.scope_size,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Prediction {
    model_version: String,
    logits: [f32; 3],
}

#[derive(Default, Deserialize)]
struct Receipt {
    v: Option<u32>,
    kind: Option<String>,
    stage: Option<String>,
    unit: Option<String>,
    #[serde(alias = "attempt")]
    attempt_id: Option<String>,
    wish_id: Option<String>,
    fix_chain: Option<String>,
    tier: Option<Tier>,
    role: Option<Tier>,
    #[serde(alias = "started_ms")]
    claimed_ms: Option<i64>,
    ended_ms: Option<i64>,
    end: Option<String>,
    status: Option<String>,
    outcome: Option<String>,
    cause: Option<String>,
    #[serde(flatten)]
    flat_features: RawFeatures,
    features: Option<RawFeatures>,
    prediction: Option<Prediction>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Failed,
    Verified,
}

#[derive(Clone, Copy)]
enum Source {
    Attempt,
    Legacy,
    Routing,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Self::Attempt => "attempts.jsonl",
            Self::Legacy => "runs.jsonl",
            Self::Routing => "routing.jsonl",
        }
    }
}

fn merge<T: PartialEq>(slot: &mut Option<T>, next: Option<T>, conflict: &mut bool) {
    if let Some(next) = next {
        match slot {
            None => *slot = Some(next),
            Some(existing) => *conflict |= *existing != next,
        }
    }
}

#[derive(Default)]
struct Attempt {
    tier: Option<Tier>,
    role: Option<Tier>,
    start: Option<i64>,
    end: Option<i64>,
    outcome: Option<Outcome>,
    failed_needs_cause: bool,
    capable: bool,
    features: RawFeatures,
    prediction: Option<Prediction>,
    excluded: bool,
    conflicted: bool,
    opened: bool,
    settled: bool,
    legacy: bool,
}

impl Attempt {
    fn add(&mut self, source: Source, row: Receipt) {
        let attempt_kind = row.kind.as_deref();
        let starts = matches!(source, Source::Legacy)
            || matches!(source, Source::Attempt) && attempt_kind == Some("open");
        let settles = matches!(source, Source::Legacy)
            || matches!(source, Source::Attempt) && attempt_kind == Some("settle");
        self.legacy |= matches!(source, Source::Legacy);
        self.opened |= starts;
        self.settled |= settles;
        let cause = row.cause.as_deref();
        let capability = matches!(cause, Some("capability" | "model"));
        self.excluded |= cause.is_some() && !capability;
        self.capable |= capability;
        let c = &mut self.conflicted;
        merge(&mut self.tier, row.tier.and_then(Tier::known), c);
        if starts {
            merge(&mut self.role, row.role.and_then(Tier::known), c);
            merge(&mut self.start, row.claimed_ms, c);
        }
        if settles {
            merge(&mut self.end, row.ended_ms, c);
            self.excluded |= matches!(
                row.end.as_deref(),
                Some("timeout" | "interrupted" | "crashed")
            ) || matches!(
                row.status.as_deref(),
                Some("timeout" | "interrupted" | "crashed")
            );
            let verdict = row.outcome.as_deref().or(row.status.as_deref());
            self.failed_needs_cause |= verdict == Some("failed");
            let outcome = match verdict {
                Some("verified") if row.end.as_deref().is_none_or(|e| e == "completed") => {
                    Some(Outcome::Verified)
                }
                Some("rejected") => Some(Outcome::Failed),
                Some("failed") => Some(Outcome::Failed),
                _ => None,
            };
            merge(&mut self.outcome, outcome, c);
        }
        merge(&mut self.prediction, row.prediction, c);
        for features in [Some(row.flat_features), row.features]
            .into_iter()
            .flatten()
        {
            merge(&mut self.features.brief_tokens, features.brief_tokens, c);
            merge(&mut self.features.scope_size, features.scope_size, c);
            merge(&mut self.features.risk, features.risk, c);
            merge(&mut self.features.area, features.area, c);
        }
    }

    fn usable(&self) -> Option<(Tier, i64, i64, Outcome)> {
        if self.excluded || self.conflicted || !(self.legacy || self.opened && self.settled) {
            return None;
        }
        let (start, end) = (self.start?, self.end?);
        let outcome = self.outcome?;
        if outcome == Outcome::Failed && self.failed_needs_cause && !self.capable {
            return None;
        }
        (start <= end).then_some((self.tier.or(self.role)?, start, end, outcome))
    }
}

type Node = (&'static str, String);

#[derive(Default)]
struct Unit {
    attempts: BTreeMap<String, Attempt>,
    wishes: BTreeSet<String>,
    chains: BTreeSet<String>,
}

fn receipts(store: &Path, source: Source) -> Res<Vec<Receipt>> {
    let path = store.join("receipts").join(source.name());
    let bytes = match crate::storage::archive::read(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(e)),
    };
    bytes
        .split(|b| *b == b'\n')
        .enumerate()
        .filter(|(_, line)| !line.iter().all(u8::is_ascii_whitespace))
        .map(|(n, line)| {
            serde_json::from_slice(line)
                .map_err(|_| invalid(format!("{}:{}: malformed receipt", source.name(), n + 1)))
        })
        .collect()
}

fn load_units(store: &Path) -> Res<BTreeMap<String, Unit>> {
    let mut units = BTreeMap::<String, Unit>::new();
    for source in [Source::Attempt, Source::Legacy, Source::Routing] {
        for mut row in receipts(store, source)? {
            if matches!(source, Source::Attempt) {
                if row.v != Some(1) || !matches!(row.kind.as_deref(), Some("open" | "settle")) {
                    return Err(invalid("unsupported attempt receipt version or event kind"));
                }
                if !matches!(row.stage.as_deref(), Some("dispatch" | "codex")) {
                    continue;
                }
            }
            let (Some(unit), Some(id)) = (row.unit.take(), row.attempt_id.take()) else {
                continue;
            };
            if unit.is_empty() || id.is_empty() {
                continue;
            }
            let unit = units.entry(unit).or_default();
            unit.wishes
                .extend(row.wish_id.take().filter(|s| !s.is_empty()));
            unit.chains
                .extend(row.fix_chain.take().filter(|s| !s.is_empty()));
            unit.attempts.entry(id).or_default().add(source, row);
        }
    }
    Ok(units)
}

#[derive(Default)]
struct Components {
    nodes: BTreeMap<Node, usize>,
    entries: Vec<(usize, usize, Node)>,
}

impl Components {
    fn intern(&mut self, key: Node) -> usize {
        *self.nodes.entry(key.clone()).or_insert_with(|| {
            let id = self.entries.len();
            self.entries.push((id, 1, key));
            id
        })
    }

    fn root(&mut self, mut id: usize) -> usize {
        while self.entries[id].0 != id {
            self.entries[id].0 = self.entries[self.entries[id].0].0;
            id = self.entries[id].0;
        }
        id
    }

    fn link(&mut self, a: usize, b: usize) {
        let (mut a, mut b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        if self.entries[a].1 < self.entries[b].1 {
            std::mem::swap(&mut a, &mut b);
        }
        self.entries[b].0 = a;
        self.entries[a].1 += self.entries[b].1;
        if self.entries[b].2 < self.entries[a].2 {
            self.entries[a].2 = self.entries[b].2.clone();
        }
    }

    fn representative(&mut self, id: usize) -> &Node {
        let root = self.root(id);
        &self.entries[root].2
    }
}

#[derive(Serialize)]
struct DatasetRow {
    features: Features,
    low_tier: Tier,
    high_tier: Tier,
    outcome: &'static str,
}

struct Pair {
    group: usize,
    key: [u8; 32],
    row: DatasetRow,
    prediction: Option<Prediction>,
}

fn pairs(unit: Unit, name: &str, group: usize, namespace: &str, out: &mut Vec<Pair>) -> Res<()> {
    let mut verified = [Vec::new(), Vec::new(), Vec::new()];
    for (id, attempt) in &unit.attempts {
        if let Some((tier, start, end, Outcome::Verified)) = attempt.usable() {
            verified[tier as usize].push((start, end, id));
        }
    }
    for v in &mut verified {
        v.sort_unstable();
    }
    for (id, attempt) in &unit.attempts {
        let Some((low_tier, _, ended, Outcome::Failed)) = attempt.usable() else {
            continue;
        };
        let next = [Tier::Sol, Tier::Astra]
            .into_iter()
            .filter(|tier| *tier > low_tier)
            .filter_map(|tier| {
                let v = &verified[tier as usize];
                let i = v.partition_point(|&(start, end, _)| (start, end) <= (ended, ended));
                v.get(i).map(|&(start, end, high)| (start, end, high, tier))
            })
            .min();
        if let Some((_, _, high, high_tier)) = next {
            out.push(Pair {
                group,
                key: hash(&(namespace, name, id, high))?,
                row: DatasetRow {
                    features: attempt.features.clone().into(),
                    low_tier,
                    high_tier,
                    outcome: "verified",
                },
                prediction: attempt.prediction.clone().filter(|p| {
                    !p.model_version.is_empty() && p.logits.iter().all(|v| v.is_finite())
                }),
            });
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct LegacyFix {
    unit: String,
    parent: String,
}

fn add_store(
    store: &Path,
    index: usize,
    components: &mut Components,
    out: &mut Vec<Pair>,
) -> Res<()> {
    let units = load_units(store)?;
    let any_wishes: BTreeSet<_> = units
        .values()
        .flat_map(|u| u.wishes.iter().cloned())
        .collect();
    let store_wish = store
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| base::is_wish_id(s));
    let local = |name: &str| ("~unit", format!("{index}:{name}"));
    match fs::read_dir(store.join("routing")) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(io)?;
                if !entry.file_type().map_err(io)?.is_file()
                    || !entry.file_name().to_string_lossy().ends_with(".fix.json")
                {
                    continue;
                }
                let fix: LegacyFix = serde_json::from_slice(&fs::read(entry.path()).map_err(io)?)
                    .map_err(|_| invalid("malformed legacy fix record"))?;
                let a = components.intern(local(&fix.unit));
                let b = components.intern(local(&fix.parent));
                components.link(a, b);
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(io(e)),
    }
    for (name, unit) in units {
        let group = components.intern(local(&name));
        for chain in &unit.chains {
            let chain = components.intern(("~chain", chain.clone()));
            components.link(group, chain);
        }
        let wish_ids: Vec<_> = unit
            .wishes
            .iter()
            .map(String::as_str)
            .chain(store_wish)
            .collect();
        if wish_ids.is_empty() {
            let fallback = components.intern(("~unknown_wish", String::new()));
            components.link(group, fallback);
            for wish in &any_wishes {
                let wish = components.intern(("wish", wish.clone()));
                components.link(group, wish);
            }
        } else {
            for wish in &wish_ids {
                let wish = components.intern(("wish", (*wish).to_owned()));
                components.link(group, wish);
            }
        }
        let namespace = wish_ids.first().copied().unwrap_or_default().to_owned();
        pairs(unit, &name, group, &namespace, out)?;
    }
    Ok(())
}

#[derive(Serialize)]
struct WeightTraining {
    status: &'static str,
    reason: String,
}

#[derive(Serialize)]
struct CalibrationReport {
    seed: u64,
    assignment_sha256: String,
    pairs_total: usize,
    calibration_pairs: usize,
    heldout_pairs: usize,
    calibration_scored: usize,
    heldout_scored: usize,
    ece_bins: usize,
    temperature: Option<f64>,
    temperature_at_grid_edge: Option<bool>,
    ece_before: Option<f64>,
    ece_after: Option<f64>,
    weight_training: WeightTraining,
}

#[derive(Clone, Copy)]
struct Example {
    logits: [f64; 3],
    label: usize,
}

impl Example {
    fn from_pair(pair: &Pair) -> Option<Self> {
        let raw = pair.prediction.as_ref()?.logits.map(f64::from);
        let max = raw.into_iter().fold(f64::NEG_INFINITY, f64::max);
        Some(Self {
            logits: raw.map(|v| v - max),
            label: pair.row.high_tier as usize,
        })
    }

    fn scaled(self, temperature: f64) -> [f64; 3] {
        self.logits.map(|x| (x / temperature).exp())
    }
}

struct Fit {
    temperature: f64,
    at_grid_edge: bool,
}

fn fit(calibration: &[Example]) -> Option<Fit> {
    if calibration.is_empty() {
        return None;
    }
    let loss = |t: f64| {
        calibration
            .iter()
            .map(|e| e.scaled(t).iter().sum::<f64>().ln() - e.logits[e.label] / t)
            .sum::<f64>()
    };
    let mut best = (loss(1.0), 1.0, false);
    for step in -40_i32..=40 {
        let t = (f64::from(step) / 10.0).exp();
        let l = loss(t);
        if l < best.0 {
            best = (l, t, step.abs() == 40);
        }
    }
    Some(Fit {
        temperature: best.1,
        at_grid_edge: best.2,
    })
}

fn ece(test: &[Example], temperature: f64) -> Option<f64> {
    if test.is_empty() {
        return None;
    }
    let mut bins = [(0.0, 0_usize); BINS];
    for example in test {
        let scaled = example.scaled(temperature);
        let top = (1..scaled.len()).fold(0, |best, i| {
            if example.logits[i] > example.logits[best] {
                i
            } else {
                best
            }
        });
        let confidence = scaled[top] / scaled.iter().sum::<f64>();
        let bin = &mut bins[((confidence * BINS as f64) as usize).min(BINS - 1)];
        bin.0 += confidence;
        bin.1 += usize::from(top == example.label);
    }
    Some(
        bins.iter()
            .map(|&(sum, correct)| (sum - correct as f64).abs())
            .sum::<f64>()
            / test.len() as f64,
    )
}

fn path_eq(a: &Path, b: &Path) -> bool {
    let normalize = |p: &Path| -> Option<PathBuf> {
        let parent = p.parent()?;
        Some(
            fs::canonicalize(if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            })
            .ok()?
            .join(p.file_name()?),
        )
    };
    match (normalize(a), normalize(b)) {
        (Some(a), Some(b)) if cfg!(windows) => a
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy()),
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

pub(super) fn run(home: &Path, stores: &[PathBuf], out: &Path, apply: bool) -> Res<()> {
    let mut groups = Components::default();
    let mut rows = Vec::new();
    let stores = stores
        .iter()
        .map(fs::canonicalize)
        .collect::<Result<BTreeSet<_>, _>>()
        .map_err(io)?;
    for (i, store) in stores.iter().enumerate() {
        if !store.is_dir() {
            return Err(invalid("receipt store is not a directory"));
        }
        add_store(store, i, &mut groups, &mut rows)?;
    }
    let mut assigned = rows
        .iter()
        .map(|pair| {
            let node = groups.representative(pair.group);
            let digest = hash(&(SEED, node.0, &node.1))?;
            Ok((pair.key, digest[0] & 1 == 1, pair))
        })
        .collect::<Res<Vec<_>>>()?;
    assigned.sort_by_key(|(key, test, _)| (*key, *test));
    let mut assignment = Sha256::new();
    assignment.update(SEED.to_le_bytes());
    let mut dataset = Vec::new();
    let [mut calibration, mut test] = [Vec::new(), Vec::new()];
    let mut heldout_pairs = 0;
    let [mut calibration_versions, mut test_versions] = [BTreeSet::new(), BTreeSet::new()];
    for (key, heldout, pair) in assigned {
        assignment.update(key);
        assignment.update([u8::from(heldout)]);
        dataset.extend(json_bytes(&pair.row)?);
        dataset.push(b'\n');
        heldout_pairs += usize::from(heldout);
        if let Some(example) = Example::from_pair(pair) {
            if let Some(prediction) = &pair.prediction {
                if heldout {
                    &mut test_versions
                } else {
                    &mut calibration_versions
                }
                .insert(prediction.model_version.as_str());
            }
            if heldout { &mut test } else { &mut calibration }.push(example);
        }
    }
    let fit_version = (calibration_versions.len() == 1)
        .then(|| calibration_versions.first().copied())
        .flatten();
    let fitted = fit_version.and_then(|_| fit(&calibration));
    let temperature = fitted.as_ref().map(|f| f.temperature);
    let comparable = fit_version.filter(|v| test_versions.len() == 1 && test_versions.contains(v));
    let pairs_total = rows.len();
    let report = CalibrationReport {
        seed: SEED,
        assignment_sha256: format!("{:x}", assignment.finalize()),
        pairs_total,
        calibration_pairs: pairs_total - heldout_pairs,
        heldout_pairs,
        calibration_scored: calibration.len(),
        heldout_scored: test.len(),
        ece_bins: BINS,
        temperature,
        temperature_at_grid_edge: fitted.as_ref().map(|f| f.at_grid_edge),
        ece_before: comparable.and_then(|_| ece(&test, 1.0)),
        ece_after: comparable.zip(temperature).and_then(|(_, temp)| ece(&test, temp)),
        weight_training: WeightTraining {
            status: "NOT_RUN",
            reason: format!("pairs_total={pairs_total}, heldout_pairs={heldout_pairs}; ONNX weight training requires an owner decision and at least 100 held-out pairs (10 per bin, 10 bins)"),
        },
    };
    let config = router::load_config(home)?;
    let model_dir = config
        .model_dir
        .clone()
        .unwrap_or_else(|| base::laya_dir(home).join("model"));
    let current = config
        .calibration
        .clone()
        .unwrap_or_else(|| model_dir.join("calibration.json"));
    fs::create_dir_all(out).map_err(io)?;
    let [dataset_path, report_path] = [out.join("dataset.jsonl"), out.join("calibration.json")];
    if [&dataset_path, &report_path]
        .into_iter()
        .any(|path| path_eq(path, &current) || path_eq(path, &model_dir.join("calibration.json")))
    {
        return Err(invalid(
            "output must not overwrite a router calibration file",
        ));
    }
    base::atomic_write(&dataset_path, &dataset).map_err(io)?;
    base::atomic_write(&report_path, &json_bytes(&report)?).map_err(io)?;
    let number =
        |value: Option<f64>| value.map_or_else(|| "n/a".to_owned(), |v| format!("{v:.12}"));
    let summary = format!(
        "test ECE before={}, after={} ({} scored of {} test pairs)",
        number(report.ece_before),
        number(report.ece_after),
        report.heldout_scored,
        report.heldout_pairs
    );
    if apply {
        let refuse =
            |reason: &str| Failure::new("laya_distill_refused", format!("{reason}; {summary}"));
        let Some((before, after, temperature, version)) = report
            .ece_before
            .zip(report.ece_after)
            .zip(temperature.zip(comparable))
            .map(|((b, a), (t, v))| (b, a, t, v))
        else {
            return Err(refuse(
                "need separate scored calibration and test data from one model version",
            ));
        };
        if fitted.as_ref().is_some_and(|f| f.at_grid_edge) {
            return Err(refuse(
                "fitted temperature sits on the grid edge, so the optimum is unresolved",
            ));
        }
        if after >= before {
            return Err(refuse("test ECE did not improve"));
        }
        install(
            home,
            config,
            &model_dir,
            &current,
            version,
            temperature,
            &test,
            &refuse,
        )?;
    }
    println!("{summary}");
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn install(
    home: &Path,
    mut config: router::RouterConfig,
    model_dir: &Path,
    current: &Path,
    version: &str,
    temperature: f64,
    test: &[Example],
    refuse: &impl Fn(&str) -> Failure,
) -> Res<()> {
    let model = ort::verify_dir(model_dir)
        .map_err(|_| refuse("cannot verify the local model artifacts"))?;
    if model.model_version != version {
        return Err(refuse(
            "prediction model version differs from the local model",
        ));
    }
    let mut calibration = if config.calibration.is_some() || current.exists() {
        infer::load_calibration(current)
            .map_err(|_| refuse("cannot load the current calibration"))?
    } else {
        infer::Calibration {
            format: 1,
            model_version: model.model_version.clone(),
            types: BTreeMap::new(),
        }
    };
    if calibration.model_version != version {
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
    let dir = base::laya_dir(home).join("distill");
    fs::create_dir_all(&dir).map_err(io)?;
    let file = fs::canonicalize(dir)
        .map_err(io)?
        .join(format!("{:x}.json", Sha256::digest(&bytes)));
    base::atomic_write(&file, &bytes).map_err(io)?;
    config.calibration = Some(file);
    router::save_config(home, &config)
}
