pub mod scheduler;
#[cfg(test)]
mod read_cost_tests;
#[cfg(test)]
#[path = "lifecycle/core/command_read_tests.rs"]
mod command_read_tests;
#[cfg(test)]
use super::evidence::read_count;
use super::*;
use crate::base::{self, Failure, Res};
use serde_json::Value;
use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Mutex,
    time::Duration,
};

/// Test scratch space under the project root; the sandbox cannot write to the system temp directory.
pub const TEMP_DIR: &str = ".axiom-tmp/";
pub enum Begin {
    Run {
        brief: Brief,
        attempt: u32,
        attempt_id: String,
    },
    Reused,
}
#[derive(serde::Serialize, Debug, Clone)]
pub struct Owner {
    pub wish: String,
    pub module: String,
    pub unit: String,
    pub attempt: String,
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Finished {
    pub state: String,
    pub verify_exit: Option<i32>,
    pub verify_tail: String,
    pub verify_output: Option<PathBuf>,
    pub outside_scope: Vec<String>,
    pub ignored: Vec<(String, String)>,
    pub unattributed: Vec<String>,
    pub changed: Vec<String>,
    pub pack: Option<PathBuf>,
    pub pack_error: Option<ReviewPackError>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(untagged)]
pub enum ReviewPackError {
    Failure { kind: String, message: String },
    Legacy(String),
}

impl From<Failure> for ReviewPackError {
    fn from(Failure { kind, message }: Failure) -> Self {
        Self::Failure { kind, message }
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Checkpoint {
    unit: String,
    attempt: u32,
    attempt_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    receipt_id: Option<String>,
    #[serde(default)]
    supervised: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original_commit: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    red_rows: std::collections::BTreeMap<String, matrix::RowProof>,
    base_tree: String,
    brief_sha256: String,
    routing: Option<crate::codex::routing::RoutingSnapshot>,
    stage: String,
    pid: u32,
    updated: String,
    #[serde(default)]
    worker_result: Option<Value>,
    #[serde(default)]
    finished: Option<Finished>,
    #[serde(default)]
    finished_tree: String,
    #[serde(default)]
    evidence_start: usize,
    #[serde(default)]
    red_tree: Option<String>,
    #[serde(default, skip_serializing_if="Option::is_none")]
    release_module: Option<String>,
    #[serde(default, skip_serializing_if="Option::is_none")]
    release_end: Option<attempts::AttemptEnd>,
}
impl Checkpoint {
    fn accounting_id(&self) -> &str {
        self.receipt_id.as_deref().unwrap_or(&self.attempt_id)
    }
}
pub(crate) fn checkpoint_worker(store: &Path, unit: &str, attempt: &str, report: Option<&Value>) -> Res<Option<Value>> {
    with_lock(store, false, || {
        let mut cp = owned_checkpoint(store, unit, attempt)?;
        if let Some(report) = report {
            cp.worker_result = Some(report.clone());
            if cp.stage == "claimed" { cp.stage = "worker_done".into(); }
            cp.updated = base::now_iso();
            write_checkpoint(store, &cp)?;
        }
        Ok(cp.worker_result)
    })
}
// Stage transitions and their durable result share the claim's store lock.
pub(crate) fn checkpoint_stage(store: &Path, unit: &str, attempt: &str, stage: &str, repo: &Path) -> Res<()> {
    let fence = || {
        let row = read_units(store)?.into_iter().find(|r| r.id == unit)
            .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
        reservation::Fence::read(store, &row)
    };
    let prepared = if matches!(stage, "selfchecked" | "reviewed") {
        let before = with_lock(store, false, || {
            owned_checkpoint(store, unit, attempt)?;
            fence()
        })?;
        Some((before, claims_impl::PreparedTree::read(store, unit, repo, false)?))
    } else {
        None
    };
    with_lock(store, false, || {
        let mut cp = owned_checkpoint(store, unit, attempt)?;
        let rank = |s: &str| match s { "reviewed" => 4, "selfchecked" => 3, "verified" => 2, "worker_done" => 1, _ => 0 };
        if rank(stage) > rank(&cp.stage) { cp.stage = stage.into(); }
        // A self-check may repair the tree and verify it again. Cache that result,
        // not the pre-repair tree, so a crash after self-check does not verify twice.
        if let Some((before, prepared)) = &prepared {
            if &fence()? != before {
                return Err(Failure::new("conflict", "checkpoint inputs changed during repository observation"));
            }
            let rows = evidence(store, unit)?;
            let latest = rows.iter().rfind(|r| r.kind == "verify");
            if stage == "reviewed" && (derive_unit_state(store, unit, &rows, needs_accept(store, unit)?) != "verified"
                || latest.is_none_or(|r| r.commit != prepared.tree || r.commit.is_empty())) {
                return Ok(());
            }
            if let Some(check) = latest.filter(|r| r.commit == prepared.tree) {
                cp.finished_tree = prepared.tree.clone();
                if let Some(finished) = &mut cp.finished { finished.verify_exit = Some(check.exit_code); }
            }
        }
        cp.updated = base::now_iso();
        write_checkpoint(store, &cp)
    })
}
fn checkpoint_path(store: &Path, unit: &str) -> PathBuf {
    store.join("checkpoints").join(format!("{unit}.json"))
}
fn read_checkpoint(store: &Path, unit: &str) -> Res<Checkpoint> {
    let bytes = std::fs::read(checkpoint_path(store, unit)).map_err(|e| Failure::new("io", e.to_string()))?;
    serde_json::from_slice(&bytes).map_err(|e| Failure::new("io", e.to_string()))
}

pub(super) fn proof_base(store: &Path, unit: &str) -> Option<String> {
    let checkpoint = read_checkpoint(store, unit).ok()?;
    (checkpoint.unit == unit).then_some(checkpoint.base_tree)
}

pub(super) fn active_worker_base(store: &Path, unit: &str) -> Res<Option<(String, String)>> {
    let bytes = match std::fs::read(checkpoint_path(store, unit)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    let checkpoint: Checkpoint =
        serde_json::from_slice(&bytes).map_err(|e| Failure::new("io", e.to_string()))?;
    Ok((checkpoint.unit == unit && checkpoint.pid == std::process::id() && checkpoint.stage == "claimed")
        .then_some((checkpoint.attempt_id, checkpoint.base_tree)))
}

fn owned_checkpoint(store: &Path, unit: &str, attempt: &str) -> Res<Checkpoint> {
    check_owner(store, unit, attempt)?;
    let cp = read_checkpoint(store, unit)?;
    if cp.unit != unit || cp.attempt_id != attempt || cp.stage == "releasing" {
        return Err(Failure::new("conflict", "checkpoint no longer belongs to the active lease"));
    }
    Ok(cp)
}
fn write_checkpoint(store: &Path, cp: &Checkpoint) -> Res<()> {
    let path = checkpoint_path(store, &cp.unit);
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| Failure::new("io", e.to_string()))?;
    let data = serde_json::to_vec(cp).map_err(|e| Failure::new("io", e.to_string()))?;
    base::atomic_write(&path, &data).map_err(|e| Failure::new("io", e.to_string()))
}
/// Whether a unit can finish on its last VERIFY without a new worker run:
/// built, with an unchanged brief and that VERIFY passing on its files now.
fn reusable(store: &Path, u: &Unit, rows: &[Evidence], tree: &str, needs_accept: bool) -> Res<bool> {
    // A matching scope tree alone cannot justify reusing a changed brief.
    Ok(derive_unit_state(store, &u.id, rows, needs_accept) == "built"
        && completed_brief_matches(store, &u.id, Path::new(&u.brief))?
        && rows.iter().rev().find(|r| r.kind == "verify").is_some_and(|r| {
            r.exit_code == 0 && !r.commit.is_empty() && tree == r.commit
        }))
}
/// Whether a unit that units.tsv records as verified is reusable because
/// evidence appended after its own evidence verified it reopened it. Without
/// that, units.tsv is the record: legacy evidence may never derive verified.
fn completed_reusable(store: &Path, unit: &str, u: &Unit, rows: &[Evidence], tree: &str) -> Res<bool> {
    let needs = needs_accept(store, unit)?;
    if !(1..rows.len()).any(|n| derive_unit_state(store, unit, &rows[..n], needs) == "verified") {
        return Ok(false);
    }
    reusable(store, u, rows, tree, needs)
}
fn verified_owner(store: &Path, u: &Unit, rows: &[Evidence]) -> Owner {
    Owner {
        wish: wish_of_store(store),
        module: u.track.clone(),
        unit: u.id.clone(),
        attempt: rows.iter().filter(|r| r.kind == "run").count().to_string(),
    }
}
fn completed_brief_matches(store: &Path, unit: &str, brief_path: &Path) -> Res<bool> {
    let saved: Option<Value> = std::fs::read(store.join("reports").join(format!("{unit}.json")))
        .ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    // Older reports have no digest; preserve their existing resume behavior.
    let Some(digest) = saved.as_ref().and_then(|v| v["brief_sha256"].as_str()) else {
        return Ok(true);
    };
    let bytes = std::fs::read(brief_path).map_err(|e| Failure::new("io", e.to_string()))?;
    Ok(crate::seams::sha256_hex(&bytes) == digest)
}
pub(crate) fn checkpoint_routing(store: &Path, unit: &str, snapshot: &crate::codex::routing::RoutingSnapshot) -> Res<()> {
    with_lock(store, false, || {
        let mut cp = owned_checkpoint(store, unit, &snapshot.attempt_id)?;
        cp.routing = Some(snapshot.clone());
        cp.updated = base::now_iso();
        write_checkpoint(store, &cp)
    })
}
#[path = "lifecycle/core/claims_leaf.rs"]
mod claims_leaf;
use claims_leaf::{leaf_for, AcceptHolder, Claim};
fn discard_local(store: &Path, unit: &str, attempt: &str) -> Res<()> {
    leaf_for(store).lock("claims")?.remove_matching(unit, attempt);
    Ok(())
}
fn check_owner(store: &Path, unit: &str, attempt: &str) -> Res<Vec<DiskClaim>> {
    let disk = read_claims(store)?;
    if !disk.iter().any(|c| c.unit == unit && c.attempt == attempt) {
        discard_local(store, unit, attempt)?;
        return Err(Failure::new("conflict", format!("disk claim for {unit} no longer matches {attempt}")));
    }
    if read_checkpoint(store, unit).is_ok_and(|cp| cp.attempt_id == attempt && cp.supervised) {
        supervise::validate_attempt(store, unit, attempt)?;
    }
    Ok(disk)
}
fn claim_owner(store: &Path, c: &DiskClaim, units: &[Unit]) -> Owner {
    Owner {
        wish: if c.wish.is_empty() {
            wish_of_store(store)
        } else {
            c.wish.clone()
        },
        module: if c.module.is_empty() {
            units
                .iter()
                .find(|u| u.id == c.unit)
                .map(|u| u.track.clone())
                .unwrap_or_default()
        } else {
            c.module.clone()
        },
        unit: c.unit.clone(),
        attempt: c.attempt.clone(),
    }
}
fn owner_text(owner: &Owner) -> String {
    format!(
        "wish {}, module {}, unit {}, attempt {}",
        owner.wish, owner.module, owner.unit, owner.attempt
    )
}
pub fn unit_owner(store: &Path, unit: &str) -> Res<Option<Owner>> {
    with_lock(store, false, || {
        let units = read_units(store)?;
        if let Some(c) = read_claims(store)?.iter().find(|c| c.unit == unit) {
            return Ok(Some(claim_owner(store, c, &units)));
        }
        let Some(u) = units.iter().find(|u| u.id == unit) else {
            return Ok(None);
        };
        let rows = evidence(store, unit)?;
        if derive_unit_state(store, unit, &rows, needs_accept(store, unit)?) != "verified" {
            return Ok(None);
        }
        Ok(Some(Owner {
            wish: wish_of_store(store),
            module: u.track.clone(),
            unit: unit.into(),
            attempt: rows.iter().filter(|r| r.kind == "run").count().to_string(),
        }))
    })
}
fn dirty(repo: &Path) -> Res<BTreeSet<String>> {
    let out = base::proc::checked_cmd("git")?
        .current_dir(repo)
        .args([
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--ignored=traditional",
        ])
        .output()
        .map_err(|e| Failure::new("process", e.to_string()))?;
    if !out.status.success() {
        return Err(Failure::new("dirty_baseline", String::from_utf8_lossy(&out.stderr)));
    }
    if out.stdout.is_empty() {
        return Ok(BTreeSet::new());
    }
    let prefix = super::report::project_prefix(repo)?;
    let project: Vec<_> = prefix.split('/').filter(|p| !p.is_empty()).collect();
    let relative = |path: &[u8]| {
        let path = String::from_utf8_lossy(path).replace('\\', "/");
        let parts: Vec<_> = path.split('/').collect();
        let common = project
            .iter()
            .zip(&parts)
            .take_while(|(a, b)| a == b)
            .count();
        let mut result = vec![".."; project.len() - common];
        result.extend_from_slice(&parts[common..]);
        result.join("/")
    };
    let mut parts = out.stdout.split(|b| *b == 0);
    let mut result = BTreeSet::new();
    while let Some(p) = parts.next() {
        if p.len() < 4 {
            continue;
        }
        let status = &p[..2];
        result.insert(relative(&p[3..]));
        if status.contains(&b'R') || status.contains(&b'C') {
            if let Some(old) = parts.next() {
                result.insert(relative(old));
            }
        }
    }
    Ok(result)
}
/// A unit's evidence and the state derived from it.
struct UnitState {
    rows: Vec<Evidence>,
    needs_accept: bool,
    state: String,
}
impl UnitState {
    fn next_after_check(&self) -> Option<String> {
        matches!(self.state.as_str(), "built" | "accept-failed" | "review-failed")
            .then(|| next_step(&self.rows, &self.state, self.needs_accept))
    }
}
/// One read of a store shared by the scheduling read paths of a single call.
///
/// Units, claims, the module map, each unit's evidence and brief, and each module's missing
/// dependencies are read or derived at most once, so one call costs one pass over the store
/// instead of one pass per unit and per dependency. Each part is read when a read path first
/// needs it.
/// It never takes the store lock.
pub(crate) struct Scan<'a> {
    store: &'a Path,
    units: Vec<Unit>,
    claims: OnceCell<Vec<DiskClaim>>,
    map: OnceCell<Option<Map>>,
    states: RefCell<HashMap<String, Rc<UnitState>>>,
    missing: RefCell<HashMap<String, Rc<Vec<String>>>>,
    briefs: RefCell<HashMap<String, Rc<Res<Brief>>>>,
    ready: OnceCell<Vec<String>>,
    waiting: OnceCell<Vec<Waiting>>,
}
impl<'a> Scan<'a> {
    pub(crate) fn new(store: &'a Path) -> Res<Self> {
        Ok(Self::with_units(store, read_units(store)?))
    }
    pub(crate) fn with_map(store: &'a Path, map: Map) -> Res<Self> {
        Ok(Self { map: OnceCell::from(Some(map)), ..Self::new(store)? })
    }
    pub(crate) fn with_units(store: &'a Path, units: Vec<Unit>) -> Self {
        Self {
            store,
            units,
            claims: OnceCell::new(),
            map: OnceCell::new(),
            states: RefCell::default(),
            missing: RefCell::default(),
            briefs: RefCell::default(),
            ready: OnceCell::new(),
            waiting: OnceCell::new(),
        }
    }
    pub(crate) fn units(&self) -> &[Unit] {
        &self.units
    }
    pub(crate) fn after_unit_change(self, units: Vec<Unit>) -> Self {
        Self { map: self.map, ..Self::with_units(self.store, units) }
    }
    fn claims(&self) -> Res<&[DiskClaim]> {
        if let Some(claims) = self.claims.get() {
            return Ok(claims);
        }
        let claims = read_claims(self.store)?;
        Ok(self.claims.get_or_init(|| claims))
    }
    /// The parsed modules.md, or `None` when the store has none.
    fn map(&self) -> Res<Option<&Map>> {
        if let Some(map) = self.map.get() {
            return Ok(map.as_ref());
        }
        let path = self.store.join("modules.md");
        let map = if path.exists() {
            #[cfg(test)]
            read_count::map();
            let text =
                crate::base::read_view::read_to_string(&path).map_err(|e| Failure::new("io", e.to_string()))?;
            Some(parse_map(&text).map_err(|e| Failure::new("invalid_argument", e))?)
        } else {
            None
        };
        Ok(self.map.get_or_init(|| map).as_ref())
    }
    /// Whether the unit's track is a module; without a map every track is known.
    fn known_track(&self, u: &Unit) -> Res<bool> {
        Ok(self
            .map()?
            .is_none_or(|map| map.modules.iter().any(|m| m.id == u.track)))
    }
    /// The unit's evidence and derived state, including completed review retries. As in
    /// `needs_accept`, the first row with the unit's id decides whether it needs an accept.
    fn unit_state(&self, u: &Unit) -> Res<Rc<UnitState>> {
        if let Some(state) = self.states.borrow().get(&u.id) {
            return Ok(state.clone());
        }
        let rows = evidence(self.store, &u.id)?;
        let track = self
            .units
            .iter()
            .find(|x| x.id == u.id)
            .map_or(&u.track, |x| &x.track);
        let needs_accept = self
            .map()?
            .is_some_and(|map| map.modules.iter().any(|m| &m.id == track));
        let state = Rc::new(UnitState {
            state: if matches!(u.state.as_str(), "premise_check" | "rebrief") {
                u.state.clone()
            } else {
                derive_unit_state(self.store, &u.id, &rows, needs_accept)
            },
            rows,
            needs_accept,
        });
        self.states.borrow_mut().insert(u.id.clone(), state.clone());
        Ok(state)
    }
    pub(crate) fn state(&self, u: &Unit) -> Res<String> {
        Ok(self.unit_state(u)?.state.clone())
    }
    fn brief(&self, unit: &str) -> Rc<Res<Brief>> {
        if let Some(brief) = self.briefs.borrow().get(unit) {
            return brief.clone();
        }
        let brief = Rc::new(unit_brief(self.store, unit));
        self.briefs
            .borrow_mut()
            .insert(unit.to_owned(), brief.clone());
        brief
    }
    /// The units of the modules `u`'s module depends on that are not verified. They depend
    /// only on the module, so each module's list is derived once.
    fn missing(&self, u: &Unit) -> Res<Rc<Vec<String>>> {
        if let Some(missing) = self.missing.borrow().get(&u.track) {
            return Ok(missing.clone());
        }
        let mut missing = Vec::new();
        if let Some(map) = self.map()? {
            let deps = map
                .modules
                .iter()
                .find(|m| m.id == u.track)
                .map(|m| m.depends.as_slice())
                .unwrap_or(&[]);
            for dep in deps {
                let registered: Vec<_> = self.units.iter().filter(|x| &x.track == dep).collect();
                if registered.is_empty() {
                    missing.push(format!("{dep} (no units registered)"));
                }
                let mut seen = BTreeSet::new();
                for other in registered {
                    let Some(standing) = standing_unit(&self.units, other) else {
                        missing.push(format!(
                            "{} ({}; replacement chain is broken)",
                            other.id, other.state
                        ));
                        continue;
                    };
                    if !seen.insert(&standing.id) {
                        continue;
                    }
                    let s = self.unit_state(standing)?;
                    if s.state != "verified" {
                        missing.push(format!(
                            "{} ({}; next {})",
                            standing.id,
                            s.state,
                            next_step(&s.rows, &s.state, s.needs_accept)
                        ));
                    }
                }
            }
        }
        let missing = Rc::new(missing);
        self.missing
            .borrow_mut()
            .insert(u.track.clone(), missing.clone());
        Ok(missing)
    }
    fn runs(rows: &[Evidence]) -> usize {
        rows.iter().filter(|r| r.kind == "run").count()
    }
    pub(crate) fn ready(&self) -> Res<&[String]> {
        if let Some(ready) = self.ready.get() {
            return Ok(ready);
        }
        let disk = self.claims()?;
        let mut selected: Vec<Vec<String>> = disk.iter().map(|c| c.scope.clone()).collect();
        let mut result = vec![];
        for u in self.units.iter().filter(|u| u.superseded_by().is_none()) {
            let s = self.unit_state(u)?;
            if !self.known_track(u)?
                || !["pending", "failed"].contains(&s.state.as_str())
                || Self::runs(&s.rows) >= 2
                || !self.missing(u)?.is_empty()
            {
                continue;
            }
            let brief = self.brief(&u.id);
            let brief = match &*brief {
                Ok(b) => b,
                Err(e) if e.kind == "no_brief" => continue,
                Err(e) => return Err(e.clone()),
            };
            if disk.iter().any(|c| c.unit == u.id)
                || selected.iter().any(|s| overlaps(s, &brief.scope))
            {
                continue;
            }
            selected.push(brief.scope.clone());
            result.push(u.id.clone());
        }
        Ok(self.ready.get_or_init(|| result))
    }
    pub(crate) fn waiting(&self) -> Res<&[Waiting]> {
        if let Some(waiting) = self.waiting.get() {
            return Ok(waiting);
        }
        let ready = self.ready()?;
        // Copy the attempts out so no file is read while the claims are locked.
        let active: HashMap<String, String> = leaf_for(self.store).lock("claims")?
            .iter()
            .map(|(k, c)| (k.clone(), c.attempt_id.clone()))
            .collect();
        let disk = self.claims()?;
        let mut waiting = Vec::new();
        for u in self.units.iter().filter(|u| u.superseded_by().is_none()) {
            let s = self.unit_state(u)?;
            let state = &s.state;
            let known = self.known_track(u)?;
            if (known && state == "verified" && !disk.iter().any(|c| c.unit == u.id))
                || ready.contains(&u.id)
            {
                continue;
            }
            let next = if !known {
                "unknown_track".into()
            } else if let Some(c) = disk.iter().find(|c| c.unit == u.id) {
                if active
                    .get(&u.id)
                    .is_some_and(|a| *a == c.attempt)
                {
                    "running".to_string()
                } else {
                    format!("unknown {}", c.attempt)
                }
            } else if matches!(state.as_str(), "premise_check" | "rebrief") {
                state.clone()
            } else if let Some(next) = s.next_after_check() {
                next
            } else {
                let missing = self.missing(u)?;
                if !missing.is_empty() {
                    format!("wait {}", missing.join(", "))
                } else if Self::runs(&s.rows) >= 2 || self.brief(&u.id).is_err() {
                    "blocked".into()
                } else {
                    "busy".into()
                }
            };
            waiting.push(Waiting {
                unit: u.id.clone(),
                state: state.clone(),
                next,
            });
        }
        Ok(self.waiting.get_or_init(|| waiting))
    }
    /// What `unit` waits on: "ready", a waiting unit's next step, or "verified".
    pub(crate) fn next_step(&self, unit: &str) -> Res<String> {
        if let Some(row) = self.units.iter().find(|u| u.id == unit && u.superseded_by().is_none()) {
            let state = self.unit_state(row)?;
            if let Some(next) = state.next_after_check() {
                if self.known_track(row)? && !self.claims()?.iter().any(|claim| claim.unit == unit) {
                    return Ok(next);
                }
            }
        }
        if self.ready()?.iter().any(|id| id == unit) {
            return Ok("ready".into());
        }
        Ok(self
            .waiting()?
            .iter()
            .find(|w| w.unit == unit)
            .map(|w| w.next.clone())
            .unwrap_or_else(|| "verified".into()))
    }
}
fn known_track(store: &Path, u: &Unit) -> Res<bool> {
    Scan::with_units(store, vec![]).known_track(u)
}
pub(super) fn next_step(rows: &[Evidence], state: &str, needs_accept: bool) -> String {
    match state {
        "built" => {
            let verify = rows.iter().rposition(|r| r.kind == "verify");
            if needs_accept
                && verify.is_some_and(|v| !rows[v + 1..].iter().any(|r| r.kind == "accept"))
            {
                "accept".into()
            } else {
                "review".into()
            }
        }
        "accept-failed" | "review-failed" => "fix".into(),
        "failed" if rows.iter().filter(|r| r.kind == "run").count() >= 2 => "fix".into(),
        _ => "run".into(),
    }
}
#[path = "lifecycle/core/claims_impl.rs"]
mod claims_impl;
#[path = "lifecycle/core/reservation.rs"]
mod reservation;
pub use claims_impl::*;

pub(crate) fn reservation_identity(marker: &str) -> Option<String> {
    reservation::committed_id(marker)
}

#[path = "lifecycle/core/finish_impl.rs"]
mod finish_impl;
pub use finish_impl::finish_unit;
pub(crate) use finish_impl::{finish_checkpointed, report_paths};

#[path = "lifecycle/core/matrix.rs"]
mod matrix;
pub use matrix::*;

#[path = "lifecycle/core/matrix_base.rs"]
mod matrix_base;

#[path = "lifecycle/core/proof_inputs.rs"]
pub(super) mod proof_inputs;

#[cfg(test)]
mod checkpoint_fence_tests {
    use super::*;
    use std::fs;

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path();
        fs::create_dir(store.join("checkpoints")).unwrap();
        fs::write(store.join("claims.tsv"), "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\nu\ta1\tx\tthen\tm\tw\t0\t\n").unwrap();
        let brief = store.join("u.brief");
        fs::write(&brief, "GOAL test\nSCOPE x\nVERIFY echo ok\n").unwrap();
        fs::write(store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\t{}\n", brief.display())).unwrap();
        fs::write(checkpoint_path(store, "u"), serde_json::to_vec(&serde_json::json!({
            "unit":"u","attempt":1,"attempt_id":"a1","base_tree":"","brief_sha256":"",
            "routing":null,"stage":"worker_done","pid":0,"updated":"then"
        })).unwrap()).unwrap();
        dir
    }

