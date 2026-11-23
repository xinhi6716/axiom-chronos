use super::*;

pub(super) struct PreparedTree {
    path: String,
    bytes: Vec<u8>,
    brief: Brief,
    pub(super) tree: String,
    dirty: Option<Res<BTreeSet<String>>>,
}

impl PreparedTree {
    pub(super) fn read(store: &Path, unit: &str, repo: &Path, need_dirty: bool) -> Res<Self> {
        let row = read_units(store)?.into_iter().find(|r| r.id == unit)
            .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
        row.refuse_superseded()?;
        let path = row.brief;
        if path.is_empty() {
            return Err(Failure::new("no_brief", format!("unit {unit} has no brief")));
        }
        let bytes = std::fs::read(&path).map_err(|e| Failure::new("io", e.to_string()))?;
        let text = std::str::from_utf8(&bytes).map_err(|e| Failure::new("io", e.to_string()))?;
        let brief = parse_brief(text).map_err(|e| Failure::new("invalid_argument", format!("brief {path} {e}")))?;
        let dirty = need_dirty.then(|| dirty(repo));
        let tree = match &dirty {
            Some(Ok(_)) => crate::orch::evidence::snapshots::snapshot_in_worktree(repo, &brief.scope)
                .unwrap_or_default(),
            _ => snapshot(repo, &brief.scope),
        };
        Ok(Self { path, bytes, brief, tree, dirty })
    }

    pub(super) fn check(&self, row: &Unit) -> Res<()> {
        if row.brief != self.path || std::fs::read(&row.brief).ok().as_ref() != Some(&self.bytes) {
            return Err(Failure::new("conflict", format!("unit {} brief changed while reading the repository", row.id)));
        }
        Ok(())
    }
}

pub fn begin_unit(
    store: &Path,
    unit: &str,
    role: &str,
    repo: &Path,
    astra_required: bool,
) -> Res<Begin> {
    Ok(begin_inner(store, unit, role, || Ok(repo), astra_required, None, &mut None)?.unwrap_or(Begin::Reused))
}

/// Performs the normal begin gates atomically, returning None for a resumable build.
pub fn begin_unit_cycle(
    store: &Path,
    unit: &str,
    role: &str,
    repo: &Path,
    astra_required: bool,
) -> Res<Option<Begin>> {
    begin_inner(store, unit, role, || Ok(repo), astra_required, None, &mut None)
}

pub(crate) fn begin_dispatch(
    store: &Path,
    unit: &str,
    role: &str,
    repo: &Path,
    astra_required: bool,
    _cycle: bool,
) -> (Res<Option<Begin>>, Option<Owner>) {
    let mut owner = None;
    let result = begin_inner(store, unit, role, || Ok(repo), astra_required, None, &mut owner);
    (result, owner)
}

pub(crate) fn begin_supervised(
    store: &Path,
    unit: &str,
    role: &str,
    attempt: &str,
    prepare_writer: impl FnOnce() -> Res<PathBuf>,
) -> Res<Option<Begin>> {
    begin_inner(store, unit, role, prepare_writer, false, Some(attempt), &mut None)
}

