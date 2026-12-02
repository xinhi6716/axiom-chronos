//! D1 contention, store reservations and the lock dependency graph of build lanes.
#[path = "build_lock_order.rs"]
mod builds;
#[path = "reservation.rs"]
pub mod reservation;
use crate::checker::{Model, Rule};
use crate::statechart::View;
use reservation::{Phase, Tx};

pub const COVERED: &[&str] = &[
    "src/base/events.rs",
    "src/base/locks.rs",
    "src/base/proc.rs",
    "src/bridge/codex_tool.rs",
    "src/codex/run.rs",
    "src/codex/slots.rs",
    "src/orch/evidence/carry.rs",
    "src/orch/evidence/full.rs",
    "src/orch/evidence/runner.rs",
    "src/orch/lifecycle.rs",
    "src/orch/lifecycle/core/claims_impl.rs",
    "src/orch/lifecycle/core/claims_leaf.rs",
    "src/orch/lifecycle/core/finish_impl.rs",
    "src/orch/lifecycle/core/matrix.rs",
    "src/orch/lifecycle/core/reservation.rs",
    "src/orch/receipts.rs",
    "src/orch/store.rs",
    "src/orch/store/locking.rs",
    "src/orch/supervise/cycle.rs",
    "src/orch/supervise/pool.rs",
    "src/orch/validation.rs",
    "src/orch/worktrees/queue.rs",
    "src/setup/mod.rs",
    "src/storage/lane.rs",
    "src/storage/lane/builds.rs",
];
pub const LEAVES_OUT: &[&str] = &[
    "Two processes, one store and unit, and one successor. Each reservation transaction is atomic under store; the claims leaf only copies or changes one entry.",
    "The store gate and file lock are one rank. Time is discrete; only waiting consumes time. The peer can retain events across the deadline.",
    "Holder-file I/O, OS scheduling, crash/event replay and ACCEPT single-flight are outside this model. The live claims leaf has a separate Loom check.",
    "The build projection covers lock nesting in the engine, including Cargo's profile lock. It assumes child build commands do not re-enter engine operations on their own lane.",
];
pub const IDENTIFIERS: &[&str] = &["pc", "held"];

pub const D1_ORDER: [&str; 5] = ["store", "events", "runs", "routing", "claims"];
pub const CAPS: [u8; 5] = [30, 10, 5, 5, 1];
const STORE: u8 = 0;
const EVENTS: u8 = 1;
const RUNS: u8 = 2;
const ROUTING: u8 = 3;
const CLAIMS: u8 = 4;
const DONE: usize = usize::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Correct,
    ClaimsSpansStore,
    ReversedAcquire,
    ReversedWithoutRankGuard,
    NoEventsDeadline,
    ChildUnderLock,
    MissingFence,
    ReversedMergeSlot,
}

