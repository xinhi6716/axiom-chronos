use super::hillclimb::Stage;
use super::{
    answers, catalog::Entry, check_reply, hillclimb, intake, records::*, skills, Playbook,
};
use crate::base::{Failure, Res};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Other,
    Plan,
    Map,
    Dispatch,
    Build,
    Verify,
    Ship,
    Close,
}

impl Phase {
    fn of(step: &str, declared: bool, mode: &str) -> Self {
        match step {
            "plan" => Self::Plan,
            "map" | "architect" => Self::Map,
            "dispatch" | "schedule" | "claim" => Self::Dispatch,
            "green" | "fix" | "implement" | "migrate" | "build" | "run" | "edit" | "write"
            | "reshape" => Self::Build,
            "verify" | "accept" | "self-check" => Self::Verify,
            "ship" | "land" | "merge" | "push" | "open-pr" => Self::Ship,
            "done" | "close" => Self::Close,
            "red" | "ground" | "grounding" | "how" | "why" => Self::Other,
            _ if mode == "change" && !declared => Self::Build,
            _ => Self::Other,
        }
    }
}

struct Context<'a> {
    store: &'a Path,
    goal: Goal,
    entry: &'static Entry,
    plan: Plan,
    unit: Unit,
}

impl<'a> Context<'a> {
    fn load(store: &'a Path) -> Res<Self> {
        let goal = Goal::load(store)?;
        let entry = goal.entry()?;
        Ok(Self {
            store,
            goal,
            entry,
            plan: record(store, "plan.json")?.unwrap_or_default(),
            unit: record(store, "unit.json")?.unwrap_or_default(),
        })
    }

