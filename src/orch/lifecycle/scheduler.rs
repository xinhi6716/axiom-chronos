use crate::{
    base::{goal, Failure, Res},
    orch::{self, events},
    seams::{self, ConflictVerdict},
};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Serialize, Debug, Clone)]
pub struct ModuleWait {
    pub module: String,
    pub on: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict: Option<String>,
}
#[derive(Serialize, Debug, Clone)]
pub struct Stuck {
    pub module: String,
    pub reason: String,
    /// The orch command that claims the module again.
    pub claim: String,
}
#[derive(Serialize, Debug, Clone)]
pub struct ScheduleReply {
    pub cursor: u64,
    pub start: Vec<String>,
    pub units_ready: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub race_offers: Vec<orch::dag::RaceOffer>,
    pub running: Vec<String>,
    pub verified: Vec<String>,
    pub waiting: Vec<ModuleWait>,
    pub stuck: Vec<Stuck>,
    pub held: Option<String>,
    pub done: bool,
    pub timed_out: bool,
    pub events: Vec<events::Event>,
    pub events_truncated: bool,
}
fn map(store: &Path) -> Res<orch::Map> {
    Ok(map_with_text(store)?.0)
}

fn map_with_text(store: &Path) -> Res<(orch::Map, String)> {
    #[cfg(test)]
    orch::evidence::read_count::map();
    let text = crate::base::read_view::read_to_string(store.join("modules.md")).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Failure::new("no_map", "modules.md not found")
        } else {
            Failure::new("io", e.to_string())
        }
    })?;
    let map = orch::parse_map(&text).map_err(|e| Failure::new("invalid_argument", e))?;
    Ok((map, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_reuses_the_map_from_its_claim_check() {
        let home = tempfile::tempdir().unwrap();
        let store = home.path().join("orchestrate/demo");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(store.join("modules.md"),
            "## a\nPURPOSE x\nPATHS a/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n").unwrap();
        std::fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();
        orch::evidence::read_count::take();
        let reply = next_with_inputs(&store, None, Duration::ZERO, ScheduleInputs::default).unwrap();
        assert_eq!(reply.start, ["a"]);
        assert_eq!(orch::evidence::read_count::take().1, 1,
            "the response reuses the module table of its authoritative claim check");
    }
}

fn checkpoint_allows(required: bool, map: &orch::Map, module: &str) -> bool {
    !required || orch::dag::scaffold(Some(map), module)
}
fn store_home_project(store: &Path) -> Res<(&Path, &str)> {
    let project_store = if store
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(orch::is_wish_id)
    {
        store.parent()
    } else {
        Some(store)
    }
    .ok_or_else(|| Failure::new("invalid_argument", "invalid store path"))?;
    let project = project_store
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Failure::new("invalid_argument", "invalid project"))?;
    let home = project_store
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| Failure::new("invalid_argument", "invalid store path"))?;
    Ok((home, project))
}
#[derive(Clone)]
pub struct ScheduleInputs {
    pub interjection_paused: Res<Option<String>>,
    pub goal_hold: Res<Option<String>>,
    pub disk_pause: Res<Option<String>>,
    pub repo: Option<PathBuf>,
}

impl Default for ScheduleInputs {
    fn default() -> Self {
        Self {
            interjection_paused: Ok(None),
            goal_hold: Ok(None),
            disk_pause: Ok(None),
            repo: None,
        }
    }
}

impl ScheduleInputs {
    pub(in crate::orch) fn hold(&self) -> Res<Option<String>> {
        if let Some(id) = self.interjection_paused.clone()? {
            return Ok(Some(format!("interjection {id} paused")));
        }
        if let Some(hold) = self.goal_hold.clone()? {
            return Ok(Some(hold));
        }
        self.disk_pause.clone()
    }
}

pub(in crate::orch) fn runtime_holds(store: &Path) -> ScheduleInputs {
    holds_with_pause(store, orch::dag::pause_state(store))
}

fn holds_with_pause(store: &Path, paused: Res<Option<String>>) -> ScheduleInputs {
    let mut inputs = ScheduleInputs {
        interjection_paused: paused,
        ..Default::default()
    };
    if matches!(inputs.interjection_paused, Ok(None)) {
        inputs.goal_hold = store_home_project(store)
            .and_then(|(home, project)| goal::accept_hold(home, project));
    }
    inputs
}

