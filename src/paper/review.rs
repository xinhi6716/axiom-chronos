//! Independent paper review.
use super::{
    budget::PaperBudget, readiness, runner::RunConfig, state, Step,
};
use crate::{
    base::{atomic_write, domain::{MemberCall, ResearchMember, Status}, models::ASTRA, now_iso, schema, Failure, Res},
    seams::sha256_hex,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

mod venue;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ReviewRecord {
    pub verdict: String,
    pub findings: Vec<serde_json::Value>,
    pub input_hash: String,
    pub model: Option<String>,
    pub usd: Option<f64>,
    pub tokens: u64,
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scores: Option<serde_json::Value>,
}
fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}
fn remove_result(path: &Path) -> Res<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(e)),
    }
}
pub fn input_files(store: &Path) -> Res<Vec<(String, PathBuf)>> {
    let files = vec![
        ("manuscript.json", readiness::final_manuscript_path(store)),
        (
            "evidence.json",
            super::paper_dir(store).join("evidence.json"),
        ),
        ("journal-rules.md", readiness::rules_path(store)),
        (
            "citation-report.json",
            readiness::citation_report_path(store),
        ),
        ("numbers-report.json", readiness::numbers_report_path(store)),
        ("compile-report.json", readiness::compile_report_path(store)),
        ("manuscript.pdf", readiness::pdf_path(store)),
    ];
    for (_, path) in &files {
        if !path.is_file() {
            return Err(Failure::new(
                "not_ready",
                format!("missing {}", path.display()),
            ));
        }
    }
    Ok(files.into_iter().map(|(n, p)| (n.to_owned(), p)).collect())
}
pub fn current_input_hash(store: &Path) -> Res<String> {
    let mut material = String::new();
    for (name, path) in input_files(store)? {
        let bytes = fs::read(path).map_err(io)?;
        material.push_str(&format!("{name}\0{}\n", sha256_hex(&bytes)));
    }
    Ok(sha256_hex(material.as_bytes()))
}
pub fn review(
    cfg: &RunConfig,
    reviewer: &dyn ResearchMember,
    budget: &mut PaperBudget,
    stop: &AtomicBool,
) -> Res<ReviewRecord> {
    review_with_venue(cfg, reviewer, budget, stop, None)
}

pub(super) fn check_venue(venue: Option<&str>) -> Res<()> {
    venue::lookup(venue).map(|_| ())
}

pub(super) fn run_for_session(
    cfg: &RunConfig,
    reviewer: &dyn ResearchMember,
    stop: &AtomicBool,
    venue: Option<&str>,
) -> Res<ReviewRecord> {
    let run_id = state::load(&cfg.store)?
        .ok_or_else(|| Failure::new("not_ready", "state missing"))?
        .run_id;
    let mut budget = PaperBudget::open(&cfg.store, &run_id, cfg.fable_cap_usd)?;
    review_with_venue(cfg, reviewer, &mut budget, stop, venue)
}

#[cfg(feature = "app")]
pub(crate) use venue::ReviewScore;

#[cfg(feature = "app")]
pub(crate) fn current_scores(store: &Path) -> Option<Vec<ReviewScore>> {
    let state = state::load(store).ok()??;
    if !state::current(&state, Step::Review) {
        return None;
    }
    let path = super::paper_dir(store).join("review/review.json");
    let record: ReviewRecord = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let scores = record.scores.as_ref()?;
    let rubric = venue::lookup(record.venue.as_deref()).ok()??;
    if state.steps.get(&Step::Review)?.output != record.input_hash
        || current_input_hash(store).ok()? != record.input_hash
    {
        return None;
    }
    let files = input_files(store).ok()?;
    let names: Vec<_> = files.iter().map(|(name, _)| name.as_str()).collect();
    rubric.validate_scores(scores, &record.findings, &names).ok()?;
    rubric.score_rows(scores, &record.findings)
}