    fn run(&self, step: &str, phase: Phase, mode: &str, declared: bool) -> Res<()> {
        let p = self.entry.playbook;
        let build = matches!(
            phase,
            Phase::Dispatch | Phase::Build | Phase::Verify | Phase::Ship
        );
        let close = phase == Phase::Close;
        if mode == "answer" {
            let declared_read_only = self.entry.mode == "answer" && declared;
            let read_only = close
                || declared_read_only
                || matches!(
                    step,
                    "ground"
                        | "grounding"
                        | "how"
                        | "why"
                        | "plan"
                        | "answer"
                        | "reply"
                        | "narrate"
                        | "locate"
                        | "reduce"
                        | "diagnose"
                        | "capture"
                        | "ingest"
                        | "parse"
                );
            ensure(
                read_only,
                "answer_read_only",
                format!("answer mode cannot enter {step}"),
            )?;
        }
        let intake = intake::intake(&self.goal.wish);
        let unattended = self.goal.headless || intake.unattended;
        if unattended || p == Playbook::AutonomousRun {
            ensure(
                intake.done.is_some(),
                "done_predicate_required",
                "an unattended run needs a checkable DONE predicate",
            )?;
        }
        if matches!(
            phase,
            Phase::Plan | Phase::Map | Phase::Dispatch | Phase::Close
        ) {
            self.gate("coverage")?;
        }
        if close && unattended {
            self.gate("decisions")?;
        }
        if mode == "answer" {
            if close {
                self.gate("answer")?;
            }
            return Ok(());
        }
        if matches!(
            phase,
            Phase::Dispatch | Phase::Build | Phase::Verify | Phase::Ship | Phase::Close
        ) && (p == Playbook::BugFix || intake::repro(&self.goal.wish))
        {
            self.gate("red")?;
        }
        if matches!(phase, Phase::Verify | Phase::Ship | Phase::Close)
            && intake::parity(&self.goal.wish)
        {
            self.gate("parity")?;
        }
        let scaffold = self.unit.kind == "scaffold" && nonempty(&self.unit.id);
        if (close || (build && !scaffold)) && self.goal.requests_checkpoint() {
            self.gate("checkpoint")?;
        }
        if phase == Phase::Verify || close {
            self.gate("skills")?;
        }
        if phase == Phase::Dispatch {
            if self.unit.risk.iter().any(|r| r == "cross_module") {
                ensure(
                    present(&self.store.join("map.md")),
                    "map_required",
                    "cross_module risk needs a map before dispatch",
                )?;
            }
            if self.unit.risk.iter().any(|r| r == "novel") {
                self.gate("arms")?;
            }
            if self
                .unit
                .risk
                .iter()
                .any(|r| matches!(r.as_str(), "concurrency" | "state_machine" | "parser"))
            {
                self.gate("formal-offer")?;
            }
        }
        if matches!(phase, Phase::Ship | Phase::Close)
            && self.unit.risk.iter().any(|r| r == "prior_failure")
        {
            self.gate("adversary")?;
        }
        use Playbook::*;
        if (build || close)
            && matches!(
                p,
                BugFix | PerfIssue | Hillclimb | Refactoring | VisualParity | Prototype | Feature
            )
        {
            let gates: &[&str] = match p {
                BugFix => &["grounding", "why"],
                PerfIssue => &["bench", "grounding"],
                Refactoring => &["refactor-baseline", "grounding", "target-shape"],
                VisualParity => &["visual-baseline"],
                Prototype => &["scratch"],
                Feature => &["grounding", "map-arena"],
                Hillclimb => &[],
                _ => unreachable!(),
            };
            for gate in gates {
                self.gate(gate)?;
            }
        }
        if p == Feature && phase == Phase::Map {
            self.gate("grounding")?;
            if step == "map" {
                self.gate("map-arena")?;
            }
        }
        if p == Refactoring && matches!(phase, Phase::Plan | Phase::Map) {
            self.gate("target-shape")?;
        }
        if p == Hillclimb && (build || close) {
            let stage = match phase {
                Phase::Dispatch => Stage::Dispatch,
                Phase::Close => Stage::Close,
                _ => Stage::Iterate,
            };
            hillclimb::audit(self.store, &self.unit, stage)?;
        }
        if matches!(phase, Phase::Verify | Phase::Ship | Phase::Close) {
            if p == Refactoring {
                self.gate("parity")?;
            }
            if p == VisualParity {
                self.gate("visual-diff")?;
            }
        }
        if matches!(phase, Phase::Ship | Phase::Close) {
            if p == BugFix {
                self.gate("repro-verified")?;
            }
            if p == Feature {
                self.gate("contested")?;
            }
            if p == Refactoring {
                self.gate("reader-load")?;
            }
            if p == PerfIssue {
                ensure(
                    bench(self.store)?.paired().is_some(),
                    "post_fix_required",
                    "record a comparable post-fix measurement before closing",
                )?;
            }
            if p == AuthoringASkill {
                ensure(
                    !self.unit.authored_skills.is_empty(),
                    "skill_record_required",
                    "record the authored SKILL.md before closing",
                )?;
            }
        }
        Ok(())
    }

