use crate::base::{Failure, Res};
use crate::laya::{
    curate::{self, CurateSpec, OutcomeSource, Split, VerifiedOutcomeSource},
    ort,
    router::{self, DecisionKind, Mode},
    shadow::{self, Confirmation, EvalReport},
    train::{self, Backend, Caps, TrainOutput, TrainSpec, Trainer},
    RoutingComparison,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{SystemTime, UNIX_EPOCH},
};

pub struct PipelineSpec {
    pub home: PathBuf,
    pub repo: PathBuf,
    pub work_dir: PathBuf,
    pub curate: CurateSpec,
    pub train: TrainSpec,
    pub date: String,
    pub dry_run: bool,
}
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct StepResult {
    pub step: String,
    pub status: String,
    pub detail: String,
}
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PipelineReport {
    pub steps: Vec<StepResult>,
    pub promoted: Option<DecisionKind>,
}

const STEPS: [&str; 7] = [
    "curate",
    "train",
    "export",
    "shadow_eval",
    "await_confirmation",
    "promote",
    "rollback",
];
fn step(name: &str, status: &str, detail: impl Into<String>) -> StepResult {
    StepResult {
        step: name.into(),
        status: status.into(),
        detail: detail.into(),
    }
}
fn curated(home: &Path, spec: &CurateSpec) -> Res<curate::Curated> {
    let (records, _) = router::read_records(home)?;
    let source = VerifiedOutcomeSource { home: home.into() };
    curate::curate(&records, &[&source], spec)
}

