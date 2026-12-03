use super::*;

#[derive(PartialEq)]
pub(super) struct Fence {
    unit: Vec<u8>,
    brief: String,
    evidence_count: usize,
    checkpoint: Option<Vec<u8>>,
}

impl Fence {
    pub(super) fn read(store: &Path, u: &Unit) -> Res<Self> {
        let io = |e: std::io::Error| Failure::new("io", e.to_string());
        let checkpoint = match std::fs::read(checkpoint_path(store, &u.id)) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(io(e)),
        };
        Ok(Self {
            unit: serde_json::to_vec(u).map_err(|e| Failure::new("serialization", e.to_string()))?,
            brief: crate::seams::sha256_hex(&std::fs::read(&u.brief).map_err(io)?),
            evidence_count: evidence(store, &u.id)?.len(),
            checkpoint,
        })
    }
}

pub(super) struct Reservation {
    row: DiskClaim,
    old_pid: Option<String>,
    fence: Fence,
}

impl Reservation {
    pub(super) fn take_for(store: &Path, unit: &str, owner: &mut Option<Owner>, supervised: Option<&str>) -> Res<Self> {
        let _ = claims_impl::reconcile_releases_locked(store)?;
        if let Some(attempt) = supervised {
            supervise::validate_attempt(store, unit, attempt)?;
        }
        let units = read_units(store)?;
        let u = units.iter().find(|u| u.id == unit).ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
        u.refuse_superseded()?;
        if matches!(u.state.as_str(), "premise_check" | "rebrief") {
            return Err(Failure::new(&u.state, format!("unit {unit} is waiting for {}", u.state)));
        }
        let mut disk = read_claims(store)?;
        let pid = std::process::id().to_string();
        let existing = disk.iter().position(|c| c.unit == unit);
        if let Some(i) = existing {
            let c = &disk[i];
            let o = claim_owner(store, c, &units);
            let description = owner_text(&o);
            *owner = Some(o);
            let owner_may_be_alive = !c.pid.is_empty()
                && c.pid.parse::<u32>().map_or(true, |pid| pid == 0 || base::proc::pid_alive(pid));
            if leaf_for(store).lock("claims")?.get(unit).is_some_and(|a| a.attempt_id == c.attempt) || owner_may_be_alive {
                return Err(Failure::new("already_running", format!("unit {unit} is already running: {description}")));
            }
            let reserved_id = committed_id(&c.attempt);
            let checkpoint = read_checkpoint(store, unit).ok().filter(|cp|
                cp.unit == unit && (cp.attempt_id == c.attempt || Some(&cp.attempt_id) == reserved_id.as_ref()));
            if let Some(cp) = checkpoint {
                let marker = disk[i].attempt.clone();
                if marker != cp.attempt_id {
                    disk[i].attempt.clone_from(&cp.attempt_id);
                    replace_peer_id(&mut disk, &marker, &cp.attempt_id);
                }
            } else if reserved_id.is_none() {
                return Err(Failure::new("outcome_unknown", format!("claim outcome unknown: {description}")));
            }
            if supervised.is_some()
                || read_checkpoint(store, unit).is_ok_and(|cp| cp.supervised)
            {
                return Err(Failure::new("outcome_unknown", format!("supervised claim requires adjudication: {description}")));
            }
            let fence = Fence::read(store, u)?;
            let old_pid = Some(std::mem::replace(&mut disk[i].pid, pid));
            let row = disk[i].clone();
            save_claims(store, &disk)?;
            return Ok(Self { row, fence, old_pid });
        }
        let brief = match unit_brief(store, unit) {
            Ok(brief) => brief,
            Err(_) if u.state == "verified" => {
                *owner = Some(verified_owner(store, u, &evidence(store, unit)?));
                return Err(Failure::new("already_verified", format!("unit {unit} is already verified; nothing to run")));
            }
            Err(e) => return Err(e),
        };
        let rows = evidence(store, unit)?;
        let last_tree = rows.iter().rfind(|row| row.kind == "verify")
            .map_or("", |row| row.commit.as_str());
        if u.state == "verified" && !completed_reusable(store, unit, u, &rows, last_tree).unwrap_or(false) {
            *owner = Some(verified_owner(store, u, &rows));
            return Err(Failure::new("already_verified", format!("unit {unit} is already verified; nothing to run")));
        }
        if let Some(c) = disk.iter().find(|c| overlaps(&brief.scope, &c.scope)) {
            return Err(Failure::new("busy", format!("scope busy: {unit}; {}", owner_text(&claim_owner(store, c, &units)))));
        }
        let attempt = rows.iter().filter(|r| r.kind == "run").count().checked_add(1)
            .ok_or_else(|| Failure::new("invalid_attempt", "attempt number exhausted"))?;
        let suffix = if let Some(id) = supervised {
            let (_, suffix) = id.split_once('-')
                .filter(|(number, _)| number.parse::<usize>().ok() == Some(attempt))
                .ok_or_else(|| Failure::new("conflict", "run evidence changed before reservation"))?;
            suffix.to_owned()
        } else {
            base::unique()
        };
        let row = DiskClaim { unit: unit.into(), attempt: format!("{attempt}-reserve-{suffix}"), scope: brief.scope,
            started: base::now_iso(), module: u.track.clone(), wish: wish_of_store(store), pid,
            peers: disk.iter().map(|c| c.attempt.clone()).collect() };
        let fence = Fence::read(store, u)?;
        disk.push(row.clone());
        save_claims(store, &disk)?;
        Ok(Self { row, fence, old_pid:None })
    }