pub fn t11_controls() -> Vec<(Variant, &'static str)> {
    use Variant::*;
    vec![
        (ClaimsSpansStore, "IncreasingRank"),
        (ReversedAcquire, "IncreasingRank"),
        (NoEventsDeadline, "BoundedWait"),
        (ChildUnderLock, "NoChildUnderLock"),
        (MissingFence, "FenceUnchanged"),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Take(u8),
    Unwind,
    Child,
}
use Op::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wait {
    Until(u8),
    Forever,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct Call {
    pub pc: usize,
    pub held: u8,
    pub outer: u8,
    pub wait: Option<Wait>,
    pub timeout: bool,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct Locks {
    pub calls: [Call; 2],
    pub peer_lock: u8,
    pub inverted: bool,
    pub child: bool,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum State {
    Locks(Locks),
    Transaction(Tx),
    BuildOrder(bool),
}

pub struct LockOrder {
    pub variant: Variant,
}

impl LockOrder {
    fn program(&self, actor: usize, peer_lock: u8) -> Vec<Op> {
        if actor == 1 {
            return if peer_lock == CLAIMS {
                vec![Take(STORE), Take(EVENTS), Unwind]
            } else {
                vec![Take(peer_lock), Unwind]
            };
        }
        let mut ops = vec![
            Take(STORE),
            Take(EVENTS),
            Take(RUNS),
            Take(ROUTING),
            Take(CLAIMS),
            Unwind,
            Child,
        ];
        match self.variant {
            Variant::ClaimsSpansStore => {
                ops.remove(4);
                ops.insert(0, Take(CLAIMS));
            }
            Variant::ReversedAcquire | Variant::ReversedWithoutRankGuard => ops.swap(0, 1),
            Variant::ChildUnderLock => {
                ops.pop();
                ops.insert(1, Child);
            }
            _ => {}
        }
        ops
    }

    pub fn acquire_order(&self, actor: usize) -> Vec<&'static str> {
        self.program(actor, EVENTS)
            .into_iter()
            .filter_map(|op| match op {
                Take(l) => Some(D1_ORDER[l as usize]),
                _ => None,
            })
            .collect()
    }

    fn lock_steps(&self, locks: Locks) -> Vec<(&'static str, State)> {
        let mut out = Vec::new();
        for actor in 0..2 {
            let mut t = locks;
            let call = &mut t.calls[actor];
            let prog = self.program(actor, t.peer_lock);
            let Some(&op) = prog.get(call.pc) else {
                continue;
            };
            let action = match op {
                Take(_) if call.outer == 0 => {
                    call.held = 0;
                    call.wait = None;
                    call.timeout = true;
                    call.pc = DONE;
                    "LockTimeout"
                }
                Take(l) if call.held >> l != 0 && self.variant != Variant::ReversedWithoutRankGuard => {
                    t.inverted = true;
                    call.pc = DONE;
                    call.held = 0;
                    call.wait = None;
                    "LockOrderError"
                }
                Take(l) if l != CLAIMS && locks.calls[1 - actor].held & (1 << l) != 0 => {
                    if call.wait.is_some() {
                        continue;
                    }
                    call.wait = Some(if l == EVENTS && self.variant == Variant::NoEventsDeadline {
                        Wait::Forever
                    } else {
                        Wait::Until(call.outer.min(CAPS[l as usize]))
                    });
                    "Wait"
                }
                Take(l) => {
                    call.wait = None;
                    call.held |= 1 << l;
                    call.pc += 1;
                    ["TakeStore", "TakeEvents", "TakeRuns", "TakeRouting", "TakeClaims"][l as usize]
                }
                Unwind => {
                    call.held = 0;
                    call.pc += 1;
                    "Unlock"
                }
                Child => {
                    t.child |= call.held != 0;
                    call.pc += 1;
                    "RunChild"
                }
            };
            out.push((action, State::Locks(t)));
        }
        if locks.calls.iter().any(|c| c.wait.is_some()) {
            let mut t = locks;
            let mut timeout = false;
            for (actor, call) in t.calls.iter_mut().enumerate() {
                if call.pc >= self.program(actor, locks.peer_lock).len() {
                    continue;
                }
                call.outer = call.outer.saturating_sub(1);
                if let Some(Wait::Until(n)) = call.wait {
                    if n <= 1 || call.outer == 0 {
                        call.pc = DONE;
                        call.held = 0;
                        call.wait = None;
                        call.timeout = true;
                        timeout = true;
                    } else {
                        call.wait = Some(Wait::Until(n - 1));
                    }
                }
            }
            out.push((if timeout { "LockTimeout" } else { "Clock" }, State::Locks(t)));
        }
        out
    }
}

impl Model for LockOrder {
    type State = State;
    fn name(&self) -> &'static str {
        use Variant::*;
        match self.variant {
            Correct => "LockOrder",
            ReversedAcquire => "LockOrderReversedAcquire",
            ReversedWithoutRankGuard => "ReversedWithoutRankGuard",
            ClaimsSpansStore => "ClaimsSpansStore",
            NoEventsDeadline => "NoEventsDeadline",
            ChildUnderLock => "ChildUnderLock",
            MissingFence => "MissingFence",
            ReversedMergeSlot => "ReversedMergeSlot",
        }
    }
    fn init(&self) -> Vec<State> {
        let mut out = vec![State::Transaction(Tx::default()), State::BuildOrder(false)];
        for peer_lock in STORE..=CLAIMS {
            for outer in [2, 12] {
                let call = Call {
                    pc: 0,
                    held: 0,
                    outer,
                    wait: None,
                    timeout: false,
                };
                out.push(State::Locks(Locks {
                    calls: [call; 2],
                    peer_lock,
                    inverted: false,
                    child: false,
                }));
            }
        }
        out
    }
    fn next(&self, s: &State) -> Vec<(&'static str, State)> {
        match *s {
            State::Locks(l) => self.lock_steps(l),
            State::Transaction(t) => t
                .next(self.variant == Variant::MissingFence)
                .into_iter()
                .map(|(a, t)| (a, State::Transaction(t)))
                .collect(),
            State::BuildOrder(false) => vec![("RecordBuildDependencies", State::BuildOrder(true))],
            State::BuildOrder(true) => Vec::new(),
        }
    }
    fn rules(&self) -> Vec<Rule<State>> {
        let variant = self.variant;
        vec![
            Rule {
                name: "NoWaitCycle",
                reader: "Store callers and build lanes cannot form a circular wait.",
                holds: Box::new(move |s| {
                    if matches!(s, State::BuildOrder(true)) {
                        return builds::acyclic(variant == Variant::ReversedMergeSlot);
                    }
                    let State::Locks(locks) = s else { return true };
                    !(0..2).all(|actor| {
                        let call = locks.calls[actor];
                        call.wait.is_some()
                            && matches!(
                                (LockOrder { variant }).program(actor, locks.peer_lock).get(call.pc),
                                Some(Take(rank)) if locks.calls[1 - actor].held & (1 << rank) != 0
                            )
                    })
                }),
            },
            Rule {
                name: "IncreasingRank",
                reader: "A caller never requests a lower or equal rank.",
                holds: Box::new(|s| !matches!(s, State::Locks(l) if l.inverted)),
            },
            Rule {
                name: "BoundedWait",
                reader: "Every contended call has a deadline within its remaining time.",
                holds: Box::new(
                    |s| !matches!(s, State::Locks(l) if l.calls.iter().any(|c| match c.wait { Some(Wait::Until(n)) => n > c.outer, Some(Wait::Forever) => true, None => false })),
                ),
            },
            Rule {
                name: "NoChildUnderLock",
                reader: "A caller starts git only after releasing its locks.",
                holds: Box::new(|s| !matches!(s, State::Locks(l) if l.child)),
            },
            Rule {
                name: "FenceUnchanged",
                reader: "A worker starts only with the reservation and inputs it sampled.",
                holds: Box::new(
                    |s| !matches!(s, State::Transaction(t) if t.launched_against.is_some_and(|f| f != t.saved)),
                ),
            },
        ]
    }
    fn vars(&self, s: &State) -> Vec<(String, String)> {
        let label = match s {
            State::Locks(l) if l.inverted => "Out-of-order request refused",
            State::Locks(l) if l.calls.iter().any(|c| c.timeout) => "Caller timed out",
            State::Locks(l) if l.calls.iter().any(|c| c.wait.is_some()) => "Waiting for a peer",
            State::Locks(l) if l.calls.iter().any(|c| c.held != 0) => "Inside a critical section",
            State::Locks(_) => "Outside the locks",
            State::BuildOrder(false) => "Build lock order",
            State::BuildOrder(true) => "Build lock dependencies recorded",
            State::Transaction(t) => match t.phase {
                Phase::Ready => "Ready to resume",
                Phase::Reserved => "Reservation written",
                Phase::Sampled => "Sampling finished",
                Phase::Working => "Runner launched",
                Phase::Closed => "Call ended",
            },
        };
        vec![("stage".into(), label.into())]
    }
}

pub fn view() -> View<'static> {
    View {
        state: Some(Box::new(|v| v[0].1.clone())),
        step: Some(Box::new(|a, _, _| {
            Some(
                match a {
                    "SampleClean" => "find no dirty files [outside the locks]",
                    "CleanupDropsStale" | "SettleDropsStale" => "forget the old entry [disk ownership changed]",
                    "TakeStore" => "enter the store [when free]",
                    "TakeEvents" => "take the event log [when free]",
                    "TakeRuns" => "take the run log [when free]",
                    "TakeRouting" => "take the routing log [when free]",
                    "TakeClaims" => "enter the local map [for one entry]",
                    "Unlock" => "leave the critical section [when finished]",
                    "RunChild" => "start git [at the sampling step]",
                    "LockOrderError" => "refuse the request [rank would decrease]",
                    "Wait" => "wait for a lock [another process owns it]",
                    "Clock" => "time passes [a caller waits]",
                    "LockTimeout" => "unwind the call [deadline reached]",
                    "RecordBuildDependencies" => "record nesting of build locks",
                    "Reserve" => "save a reservation [unit is free]",
                    "SampleDirty" => "read the dirty files [outside the locks]",
                    "SampleUnavailable" => "sampling failed [outside the locks]",
                    "CommitResume" => "start the worker [baseline available]",
                    "Conflict" => "refuse the commit [inputs changed]",
                    "RefuseMissingBaseline" => "stop the resume [baseline unavailable]",
                    "DropStale" => "forget the old entry [disk ownership changed]",
                    "ForeignRelease" => "another process clears the reservation [unit claimed]",
                    "ForeignReserve" => "another attempt takes the unit [unit released]",
                    "ForeignEdit" => "another writer changes inputs [resume in progress]",
                    _ => "close the attempt [ownership confirmed]",
                }
                .into(),
            )
        })),
        title: Some("Who may resume work and when callers wait".into()),
        ..Default::default()
    }
}
