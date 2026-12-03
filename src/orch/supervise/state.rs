use super::{io, now_ms, process::Owner, LEASE_MS};

#[cfg(test)]
#[path = "state_clock_tests.rs"]
pub(super) mod clock_tests;
use crate::base::{self, Failure, Res};
use crate::orch::{attempts::Usage, worktrees::Writer};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions, TryLockError},
    io::ErrorKind,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stage {
    Claimed,
    PrepareWriter,
    Worker,
    RecoverClaim,
    Verify,
    ReadyAccept,
    Accept,
    RecoverAccept,
    Settling,
    WaitingExpiry,
    Done,
    Interrupted,
    Failed,
    Held,
    Released,
}

impl Stage {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Claimed
                | Self::PrepareWriter
                | Self::Worker
                | Self::RecoverClaim
                | Self::Verify
                | Self::ReadyAccept
                | Self::Accept
                | Self::RecoverAccept
                | Self::Settling
        )
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Lease {
    #[serde(flatten)]
    pub owner: Owner,
    pub attempt_id: String,
    pub fence: u64,
    pub expires_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Entry {
    pub lease: Lease,
    pub stage: Stage,
    pub message: Option<String>,
    #[serde(default)]
    retryable_failure: bool,
    #[serde(default)]
    pub writer: Option<Writer>,
    #[serde(default)]
    pub receipt_open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started: Option<bool>,
    #[serde(default)]
    pub usage: Usage,
    #[serde(default)]
    pub completed: Vec<Stage>,
}

impl Entry {
    pub fn needs_adjudication(&self) -> bool {
        self.stage == Stage::Interrupted || (self.stage == Stage::Failed && !self.retryable_failure)
    }
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Journal {
    next_fence: u64,
    pub held: bool,
    pub stopped: bool,
    pub entries: BTreeMap<String, Entry>,
}

impl Journal {
    fn has_live_leases(&self) -> bool {
        self.entries.values().any(|e| e.stage.active() || e.stage == Stage::WaitingExpiry)
    }
}

pub(super) fn read<T: DeserializeOwned>(path: &Path) -> Res<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| Failure::new("supervisor_state", format!("{}: {e}", path.display()))),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io(err)),
    }
}

pub(super) fn write(path: &Path, value: &impl Serialize) -> Res<()> {
    let bytes = serde_json::to_vec(value).map_err(io)?;
    base::atomic_write(path, &bytes).map_err(io)
}

pub(super) fn lock_file(path: &Path) -> Res<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io)
}

pub(super) fn load(store: &Path) -> Res<Journal> {
    Ok(read(&store.join("supervise-steps.json"))?.unwrap_or_default())
}

fn update<T>(store: &Path, f: impl FnOnce(&mut Journal) -> Res<(T, bool)>) -> Res<T> {
    let lock = lock_file(&store.join("supervise-state.lock"))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(TryLockError::WouldBlock) => {
                return Err(Failure::new(
                    "lock_timeout",
                    "supervise-state.lock holder unknown",
                ))
            }
            Err(TryLockError::Error(e)) => return Err(io(e)),
        }
    }
    let mut journal = load(store)?;
    let (result, changed) = f(&mut journal)?;
    if changed {
        write(&store.join("supervise-steps.json"), &journal)?;
    }
    Ok(result)
}

pub(super) fn hold(store: &Path, held: bool) -> Res<Value> {
    update(store, |j| {
        let changed = j.held != held;
        j.held = held;
        if changed && !held {
            for entry in j.entries.values_mut().filter(|e| e.stage == Stage::Held) {
                entry.stage = Stage::Released;
            }
        }
        Ok((
            json!({"held": held, "steps": j.entries, "next": if held { "resume" } else { "dispatch_ready" }}),
            changed,
        ))
    })
}

pub(super) fn set_stopped(store: &Path, stopped: bool) -> Res<()> {
    if !store.is_dir() && stopped {
        return Ok(());
    }
    update(store, |j| {
        let changed = j.stopped != stopped;
        j.stopped = stopped;
        Ok(((), changed))
    })
}

pub(super) fn release_ready(store: &Path, unit: &str, entry: &Entry) -> Res<bool> {
    if !matches!(entry.stage, Stage::Done | Stage::Failed) || entry.needs_adjudication() {
        return Ok(false);
    }
    let rows = crate::orch::evidence(store, unit)?;
    let ready = crate::orch::derive_unit_state(store, unit, &rows, false);
    if !matches!(ready.as_str(), "pending" | "failed") {
        return Ok(false);
    }
    release(store, unit, entry)
}

pub(super) fn release(store: &Path, unit: &str, expected: &Entry) -> Res<bool> {
    update(store, |j| {
        let Some(entry) = j.entries.get_mut(unit).filter(|entry| {
            entry.stage == expected.stage
                && entry.lease.fence == expected.lease.fence
                && entry.lease.attempt_id == expected.lease.attempt_id
        }) else {
            return Ok((false, false));
        };
        entry.stage = Stage::Released;
        Ok((true, true))
    })
}

pub(super) fn claim(store: &Path, unit: &str, owner: &Owner, now: u64) -> Res<Option<Lease>> {
    update(store, |j| {
        if j.stopped
            || j.held
            || j.entries
                .get(unit)
                .is_some_and(|entry| entry.stage != Stage::Released)
        {
            return Ok((None, false));
        }
        let fence = j.next_fence.checked_add(1).ok_or_else(|| {
            Failure::new("fence_exhausted", "supervisor fencing counter exhausted")
        })?;
        j.next_fence = fence;
        let attempt = super::orch_attempt_number(store, unit)?;
        let lease = Lease {
            owner: owner.clone(),
            attempt_id: format!("{attempt}-{}", base::unique()),
            fence,
            expires_ms: now.saturating_add(LEASE_MS),
        };
        j.entries.insert(
            unit.into(),
            Entry {
                lease: lease.clone(),
                stage: Stage::Claimed,
                message: None,
                retryable_failure: false,
                writer: None,
                receipt_open: false,
                turn_started: None,
                usage: Usage::default(),
                completed: vec![],
            },
        );
        Ok((Some(lease), true))
    })
}