fn begin_inner<R: AsRef<Path>>(
    store: &Path,
    unit: &str,
    role: &str,
    prepare_repo: impl FnOnce() -> Res<R>,
    astra_required: bool,
    supervisor_attempt: Option<&str>,
    refused_owner: &mut Option<Owner>,
) -> Res<Option<Begin>> {
    attempts::reconcile(store)?;
    let reservation = with_lock(store, false, || {
        reservation::Reservation::take_for(store, unit, refused_owner, supervisor_attempt)
    })?;
    #[cfg(test)]
    hooks::recovery_tests::after_reservation(store);
    let prepared = prepare_repo().and_then(|repo| {
        let repo = repo.as_ref();
        let p = PreparedTree::read(store, unit, repo, true)?;
        let original = if !reservation.resume() && !p.brief.test_matrix.is_empty() {
            proof_inputs::head_commit(repo)?
        } else { None };
        Ok((p, original))
    });
    with_lock(store, false, || { let result = (|| {
        let units = read_units(store)?;
        let u = units
            .iter()
            .find(|u| u.id == unit)
            .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
        let mut disk = read_claims(store)?;
        reservation.validate(store,u,&disk)?;
        if let Some(attempt) = supervisor_attempt {
            supervise::validate_attempt(store, unit, attempt)?;
        }
        let reserved = disk.clone();
        u.refuse_superseded()?;
        let rows = evidence(store, unit)?;
        let mut past_peers = Vec::new();
        if !reservation.resume() {
            let i = disk.iter().position(|c| c.unit == unit).unwrap();
            past_peers = disk.remove(i).peers;
        }
        let (brief, mut cp, before) = if let Some(index) = disk.iter().position(|c| c.unit == unit) {
            let c = &disk[index];
            let owner = claim_owner(store, c, &units);
            let text = owner_text(&owner);
            *refused_owner = Some(owner);
            let cp = read_checkpoint(store, unit).ok()
                .filter(|cp| cp.unit == unit && cp.attempt_id == c.attempt && matches!(cp.stage.as_str(), "claimed" | "worker_done" | "verified" | "selfchecked" | "reviewed"))
                .ok_or_else(|| Failure::new("outcome_unknown", format!("claim outcome unknown: {text}")))?;
            // Later checkpoints only finish the existing attempt; a claimed
            // checkpoint would start a worker again for completed work.
            if u.state == "verified" && cp.stage == "claimed" {
                return Err(Failure::new("already_verified", format!("unit {unit} is already verified; nothing to run")));
            }
            let (prepared, _) = prepared?;
            prepared.check(u)?;
            if crate::seams::sha256_hex(&prepared.bytes) != cp.brief_sha256 {
                return Err(Failure::new("brief_changed", "brief changed since claim"));
            }
            let brief = prepared.brief;
            let before = prepared.dirty.expect("begin requests dirty paths")?;
            disk[index].pid = std::process::id().to_string();
            let mut cp = cp;
            cp.pid = std::process::id();
            cp.updated = base::now_iso();
            (brief, cp, before)
        } else {
        // A legacy store may have no run evidence; changed trees also do not
        // make an explicitly completed unit eligible for a new execution
        // (tests/resume_201.rs). units.tsv only caches the state, so evidence
        // recorded after the unit's own evidence verified it, such as a new
        // VERIFY that awaits ACCEPT, can leave it built. It may then finish
        // on that VERIFY without a worker, never with one.
        let completed = u.state == "verified";
        if let Ok((prepared, _)) = &prepared {
            prepared.check(u)?;
        }
        if completed && !prepared.as_ref().is_ok_and(|(p, _)| matches!(completed_reusable(store, unit, u, &rows, &p.tree), Ok(true))) {
            *refused_owner = Some(verified_owner(store, u, &rows));
            return Err(Failure::new("already_verified", format!("unit {unit} is already verified; nothing to run")));
        }
        let (prepared, original_commit) = prepared?;
        let brief = prepared.brief;
        if let Some(c) = disk.iter().find(|c| overlaps(&brief.scope, &c.scope)) {
            return Err(Failure::new(
                "busy",
                format!(
                    "scope busy: {unit}; {}",
                    owner_text(&claim_owner(store, c, &units))
                ),
            ));
        }
        if role != "sol" && !known_track(store, u)? {
            return Err(Failure::new(
                "unknown_track",
                format!(
                    "unit {unit} track {} is not a module in modules.md",
                    u.track
                ),
            ));
        }
        let missing = crate::orch::dag::missing_for_claim(store, u, &units, &disk)?;
        if !missing.is_empty() {
            let ready = crate::orch::dag::ready_units(store, usize::MAX)?;
            return Err(Failure::new(
                "not_ready",
                format!(
                    "{unit} waits on {}; {}",
                    missing.join(", "),
                    if ready.is_empty() {
                        "none ready".to_string()
                    } else {
                        format!("ready now: {}", ready.join(", "))
                    }
                ),
            ));
        }
        let needs_accept = needs_accept(store, unit)?;
        let state = derive_state(&rows, needs_accept);
        if state == "verified"
            && rows
                .iter()
                .rev()
                .find(|r| r.kind == "verify")
                .is_some_and(|r| !r.commit.is_empty() && prepared.tree == r.commit)
        {
            let owner = verified_owner(store, u, &rows);
            let text = owner_text(&owner);
            *refused_owner = Some(owner);
            return Err(Failure::new(
                "already_verified",
                format!("unit {unit} is already verified: {text}; nothing to run"),
            ));
        }
        // A completed unit passed the check above only because it was reusable;
        // it is not checked again, so a later tree change cannot start a worker.
        if completed || reusable(store, u, &rows, &prepared.tree, needs_accept)? {
            return Ok(None);
        }
        let count = rows.iter().filter(|r| r.kind == "run").count();
        if astra_required {
            astra_gate(store)?;
        }
        if count >= 2 {
            return Err(Failure::new(
                "fix_limit",
                format!("unit {unit} has reached its fix limit"),
            ));
        }
        if state != "built"
            && state != "verified"
            && brief.test_matrix.is_empty()
            && crate::orch::brief_gate::routed_store(store)?
        {
            return Err(Failure::new(
                "contract_required",
                "routed unit requires a TEST_MATRIX",
            ));
        }
        let attempt = count as u32 + 1;
        let attempt_id = reservation::committed_id(reservation.id())
            .ok_or_else(|| Failure::new("conflict", "fresh claim has no reservation marker"))?;
        let before = prepared.dirty.expect("begin requests dirty paths")?;
        let base = prepared.tree;
        past_peers.extend(disk.iter().map(|c| c.attempt.clone()));
        past_peers.sort();
        past_peers.dedup();
        let peers = past_peers;
        reservation::replace_peer_id(&mut disk, reservation.id(), &attempt_id);
        for c in &mut disk {
            if !c.peers.contains(&attempt_id) { c.peers.push(attempt_id.clone()); }
        }
        disk.push(DiskClaim {
            unit: unit.into(),
            attempt: attempt_id.clone(),
            scope: brief.scope.clone(),
            started: base::now_iso(),
            module: u.track.clone(),
            wish: wish_of_store(store),
            pid: std::process::id().to_string(),
            peers,
        });
        let cp = Checkpoint { unit: unit.into(), attempt, attempt_id, receipt_id: None, supervised: supervisor_attempt.is_some(), original_commit, red_rows: Default::default(), base_tree: base, brief_sha256: crate::seams::sha256_hex(&prepared.bytes), routing: None, stage: "claimed".into(), pid: std::process::id(), updated: base::now_iso(), worker_result: None, finished: None, finished_tree: String::new(), evidence_start: rows.len(), red_tree: None, release_module:None, release_end:None };
        (brief, cp, before)
        };
        reservation.recover_period(store, &mut cp, rows.len())?;
        let stage = match cp.stage.as_str() {
            "worker_done" => "verify",
            "verified" | "selfchecked" | "reviewed" => "review",
            _ => "claimed",
        };
        let opened = hooks::attempt_open(unit, role, cp.accounting_id(), stage, &cp.updated)?;
        hooks::on_claim(store, &opened)?;
        #[cfg(test)]
        hooks::recovery_tests::crash_at_receipt(store, "opened");
        let publish = (|| {
            write_checkpoint(store, &cp)?;
            let claim = Claim { dirty: before, attempt_id: cp.attempt_id.clone(), base: cp.base_tree.clone() };
            claims_leaf::publish_running(store, &disk, unit, claim, save_claims)
        })();
        if let Err(error) = publish {
            hooks::on_settle(store, cp.accounting_id(), attempts::AttemptEnd::Interrupted, &attempts::Usage::default())?;
            save_claims(store, &reserved)?;
            reservation.restore_checkpoint(store)?;
            return Err(error);
        }
        Ok(Some(Begin::Run { brief, attempt: cp.attempt, attempt_id: cp.attempt_id }))
    })();
        if !matches!(result, Ok(Some(_))) { reservation.undo(store)?; }
        result
    })
}
/// Resume only a built unit whose verified scope still matches and is unclaimed.
pub fn resume_built(store: &Path, unit: &str, repo: &Path) -> Res<bool> {
    let prepared = PreparedTree::read(store, unit, repo, false);
    with_lock(store, false, || {
        let units = read_units(store)?;
        let u = units
            .iter()
            .find(|u| u.id == unit)
            .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
        u.refuse_superseded()?;
        let prepared = prepared?;
        prepared.check(u)?;
        let brief = prepared.brief;
        if let Some(c) = read_claims(store)?
            .iter()
            .find(|c| c.unit == unit || overlaps(&brief.scope, &c.scope))
        {
            return Err(
                if lock_claims()?
                    .get(&key(store, &c.unit))
                    .is_some_and(|a| a.attempt_id == c.attempt)
                {
                    Failure::new("busy", format!("scope busy: {unit}"))
                } else {
                    Failure::new(
                        "outcome_unknown",
                        format!("claim outcome unknown: {}", c.attempt),
                    )
                },
            );
        }
        let rows = evidence(store, unit)?;
        Ok(derive_state(&rows, needs_accept(store, unit)?) == "built"
            && completed_brief_matches(store, unit, Path::new(&u.brief))?
            && rows
                .iter()
                .rev()
                .find(|r| r.kind == "verify")
                .is_some_and(|r| {
                    r.exit_code == 0
                        && !r.commit.is_empty()
                        && prepared.tree == r.commit
                }))
    })
}
/// Relinquish ownership without finishing (or discarding) the attempt.
pub(crate) fn suspend_claim(store: &Path, unit: &str, attempt_id: &str) -> Res<()> {
    with_lock(store, false, || {
        let mut disk = check_owner(store, unit, attempt_id)?;
        let claim = disk.iter_mut().find(|c| c.unit == unit && c.attempt == attempt_id)
            .ok_or_else(|| Failure::new("claim_mismatch", "claim does not match"))?;
        let mut cp = read_checkpoint(store, unit)?;
        if cp.attempt_id != attempt_id { return Err(Failure::new("claim_mismatch", "checkpoint does not match")); }
        cp.pid = 0;
        cp.updated = base::now_iso();
        write_checkpoint(store, &cp)?;
        // Empty is deliberately not a live PID (including on Unix, where PID 0 is a group).
        claim.pid.clear();
        claims_leaf::remove_running(store, &disk, unit, attempt_id, save_claims)
    })
}
pub fn release_claim(store: &Path, unit: &str, attempt_id: &str) -> Res<()> {
    clear_claim(store, unit, attempt_id, attempts::AttemptEnd::Interrupted, false)
}