fn with_repo(store: &Path, mut inputs: ScheduleInputs) -> ScheduleInputs {
    if matches!(inputs.hold(), Ok(None)) && seams::conflict_oracle().is_some() {
        if let Ok((home, project)) = store_home_project(store) {
            let wish = store
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| orch::is_wish_id(s));
            inputs.repo = active_goal(home, project)
                .ok()
                .flatten()
                .filter(|g| wish.is_none() || g.wish_id.as_deref() == wish)
                .and_then(|g| g.cwd.map(PathBuf::from));
        }
    }
    inputs
}

fn active_goal(home: &Path, project: &str) -> Res<Option<goal::Goal>> {
    let io = |error: std::io::Error| Failure::new("io", error.to_string());
    let entries = match std::fs::read_dir(home.join("goals")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io(error)),
    };
    let mut newest = None;
    for entry in entries {
        let entry = entry.map_err(io)?;
        let file = entry.path();
        if file.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(session) = file.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if goal::path(home, session).is_err() {
            continue;
        }
        let Some(goal) = goal::load(home, session)? else {
            continue;
        };
        if goal.status == "active" && goal.project.as_deref() == Some(project) {
            let modified = entry.metadata().and_then(|m| m.modified()).map_err(io)?;
            if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
                newest = Some((modified, goal));
            }
        }
    }
    Ok(newest.map(|(_, goal)| goal))
}

#[derive(Default)]
struct ConflictChecks {
    owners: HashMap<String, (usize, Vec<String>)>,
    cuts: Vec<ConflictVerdict>,
    unavailable: Option<String>,
    reported: HashSet<String>,
}

impl ConflictChecks {
    fn prepare(store: &Path, inputs: &ScheduleInputs) -> Res<Self> {
        let mut checks = Self::default();
        let Some(oracle) = seams::conflict_oracle() else {
            checks.unavailable = Some("conflict oracle not installed".into());
            return Ok(checks);
        };
        let Some(repo) = inputs.repo.as_deref() else {
            checks.unavailable = Some("repository unknown".into());
            return Ok(checks);
        };
        if !matches!(inputs.hold(), Ok(None)) {
            return Ok(checks);
        }
        let modules = map(store)?.modules;
        for (i, m) in modules.iter().enumerate() {
            checks.owners.insert(m.id.clone(), (i, m.paths.clone()));
        }
        let bits = usize::BITS - modules.len().saturating_sub(1).leading_zeros();
        for bit in 0..bits {
            let mut sides = [Vec::new(), Vec::new()];
            for (i, m) in modules.iter().enumerate() {
                sides[(i >> bit) & 1].extend_from_slice(&m.paths);
            }
            checks.cuts.push(oracle.check(repo, &sides[0], &sides[1]));
        }
        Ok(checks)
    }

    /// Any two distinct map indices differ in a bit. A disjoint verdict for that cut
    /// proves the pair disjoint; a cut-wide overlap still needs a pair's own PATHS witness.
    fn verdict(&self, a: &orch::Module, b: &orch::Module) -> Option<&ConflictVerdict> {
        let (i, ax) = self.owners.get(&a.id)?;
        let (j, bx) = self.owners.get(&b.id)?;
        if ax != &a.paths || bx != &b.paths {
            return None;
        }
        self.cuts.get((i ^ j).trailing_zeros() as usize)
    }

    fn blocking(
        &mut self,
        store: &Path,
        m: &orch::Module,
        active: &[orch::Module],
    ) -> Res<Option<(String, String)>> {
        for other in active.iter().filter(|peer| !exempt(m, peer)) {
            let reason = match self.verdict(m, other) {
                Some(ConflictVerdict::Disjoint) => continue,
                Some(ConflictVerdict::Overlap { .. }) => None,
                Some(ConflictVerdict::Unknown { reason }) => Some(reason.clone()),
                None => Some(
                    self.unavailable
                        .clone()
                        .unwrap_or_else(|| "ownership changed".into()),
                ),
            };
            if let Some(reason) = reason {
                if self.reported.insert(reason.clone()) {
                    record_fallback(store, &m.id, &reason)?;
                }
            }
            if let Some(x) = m.paths.iter().find(|x| {
                other
                    .paths
                    .iter()
                    .any(|y| orch::dag::owned_path_overlap(x, y))
            }) {
                return Ok(Some((other.id.clone(), format!("path {x}"))));
            }
        }
        Ok(None)
    }
}

