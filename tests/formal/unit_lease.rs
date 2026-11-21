//! UnitLease: the supervisor's claim lease, fencing token, step journal and interrupted state
//! (modules.md ## supervise CONTRACT; SK-35). Two runners compete for one unit with one side
//! effect step. A runner may pause past its lease, die, or finish late; at most two attempts
//! are issued, as the CONTRACT's "reclaimed once with a new attempt".
//!
//! Claim and Begin follow `state::claim`, `state::checkpoint`, and lifecycle's two
//! `validate_attempt` checks around the writer preparation. Finish follows the
//! journal's fenced transition out of an active step. Expire and RecordInterruption
//! distinguish elapsed time from `state::maintain` recording a cut step. The pool
//! keeps the journal entry out of dispatch until adjudication releases that lease.

use crate::checker::{Model, Rule};
use crate::statechart::{Vars, View};

pub const COVERED: &[&str] = &[
    "src/orch/supervise/mod.rs",
    "src/orch/supervise/state.rs",
    "src/orch/supervise/cycle.rs",
    "src/orch/supervise/pool.rs",
    "src/orch/supervise/decisions.rs",
    "src/orch/lifecycle.rs",
    "src/orch/lifecycle/core/claims_impl.rs",
    "src/orch/lifecycle/core/finish_impl.rs",
    "src/orch/lifecycle/core/reservation.rs",
    "src/orch/store.rs",
];

pub const LEAVES_OUT: &[&str] = &[
    "Time: a lease runs out at any moment, so renewal every 10 s and the 30 s expiry are not modelled.",
    "More than one unit, more than two attempts, and units with more than one side effect step.",
    "What a decision does with an interrupted step; the model stops when the step is interrupted.",
    "The worker's own work before the side effect, VERIFY, ACCEPT (including a new fence at ReadyAccept) and review.",
    "Process identity: a runner that dies never comes back, and pid reuse is not modelled.",
];

pub const IDENTIFIERS: &[&str] = &[
    "holder", "issued", "runner1", "runner2", "journal", "stale_accepted", "reran_done",
    "retried_interrupted", "Claim", "Begin", "Expire", "Crash", "Finish", "Reclaim",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Correct,
    NoFencing,
    NoJournal,
    NoBeginFence,
    BudgetedRecovery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    Idle,
    Claimed(u8),
    InEffect(u8),
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Journal {
    Pending,
    Started(u8),
    Done,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct State {
    pub holder: Option<(usize, u8)>,
    pub issued: u8,
    pub runners: [Phase; 2],
    pub journal: Journal,
    pub stale_accepted: bool,
    pub stale_begin: bool,
    pub reran_done: bool,
    pub retried_interrupted: bool,
}

pub struct UnitLease {
    pub variant: Variant,
}

const ATTEMPTS: u8 = 2;

impl Model for UnitLease {
    type State = State;

    fn name(&self) -> &'static str {
        match self.variant {
            Variant::Correct => "UnitLease",
            Variant::NoFencing => "UnitLeaseNoFencing",
            Variant::NoJournal => "UnitLeaseNoJournal",
            Variant::NoBeginFence => "UnitLeaseNoBeginFence",
            Variant::BudgetedRecovery => "UnitLeaseBudgetedRecovery",
        }
    }

    fn init(&self) -> Vec<State> {
        vec![State {
            holder: None,
            issued: 0,
            runners: [Phase::Idle; 2],
            journal: Journal::Pending,
            stale_accepted: false,
            stale_begin: false,
            reran_done: false,
            retried_interrupted: false,
        }]
    }

    fn next(&self, s: &State) -> Vec<(&'static str, State)> {
        let mut out = Vec::new();
        let journal_kept = self.variant != Variant::NoJournal;
        for w in 0..2 {
            match s.runners[w] {
                Phase::Idle if s.holder.is_none() && s.issued < ATTEMPTS => {
                    let token = s.issued + 1;
                    match s.journal {
                        Journal::Pending => {
                            let mut t = s.clone();
                            t.issued = token;
                            t.holder = Some((w, token));
                            t.runners[w] = Phase::Claimed(token);
                            out.push(("Claim", t));
                        }
                        Journal::Done if !journal_kept => {
                            let mut t = s.clone();
                            t.issued = token;
                            t.holder = Some((w, token));
                            t.runners[w] = Phase::Claimed(token);
                            out.push(("Claim", t));
                        }
                        Journal::Started(_) => {
                            let mut t = s.clone();
                            t.issued = token;
                            if !journal_kept {
                                t.holder = Some((w, token));
                                t.runners[w] = Phase::InEffect(token);
                                t.journal = Journal::Started(token);
                                t.retried_interrupted = true;
                                out.push(("Reclaim", t));
                            }
                        }
                        _ => {}
                    }
                }
                Phase::Claimed(token) => {
                    let ready = match s.journal {
                        Journal::Pending => true,
                        Journal::Done => !journal_kept,
                        _ => false,
                    };
                    let owns = s.holder == Some((w, token)) && s.issued == token;
                    if ready && (owns || self.variant == Variant::NoBeginFence) {
                        let mut t = s.clone();
                        t.stale_begin |= !owns;
                        if t.journal == Journal::Done {
                            t.reran_done = true;
                        }
                        t.journal = Journal::Started(token);
                        t.runners[w] = Phase::InEffect(token);
                        out.push(("Begin", t));
                    }
                }
                Phase::InEffect(token) => {
                    let mut t = s.clone();
                    let latest = s.holder == Some((w, token)) && token == s.issued;
                    t.runners[w] = Phase::Idle;
                    if latest || self.variant == Variant::NoFencing {
                        t.journal = Journal::Done;
                        t.stale_accepted = !latest;
                        if s.holder == Some((w, token)) {
                            t.holder = None;
                        }
                    }
                    out.push(("Finish", t));
                }
                _ => {}
            }
            if matches!(s.runners[w], Phase::Claimed(_) | Phase::InEffect(_)) {
                let mut t = s.clone();
                t.runners[w] = Phase::Gone;
                out.push(("Crash", t));
            }
        }
        if s.holder.is_some() {
            let mut t = s.clone();
            t.holder = None;
            out.push(("Expire", t));
        }
        if journal_kept && matches!(s.journal, Journal::Started(_)) && s.holder.is_none()
            && (self.variant != Variant::BudgetedRecovery || s.issued < ATTEMPTS) {
            let mut t = s.clone();
            t.journal = Journal::Interrupted;
            out.push(("RecordInterruption", t));
        }
        out
    }

    fn rules(&self) -> Vec<Rule<State>> {
        vec![
            Rule {
                name: "StaleFinishRefused",
                reader: "A runner whose lease ran out can never record its result.",
                holds: Box::new(|s| !s.stale_accepted),
            },
            Rule {
                name: "StaleBeginRefused",
                reader: "Only the owner of the current lease can start the side effect.",
                holds: Box::new(|s| !s.stale_begin),
            },
            Rule {
                name: "InterruptionRecoverable",
                reader: "A stranded journal entry can be marked interrupted, even on the last attempt.",
                holds: { let variant = self.variant; Box::new(move |s| s.holder.is_some() || !matches!(s.journal, Journal::Started(_)) || UnitLease { variant }.next(s).iter().any(|(_,t)| t.journal == Journal::Interrupted)) },
            },
            Rule {
                name: "DoneStepNeverReruns",
                reader: "A step that finished never runs again.",
                holds: Box::new(|s| !s.reran_done),
            },
            Rule {
                name: "InterruptedNeverRetried",
                reader: "A step cut off in the middle waits for a decision; it never runs again on its own.",
                holds: Box::new(|s| !s.retried_interrupted),
            },
        ]
    }

    fn vars(&self, s: &State) -> Vec<(String, String)> {
        let phase = |p: Phase| match p {
            Phase::Idle => "\"idle\"".to_string(),
            Phase::Claimed(t) => format!("<<\"claimed\", {t}>>"),
            Phase::InEffect(t) => format!("<<\"in_effect\", {t}>>"),
            Phase::Gone => "\"gone\"".to_string(),
        };
        let journal = match s.journal {
            Journal::Pending => "\"pending\"".to_string(),
            Journal::Started(t) => format!("<<\"started\", {t}>>"),
            Journal::Done => "\"done\"".to_string(),
            Journal::Interrupted => "\"interrupted\"".to_string(),
        };
        let holder = match s.holder {
            None => "<<>>".to_string(),
            Some((w, t)) => format!("<<{}, {t}>>", w + 1),
        };
        let flag = |b: bool| if b { "TRUE" } else { "FALSE" }.to_string();
        vec![
            ("holder".into(), holder),
            ("issued".into(), s.issued.to_string()),
            ("journal".into(), journal),
            ("reran_done".into(), flag(s.reran_done)),
            ("retried_interrupted".into(), flag(s.retried_interrupted)),
            ("runner1".into(), phase(s.runners[0])),
            ("runner2".into(), phase(s.runners[1])),
            ("stale_accepted".into(), flag(s.stale_accepted)),
            ("stale_begin".into(), flag(s.stale_begin)),
        ]
    }
}

fn get<'v>(vars: &'v Vars, name: &str) -> &'v str {
    vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).unwrap_or("")
}

