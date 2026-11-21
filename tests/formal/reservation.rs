//! Store-serialized transactions for the D1 reservation model. Each transaction is a
//! single store critical section, including its short local-map update. Sampling is a
//! separate, unlocked step. A foreign release cannot reach into the first process's map.

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct Key {
    pub store: u8,
    pub unit: u8,
    pub attempt: u8,
}

const FIRST: Key = Key {
    store: 1,
    unit: 1,
    attempt: 1,
};
const NEXT: Key = Key { attempt: 2, ..FIRST };

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct Claim {
    pub key: Key,
    pub pid: u8,
}

#[derive(Clone, Copy, Default, Debug, Hash, PartialEq, Eq)]
pub struct Fence {
    pub row: Option<Claim>,
    unit_state: u8,
    evidence_count: u8,
    checkpoint_attempt: u8,
    checkpoint_stage: u8,
    brief_hash: u8,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct Entry {
    pub key: Key,
    pub baseline: Option<u8>,
}

pub fn locally_live(entry: Option<Entry>, disk: Option<Claim>) -> bool {
    matches!((entry,disk), (Some(e), Some(c)) if e.key == c.key)
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Ready,
    Reserved,
    Sampled,
    Working,
    Closed,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct Tx {
    pub phase: Phase,
    pub disk: Fence,
    pub local: [Option<Entry>; 2],
    pub saved: Fence,
    pub sample: Option<u8>,
    pub edited: bool,
    pub released: bool,
    pub launched_against: Option<Fence>,
}

impl Tx {
    pub fn next(self, missing_fence: bool) -> Vec<(&'static str, Self)> {
        let mut out = Vec::new();
        let mut t = self;
        match self.phase {
            Phase::Ready => {
                t.disk.row = Some(Claim { key: FIRST, pid: 7 });
                t.local[0] = Some(Entry {
                    key: FIRST,
                    baseline: None,
                });
                t.saved = t.disk;
                t.phase = Phase::Reserved;
                out.push(("Reserve", t));
            }
            Phase::Reserved => {
                t.phase = Phase::Sampled;
                out.push(("SampleUnavailable", t));
                t.sample = Some(1);
                out.push(("SampleDirty", t));
                t.sample = Some(0);
                out.push(("SampleClean", t));
            }
            Phase::Sampled => {
                if !missing_fence && (self.disk != self.saved || !locally_live(self.local[0], self.disk.row)) {
                    t.cancel();
                    out.push(("Conflict", t));
                } else if let Some(baseline) = self.sample {
                    t.launched_against = Some(t.disk);
                    t.disk.checkpoint_attempt = FIRST.attempt;
                    t.local[0] = Some(Entry {
                        key: FIRST,
                        baseline: Some(baseline),
                    });
                    t.phase = Phase::Working;
                    out.push(("CommitResume", t));
                } else {
                    t.cancel();
                    out.push(("RefuseMissingBaseline", t));
                }
            }
            Phase::Working => {
                for op in ["Finish", "Cleanup", "Settle"] {
                    let mut t = self;
                    let current = locally_live(t.local[0], t.disk.row);
                    t.cancel();
                    if current && op == "Finish" {
                        t.disk.evidence_count += 1;
                    }
                    let action = match (current, op) {
                        (false, "Finish") => "DropStale",
                        (false, "Cleanup") => "CleanupDropsStale",
                        (false, "Settle") => "SettleDropsStale",
                        _ => op,
                    };
                    out.push((action, t));
                }
            }
            Phase::Closed => {}
        }
        if matches!(self.phase, Phase::Reserved | Phase::Sampled | Phase::Working) && !self.released {
            let mut t = self;
            t.disk.row = None;
            t.released = true;
            out.push(("ForeignRelease", t));
        }
        if self.released && self.disk.row.is_none() && self.local[1].is_none() {
            let mut t = self;
            t.disk.row = Some(Claim { key: NEXT, pid: 8 });
            t.disk.checkpoint_attempt = NEXT.attempt;
            t.local[1] = Some(Entry {
                key: NEXT,
                baseline: None,
            });
            out.push(("ForeignReserve", t));
        }
        if matches!(self.phase, Phase::Reserved | Phase::Sampled) && !self.edited {
            for field in 0..5 {
                let mut t = self;
                match field {
                    0 => t.disk.unit_state += 1,
                    1 => t.disk.evidence_count += 1,
                    2 => t.disk.checkpoint_attempt += 1,
                    3 => t.disk.checkpoint_stage += 1,
                    _ => t.disk.brief_hash += 1,
                }
                t.edited = true;
                out.push(("ForeignEdit", t));
            }
        }
        out
    }

    fn cancel(&mut self) {
        if self.disk.row.is_some_and(|c| c.key == FIRST) {
            self.disk.row = None;
        }
        self.local[0] = None;
        self.phase = Phase::Closed;
    }
}