fn exempt(a: &orch::Module, b: &orch::Module) -> bool {
    a.id == b.id || a.shared_owner.as_ref() == Some(&b.id) || b.shared_owner.as_ref() == Some(&a.id)
}

fn record_fallback(store: &Path, module: &str, reason: &str) -> Res<()> {
    let kind = "conflict_fallback";
    match events::append_if(
        store,
        kind,
        Some(module),
        None,
        json!({"policy":"PATHS", "reason":reason}),
        |history| {
            if history
                .iter()
                .any(|e| e.kind == kind && e.data["reason"] == reason)
            {
                Err(Failure::new("already_recorded", reason))
            } else {
                Ok(())
            }
        },
    ) {
        Ok(_) => Ok(()),
        Err(e) if e.kind == "already_recorded" => Ok(()),
        Err(e) => Err(e),
    }
}
/// Each module's latest claim, release or verified event. A release made while the module was
/// ready (its dispatcher stopped without `module_done`) stays `module_released`, listed in `stuck`
/// until the core claims it, so a failing dispatcher is not restarted in a loop. Any other release
/// (made while a dependency was unverified, or by an engine that did not record `ready`) leaves
/// the module unclaimed, so `schedule next` claims it again once its DEPENDS are verified.
pub(in crate::orch) fn states(store: &Path) -> Res<HashMap<String, String>> {
    Ok(states_from(&events::read_events(store, 0)?))
}

fn states_from(history: &[events::Event]) -> HashMap<String, String> {
    let mut result = HashMap::new();
    for e in history {
        if let Some(m) = &e.module {
            if e.kind == events::MODULE_RELEASED && e.data["ready"] != true {
                result.remove(m);
            } else if [
                events::MODULE_CLAIMED,
                events::MODULE_RELEASED,
                events::MODULE_VERIFIED,
            ]
            .contains(&e.kind.as_str())
            {
                result.insert(m.clone(), e.kind.clone());
            }
        }
    }
    result
}
pub fn module_verified(store: &Path, module: &str) -> Res<bool> {
    module_verified_using(store, module, None)
}

fn module_verified_using(store: &Path, module: &str, map: Option<&orch::Map>) -> Res<bool> {
    let units = orch::read_units(store)?;
    let relevant: Vec<_> = units
        .iter()
        .filter(|u| u.track == module && u.superseded_by().is_none())
        .collect();
    if relevant.is_empty() {
        return Ok(false);
    }
    let claims = orch::read_claims(store)?;
    if claims
        .iter()
        .any(|c| c.module == module || units.iter().any(|u| u.track == module && u.id == c.unit))
    {
        return Ok(false);
    }
    for u in relevant {
        if u.brief.is_empty() || orch::unit_brief(store, &u.id).is_err() {
            return Ok(false);
        }
        let rows = orch::evidence(store, &u.id)?;
        // derive_state orders ACCEPT and review: a review stands until a later VERIFY or ACCEPT
        // saw different files, so re-running ACCEPT on reviewed, unchanged code keeps it.
        let needs_accept = match map {
            Some(map) => map.modules.iter().any(|m| m.id == module),
            None => orch::needs_accept(store, &u.id)?,
        };
        if orch::derive_state(&rows, needs_accept) != "verified" {
            return Ok(false);
        }
    }
    Ok(true)
}
pub fn claimed_modules(store: &Path) -> Res<Vec<String>> {
    claimed_modules_using(store, &map(store)?, &states(store)?)
}

fn claimed_modules_using(store: &Path, map: &orch::Map, state: &HashMap<String, String>) -> Res<Vec<String>> {
    let mut out = Vec::new();
    for m in &map.modules {
        if state
            .get(&m.id)
            .is_some_and(|s| s == events::MODULE_CLAIMED)
            && !module_verified_using(store, &m.id, Some(map))?
        {
            out.push(m.id.clone());
        }
    }
    Ok(out)
}
pub fn claim_ready(store: &Path) -> Res<Vec<String>> {
    let checks = &mut ConflictChecks::prepare(store, &with_repo(store, runtime_holds(store)))?;
    Ok(claim_ready_using(store, checks, false, || runtime_holds(store).hold())?.started)
}