fn summary(report: &EvalReport) -> String {
    report
        .metrics
        .iter()
        .map(|(k, m)| {
            format!(
                "{}: samples={}, agreement={}",
                k.as_str(),
                m.samples,
                m.agreement.map_or_else(|| "n/a".into(), |v| v.to_string())
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn run(
    spec: &PipelineSpec,
    trainer: &dyn Trainer,
    eval: &dyn Fn(&TrainOutput) -> Res<EvalReport>,
    confirm: Option<&Confirmation>,
) -> Res<PipelineReport> {
    let mut result = PipelineReport {
        steps: Vec::new(),
        promoted: None,
    };
    if spec.dry_run {
        result.steps = STEPS
            .iter()
            .map(|s| step(s, "preview", "dry run"))
            .collect();
        return Ok(result);
    }
    macro_rules! perform {
        ($name:expr, $body:expr) => {{
            match $body {
                Ok((value, detail)) => {
                    result.steps.push(step($name, "ok", detail));
                    value
                }
                Err(e) => {
                    result.steps.push(step($name, "failed", format!("{}", e)));
                    while result.steps.len() < STEPS.len() {
                        result.steps.push(step(
                            STEPS[result.steps.len()],
                            "skipped",
                            "previous step failed",
                        ));
                    }
                    return Ok(result);
                }
            }
        }};
    }
    perform!(
        "curate",
        (|| -> Res<_> {
            let data = curated(&spec.home, &spec.curate)?;
            curate::write(&data, &spec.train.dataset_dir)?;
            let detail = [
                Split::Train,
                Split::Calibration,
                Split::Dev,
                Split::Acceptance,
            ]
            .iter()
            .zip(["train", "calibration", "dev", "acceptance"])
            .map(|(s, n)| format!("{}={}", n, data.splits.get(s).map_or(0, Vec::len)))
            .collect::<Vec<_>>()
            .join(", ");
            Ok(((), detail))
        })()
    );
    let output = perform!(
        "train",
        (|| -> Res<_> {
            let output = trainer.train(&spec.train, &AtomicBool::new(false))?;
            let dir = crate::laya::laya_dir(&spec.home);
            fs::create_dir_all(&dir).map_err(|e| Failure::new("io", e.to_string()))?;
            let _guard = crate::orch::store::lock_store(&dir)?;
            crate::usage::laya::record(&spec.home, &output.usage)?;
            Ok((output, "training complete".to_string()))
        })()
    );
    perform!(
        "export",
        (|| -> Res<_> { Ok(((), ort::verify_dir(&output.onnx_dir)?.model_version)) })()
    );
    let report = perform!(
        "shadow_eval",
        (|| -> Res<_> {
            let report = eval(&output)?;
            let detail = summary(&report);
            Ok((report, detail))
        })()
    );
    let Some(confirm) = confirm else {
        result.steps.push(step(
            "await_confirmation",
            "waiting",
            "confirmation required",
        ));
        result
            .steps
            .push(step("promote", "skipped", "confirmation required"));
        result
            .steps
            .push(step("rollback", "skipped", "confirmation required"));
        return Ok(result);
    };
    result
        .steps
        .push(step("await_confirmation", "ok", "confirmation supplied"));
    let thresholds = perform!(
        "promote",
        (|| -> Res<_> {
            let (t, _) = shadow::load_thresholds(None)?;
            shadow::promote(
                &spec.home,
                &spec.repo,
                &[confirm.kind],
                &report,
                &t,
                Some(confirm),
                &spec.date,
            )?;
            Ok((t, confirm.kind.as_str().to_string()))
        })()
    );
    result.promoted = Some(confirm.kind);
    let rollback = (|| -> Res<(Vec<&'static str>, Vec<&'static str>)> {
        let state = shadow::load_state(&spec.home)?;
        let mut rolled = Vec::new();
        let mut missing = Vec::new();
        for (kind, state) in state.types {
            if state.decider == "laya" {
                let Some(m) = report.metrics.get(&kind).filter(|m| m.kind == kind) else {
                    missing.push(kind.as_str());
                    continue;
                };
                if shadow::check_drift(&spec.home, kind, m, &thresholds)?.is_some() {
                    rolled.push(kind.as_str());
                }
            }
        }
        Ok((rolled, missing))
    })();
    match rollback {
        Ok((rolled, missing)) => {
            let status = if rolled.is_empty() { "skipped" } else { "ok" };
            let mut detail = if rolled.is_empty() {
                "no drift".into()
            } else {
                rolled.join(", ")
            };
            if !missing.is_empty() {
                detail.push_str(&format!("; missing metrics: {}", missing.join(", ")));
            }
            result.steps.push(step("rollback", status, detail));
        }
        Err(e) => result.steps.push(step("rollback", "failed", e.to_string())),
    }
    Ok(result)
}

fn default_train(dataset: PathBuf, out: PathBuf) -> TrainSpec {
    TrainSpec {
        dataset_dir: dataset,
        out_dir: out,
        upstream: std::env::var_os("AXIOM_LAYA_UPSTREAM")
            .filter(|v| !v.is_empty())
            .map_or_else(|| PathBuf::from("."), PathBuf::from),
        base: "convaiinnovations/laya-multilingual".into(),
        revision: "main".into(),
        epochs: 3,
        seed: 0,
        backend: Backend::Colab,
        caps: Caps {
            wall_clock_s: 7200,
            compute_units: 10.0,
        },
    }
}
enum CliError {
    Usage(String),
    Failure(Failure),
}
impl From<Failure> for CliError {
    fn from(e: Failure) -> Self {
        Self::Failure(e)
    }
}
fn usage(message: impl Into<String>) -> CliError {
    CliError::Usage(message.into())
}
fn flags(args: &[String], allowed: &[&str]) -> Result<BTreeMap<String, String>, CliError> {
    let mut map = BTreeMap::new();
    let mut i = 0;
    while i < args.len() {
        let key = &args[i];
        if !allowed.contains(&key.as_str())
            || i + 1 == args.len()
            || args[i + 1].starts_with("--")
            || map.contains_key(key)
        {
            return Err(usage(format!("invalid option {key}")));
        }
        map.insert(key.clone(), args[i + 1].clone());
        i += 2;
    }
    Ok(map)
}
fn required<'a>(m: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str, CliError> {
    m.get(key)
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .ok_or_else(|| usage(format!("{key} required")))
}
fn io(e: impl std::fmt::Display) -> CliError {
    CliError::Failure(Failure::new("io", e.to_string()))
}
fn evaluation_model(home: &Path) -> Result<(String, String), CliError> {
    let cfg = router::read_config(home)?;
    let dir = cfg.model_dir.ok_or_else(|| {
        CliError::Failure(Failure::new("model_required", "router model_dir required"))
    })?;
    let model = ort::read_manifest(&dir)?;
    Ok((ort::sha256_file(&dir.join("axiom-laya.json"))?, model.model_version))
}

fn routing_comparison(
    records: &[router::DecisionRecord],
    rows: &[curate::Row],
    model_version: &str,
) -> Option<RoutingComparison> {
    let routing = DecisionKind::Routing;
    let mut labels: HashMap<_, _> = rows
        .iter()
        .filter(|row| row.meta.kind == routing)
        .filter_map(|row| Some((row.meta.record.as_str(), row.expected[routing.as_str()].as_str()?)))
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
pub fn status_text(home: &Path) -> Res<String> {
    let cfg = router::load_config(home)?;
    let runtime = cfg
        .runtime_lib
        .filter(|path| path.is_file())
        .or_else(|| ort::find_runtime(Some(home), None).ok());
    let mut text = format!(
        "mode: {}\nkill: {}\nruntime: {}\n",
        if cfg.mode == Mode::Off {
            "off"
        } else {
            "shadow"
        },
        if router::killed(home) { "yes" } else { "no" },
        runtime.map_or_else(|| "not found".into(), |p| format!("found {}", p.display())),
    );
    let state = shadow::load_state(home)?;
    if state.types.is_empty() {
        text.push_str("promotion: none\n");
    } else {
        for (kind, state) in state.types {
            let label = if state.decider == "laya" { "shadow candidate" } else { &state.decider };
            text.push_str(&format!("promotion {}: {label}\n", kind.as_str()));
        }
    }
    text.push_str(&crate::usage::laya::cli_text(home)?);
    Ok(text)
}

pub fn dry_run_json(home: &Path) -> Res<String> {
    let work = crate::laya::laya_dir(home).join("work");
    let spec = PipelineSpec {
        home: home.into(),
        repo: PathBuf::from("."),
        work_dir: work.clone(),
        curate: CurateSpec::new(0),
        train: default_train(work.join("dataset"), work.join("out")),
        date: crate::base::today(),
        dry_run: true,
    };
    struct NoTrainer;
    impl Trainer for NoTrainer {
        fn train(&self, _: &TrainSpec, _: &AtomicBool) -> Res<TrainOutput> {
            unreachable!()
        }
    }
    let report = run(&spec, &NoTrainer, &|_| unreachable!(), None)?;
    serde_json::to_string_pretty(&report).map_err(|e| Failure::new("json", e.to_string()))
}

const LAYA_USAGE: &str = "unknown subcommand\nusage: axiom laya status|shadow|kill|unkill|curate|bundle|eval|promote|run|distill";

fn distill_args(home: &Path, args: &[String]) -> Result<(), CliError> {
    let mut stores = Vec::new();
    let mut out = None;
    let mut apply = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let value = |args: &mut std::slice::Iter<'_, String>| {
            args.next().filter(|s| !s.is_empty() && !s.starts_with("--"))
                .map(PathBuf::from).ok_or_else(|| usage(format!("{arg} needs a path")))
        };
        match arg.as_str() {
            "--receipts" => stores.push(value(&mut args)?),
            "--out" if out.is_none() => out = Some(value(&mut args)?),
            "--apply" if !apply => apply = true,
            _ => return Err(usage(format!("invalid distill option {arg}"))),
        }
    }
    if stores.is_empty() {
        return Err(usage("--receipts required"));
    }
    let out = out.ok_or_else(|| usage("--out required"))?;
    Ok(crate::laya::distill::run(home, &stores, &out, apply)?)
}

fn cli_inner(home: &Path, sub: &str, args: &[String]) -> Result<(), CliError> {
    match sub {
        "distill" => distill_args(home, args)?,
        "status" => {
            flags(args, &[])?;
            print!("{}", status_text(home)?);
        }
        "shadow" => {
            let mode = match args.first().map(String::as_str) { Some("on") => Mode::Shadow, Some("off") => Mode::Off, _ => return Err(usage("shadow requires on or off")) };
            let m = flags(&args[1..], &["--model", "--calibration", "--runtime"])?;
            let mut cfg = router::read_config(home)?; cfg.mode = mode;
            if let Some(v) = m.get("--model") { cfg.model_dir = Some(v.into()); }
            if let Some(v) = m.get("--calibration") { cfg.calibration = Some(v.into()); }
            if let Some(v) = m.get("--runtime") { cfg.runtime_lib = Some(v.into()); }
            router::save_config(home, &cfg)?;
        }
        "kill" | "unkill" => { flags(args, &[])?; if sub == "kill" { router::kill(home)? } else { router::unkill(home)? } }
        "curate" => {
            let m = flags(args, &["--out", "--seed"])?;
            let out = PathBuf::from(required(&m, "--out")?);
            let seed = m.get("--seed").map_or(Ok(0), |v| v.parse::<u64>().map_err(|_| usage("invalid seed")))?;
            curate::write(&curated(home, &CurateSpec::new(seed))?, &out)?;
            println!("{}", out.join("datasheet.json").display());
        }
        "bundle" => {
            let m = flags(args, &["--dataset", "--out"])?;
            let dataset = PathBuf::from(required(&m, "--dataset")?); let out = PathBuf::from(required(&m, "--out")?);
            train::colab_bundle(&default_train(dataset, out.clone()), &out)?;
            println!("{}", out.join("manifest.json").display());
        }
        "eval" => {
            let m = flags(args, &["--split"])?;
            let split_name = required(&m, "--split")?;
            let split = match split_name { "dev" => Split::Dev, "acceptance" => Split::Acceptance, _ => return Err(usage("split must be dev or acceptance")) };
            let (hash, model_version) = evaluation_model(home)?;
            let (thresholds, digest) = shadow::load_thresholds(None)?;
            let (records, _) = router::read_records(home)?;
            let source = VerifiedOutcomeSource { home: home.into() };
            let data = curate::curate(&records, &[&source], &CurateSpec::new(0))?;
            let rows = data.splits.get(&split).map_or(&[][..], Vec::as_slice);
            let ids: HashSet<_> = rows.iter().map(|r| r.meta.record.as_str()).collect();
            let records: Vec<_> = records.into_iter().filter(|r| ids.contains(r.id.as_str())).collect();
            let outcomes = source.outcomes()?;
            let comparison = if split == Split::Acceptance {
                routing_comparison(&records, rows, &model_version)
            } else {
                None
            };
            let report = EvalReport { model_hash: hash, split: split_name.into(), thresholds_sha256: digest, metrics: shadow::metrics(&records, &outcomes, thresholds.ece_bins), ts_ms: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis().min(i64::MAX as u128) as i64 };
            shadow::save_report_with_comparison(home, &report, comparison)?;
            println!("type\tsamples\tagreement");
            for (kind, m) in &report.metrics { println!("{}\t{}\t{}", kind.as_str(), m.samples, m.agreement.map_or_else(|| "n/a".into(), |v| v.to_string())); }
        }
        "promote" => {
            let kind = args.first().and_then(|s| DecisionKind::parse(s)).ok_or_else(|| usage("unknown promotion type"))?;
            let m = flags(&args[1..], &["--repo", "--confirm", "--date"])?;
            if required(&m, "--confirm")? != kind.as_str() { return Err(usage("confirmation type must match")); }
            let repo = PathBuf::from(required(&m, "--repo")?); let date = m.get("--date").cloned().unwrap_or_else(crate::base::today);
            let hash = super::require_promotion_evidence(home, &router::read_config(home)?)?;
            let path = super::acceptance_path(home, &hash);
            let report: EvalReport = serde_json::from_slice(&fs::read(path).map_err(io)?).map_err(io)?;
            if report.model_hash != hash { return Err(CliError::Failure(Failure::new("model_mismatch", "acceptance report model hash differs"))); }
            let (t, _) = shadow::load_thresholds(None)?;
            let confirmation = Confirmation { kind, model_hash: hash };
            let state = shadow::promote(home, &repo, &[kind], &report, &t, Some(&confirmation), &date)?;
            println!("branch: laya/{}-{date}\n{}", kind.as_str(), serde_json::to_string_pretty(&state).map_err(io)?);
        }
        "run" => {
            if args != ["--dry-run"] { return Err(usage("real runs need curate, bundle, eval and promote separately")); }
            println!("{}", dry_run_json(home)?);
        }
        _ => return Err(usage(LAYA_USAGE)),
    }
    Ok(())
}
pub fn cli(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if ![
        "status", "shadow", "kill", "unkill", "curate", "bundle", "eval", "promote", "run", "distill",
    ]
    .contains(&sub)
    {
        eprintln!("axiom: laya: {LAYA_USAGE}");
        return 2;
    }
    let home = if crate::base::test_home_guard() {
        match crate::base::axiom_home() {
            Ok(home) => home,
            Err(error) => {
                eprintln!("axiom: laya: {error}");
                return 2;
            }
        }
    } else {
        let Some(home) = std::env::var_os("AXIOM_DATA_HOME").filter(|value| !value.is_empty()) else {
            eprintln!("axiom: laya: AXIOM_DATA_HOME required");
            return 2;
        };
        PathBuf::from(home)
    };
    match cli_inner(&home, sub, &args[1..]) {
        Ok(()) => 0,
        Err(CliError::Usage(e)) => {
            eprintln!("axiom: laya: {e}");
            2
        }
        Err(CliError::Failure(e)) => {
            eprintln!("axiom: laya: {e}");
            1
        }
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;
    use crate::{base::laya_dir, orch::store::lock_store, usage::laya::{summarize, UsageEvent}};
    use std::cell::RefCell;

    struct Probe<'a> {
        home: &'a Path,
        available: RefCell<Vec<bool>>,
    }

    impl Trainer for Probe<'_> {
        fn train(&self, spec: &TrainSpec, _: &AtomicBool) -> Res<TrainOutput> {
            self.available.borrow_mut().push(lock_store(&laya_dir(self.home)).is_ok());
            Ok(TrainOutput {
                checkpoint: PathBuf::new(), onnx_dir: spec.out_dir.clone(),
                tokenizer: PathBuf::new(), calibration: PathBuf::new(),
                usage: UsageEvent {
                    id: "train".into(), ts_ms: 1, model_version: "probe".into(),
                    kind: "train".into(), backend: "local".into(),
                    tokens: Some(0), gpu_hours: None, compute_units: None,
                },
            })
        }
    }

    #[test]
    fn training_precedes_the_usage_lock_and_lock_failure_fails_the_train_step() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let dir = laya_dir(home);
        fs::create_dir_all(&dir).unwrap();
        let spec = PipelineSpec {
            home: home.into(), repo: home.into(), work_dir: home.into(),
            curate: CurateSpec::new(0), train: default_train(home.join("dataset"), home.join("out")),
            date: "2026-11-20".into(), dry_run: false,
        };
        let trainer = Probe { home, available: RefCell::default() };
        let run_train = |trainer: &Probe<'_>| run(&spec, trainer, &|_| unreachable!(), None).unwrap().steps;

        let held = lock_store(&dir).unwrap();
        let (blocked, trainer) = std::thread::scope(|scope| {
            scope.spawn(move || {
                let blocked = crate::base::locks::with_test_tick(
                    std::time::Duration::from_millis(1), || run_train(&trainer),
                );
                (blocked, trainer)
            }).join().unwrap()
        });
        assert_eq!(blocked[1].status, "failed", "usage lock failure must be reported by the train step");
        assert!(blocked[2..].iter().all(|step| step.status == "skipped"));
        assert!(summarize(home).unwrap().models.is_empty());
        drop(held);

        let steps = run(&spec, &trainer, &|_| unreachable!(), None).unwrap().steps;
        assert_eq!(steps[1].status, "ok");
        assert_eq!(*trainer.available.borrow(), [false, true], "training must run before acquiring the usage lock");
        let models = summarize(home).unwrap().models;
        assert_eq!((models[0].events, models[0].tokens_unknown), (1, 0));
    }
}