pub(crate) fn clear_unsubmitted_claim(store: &Path, unit: &str, attempt: &str) -> Res<()> {
    with_lock(store, false, || {
        supervise::validate_attempt(store, unit, attempt)?;
        let mut claims = read_claims(store)?;
        let Some(index) = claims.iter().position(|claim| claim.unit == unit && claim.attempt == attempt) else {
            return Ok(());
        };
        let cp = read_checkpoint(store, unit)?;
        if !cp.supervised || cp.unit != unit || cp.attempt_id != attempt || cp.stage != "claimed"
            || cp.worker_result.is_some() || cp.finished.is_some()
        {
            return Err(Failure::new("conflict", format!("claim for {unit} has advanced past bootstrap")));
        }
        claims.remove(index);
        for claim in &mut claims {
            claim.peers.retain(|peer| peer != attempt);
        }
        save_claims(store, &claims)?;
        complete_release(store, unit, attempt, None, None)
    })
}
pub(super) fn release_after_finish(store: &Path, unit: &str, attempt_id: &str) -> Res<()> {
    clear_claim(store, unit, attempt_id, attempts::AttemptEnd::Crashed, true)
}
fn clear_claim(store: &Path, unit: &str, attempt_id: &str, settle_as: attempts::AttemptEnd, after_finish: bool) -> Res<()> {
    let deadline = base::locks::Rank::Events.deadline();
    loop { let result = super::store::with_lock_until(store, deadline, || {
        let disk = read_claims(store)?;
        let cp = read_checkpoint(store,unit).ok();
        let pending = cp.as_ref().filter(|c| c.stage == "releasing" && c.unit == unit && c.attempt_id == attempt_id);
        if let Some(cp) = pending {
            let guard = base::events::lock_within(store,"release_claim",std::time::Instant::now())?;
            return replay_release(store, cp, disk, guard);
        }
        let mut disk = check_owner(store, unit, attempt_id)?;
        let index = disk
            .iter()
            .position(|c| c.unit == unit && c.attempt == attempt_id)
            .ok_or_else(|| Failure::new("claim_mismatch", "claim not found or attempt does not match"))?;
        if cp.as_ref().is_some_and(|cp| cp.attempt_id != attempt_id) {
            discard_local(store, unit, attempt_id)?;
            return Err(Failure::new("conflict", "checkpoint belongs to another attempt"));
        }
        let removed = disk.remove(index);
        let verified_candidate = !removed.module.is_empty() && store.join("modules.md").is_file()
            && derive_state(&evidence(store,unit)?,needs_accept(store,unit)?) == "verified";
        let finished = cp.as_ref().and_then(|c| c.finished.as_ref());
        let needs_events = !after_finish || finished.is_none() || verified_candidate;
        let event_guard = needs_events.then(|| base::events::lock_within(store, "release_claim", std::time::Instant::now())).transpose()?;
        let end = finished.map_or(settle_as, hooks::finish_end);
        hooks::on_settle(store, cp.as_ref().map_or(attempt_id, Checkpoint::accounting_id), end, &attempts::Usage::default())?;
        #[cfg(test)]
        hooks::recovery_tests::crash_at_receipt(store, "release_settled");
        if let Some(mut cp) = cp {
            cp.stage = "releasing".into();
            cp.release_module = verified_candidate.then(|| removed.module.clone());
            cp.release_end = Some(end);
            write_checkpoint(store,&cp)?;
        }
        claims_leaf::remove_running(store, &disk, unit, attempt_id, save_claims)?;
        complete_release(store, unit, attempt_id, event_guard, verified_candidate.then_some(removed.module.as_str()))
    }); match result {
        Err(e) if verified_lock_busy(&e) && std::time::Instant::now() < deadline => {
            drop(base::events::lock_within(store,"release_claim",deadline)?);
        },
        other => return other,
    }}
}
fn complete_release(store: &Path, unit: &str, attempt_id: &str, event: Option<base::events::EventLock>, module: Option<&str>) -> Res<()> {
    if let (Some(guard), Some(module)) = (&event, module) {
        if scheduler::module_verified(store,module)? { guard.verified_once(module,attempt_id)?; }
    }
    drop(event);
    match std::fs::remove_file(checkpoint_path(store,unit)) {
        Err(e) if e.kind()!=std::io::ErrorKind::NotFound => Err(Failure::new("io",e.to_string())),
        _ => Ok(()),
    }
}
fn replay_release(store: &Path, cp: &Checkpoint, mut claims: Vec<DiskClaim>, guard: base::events::EventLock) -> Res<()> {
    let index = claims.iter().position(|claim| claim.unit == cp.unit);
    if index.is_some_and(|i| claims[i].attempt != cp.attempt_id) {
        drop(guard);
        discard_local(store, &cp.unit, &cp.attempt_id)?;
        return Err(Failure::new("conflict", "release intent belongs to a previous owner"));
    }
    if let Some(end) = cp.release_end {
        hooks::on_settle(store, cp.accounting_id(), end, &attempts::Usage::default())?;
    }
    if let Some(i) = index {
        claims.remove(i);
        claims_leaf::remove_running(store, &claims, &cp.unit, &cp.attempt_id, save_claims)?;
    } else {
        discard_local(store, &cp.unit, &cp.attempt_id)?;
    }
    complete_release(store, &cp.unit, &cp.attempt_id, Some(guard), cp.release_module.as_deref())
}
fn verified_lock_busy(e: &Failure) -> bool { e.kind == "lock_timeout" && e.message.contains("operation=release_claim") }
pub fn abort_unit(store: &Path, unit: &str, attempt_id: &str) -> bool {
    match clear_claim(store, unit, attempt_id, attempts::AttemptEnd::Crashed, false) {
        Ok(()) => true, Err(e) => { eprintln!("{e}"); false }
    }
}
pub fn running() -> Vec<String> {
    let active = match lock_claims() {
        Ok(active) => active,
        Err(e) => {
            eprintln!("{e}");
            return Vec::new();
        }
    };
    let mut v: Vec<_> = active
        .keys()
        .map(|k| k.rsplit('|').next().unwrap_or(k).to_owned())
        .collect();
    v.sort();
    v
}
pub fn ready_units(store: &Path) -> Res<Vec<String>> {
    Ok(Scan::new(store)?.ready()?.to_vec())
}
#[derive(Debug, Clone, serde::Serialize)]
pub struct Waiting {
    pub unit: String,
    pub state: String,
    pub next: String,
}