    pub(super) fn resume(&self) -> bool { self.old_pid.is_some() && committed_id(self.id()).is_none() }
    pub(super) fn id(&self) -> &str { &self.row.attempt }
    pub(super) fn recover_period(&self, store: &Path, cp: &mut Checkpoint, evidence_count: usize) -> Res<()> {
        let Some(old_pid) = &self.old_pid else { return Ok(()) };
        let end = if old_pid.is_empty() {
            attempts::AttemptEnd::Interrupted
        } else {
            attempts::AttemptEnd::Crashed
        };
        match hooks::on_settle(store, cp.accounting_id(), end, &attempts::Usage::default()) {
            Ok(()) => cp.receipt_id = Some(base::unique()),
            Err(e) if e.kind == "attempt_not_open" && cp.stage == "claimed"
                && cp.worker_result.is_none() && cp.finished.is_none() && cp.evidence_start == evidence_count => {}
            Err(e) => return Err(e),
        }
        Ok(())
    }
    pub(super) fn restore_checkpoint(&self, store: &Path) -> Res<()> {
        let path = checkpoint_path(store, &self.row.unit);
        match &self.fence.checkpoint {
            Some(bytes) => base::atomic_write(&path, bytes),
            None => match std::fs::remove_file(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                result => result,
            },
        }.map_err(|e| Failure::new("io", e.to_string()))
    }
    fn matches(&self, row: &DiskClaim) -> bool {
        let mut expected = self.row.clone();
        expected.peers.clone_from(&row.peers);
        *row == expected
    }
    pub(super) fn validate(&self, store: &Path, unit: &Unit, disk: &[DiskClaim]) -> Res<()> {
        if !disk.iter().any(|r| self.matches(r)) || Fence::read(store, unit).ok().as_ref() != Some(&self.fence) {
            return Err(Failure::new("conflict", format!("reservation for {} changed while observing repository", unit.id)));
        }
        Ok(())
    }
    pub(super) fn undo(&self, store: &Path) -> Res<()> {
        let mut disk = read_claims(store)?;
        if let Some(i) = disk.iter().position(|c| self.matches(c)) {
            if let Some(pid) = &self.old_pid { disk[i].pid = pid.clone(); }
            else { disk.remove(i); for c in &mut disk { c.peers.retain(|p| p != &self.row.attempt); } }
            save_claims(store, &disk)?;
        }
        Ok(())
    }
}

pub(super) fn committed_id(marker: &str) -> Option<String> {
    let (number, token) = marker.split_once("-reserve-")?;
    Some(format!("{number}-{token}"))
}

pub(super) fn replace_peer_id(claims: &mut [DiskClaim], old: &str, new: &str) {
    for claim in claims {
        for peer in &mut claim.peers {
            if peer == old {
                *peer = new.to_owned();
            }
        }
    }
}