fn label(vars: &Vars) -> String {
    let held = get(vars, "holder") != "<<>>";
    let journal = get(vars, "journal");
    let bad = get(vars, "stale_accepted") == "TRUE"
        || get(vars, "reran_done") == "TRUE"
        || get(vars, "retried_interrupted") == "TRUE";
    let base = if journal == "\"pending\"" {
        if held { "Claimed, work not started" } else { "Waiting for a runner" }
    } else if journal.starts_with("<<\"started\"") {
        if held { "Side effect running under a live lease" } else { "Side effect running, lease lapsed" }
    } else if journal == "\"done\"" {
        if held { "Done, lease still held" } else { "Done" }
    } else {
        "Interrupted, waiting for a decision"
    };
    if bad {
        format!("{base} (a rule is broken)")
    } else {
        base.to_string()
    }
}

fn step_label(action: &str, from: &Vars, to: &Vars) -> Option<String> {
    let held = get(from, "holder") != "<<>>";
    let text = match action {
        "Claim" => "a runner takes the lease [while an attempt is left]",
        "Begin" if held => "the runner starts the side effect [while it owns the current lease]",
        "Begin" => "a runner starts the side effect [after its lease ran out]",
        "Expire" => "the lease runs out [while ownership is live]",
        "Crash" => "the runner dies [before returning its result]",
        "RecordInterruption" => "mark the step interrupted [after ownership is lost]",
        "Reclaim" => "a new runner finds the step cut off [while an attempt is left]",
        "Finish" if get(from, "journal") == get(to, "journal") => "a late result is refused [after ownership is lost]",
        "Finish" if get(to, "stale_accepted") == "TRUE" && get(from, "stale_accepted") == "FALSE" => {
            "a late result is recorded [after ownership is lost]"
        }
        "Finish" if held => "the runner records the result [while it holds the lease]",
        "Finish" => "a late result is recorded [after ownership is lost]",
        _ => action,
    };
    Some(text.to_string())
}

pub fn view() -> View<'static> {
    View {
        parent: None,
        state: Some(Box::new(label)),
        step: Some(Box::new(step_label)),
        group: None,
        colors: Vec::new(),
        title: Some("A unit's lease, from claim to done".into()),
    }
}
