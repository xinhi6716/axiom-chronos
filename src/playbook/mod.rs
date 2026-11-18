use crate::base::Res;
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