struct ClaimPass {
    map: orch::Map,
    checkpoint: bool,
    started: Vec<String>,
    selection: orch::dag::Selection,
}

fn claim_ready_using(
    store: &Path,
    checks: &mut ConflictChecks,
    offer_units: bool,
    hold: impl FnOnce() -> Res<Option<String>>,
) -> Res<ClaimPass> {
    orch::with_lock(store, false, || {
        let (map, text) = map_with_text(store)?;
        let held = hold()?;
        let checkpoint = orch::dag::checkpoint_required(store, Some(&text))?;
        let mut pass = ClaimPass { map, checkpoint, started: vec![], selection: Default::default() };
        if held.is_some() {
            return Ok(pass);
        }
        let map = &pass.map;
        let history = events::read_events(store, 0)?;
        let state = states_from(&history);
        let free = if offer_units {
            let (home, _) = store_home_project(store)?;
            let cap = crate::codex::slots::cap(home)?;
            let occupied = crate::codex::slots::in_use(home)?;
            usize::try_from(cap.saturating_sub(occupied)).unwrap_or(usize::MAX)
        } else { 0 };
        pass.selection = orch::dag::ready_offers_for_map(store, free, &state, Some(map.clone()), checkpoint, None)?;
        pass.selection.record_rejections(store, &history)?;
        let mut active = Vec::new();
        for m in &map.modules {
            if state
                .get(&m.id)
                .is_some_and(|s| s == events::MODULE_CLAIMED)
                && !module_verified_using(store, &m.id, Some(map))?
            {
                active.push(m.clone());
            }
        }
        for m in &map.modules {
            if !checkpoint_allows(checkpoint, map, &m.id) || pass.selection.blocked_modules.contains(&m.id) || state
                .get(&m.id)
                .is_some_and(|s| s == events::MODULE_CLAIMED || s == events::MODULE_RELEASED)
                || module_verified_using(store, &m.id, Some(map))?
            {
                continue;
            }
            let mut ready = true;
            for d in &m.depends {
                if !module_verified_using(store, d, Some(map))? {
                    ready = false;
                    break;
                }
            }
            if ready && checks.blocking(store, m, &active)?.is_none() {
                events::append_event(
                    store,
                    events::MODULE_CLAIMED,
                    Some(&m.id),
                    None,
                    json!({"depends":m.depends}),
                )?;
                pass.started.push(m.id.clone());
                active.push(m.clone());
            }
        }
        Ok(pass)
    })
}
pub fn claim(store: &Path, module: &str) -> Res<()> {
    claim_with_pause(store, module, || orch::dag::pause_state(store))
}

pub fn claim_with_pause(
    store: &Path,
    module: &str,
    paused: impl Fn() -> Res<Option<String>>,
) -> Res<()> {
    let holds = || holds_with_pause(store, paused());
    claim_using(store, module, &with_repo(store, holds()), || holds().hold())
}

pub fn claim_with_inputs(store: &Path, module: &str, inputs: &ScheduleInputs) -> Res<()> {
    claim_using(store, module, inputs, || inputs.hold())
}