    fn gate(&self, gate: &str) -> Res<()> {
        let s = self.store;
        match gate {
            "journal" => Ok(()),
            "checkpoint" => checkpoint(s),
            "red" => red_pair(s, &self.unit).map(|_| ()),
            "repro-verified" => ensure(
                red_pair(s, &self.unit)?.1.is_some(),
                "repro_unverified",
                "re-run the same reproduction on the fixed surface",
            ),
            "grounding" => grounding(s, &self.plan.locations),
            "why" => why(s),
            "bench" => bench(s).map(|_| ()),
            "skills" => skills::validate(s, &self.unit, &self.plan),
            "answer" => answers::validate(s, &self.goal, self.entry.playbook)
                .and_then(|answer| answers::offer(&answer))
                .map(|_| ()),
            "reply" => check_reply(s),
            "freeze-harness" => hillclimb::audit(s, &self.unit, Stage::Freeze).map(|_| ()),
            "harness" => hillclimb::audit(s, &self.unit, Stage::Iterate).map(|_| ()),
            "hillclimb-stop" => hillclimb::audit(s, &self.unit, Stage::Close).map(|_| ()),
            "coverage" => self.coverage(),
            "decisions" => self.decisions(),
            "predicate" => ensure(
                intake::intake(&self.goal.wish).done.is_some(),
                "done_predicate_required",
                "state the predicate before iterating",
            ),
            "principles" => ensure(
                present(&s.join("grounding/principles.md")),
                "principles_required",
                "record the Principles section before the phases",
            ),
            "scratch" => scratch(s).map(|_| ()),
            "refactor-baseline" => refactor_baseline(s, &self.unit).map(|_| ()),
            "pin" | "parity" => {
                parity(s, &self.unit, self.entry.playbook == Playbook::Refactoring).map(|_| ())
            }
            "target-shape" => ensure(
                self.plan.target_shape.as_ref().is_some_and(|shape| {
                    [&shape.module_layout, &shape.types, &shape.call_graph]
                        .into_iter()
                        .all(|s| nonempty(s))
                }),
                "target_shape_required",
                "refactoring needs target module layout, types and call graph",
            ),
            "reader-load" => reader_load(s).map(|_| ()),
            "arms" => super::arena::unit_arms(s, &self.unit.id, self.unit.kind == "prototype"),
            "map-arena" => {
                if self
                    .plan
                    .modules
                    .iter()
                    .filter(|m| nonempty(m))
                    .collect::<BTreeSet<_>>()
                    .len()
                    > 1
                {
                    arms(s)
                } else {
                    Ok(())
                }
            }
            "contested" => {
                if self.plan.contested {
                    adversary(s, &self.unit)
                } else {
                    Ok(())
                }
            }
            "adversary" => adversary(s, &self.unit),
            "formal-offer" => self.formal_offer(),
            "visual-baseline" => visual_baseline(s).map(|_| ()),
            "visual-diff" => visual_diff(s).map(|_| ()),
            _ => Err(Failure::new(
                "invalid_playbook_catalog",
                format!("unknown gate {gate}"),
            )),
        }
    }

    fn coverage(&self) -> Res<()> {
        let wish = intake::intake(&self.goal.wish);
        for (name, requirement) in [("DONE", wish.done), ("PROOF", wish.proof)] {
            for part in requirement.iter().flat_map(|text| text.lines()) {
                ensure(
                    self.plan
                        .verifies
                        .iter()
                        .any(|v| nonempty(&v.command) && v.covers.iter().any(|s| s == part)),
                    "verify_coverage",
                    format!("a plan VERIFY must cover {name}: {part}"),
                )?;
            }
        }
        Ok(())
    }

    fn decisions(&self) -> Res<()> {
        let rows = decisions(self.store)?;
        ensure(
            !rows.is_empty()
                && self
                    .plan
                    .forks
                    .iter()
                    .all(|f| rows.iter().any(|row| row.id == *f && nonempty(&row.reason))),
            "decision_rows_required",
            "record decisions for the run and each fork",
        )
    }

    fn formal_offer(&self) -> Res<()> {
        let rows = decisions(self.store)?;
        let offers: Vec<_> = rows
            .iter()
            .filter(|row| row.kind == "formal_offer" && row.id == self.unit.id)
            .collect();
        ensure(
            offers.len() == 1
                && nonempty(&offers[0].reason)
                && (!(self.goal.headless || intake::intake(&self.goal.wish).unattended)
                    || offers[0].adjudicated),
            "formal_offer_required",
            "record exactly one formal offer for this unit (adjudicated when unattended)",
        )
    }

    fn audit_journal(&self) -> Res<()> {
        let rows: Vec<JournalRow> = record(self.store, "step-journal.json")?.unwrap_or_default();
        let mut relevant = rows
            .iter()
            .filter(|r| self.entry.steps.iter().any(|s| s.id == r.step));
        for step in &self.entry.steps {
            let row = relevant
                .next()
                .filter(|r| r.step == step.id)
                .ok_or_else(|| {
                    Failure::new(
                        "unresolved_step",
                        format!(
                            "{}: missing or out of order: {}",
                            super::id(self.entry.playbook),
                            step.id
                        ),
                    )
                })?;
            if row.state == "done" {
                self.gate(step.gate)?;
            } else {
                ensure(
                    self.entry.playbook != Playbook::Feature || step.id != "implement",
                    "unresolved_step",
                    "feature implementation cannot be skipped",
                )?;
                ensure(
                    row.state.strip_prefix("skip:").is_some_and(nonempty),
                    "unresolved_step",
                    format!("{} must be done or skip: <reason>", step.id),
                )?;
            }
        }
        ensure(
            relevant.next().is_none(),
            "unresolved_step",
            "duplicated or out-of-order mandatory playbook step",
        )
    }
}

