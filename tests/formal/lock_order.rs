//! LockOrder: the cross-process lock order of ruling D1 (provisional until round 3):
//! claims (in-process) -> store -> events -> runs -> routing, with no git, VERIFY, ACCEPT or
//! other child process while any of them is held. Three runs share the locks: claiming a unit
//! and releasing a claim in one process (they share that process's claims mutex), and
//! recording a run receipt in another process. Each run takes its locks, lets them go in
//! reverse, then may start a child process.

use crate::checker::{Model, Rule};
use crate::statechart::{Vars, View};

pub const COVERED: &[&str] = &["src/orch/lifecycle.rs", "src/orch/store.rs", "src/base/events.rs", "src/orch/receipts.rs"];

pub const LEAVES_OUT: &[&str] = &[
    "Lock deadlines: D1's lock_timeout fallback is left out, so a wait cycle shows as a run that never ends.",
    "Which data each lock guards and what the runs write under it.",
    "More than three runs, and runs that repeat.",
    "The claims mutex inside one process is checked with loom, not here (cfg(loom)).",
    "D1's final form: round 3 may shrink or remove the claims mutex; the model is re-synced then.",
];

pub const IDENTIFIERS: &[&str] = &[
    "pc_claim", "pc_release", "pc_receipt", "owner_claims_p1", "owner_claims_p2", "owner_store",
    "owner_events", "owner_runs", "owner_routing", "child_under_lock", "Acquire", "Release", "RunChild",
];