pub fn waiting_units(store: &Path) -> Res<Vec<Waiting>> {
    Ok(Scan::new(store)?.waiting()?.to_vec())
}
pub fn next_step_for(store: &Path, unit: &str) -> Res<String> {
    Scan::new(store)?.next_step(unit)
}
#[derive(Debug, serde::Serialize)]
pub enum AutoAccept {
    Ran {
        module: String,
        exit_code: i32,
        output: String,
        output_file: PathBuf,
        states: Vec<(String, String)>,
    },
    Skipped {
        reason: String,
        detail: String,
    },
}

struct AcceptFlightGuard {
    key: (PathBuf, String),
    token: String,
}
impl Drop for AcceptFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut leaf) = lock_claims_op("accept_leave") {
            let matches = leaf
                .accept_map()
                .get(&self.key)
                .is_some_and(|holder| holder.token == self.token);
            if matches {
                leaf.accept_map().remove(&self.key);
            }
        }
    }
}

fn built_verify(rows: &[Evidence]) -> Option<usize> {
    let run = rows.iter().rposition(|r| r.kind == "run")?;
    let verify = rows.iter().rposition(|r| r.kind == "verify")?;
    (rows[run].exit_code == 0 && verify > run && rows[verify].exit_code == 0
        && !rows[run + 1..].iter().any(|r| r.kind == "scope" && r.exit_code != 0))
        .then_some(verify)
}