#[derive(Deserialize)]
struct JournalRow {
    step: String,
    state: String,
}

#[derive(Deserialize)]
struct Decision {
    id: String,
    reason: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    adjudicated: bool,
}

fn decisions(store: &Path) -> Res<Vec<Decision>> {
    jsonl(store, "decisions.jsonl")
}

pub(super) fn grounding(s: &Path, locations: &[String]) -> Res<()> {
    let text = read(&s.join("grounding/how.md"))?.unwrap_or_default();
    ensure(
        nonempty(&text) && locations.iter().all(|l| nonempty(l) && text.contains(l)),
        "grounding_required",
        "ground every plan location in grounding/how.md",
    )
}

pub(super) fn why(s: &Path) -> Res<()> {
    ensure(
        read(&s.join("grounding/why.md"))?.is_some_and(|s| nonempty(&s)),
        "why_required",
        "record the why trail in grounding/why.md",
    )
}

#[derive(Deserialize)]
pub(super) struct Bench {
    version: u64,
    method: BenchMethod,
    errors: Vec<serde_json::Value>,
    metrics: BTreeMap<String, Metric>,
}

#[derive(Deserialize)]
struct BenchMethod {
    limiter: String,
    tuning: String,
    repeats: usize,
    end_to_end: String,
    work_done: u64,
}

#[derive(Deserialize)]
struct Metric {
    samples: Vec<f64>,
    p50: f64,
    unit: String,
}

impl Bench {
    pub fn paired(&self) -> Option<(String, String, String)> {
        let baseline = self.metrics.get("baseline")?;
        let after = self.metrics.get("post_fix")?;
        if baseline.unit != after.unit {
            return None;
        }
        Some((
            format!("{} {}", baseline.p50, baseline.unit),
            format!("{} {}", after.p50, after.unit),
            format!("{:+} {}", after.p50 - baseline.p50, baseline.unit),
        ))
    }
}

pub(super) fn bench(s: &Path) -> Res<Bench> {
    let bench: Bench = required(s, "bench/results.json", "baseline_required")?;
    ensure(
        bench.version == 1 && bench.method.repeats >= 5 && bench.method.work_done != 0
            && bench.errors.is_empty()
            && [&bench.method.limiter, &bench.method.tuning, &bench.method.end_to_end]
                .into_iter().all(|v| nonempty(v))
            && bench.metrics.contains_key("baseline")
            && bench.metrics.values().all(|m| m.vetted(bench.method.repeats)),
        "baseline_required",
        "a vetted baseline needs work and error counts, a limiter, tuning, relevance and repeated raw samples",
    )?;
    Ok(bench)
}

impl Metric {
    fn vetted(&self, repeats: usize) -> bool {
        if !nonempty(&self.unit)
            || self.samples.len() < repeats
            || self.samples.iter().any(|sample| *sample < 0.0)
        {
            return false;
        }
        let mut sorted = self.samples.clone();
        sorted.sort_unstable_by(f64::total_cmp);
        self.p50 == sorted[(sorted.len() - 1) / 2]
    }
}

#[derive(Deserialize)]
pub(super) struct RefactorBase {
    base: String,
    capture: String,
    pub pin: String,
}

pub(super) fn refactor_baseline(s: &Path, unit: &Unit) -> Res<RefactorBase> {
    let row: RefactorBase = required(s, "refactor-baseline.json", "baseline_required")?;
    ensure(
        !row.base.is_empty()
            && row.base == unit.base
            && under(s, &row.capture).is_some_and(|p| present(&p)),
        "baseline_required",
        "capture the baseline from the unit's base",
    )?;
    let rows: Vec<Evidence> = jsonl(s, "evidence.jsonl")?;
    ensure(
        nonempty(&row.pin)
            && rows.iter().any(|e| {
                e.kind == "pin"
                    && e.scoped(unit)
                    && e.commit == row.base
                    && e.exit_code == 0
                    && e.command == row.pin
            }),
        "pin_required",
        "record a passing characterization pin on the base",
    )?;
    Ok(row)
}