    #[test]
    fn stale_worker_cannot_write_an_old_checkpoint() {
        let dir = fixture();
        let store = dir.path();
        let claims = store.join("claims.tsv");
        fs::write(&claims, fs::read_to_string(&claims).unwrap().replace("a1", "a2")).unwrap();
        let before = fs::read(checkpoint_path(store, "u")).unwrap();
        let result = checkpoint_worker(store, "u", "a1", Some(&serde_json::json!({"stale":true})));
        assert!(result.is_err_and(|e| e.kind == "conflict"), "a matching old checkpoint cannot authorize a worker after its disk lease changed");
        assert_eq!(fs::read(checkpoint_path(store, "u")).unwrap(), before);
        assert!(checkpoint_stage(store, "u", "a1", "verified", store).is_err_and(|e| e.kind == "conflict"));
    }

    #[test]
    fn reviewed_stage_requires_current_review_evidence() {
        let dir = fixture();
        let store = dir.path();
        checkpoint_stage(store, "u", "a1", "reviewed", store).unwrap();
        assert_ne!(read_checkpoint(store, "u").unwrap().stage, "reviewed", "a review request cannot mark a unit reviewed without passing review evidence");
    }

    #[test]
    fn receipt_release_survives_brief_claims_contention_after_settlement() {
        let dir = fixture();
        let store = dir.path();
        let open = hooks::attempt_open("u", "sol", "a1", "claimed", &base::now_iso()).unwrap();
        hooks::on_claim(store, &open).unwrap();
        std::thread::scope(|threads| {
            let claims = leaf_for(store);
            let leaf = claims.lock("receipt release fixture").unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            threads.spawn(move || tx.send(release_claim(store, "u", "a1")).unwrap());
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !read_checkpoint(store, "u").is_ok_and(|cp| cp.stage == "releasing") {
                assert!(std::time::Instant::now() < deadline, "release must record the settled checkpoint");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(read_claims(store).unwrap().iter().any(|claim| claim.unit == "u"));
            assert_eq!(
                rx.recv_timeout(Duration::from_millis(40)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout),
                "settled release must wait for the contended claims leaf"
            );
            drop(leaf);
            let result = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(result.is_ok(), "settled release must retain the claims wait budget after probing events: {result:?}");
        });
        assert!(!checkpoint_path(store, "u").exists());
        assert!(read_claims(store).unwrap().is_empty());
    }
}
