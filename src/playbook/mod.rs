mod answers;
mod catalog;
mod arena;
mod gates;
pub use arena::install_arena_reader;
mod hillclimb;
mod intake;
pub mod journal;
mod records;
mod reply;
mod skills;

use crate::base::Res;
use std::path::Path;

pub use answers::forensics_follow_up;
pub use catalog::{catalog, reply_fields as try_reply_fields, Entry, Step};
pub use gates::{checkpoint_state, Checkpoint};
pub use intake::{design_checkpoint, effective_mode};
pub use reply::{install_narrator_prose_check, resolved_reply};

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
    ($(($variant:path, $name:literal, $text:expr $(,)?)),+ $(,)?) => {
        const PLAYBOOKS: [(Playbook, &str); 23] = [$(($variant, $name),)+ (Playbook::FigureItOut, "figure-it-out")];

        fn source(p: Playbook) -> (&'static str, &'static str) {
            match p {
                $($variant => {
                    const PATH: &str = concat!("third_party/pstack/skills/poteto-mode/playbooks/", $name, ".md");
                    (PATH, $text)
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
    (
        Playbook::AuthoringASkill, "authoring-a-skill",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/authoring-a-skill.md"),
    ),
    (
        Playbook::AutonomousRun, "autonomous-run",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/autonomous-run.md"),
    ),
    (
        Playbook::AutopilotFull, "autopilot-full",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/autopilot-full.md"),
    ),
    (
        Playbook::AutopilotStack, "autopilot-stack",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/autopilot-stack.md"),
    ),
    (
        Playbook::Babysit, "babysit",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/babysit.md"),
    ),
    (
        Playbook::BugFix, "bug-fix",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/bug-fix.md"),
    ),
    (
        Playbook::Eval, "eval",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/eval.md"),
    ),
    (
        Playbook::Feature, "feature",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/feature.md"),
    ),
    (
        Playbook::Hillclimb, "hillclimb",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/hillclimb.md"),
    ),
    (
        Playbook::Investigation, "investigation",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/investigation.md"),
    ),
    (
        Playbook::MultiPhasePlan, "multi-phase-plan",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/multi-phase-plan.md"),
    ),
    (
        Playbook::OpeningAPr, "opening-a-pr",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/opening-a-pr.md"),
    ),
    (
        Playbook::PauseSafely, "pause-safely",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/pause-safely.md"),
    ),
    (
        Playbook::PerfIssue, "perf-issue",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/perf-issue.md"),
    ),
    (
        Playbook::Prototype, "prototype",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/prototype.md"),
    ),
    (
        Playbook::Refactoring, "refactoring",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/refactoring.md"),
    ),
    (
        Playbook::RuntimeForensics, "runtime-forensics",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/runtime-forensics.md"),
    ),
    (
        Playbook::SessionPickup, "session-pickup",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/session-pickup.md"),
    ),
    (
        Playbook::Shipping, "shipping",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/shipping.md"),
    ),
    (
        Playbook::TraceForensics, "trace-forensics",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/trace-forensics.md"),
    ),
    (
        Playbook::VisualParity, "visual-parity",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/visual-parity.md"),
    ),
    (
        Playbook::WorktreeCleanup, "worktree-cleanup",
        include_str!("../../third_party/pstack/skills/poteto-mode/playbooks/worktree-cleanup.md"),
    ),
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

/// Runs `f` on this thread with bug-fix's catalog entry broken, for callers' failure tests.
#[cfg(test)]
pub(crate) fn with_damaged_bug_fix<T>(f: impl FnOnce() -> T) -> T {
    catalog::tests::with_damaged_bug_fix(f)
}

/// The catalog mode a playbook runs in unless the wish or the declared mode narrows it.
pub fn default_mode(p: Playbook) -> Res<&'static str> {
    catalog::entry(p).map(|e| e.mode)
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