pub(super) fn checkpoint(
    store: &Path,
    unit: &str,
    lease: &Lease,
    from: Stage,
    change: impl FnOnce(&mut Entry),
) -> Res<()> {
    let sampled = now_ms(store)?;
    update(store, |j| {
        let (_, now) = recheck_clock(store, sampled)?;
        let entry = j
            .entries
            .get_mut(unit)
            .filter(|e| {
                e.lease.fence == lease.fence
                    && e.lease.owner == lease.owner
                    && e.lease.attempt_id == lease.attempt_id
                    && e.lease.expires_ms > now
                    && e.stage == from
            })
            .ok_or_else(|| {
                Failure::new(
                    "conflict",
                    format!("stale supervisor lease or step for {unit}"),
                )
            })?;
        let previous = entry.stage;
        change(entry);
        if previous != entry.stage
            && (j.held || j.stopped)
            && matches!(
                entry.stage,
                Stage::PrepareWriter | Stage::Worker | Stage::Verify | Stage::Accept
            )
        {
            return Err(Failure::new("interrupted", "supervisor held or stopped"));
        }
        Ok(((), true))
    })
}

pub(super) fn transition(
    store: &Path,
    unit: &str,
    lease: &Lease,
    from: Stage,
    to: Stage,
    message: Option<String>,
) -> Res<()> {
    checkpoint(store, unit, lease, from, |entry| {
        if message.is_none() && to != Stage::Interrupted && !entry.completed.contains(&from) {
            entry.completed.push(from);
        }
        entry.stage = to;
        entry.message = message;
    })
}

pub(super) fn writer_ready(store: &Path, unit: &str, lease: &Lease, writer: Writer) -> Res<()> {
    checkpoint(store, unit, lease, Stage::PrepareWriter, |entry| {
        entry.writer = Some(writer);
        if !entry.completed.contains(&Stage::PrepareWriter) {
            entry.completed.push(Stage::PrepareWriter);
        }
        entry.stage = Stage::Worker;
    })
}

pub(super) fn record_failure(
    store: &Path,
    unit: &str,
    lease: &Lease,
    retryable: bool,
) -> Res<()> {
    checkpoint(store, unit, lease, Stage::Settling, |entry| {
        entry.stage = Stage::Failed;
        entry.retryable_failure = retryable;
    })
}

fn recheck_clock(store: &Path, sampled: u64) -> Res<(u64, u64)> {
    let floor = base::clock::read_floor(store)?.unwrap_or_default().max(0) as u64;
    let issued = sampled.max(floor);
    // Fence against time elapsed acquiring the journal lock. Renewals still use issued time.
    let now = issued.max(base::clock::wall_ms() as u64);
    Ok((issued, now))
}

pub(super) fn maintain(store: &Path, owner: &Owner, renew: bool) -> Res<Vec<(String, Entry)>> {
    if !load(store)?.has_live_leases() {
        return Ok(Vec::new());
    }
    let sampled = now_ms(store)?;
    update(store, |j| {
        let mut changed = false;
        let mut lost = vec![];
        if !j.has_live_leases() {
            return Ok((lost, false));
        }
        let (issued, now) = recheck_clock(store, sampled)?;
        for (unit, entry) in &mut j.entries {
            if entry.stage == Stage::WaitingExpiry && entry.lease.expires_ms <= now {
                entry.stage = Stage::Released;
                changed = true;
                continue;
            }
            if !entry.stage.active() {
                continue;
            }
            if entry.lease.expires_ms > now && entry.lease.owner == *owner {
                if renew {
                    entry.lease.expires_ms = issued.saturating_add(LEASE_MS);
                    changed = true;
                }
            } else if entry.lease.expires_ms <= now {
                let resume = match entry.stage {
                    Stage::Worker if entry.turn_started == Some(false) => Some(Stage::RecoverClaim),
                    Stage::Accept => Some(Stage::RecoverAccept),
                    Stage::Settling if entry.message.is_none() && entry.completed.contains(&Stage::Accept) => {
                        Some(Stage::RecoverAccept)
                    }
                    Stage::ReadyAccept | Stage::RecoverClaim | Stage::RecoverAccept => Some(entry.stage),
                    _ => None,
                };
                if let Some(stage) = resume.filter(|_| entry.writer.is_some()) {
                    j.next_fence = j.next_fence.checked_add(1).ok_or_else(|| {
                        Failure::new("fence_exhausted", "supervisor fencing counter exhausted")
                    })?;
                    entry.lease.fence = j.next_fence;
                    entry.lease.owner = owner.clone();
                    entry.lease.expires_ms = issued.saturating_add(LEASE_MS);
                    entry.stage = stage;
                    changed = true;
                    continue;
                }
                if entry.receipt_open && entry.stage != Stage::Settling {
                    lost.push((unit.clone(), entry.clone()));
                }
                entry.stage = if entry.stage == Stage::Claimed {
                    Stage::Released
                } else {
                    Stage::Interrupted
                };
                if entry.message.is_none() {
                    entry.message = Some("lease expired".into());
                }
                changed = true;
            }
        }
        Ok((lost, changed))
    })
}