pub fn review_with_venue(
    cfg: &RunConfig,
    reviewer: &dyn ResearchMember,
    budget: &mut PaperBudget,
    stop: &AtomicBool,
    venue_id: Option<&str>,
) -> Res<ReviewRecord> {
    let rubric = venue::lookup(venue_id)?;
    let dir = super::paper_dir(&cfg.store).join("review");
    let result_path = dir.join("review.json");
    let st = state::load(&cfg.store)?;
    let reject = |error: Failure| -> Res<ReviewRecord> {
        remove_result(&result_path)?;
        if st
            .as_ref()
            .is_some_and(|s| s.steps.contains_key(&Step::Review))
        {
            state::invalidate(&cfg.store, Step::Review)?;
        }
        Err(error)
    };
    let Some(st) = st.as_ref() else {
        return reject(Failure::new("not_ready", "paper state missing"));
    };
    for &step in state::upstream(Step::Review) {
        if !state::current(st, step) {
            return reject(Failure::new(
                "not_ready",
                format!("{step:?} is not current"),
            ));
        }
    }
    if stop.load(Ordering::SeqCst) {
        return reject(Failure::new("cancelled", "review cancelled"));
    }
    remove_result(&result_path)?;
    state::invalidate(&cfg.store, Step::Review)?;
    let input = dir.join("input");
    match fs::remove_dir_all(&input) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(io(e)),
    }
    fs::create_dir_all(&input).map_err(io)?;
    let instructions = include_str!("../../engine/paper/prompts/review.md")
        .split_once("<!-- venue review -->")
        .ok_or_else(|| Failure::new("not_ready", "review instructions missing"))?;
    let mut prompt = format!("{}\n\n", instructions.0);
    if let Some(rubric) = &rubric {
        let description = serde_json::to_string_pretty(rubric)
            .map_err(|e| Failure::new("invalid_rubric", e.to_string()))?;
        prompt.push_str(&format!("{}\n{description}\n\n", instructions.1.trim()));
    }
    let files = input_files(&cfg.store)?;
    let mut material = String::new();
    for (name, path) in &files {
        let bytes = fs::read(path).map_err(io)?;
        atomic_write(&input.join(name), &bytes).map_err(io)?;
        let hash = sha256_hex(&bytes);
        material.push_str(&format!("{name}\0{hash}\n"));
        if name == "manuscript.pdf" {
            prompt.push_str(&format!(
                "=== manuscript.pdf === sha256 {hash}, staged as input/manuscript.pdf"
            ));
        } else {
            let content = std::str::from_utf8(&bytes)
                .map_err(|e| Failure::new("malformed", e.to_string()))?;
            prompt.push_str(&format!("=== {name} ===\n{content}\n"));
        }
    }
    budget.before_call(&cfg.store, &cfg.home, "reviewer", ASTRA)?;
    let schema = review_schema(rubric.as_ref());
    let call = MemberCall {
        member: "reviewer".into(),
        stage: "paper-review".into(),
        prompt,
        readable: files.iter().map(|(name, _)| input.join(name)).collect(),
        out_dir: dir,
        schema: schema.clone(),
        timeout_s: cfg.timeout_s,
    };
    let reply = reviewer.call(&call, stop);
    let charged = budget.charge(
        &cfg.store,
        &cfg.home,
        "reviewer",
        ASTRA,
        reply.usd,
        reply.tokens,
    );
    remove_result(&result_path)?;
    if stop.load(Ordering::SeqCst) {
        return Err(Failure::new("cancelled", "review cancelled"));
    }
    if reply.status != Status::Ok {
        return Err(Failure::new(
            "member_failed",
            reply
                .detail
                .unwrap_or_else(|| reply.status.word().to_owned()),
        ));
    }
    let output = reply
        .output
        .ok_or_else(|| Failure::new("malformed", "missing output"))?;
    schema::validate(&schema, &output).map_err(|e| Failure::new("malformed", e))?;
    let findings = output["findings"].as_array().unwrap();
    let scores = output.get("scores");
    if let (Some(rubric), Some(scores)) = (&rubric, scores) {
        let input_names: Vec<_> = files.iter().map(|(name, _)| name.as_str()).collect();
        rubric.validate_scores(scores, findings, &input_names)?;
    }
    charged.map_err(|e| Failure::new("budget_exceeded", e.to_string()))?;
    let input_hash = current_input_hash(&cfg.store)?;
    if input_hash != sha256_hex(material.as_bytes()) {
        return Err(Failure::new(
            "not_ready",
            "review inputs changed during call",
        ));
    }
    let record = ReviewRecord {
        verdict: output["verdict"].as_str().unwrap().to_owned(),
        findings: findings.clone(),
        input_hash,
        model: reply.model,
        usd: reply.usd,
        tokens: reply.tokens,
        at: now_iso(),
        venue: venue_id.filter(|_| rubric.is_some()).map(str::to_owned),
        scores: scores.cloned(),
    };
    let bytes =
        serde_json::to_vec_pretty(&record).map_err(|e| Failure::new("json", e.to_string()))?;
    atomic_write(&result_path, &bytes).map_err(io)?;
    if let Err(e) = readiness::record_gate(
        &cfg.store,
        Step::Review,
        &record.input_hash,
        true,
        Some(record.verdict.clone()),
    ) {
        let _ = fs::remove_file(&result_path);
        return Err(e);
    }
    Ok(record)
}

fn review_schema(rubric: Option<&venue::Rubric>) -> serde_json::Value {
    let mut schema = serde_json::from_str(include_str!("../../engine/paper/reviewer.schema.json"))
        .expect("valid reviewer schema");
    venue::specialize_schema(&mut schema, rubric);
    schema
}

#[cfg(test)]
pub(crate) fn shipped_review_schemas() -> Vec<(&'static str, serde_json::Value)> {
    let mut schemas = vec![("paper reviewer without venue", review_schema(None))];
    let venues: std::collections::BTreeMap<String, venue::Rubric> =
        serde_json::from_str(include_str!("../../engine/paper/presets/venues.json")).unwrap();
    for (name, rubric) in venues {
        assert_eq!(name, "iclr", "name the new review schema in the inventory");
        schemas.push(("paper reviewer iclr", review_schema(Some(&rubric))));
    }
    schemas
}