pub(super) fn parity(s: &Path, unit: &Unit, refactor: bool) -> Res<Evidence> {
    let rows: Vec<Evidence> = jsonl(s, "evidence.jsonl")?;
    let pin: Option<RefactorBase> = if refactor {
        record(s, "refactor-baseline.json")?
    } else {
        None
    };
    let last = rows.into_iter().rev().find(|e| {
        matches!(e.kind.as_str(), "unchanged" | "parity")
            && e.scoped(unit)
            && e.commit != unit.base
            && pin.as_ref().is_none_or(|p| e.command == p.pin)
    });
    if refactor && last.as_ref().is_some_and(|e| e.exit_code != 0) {
        return Err(Failure::new(
            "pin_broken",
            "behavior changed: split into a bug-fix or feature unit",
        ));
    }
    last.filter(|e| e.exit_code == 0).ok_or_else(|| {
        Failure::new("parity_required", "record passing UNCHANGED or equivalence evidence")
    })
}

#[derive(Deserialize)]
pub(super) struct ReaderLoad {
    branches: i64,
    wrappers: i64,
    loc: i64,
    #[serde(default)]
    reason: String,
}

impl ReaderLoad {
    pub fn report(&self) -> String {
        format!(
            "branches: {:+}, wrappers: {:+}, LOC: {:+}",
            self.branches, self.wrappers, self.loc
        )
    }
}

pub(super) fn reader_load(s: &Path) -> Res<ReaderLoad> {
    let delta: ReaderLoad = required(s, "reader-load.json", "reader_load_required")?;
    let lowers = [delta.branches, delta.wrappers, delta.loc]
        .into_iter()
        .any(|d| d < 0);
    ensure(
        lowers && (delta.wrappers <= 0 || nonempty(&delta.reason)),
        "reader_load_required",
        "refactor must lower reader load; added indirection needs a reason",
    )?;
    Ok(delta)
}

#[derive(Deserialize)]
struct Arms {
    candidates: Vec<Arm>,
    synthesis: String,
}

#[derive(Deserialize)]
struct Arm {
    model: String,
    artifact: String,
}

fn arms(s: &Path) -> Res<()> {
    use crate::base::{family_of, Family};
    let arms: Arms = required(s, "arms.json", "arms_required")?;
    let candidates: Vec<_> = arms
        .candidates
        .iter()
        .filter_map(|a| {
            let family = family_of(&a.model);
            let artifact = under(s, &a.artifact)?;
            (family != Family::Unknown && present(&artifact)).then_some((family, artifact))
        })
        .collect();
    let independent = candidates.iter().enumerate().any(|(i, (family, path))| {
        candidates[i + 1..]
            .iter()
            .any(|(other_family, other_path)| family != other_family && path != other_path)
    });
    ensure(
        independent && under(s, &arms.synthesis).is_some_and(|p| present(&p)),
        "arms_required",
        "design needs two different-family candidates and a synthesis artifact",
    )
}

#[derive(Deserialize)]
struct Approval {
    approved: bool,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    approved_by: String,
    #[serde(default)]
    map_sha256: String,
}

fn checkpoint_approved(s: &Path, map: Option<&str>) -> Res<bool> {
    let approval: Option<Approval> = record(s, "checkpoint.json")?;
    Ok(approval.is_some_and(|a| {
            a.approved
                && a.kind == "design_checkpoint"
                && nonempty(&a.approved_by)
                && map.is_some_and(|map| {
                    nonempty(map) && format!("{:x}", Sha256::digest(map.as_bytes())) == a.map_sha256
                })
        }))
}

