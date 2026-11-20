mod answers;
mod catalog;
mod gates;
mod hillclimb;
mod intake;
mod records;
mod reply;
mod skills;

use crate::base::Res;
use std::path::Path;

pub use answers::forensics_follow_up;
pub use catalog::{catalog, reply_fields as try_reply_fields, Entry, Step};
pub use intake::{design_checkpoint, effective_mode};
pub use reply::resolved_reply;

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

macro_rules! sources {
    ($(($variant:path, $name:literal)),+ $(,)?) => {
        const PLAYBOOKS: [(Playbook, &str); 24] = [$(($variant, $name),)+ (Playbook::FigureItOut, "figure-it-out")];

        fn source(p: Playbook) -> (&'static str, &'static str) {
            match p {
                $($variant => {
                    const PATH: &str = concat!("third_party/pstack/skills/poteto-mode/playbooks/", $name, ".md");
                    (PATH, include_str!(concat!("../../third_party/pstack/skills/poteto-mode/playbooks/", $name, ".md")))
                },)+
                Playbook::FigureItOut => (
                    "third_party/pstack/skills/figure-it-out/SKILL.md",
                    include_str!("../../third_party/pstack/skills/figure-it-out/SKILL.md"),
                ),
            }
        }
    };
}

sources! {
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
}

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
    intake::intake(wish)
}

pub fn classify(wish: &str, mode: &str) -> Option<Playbook> {
    intake::classify(wish, mode)
}

pub fn reply_fields(p: Playbook) -> Vec<&'static str> {
    try_reply_fields(p).unwrap_or_else(|e| panic!("{}: {}", e.kind, e.message))
}

pub fn check_step(store: &Path, step: &str) -> Res<()> {
    gates::check_step(store, step)
}

pub fn check_reply(store: &Path) -> Res<()> {
    resolved_reply(store).map(|_| ())
}

pub fn done_gate(store: &Path) -> Res<()> {
    check_step(store, "close")
}
