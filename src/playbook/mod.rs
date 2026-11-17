use crate::base::{Failure, Res};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playbook {
    AuthoringASkill,
    AutonomousRun,
    AutopilotFull,
    AutopilotStack,
    Babysit,
    BugFix,
    Eval,
    Feature,
    Hillclimb,
    Investigation,
    MultiPhasePlan,
    OpeningAPr,
    Orchestrate,
    PauseSafely,
    PerfIssue,
    Prototype,
    Refactoring,
    RuntimeForensics,
    SessionPickup,
    Shipping,
    TraceForensics,
    VisualParity,
    WorktreeCleanup,
    FigureItOut,
}

const PLAYBOOKS: [(Playbook, &str); 24] = [
    (Playbook::AuthoringASkill, "authoring-a-skill"),
    (Playbook::AutonomousRun, "autonomous-run"),
    (Playbook::AutopilotFull, "autopilot-full"),
    (Playbook::AutopilotStack, "autopilot-stack"),
    (Playbook::Babysit, "babysit"),
    (Playbook::BugFix, "bug-fix"),
    (Playbook::Eval, "eval"),
    (Playbook::Feature, "feature"),
    (Playbook::Hillclimb, "hillclimb"),
    (Playbook::Investigation, "investigation"),
    (Playbook::MultiPhasePlan, "multi-phase-plan"),
    (Playbook::OpeningAPr, "opening-a-pr"),
    (Playbook::Orchestrate, "orchestrate"),
    (Playbook::PauseSafely, "pause-safely"),
    (Playbook::PerfIssue, "perf-issue"),
    (Playbook::Prototype, "prototype"),
    (Playbook::Refactoring, "refactoring"),
    (Playbook::RuntimeForensics, "runtime-forensics"),
    (Playbook::SessionPickup, "session-pickup"),
    (Playbook::Shipping, "shipping"),
    (Playbook::TraceForensics, "trace-forensics"),
    (Playbook::VisualParity, "visual-parity"),
    (Playbook::WorktreeCleanup, "worktree-cleanup"),
    (Playbook::FigureItOut, "figure-it-out"),
];

pub fn id(p: Playbook) -> &'static str {
    PLAYBOOKS
        .iter()
        .find(|(value, _)| *value == p)
        .map_or("", |(_, name)| *name)
}

pub fn parse(s: &str) -> Option<Playbook> {
    PLAYBOOKS
        .iter()
        .find(|(_, name)| *name == s)
        .map(|(value, _)| *value)
}

pub struct Intake {
    pub done: Option<String>,
    pub proof: Option<String>,
    pub known: Vec<String>,
    pub constraints: Vec<String>,
    pub unattended: bool,
}

pub fn intake(wish: &str) -> Intake {
    let _ = wish;
    Intake {
        done: None,
        proof: None,
        known: vec![],
        constraints: vec![],
        unattended: false,
    }
}

pub fn classify(wish: &str, mode: &str) -> Option<Playbook> {
    let _ = (wish, mode);
    None
}

pub fn reply_fields(p: Playbook) -> Vec<&'static str> {
    let _ = p;
    vec![]
}

pub fn check_step(store: &Path, step: &str) -> Res<()> {
    let _ = (store, step);
    Ok(())
}

pub fn check_reply(store: &Path) -> Res<()> {
    let _ = store;
    Ok(())
}

pub fn done_gate(store: &Path) -> Res<()> {
    let _ = store;
    Ok(())
}

#[derive(Debug)]
pub struct Step {
    pub id: &'static str,
    pub gate: &'static str,
    pub text: &'static str,
}

#[derive(Debug)]
pub struct Entry {
    pub playbook: Playbook,
    pub source: &'static str,
    pub mode: &'static str,
    pub steps: Vec<Step>,
    pub answer_schema: Option<&'static str>,
    pub reply: Option<&'static str>,
}

pub fn catalog() -> Res<&'static [Entry]> {
    Err(Failure::new("not_implemented", "playbook catalog"))
}

pub fn effective_mode(p: Playbook, mode: &str, wish: &str) -> &'static str {
    let _ = (p, mode, wish);
    "change"
}

pub fn design_checkpoint(wish: &str) -> bool {
    let _ = wish;
    false
}

pub fn forensics_follow_up(store: &Path) -> Res<Option<Playbook>> {
    let _ = store;
    Err(Failure::new("not_implemented", "forensics follow-up"))
}

pub fn resolved_reply(store: &Path) -> Res<Vec<(&'static str, String)>> {
    let _ = store;
    Err(Failure::new("not_implemented", "reply resolution"))
}