fn checkpoint(s: &Path) -> Res<()> {
    let map = read(&s.join("modules.md"))?;
    ensure(
        checkpoint_approved(s, map.as_deref())?,
        "checkpoint_required",
        "the requested design checkpoint needs sign-off on the current modules.md before implementation",
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Checkpoint {
    Open,
    Required,
}

/// `module` supplies the exact map text used for scheduling and the candidate's kind.
pub fn checkpoint_state(store: &Path, goal: &str, module: (Option<&str>, Option<&str>)) -> Res<Checkpoint> {
    let (map, kind) = module;
    if kind == Some("scaffold") || !record::<Goal>(store, goal)?.is_some_and(|g| g.requests_checkpoint())
        || checkpoint_approved(store, map)?
    {
        return Ok(Checkpoint::Open);
    }
    Ok(Checkpoint::Required)
}

#[derive(Deserialize)]
struct Adversary {
    commit: String,
    artifact: String,
    findings: Vec<String>,
}

fn adversary(s: &Path, unit: &Unit) -> Res<()> {
    let a: Adversary = required(s, "adversary.json", "adversary_required")?;
    ensure(
        nonempty(&a.commit)
            && a.commit == unit.head
            && under(s, &a.artifact).is_some_and(|p| present(&p))
            && a.findings
                .iter()
                .all(|f| matches!(f.as_str(), "fixed" | "ruled")),
        "adversary_required",
        "run the adversary on built code and resolve each reproduced finding",
    )
}

#[derive(Deserialize)]
pub(super) struct Prototype {
    pub scratch_path: String,
    changed: Vec<String>,
}

pub(super) fn scratch(s: &Path) -> Res<Prototype> {
    let prototype: Prototype = required(s, "prototype.json", "scratch_required")?;
    let root = under(s, "scratch");
    let path = under(s, &prototype.scratch_path);
    ensure(
        path.as_ref().zip(root.as_ref()).is_some_and(|(p, root)| {
            p.is_dir()
                && p.starts_with(root)
                && prototype
                    .changed
                    .iter()
                    .all(|f| under(s, f).is_some_and(|file| file.starts_with(p)))
        }),
        "scratch_required",
        "prototype writes belong only in the isolated scratch directory",
    )?;
    Ok(prototype)
}

#[derive(Deserialize)]
pub(super) struct Visual {
    pub harness: String,
    pub components: BTreeMap<String, ComponentCapture>,
}

#[derive(Deserialize)]
pub(super) struct ComponentCapture {
    baseline: String,
    candidate: Option<String>,
    pub pixel_diff: Option<u64>,
}

fn visual_baseline(s: &Path) -> Res<Visual> {
    let visual: Visual = required(s, "visual-parity.json", "capture_required")?;
    ensure(
        under(s, &visual.harness).is_some_and(|p| present(&p))
            && !visual.components.is_empty()
            && visual.components.iter().all(|(name, c)| {
                nonempty(name) && under(s, &c.baseline).is_some_and(|p| present(&p))
            }),
        "capture_required",
        "record a baseline harness and each component's baseline capture before migrating",
    )?;
    Ok(visual)
}

pub(super) fn visual_diff(s: &Path) -> Res<Visual> {
    let visual = visual_baseline(s)?;
    ensure(
        visual.components.values().all(|c| {
            c.pixel_diff == Some(0)
                && c.candidate
                    .as_ref()
                    .and_then(|p| under(s, p))
                    .zip(under(s, &c.baseline))
                    .is_some_and(|(p, baseline)| p != baseline && present(&p))
        }),
        "capture_diff_required",
        "each component needs a distinct candidate capture and a zero pixel diff",
    )?;
    Ok(visual)
}

pub(super) fn check_step(store: &Path, step: &str) -> Res<()> {
    let step = step.trim().to_ascii_lowercase();
    let ctx = Context::load(store)?;
    let spec = ctx.entry.steps.iter().find(|s| s.id == step);
    let mode = intake::effective_mode(ctx.entry.playbook, &ctx.goal.mode, &ctx.goal.wish)?;
    let phase = Phase::of(&step, spec.is_some(), mode);
    ctx.run(&step, phase, mode, spec.is_some())?;
    if phase == Phase::Close {
        ctx.audit_journal()?;
        return check_reply(store);
    }
    if let Some(spec) = spec {
        ctx.gate(spec.gate)?;
    }
    Ok(())
}