pub const LOCKS: [&str; 6] = ["claims_p1", "claims_p2", "store", "events", "runs", "routing"];
const ACTORS: [&str; 3] = ["claim", "release", "receipt"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Correct,
    ReversedAcquire,
    ChildUnderLock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Acquire(usize),
    Release(usize),
    RunChild,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct State {
    pub pc: [usize; 3],
    pub owner: [Option<usize>; 6],
    pub child_under_lock: bool,
}

pub struct LockOrder {
    pub variant: Variant,
}

pub fn t11_controls() -> Vec<(Variant, &'static str)> { Vec::new() }

const CLAIMS_P1: usize = 0;
const STORE: usize = 2;
const EVENTS: usize = 3;
const RUNS: usize = 4;
const ROUTING: usize = 5;

impl LockOrder {
    pub fn program(&self, actor: usize) -> Vec<Op> {
        use Op::*;
        match (actor, self.variant) {
            (0, Variant::ChildUnderLock) => vec![
                Acquire(CLAIMS_P1), Acquire(STORE), RunChild, Acquire(EVENTS),
                Release(EVENTS), Release(STORE), Release(CLAIMS_P1),
            ],
            (0, _) => vec![
                Acquire(CLAIMS_P1), Acquire(STORE), Acquire(EVENTS),
                Release(EVENTS), Release(STORE), Release(CLAIMS_P1), RunChild,
            ],
            (1, _) => vec![Acquire(CLAIMS_P1), Acquire(STORE), Release(STORE), Release(CLAIMS_P1)],
            (_, Variant::ReversedAcquire) => vec![
                Acquire(EVENTS), Acquire(STORE), Acquire(RUNS), Acquire(ROUTING),
                Release(ROUTING), Release(RUNS), Release(STORE), Release(EVENTS), RunChild,
            ],
            _ => vec![
                Acquire(STORE), Acquire(EVENTS), Acquire(RUNS), Acquire(ROUTING),
                Release(ROUTING), Release(RUNS), Release(EVENTS), Release(STORE), RunChild,
            ],
        }
    }

    /// The order each program takes its locks in, for the order check against D1.
    pub fn acquire_order(&self, actor: usize) -> Vec<&'static str> {
        self.program(actor)
            .into_iter()
            .filter_map(|op| match op {
                Op::Acquire(l) => Some(LOCKS[l]),
                _ => None,
            })
            .collect()
    }
}

/// The order of ruling D1, with the in-process claims mutex first.
pub const D1_ORDER: [&str; 5] = ["claims", "store", "events", "runs", "routing"];

pub fn waits_in_cycle(s: &State, programs: &[Vec<Op>; 3]) -> bool {
    let waits_on = |a: usize| -> Option<usize> {
        match programs[a].get(s.pc[a]) {
            Some(Op::Acquire(l)) => s.owner[*l].filter(|o| *o != a),
            _ => None,
        }
    };
    for start in 0..3 {
        let mut at = start;
        for _ in 0..3 {
            match waits_on(at) {
                Some(next) if next == start => return true,
                Some(next) => at = next,
                None => break,
            }
        }
    }
    false
}

impl Model for LockOrder {
    type State = State;

    fn name(&self) -> &'static str {
        match self.variant {
            Variant::Correct => "LockOrder",
            Variant::ReversedAcquire => "LockOrderReversedAcquire",
            Variant::ChildUnderLock => "LockOrderChildUnderLock",
        }
    }

    fn init(&self) -> Vec<State> {
        vec![State { pc: [0; 3], owner: [None; 6], child_under_lock: false }]
    }

    fn next(&self, s: &State) -> Vec<(&'static str, State)> {
        let mut out = Vec::new();
        for a in 0..3 {
            let program = self.program(a);
            let Some(op) = program.get(s.pc[a]) else { continue };
            let mut t = s.clone();
            t.pc[a] += 1;
            match *op {
                Op::Acquire(l) => {
                    if s.owner[l].is_some() {
                        continue;
                    }
                    t.owner[l] = Some(a);
                    out.push(("Acquire", t));
                }
                Op::Release(l) => {
                    t.owner[l] = None;
                    out.push(("Release", t));
                }
                Op::RunChild => {
                    if s.owner.contains(&Some(a)) {
                        t.child_under_lock = true;
                    }
                    out.push(("RunChild", t));
                }
            }
        }
        out
    }

    fn rules(&self) -> Vec<Rule<State>> {
        let programs = [self.program(0), self.program(1), self.program(2)];
        vec![
            Rule {
                name: "NoWaitCycle",
                reader: "No two runs ever wait for each other's locks.",
                holds: Box::new(move |s| !waits_in_cycle(s, &programs)),
            },
            Rule {
                name: "NoChildUnderLock",
                reader: "No git, VERIFY, ACCEPT or worker process starts while a lock is held.",
                holds: Box::new(|s| !s.child_under_lock),
            },
        ]
    }

    fn vars(&self, s: &State) -> Vec<(String, String)> {
        let mut out = Vec::new();
        out.push(("child_under_lock".into(), if s.child_under_lock { "TRUE" } else { "FALSE" }.into()));
        for (l, name) in LOCKS.iter().enumerate() {
            let who = s.owner[l].map(|a| format!("\"{}\"", ACTORS[a])).unwrap_or_else(|| "\"none\"".into());
            out.push((format!("owner_{name}"), who));
        }
        for (a, name) in ACTORS.iter().enumerate() {
            out.push((format!("pc_{name}"), s.pc[a].to_string()));
        }
        out
    }
}

fn owner_of(vars: &Vars, lock: &str) -> String {
    vars.iter()
        .find(|(k, _)| k == &format!("owner_{lock}"))
        .map(|(_, v)| v.trim_matches('"').to_string())
        .unwrap_or_default()
}

fn label(vars: &Vars) -> String {
    let held: Vec<String> = LOCKS
        .iter()
        .filter(|l| owner_of(vars, l) != "none")
        .map(|l| format!("{} has {}", owner_of(vars, l), l.replace('_', " ")))
        .collect();
    if held.is_empty() {
        "No lock held".into()
    } else {
        held.join(", ")
    }
}

fn step_label(action: &str, from: &Vars, to: &Vars) -> Option<String> {
    let changed = LOCKS.iter().find(|l| owner_of(from, l) != owner_of(to, l));
    Some(match (action, changed) {
        ("Acquire", Some(l)) => format!("{} takes {}", owner_of(to, l), l.replace('_', " ")),
        ("Release", Some(l)) => format!("{} lets go of {}", owner_of(from, l), l.replace('_', " ")),
        _ => "a run starts a child process".into(),
    })
}

pub fn view() -> View<'static> {
    View {
        state: Some(Box::new(label)),
        step: Some(Box::new(step_label)),
        group: None,
        colors: Vec::new(),
        title: Some("Who holds which lock".into()),
    }
}