pub(crate) fn completed_accept(
    store: &Path, unit: &str, attempt: &str,
) -> Res<Option<Vec<(String, String)>>> {
    with_lock(store, false, || {
        if super::evidence::current_attempt(store, unit)?.as_deref() != Some(attempt) {
            return Ok(None);
        }
        let units = read_units(store)?;
        let Some(trigger) = units.iter().find(|u| u.id == unit && u.superseded_by().is_none()) else {
            return Ok(None);
        };
        let mut states = Vec::new();
        for candidate in units.iter().filter(|u| u.track == trigger.track && u.superseded_by().is_none()) {
            let rows = evidence(store, &candidate.id)?;
            let Some(verify) = built_verify(&rows) else { return Ok(None) };
            if !rows[verify + 1..].iter().rfind(|row| row.kind == "accept")
                .is_some_and(|row| row.exit_code == 0)
            {
                return Ok(None);
            }
            states.push((candidate.id.clone(), derive_state(&rows, true)));
        }
        Ok(Some(states))
    })
}

pub fn accept_if_ready(store: &Path, unit: &str, repo: &Path) -> Res<AutoAccept> {
    let skipped = |reason: &str, detail: String| AutoAccept::Skipped {
        reason: reason.into(),
        detail,
    };
    if !store.join("modules.md").exists() {
        return Ok(skipped("not_module", String::new()));
    }
    let units = read_units(store)?;
    let Some(trigger) = units.iter().find(|u| u.id == unit) else {
        return Err(Failure::new("not_found", format!("unit {unit} not found")));
    };
    if !known_track(store, trigger)? {
        return Ok(skipped("not_module", String::new()));
    }
    let store_key = std::fs::canonicalize(store).unwrap_or_else(|_| store.to_path_buf());
    let flight_key = (store_key, trigger.track.clone());
    let holder = AcceptHolder::me(unit);
    let token = holder.token.clone();
    {
        let mut leaf = lock_claims_op("accept_enter")?;
        if let Some(existing) = leaf.accept_map().get(&flight_key) {
            return Ok(skipped("accept_running", existing.summary()));
        }
        leaf.accept_map().insert(flight_key.clone(), holder);
    }
    let _flight = AcceptFlightGuard {
        key: flight_key,
        token,
    };
    let units = read_units(store)?;
    let module_units: Vec<_> = units
        .iter()
        .filter(|u| u.track == trigger.track && u.superseded_by().is_none())
        .collect();
    let claimed = with_lock(store, false, || {
        let claims = read_claims(store)?;
        let mut claimed = Vec::new();
        for other in &module_units {
            let Some(claim) = claims.iter().find(|c| c.unit == other.id) else {
                continue;
            };
            if claim.unit == unit
                && lock_claims_op("accept_check_owner")?
                    .get(&key(store, unit))
                    .is_some_and(|c| c.attempt_id == claim.attempt)
            {
                continue;
            }
            let checkpoint = match std::fs::read(checkpoint_path(store, &other.id)) {
                Ok(bytes) => Some(
                    serde_json::from_slice::<Checkpoint>(&bytes)
                        .map_err(|e| Failure::new("io", e.to_string()))?,
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(Failure::new("io", e.to_string())),
            };
            if !checkpoint.is_some_and(|cp| {
                cp.attempt_id == claim.attempt
                    && matches!(cp.stage.as_str(), "selfchecked" | "reviewed")
                    && cp.finished.is_some_and(|f| f.verify_exit == Some(0))
            }) {
                claimed.push(other.id.clone());
            }
        }
        Ok(claimed)
    })?;
    if !claimed.is_empty() {
        return Ok(skipped("claimed", claimed.join(", ")));
    }
    let rows = evidence(store, unit)?;
    let Some(verify) = built_verify(&rows) else {
        return Ok(skipped("not_built", String::new()));
    };
    if rows[verify + 1..].iter().any(|r| r.kind == "accept") {
        return Ok(skipped("already_accepted", String::new()));
    }
    let mut verify_fence = vec![(unit.to_owned(), verify, rows[verify].commit.clone())];
    let mut pending = Vec::new();
    for other in module_units.iter().filter(|u| u.id != unit) {
        let other_rows = evidence(store, &other.id)?;
        match built_verify(&other_rows) {
            Some(v) => verify_fence.push((other.id.clone(), v, other_rows[v].commit.clone())),
            None => pending.push(format!("{}={}", other.id, derive_state(&other_rows, true))),
        }
    }
    if !pending.is_empty() {
        return Ok(skipped("units_pending", pending.join(", ")));
    }
    for u in &module_units {
        proof_inputs::record(store, &u.id)?;
        hooks::refuse_lint(hooks::before_review(store, &u.id, repo)?)?;
    }
    let result = hooks::accept_run(store, &trigger.track, repo)?;
    let states = with_lock(store, false, || {
        for (uid, expected_idx, expected_commit) in &verify_fence {
            let current = evidence(store, uid)?;
            let current_verify = built_verify(&current);
            if current_verify != Some(*expected_idx)
                || current[*expected_idx].commit != *expected_commit
            {
                return Err(Failure::new(
                    "conflict",
                    format!(
                        "module {} verify fence changed during ACCEPT for unit {uid}",
                        trigger.track
                    ),
                ));
            }
        }
        module_units
            .iter()
            .map(|u| Ok((u.id.clone(), derive_state(&evidence(store, &u.id)?, true))))
            .collect::<Res<Vec<_>>>()
    })?;
    let output: String = result
        .output
        .chars()
        .rev()
        .take(2000)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    Ok(AutoAccept::Ran {
        module: trigger.track.clone(),
        exit_code: result.exit_code,
        output,
        output_file: crate::orch::evidence::accept_output_path(store, &trigger.track),
        states,
    })
}

pub(super) fn reconcile_releases_locked(store: &Path) -> Res<usize> {
    let dir = store.join("checkpoints");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    let mut reconciled = 0;
    for entry in entries {
        let entry = entry.map_err(|e| Failure::new("io", e.to_string()))?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(cp) = serde_json::from_slice::<Checkpoint>(&bytes) else {
            continue;
        };
        if cp.stage != "releasing" || path != checkpoint_path(store, &cp.unit) {
            continue;
        }
        let claims = read_claims(store)?;
        if claims.iter().any(|c| c.unit == cp.unit && c.attempt != cp.attempt_id) {
            continue;
        }
        let guard = base::events::lock_within(store, "reconcile_releases", std::time::Instant::now())?;
        replay_release(store, &cp, claims, guard)?;
        reconciled += 1;
    }
    Ok(reconciled)
}

pub fn reconcile_releases(store: &Path) -> Res<usize> {
    with_lock(store, false, || reconcile_releases_locked(store))
}