fn claim_using(
    store: &Path,
    module: &str,
    inputs: &ScheduleInputs,
    hold: impl FnOnce() -> Res<Option<String>>,
) -> Res<()> {
    let mut checks = ConflictChecks::prepare(store, inputs)?;
    orch::with_lock(store, false, || {
        let (map, text) = map_with_text(store)?;
        let m = map
            .modules
            .iter()
            .find(|m| m.id == module)
            .ok_or_else(|| Failure::new("not_found", format!("module {module} not found")))?;
        if let Some(reason) = hold()? {
            return Err(Failure::new("held", reason));
        }
        if !orch::dag::scaffold(Some(&map), module) && orch::dag::checkpoint_required(store, Some(&text))? {
            return Err(orch::dag::checkpoint_error());
        }
        if module_verified_using(store, module, Some(&map))? {
            return Err(Failure::new(
                "already_verified",
                format!("{module} is verified"),
            ));
        }
        let state = states(store)?;
        if state
            .get(module)
            .is_some_and(|s| s == events::MODULE_CLAIMED)
        {
            return Err(Failure::new(
                "already_claimed",
                format!("{module} is claimed"),
            ));
        }
        let mut missing = Vec::new();
        for d in &m.depends {
            if !module_verified_using(store, d, Some(&map))? {
                missing.push(d.clone());
            }
        }
        if !missing.is_empty() {
            return Err(Failure::new(
                "not_ready",
                format!("unverified dependencies: {}", missing.join(", ")),
            ));
        }
        let claimed = claimed_modules_using(store, &map, &state)?;
        let active: Vec<_> = map
            .modules
            .iter()
            .filter(|m| claimed.contains(&m.id))
            .cloned()
            .collect();
        if let Some((peer, reason)) = checks.blocking(store, m, &active)? {
            return Err(Failure::new("conflict", format!("{peer}: {reason}")));
        }
        events::append_event(
            store,
            events::MODULE_CLAIMED,
            Some(module),
            None,
            json!({"depends":m.depends}),
        )?;
        Ok(())
    })
}
pub fn release(store: &Path, module: &str, reason: &str) -> Res<()> {
    orch::with_lock(store, false, || {
        let map = map(store)?;
        let history = events::read_events(store, 0)?;
        let state = states_from(&history);
        if !claimed_modules_using(store, &map, &state)?.iter().any(|m| m == module) {
            let released = history.iter().rev().find(|e| e.module.as_deref() == Some(module)
                && matches!(e.kind.as_str(), events::MODULE_CLAIMED | events::MODULE_RELEASED | events::MODULE_VERIFIED))
                .is_some_and(|event| event.kind == events::MODULE_RELEASED);
            if released && !events::close_open_activities(store, Some(module), "cancelled")?.is_empty() {
                return Ok(());
            }
            return Err(Failure::new(
                "not_claimed",
                format!("{module} is not claimed"),
            ));
        }
        let mut ready = true;
        for m in map.modules.iter().filter(|m| m.id == module) {
            for d in &m.depends {
                ready &= module_verified_using(store, d, Some(&map))?;
            }
        }
        events::append_event(
            store,
            events::MODULE_RELEASED,
            Some(module),
            None,
            json!({"reason":reason,"ready":ready}),
        )?;
        events::close_open_activities(store, Some(module), "cancelled")?;
        Ok(())
    })
}
pub fn next(store: &Path, cursor: Option<u64>, timeout: Duration) -> Res<ScheduleReply> {
    next_with_pause(store, cursor, timeout, || orch::dag::pause_state(store))
}

pub fn next_with_pause(
    store: &Path,
    cursor: Option<u64>,
    timeout: Duration,
    paused: impl Fn() -> Res<Option<String>>,
) -> Res<ScheduleReply> {
    let holds = || holds_with_pause(store, paused());
    let mut checks = ConflictChecks::prepare(store, &with_repo(store, holds()))?;
    next_using(
        store,
        cursor,
        timeout,
        &mut checks,
        holds,
        |_| holds().hold(),
    )
}

/// Refreshes upper-layer state outside the store lock on each round of a long poll.
pub fn next_with_inputs(
    store: &Path,
    cursor: Option<u64>,
    timeout: Duration,
    mut inputs: impl FnMut() -> ScheduleInputs,
) -> Res<ScheduleReply> {
    let mut checks = ConflictChecks::prepare(store, &inputs())?;
    next_using(
        store,
        cursor,
        timeout,
        &mut checks,
        inputs,
        ScheduleInputs::hold,
    )
}

fn next_using(
    store: &Path,
    cursor: Option<u64>,
    timeout: Duration,
    checks: &mut ConflictChecks,
    mut inputs: impl FnMut() -> ScheduleInputs,
    claim_hold: impl Fn(&ScheduleInputs) -> Res<Option<String>>,
) -> Res<ScheduleReply> {
    let after = cursor.unwrap_or(0);
    let start_time = Instant::now();
    let mut observed = after;
    loop {
        let current = inputs();
        let ClaimPass { map: m, checkpoint, selection, .. } =
            claim_ready_using(store, checks, true, || claim_hold(&current))?;
        let history = events::read_events(store, 0)?;
        let state = states_from(&history);
        let all: Vec<_> = history.into_iter().filter(|event| event.seq > after).collect();
        observed = observed.max(all.last().map_or(after, |e| e.seq));
        let held = inputs().hold()?;
        let mut running = vec![];
        let mut verified = vec![];
        let mut waiting = vec![];
        let mut stuck = vec![];
        let mut active = Vec::new();
        for module in &m.modules {
            if state
                .get(&module.id)
                .is_some_and(|s| s == events::MODULE_CLAIMED)
                && !module_verified_using(store, &module.id, Some(&m))?
            {
                active.push(module.clone());
            }
        }
        for module in &m.modules {
            if module_verified_using(store, &module.id, Some(&m))? {
                verified.push(module.id.clone());
                continue;
            }
            if state
                .get(&module.id)
                .is_some_and(|s| s == events::MODULE_CLAIMED)
            {
                running.push(module.id.clone());
                continue;
            }
            let mut on = vec![];
            for d in &module.depends {
                if !module_verified_using(store, d, Some(&m))? {
                    on.push(d.clone());
                }
            }
            if !on.is_empty() {
                waiting.push(ModuleWait {
                    module: module.id.clone(),
                    on,
                    conflict: None,
                });
            } else if state
                .get(&module.id)
                .is_some_and(|s| s == events::MODULE_RELEASED)
            {
                orch::with_lock(store, false, || {
                    // A concurrent core claim must not be overwritten by this snapshot.
                    if states(store)?
                        .get(&module.id)
                        .is_some_and(|s| s == events::MODULE_RELEASED)
                    {
                        orch::store::add_adjudication_locked(store, "stuck", &module.id)?;
                    }
                    Ok(())
                })?;
                stuck.push(Stuck {
                    module: module.id.clone(),
                    reason: "released".into(),
                    claim: format!("schedule claim {}", module.id),
                });
            } else if let Some((peer, reason)) = checks.blocking(store, module, &active)? {
                waiting.push(ModuleWait {
                    module: module.id.clone(),
                    on: vec![peer],
                    conflict: Some(reason),
                });
            }
        }
        let done = verified.len() == m.modules.len();
        let selection = if held.is_none() && !done { selection } else { Default::default() };
        let units_ready = selection.ready;
        let signal = all.iter().any(|e| {
            [
                events::MODULE_CLAIMED,
                events::MODULE_RELEASED,
                events::MODULE_VERIFIED,
            ]
            .contains(&e.kind.as_str())
        });
        let timed_out = !signal
            && units_ready.is_empty()
            && held.is_none()
            && !done
            && start_time.elapsed() >= timeout;
        if signal || !units_ready.is_empty() || held.is_some() || done || timed_out {
            let start = running
                .iter()
                .filter(|module| {
                    held.is_none()
                        && checkpoint_allows(checkpoint, &m, module)
                        && !selection.blocked_modules.contains(*module)
                        && all.iter().any(|e| {
                            e.kind == events::MODULE_CLAIMED && e.module.as_ref() == Some(*module)
                        })
                })
                .cloned()
                .collect();
            let mut visible: Vec<_> = all
                .into_iter()
                .filter(|e| {
                    ![
                        events::HEARTBEAT,
                        events::ACTIVITY_START,
                        events::ACTIVITY_FINISH,
                    ]
                    .contains(&e.kind.as_str())
                })
                .collect();
            let events_truncated = visible.len() > 20;
            visible.truncate(20);
            return Ok(ScheduleReply {
                cursor: if events_truncated {
                    visible.last().unwrap().seq
                } else {
                    observed
                },
                start,
                units_ready,
                race_offers: selection.races,
                running,
                verified,
                waiting,
                stuck,
                held,
                done,
                timed_out,
                events: visible,
                events_truncated,
            });
        }
        let _ = events::wait_events(
            store,
            observed,
            timeout
                .saturating_sub(start_time.elapsed())
                .min(Duration::from_millis(100)),
        )?;
    }
}

impl super::Scan<'_> {
    pub(in crate::orch) fn waiting_with_ready(&self, ready: Vec<String>) -> Res<&[super::Waiting]> {
        self.ready.get_or_init(|| ready);
        self.waiting()
    }
}
