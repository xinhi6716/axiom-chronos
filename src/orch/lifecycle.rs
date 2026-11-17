pub mod scheduler;
#[cfg(test)]
mod read_cost_tests;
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
    sync::{Arc, Mutex, OnceLock},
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
    pub pack_error: Option<String>,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Checkpoint {
    unit: String,
    attempt: u32,
    attempt_id: String,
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
pub(crate) fn checkpoint_worker(store: &Path, unit: &str, attempt: &str, report: Option<&Value>) -> Res<Option<Value>> {
    with_lock(store, false, || {
        let mut cp = read_checkpoint(store, unit)?;
        if cp.attempt_id != attempt { return Err(Failure::new("claim_mismatch", "checkpoint attempt mismatch")); }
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
    let prepared = if stage == "selfchecked" {
        Some(claims_impl::PreparedTree::read(store, unit, repo, false)?)
    } else {
        None
    };
    with_lock(store, false, || {
        let mut cp = read_checkpoint(store, unit)?;
        if cp.attempt_id != attempt { return Err(Failure::new("claim_mismatch", "checkpoint attempt mismatch")); }
        let rank = |s: &str| match s { "reviewed" => 4, "selfchecked" => 3, "verified" => 2, "worker_done" => 1, _ => 0 };
        if rank(stage) > rank(&cp.stage) { cp.stage = stage.into(); }
        // A self-check may repair the tree and verify it again. Cache that result,
        // not the pre-repair tree, so a crash after self-check does not verify twice.
        if let Some(prepared) = &prepared {
            let row = read_units(store)?.into_iter().find(|r| r.id == unit)
                .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
            prepared.check(&row)?;
            if let Some(check) = evidence(store, unit)?.iter().rev().find(|r| r.kind == "verify" && r.commit == prepared.tree) {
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
    Ok(derive_state(rows, needs_accept) == "built"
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
    if !(1..rows.len()).any(|n| derive_state(&rows[..n], needs) == "verified") {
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
        let mut cp = read_checkpoint(store, unit)?;
        if cp.attempt_id != snapshot.attempt_id { return Err(Failure::new("claim_mismatch", "checkpoint attempt mismatch")); }
        cp.routing = Some(snapshot.clone());
        cp.updated = base::now_iso();
        write_checkpoint(store, &cp)
    })
}
#[derive(Clone)]
struct Claim {
    dirty: BTreeSet<String>,
    attempt_id: String,
    base: String,
}
static RUNNING: OnceLock<Mutex<HashMap<String, Claim>>> = OnceLock::new();
fn key(store: &Path, unit: &str) -> String {
    format!("{}|{unit}", store.display())
}
fn claims() -> &'static Mutex<HashMap<String, Claim>> {
    RUNNING.get_or_init(|| Mutex::new(HashMap::new()))
}
struct Claims(std::sync::MutexGuard<'static, HashMap<String, Claim>>, #[allow(dead_code)] base::locks::Held);
impl std::ops::Deref for Claims {
    type Target = HashMap<String, Claim>;
    fn deref(&self) -> &Self::Target { &self.0 }
}
impl std::ops::DerefMut for Claims { fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 } }
fn lock_claims() -> Res<Claims> {
    let rank = base::locks::Rank::Claims;
    let deadline = rank.deadline();
    let held = base::locks::Held::enter(rank, deadline)?;
    loop {
        match claims().try_lock() {
            Ok(guard) => return Ok(Claims(guard, held)),
            Err(std::sync::TryLockError::Poisoned(e)) => return Ok(Claims(e.into_inner(), held)),
            Err(std::sync::TryLockError::WouldBlock) => {
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    return Err(Failure::new("lock_timeout", format!("claims held by pid={}", std::process::id())));
                }
                std::thread::sleep(left.min(Duration::from_millis(10)));
            }
        }
    }
}
fn discard_local(store: &Path, unit: &str, attempt: &str) -> Res<()> {
    let k = key(store, unit);
    let mut local = lock_claims()?;
    if local.get(&k).is_some_and(|c| c.attempt_id == attempt) { local.remove(&k); }
    Ok(())
}
fn check_owner(store: &Path, unit: &str, attempt: &str) -> Res<Vec<DiskClaim>> {
    let disk = read_claims(store)?;
    if !disk.iter().any(|c| c.unit == unit && c.attempt == attempt) {
        discard_local(store, unit, attempt)?;
        return Err(Failure::new("conflict", format!("disk claim for {unit} no longer matches {attempt}")));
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
        if derive_state(&rows, needs_accept(store, unit)?) != "verified" {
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
    dirty_sample(repo, false)
}
fn dirty_sample(repo: &Path, required: bool) -> Res<BTreeSet<String>> {
    let out = base::proc::cmd("git")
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
        if required { return Err(Failure::new("dirty_baseline", String::from_utf8_lossy(&out.stderr))); }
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
/// One read of a store shared by the scheduling read paths of a single call.
///
/// Units, claims, the module map, each unit's evidence and brief, and each module's missing
/// dependencies are read or derived at most once, so one call costs one pass over the store
/// instead of one pass per unit and per dependency. Each part is read when a read path first
/// needs it, so a call reads nothing it did not read before and fails on the same input.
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
    fn with_units(store: &'a Path, units: Vec<Unit>) -> Self {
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
                std::fs::read_to_string(&path).map_err(|e| Failure::new("io", e.to_string()))?;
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
    /// The unit's evidence and derived state, as `derive_state(evidence, needs_accept)`. As in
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
            state: derive_state(&rows, needs_accept),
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
        // Copy the attempts out so no file is read while the process-wide claims are locked.
        let active: HashMap<String, String> = lock_claims()?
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
                    .get(&key(self.store, &u.id))
                    .is_some_and(|a| *a == c.attempt)
                {
                    "running".to_string()
                } else {
                    format!("unknown {}", c.attempt)
                }
            } else if ["built", "accept-failed", "review-failed"].contains(&state.as_str()) {
                next_step(&s.rows, state, s.needs_accept)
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
fn dependencies(store: &Path, u: &Unit, units: &[Unit]) -> Res<Vec<String>> {
    Ok(Scan::with_units(store, units.to_vec()).missing(u)?.to_vec())
}
fn next_step(rows: &[Evidence], state: &str, needs_accept: bool) -> String {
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

/// Project-relative paths of a worker report's `file_changes`.
pub(crate) fn report_paths(report: &Value, repo: &Path) -> Vec<String> {
    report
        .get("file_changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("path").and_then(Value::as_str))
        .map(|p| {
            let p = Path::new(p);
            let p = if p.is_absolute() {
                p.strip_prefix(repo).unwrap_or(p)
            } else {
                p
            };
            p.to_string_lossy().replace('\\', "/")
        })
        .collect()
}

fn ignored_reason(repo: &Path, path: &str) -> Option<&'static str> {
    let mut parts = path.split('/');
    let first = parts.next().unwrap_or("");
    let second = parts.next().unwrap_or("");
    let scratch = path.starts_with(TEMP_DIR)
        || (first
            .strip_prefix("pytest-of-")
            .is_some_and(|name| !name.is_empty())
            && second.strip_prefix("pytest-").is_some_and(|n| {
                n == "current" || (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            && parts.next().is_some());
    if scratch {
        return Some("test-scratch");
    }
    base::proc::cmd("git")
        .current_dir(repo)
        .args(["check-ignore", "-q", "--", path])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|_| "git-ignored")
}
pub fn finish_unit(
    store: &Path,
    unit: &str,
    attempt_id: &str,
    repo: &Path,
    role: &str,
    model: &str,
    report: &Value,
) -> Res<Finished> {
    finish_inner(store, unit, attempt_id, repo, role, model, report, false)
}
pub(crate) fn finish_checkpointed(store: &Path, unit: &str, attempt_id: &str, repo: &Path, role: &str, model: &str, report: &Value) -> Res<Finished> {
    finish_inner(store, unit, attempt_id, repo, role, model, report, true)
}
fn finish_inner(store: &Path, unit: &str, attempt_id: &str, repo: &Path, role: &str, model: &str, report: &Value, keep_claim: bool) -> Res<Finished> {
    struct Release<'a>(&'a Path, &'a str, &'a str);
    impl Drop for Release<'_> {
        fn drop(&mut self) {
            abort_unit(self.0, self.1, self.2);
        }
    }

    let brief = unit_brief(store, unit)?;
    let (before, had_peers, base_tree) = with_lock(store, false, || {
        let disk = check_owner(store, unit, attempt_id)?;
        let c = lock_claims()?.get(&key(store, unit)).filter(|c| c.attempt_id == attempt_id).cloned()
            .ok_or_else(|| Failure::new("conflict", "attempt has no local baseline"))?;
        let peers = disk.len() > 1 || disk.iter().any(|d| !d.peers.is_empty() && d.unit == unit);
        Ok((c.dirty, peers, c.base))
    })?;
    let _release = (!keep_claim).then(|| Release(store, unit, attempt_id));
    let mut cp: Checkpoint = with_lock(store, false, || {
        check_owner(store, unit, attempt_id)?;
        serde_json::from_slice(&std::fs::read(checkpoint_path(store, unit))
            .map_err(|e| Failure::new("io", e.to_string()))?)
            .map_err(|e| Failure::new("io", e.to_string()))
    })?;
    if cp.finished_tree == snapshot(repo, &brief.scope) {
        if let Some(finished) = &cp.finished { return Ok(finished.clone()); }
    }
    let append_once = |row: Evidence| -> Res<()> {
        with_lock(store, false, || {
            check_owner(store, unit, attempt_id)?;
            if evidence(store, unit)?.iter().skip(cp.evidence_start).any(|r| r.kind == row.kind) { return Ok(()); }
            super::evidence::append_evidence_locked(store, unit, &row)
        })
    };
    struct ScratchCleanup(PathBuf, PathBuf, crate::storage::Owner);
    impl Drop for ScratchCleanup {
        fn drop(&mut self) {
            let result = crate::storage::retention::remove_scratch(
                &self.1,
                &self.0,
                &self.2,
                "unit_ended",
                false,
            );
            if result.outcome != "done" {
                eprintln!("scratch cleanup: {}", result.outcome);
            }
        }
    }
    let (home, owner) = super::store::storage_context(store);
    let attempt_scratch = scratch_dir(store, &[unit, attempt_id]);
    crate::storage::ensure_dir(
        &home,
        &attempt_scratch,
        crate::storage::Class::Scratch,
        &owner,
    )?;
    let _scratch = ScratchCleanup(attempt_scratch, home.clone(), owner.clone());
    let status = report
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("failed");
    let mk = |kind: &str, command: &str, code: i32, commit: String| Evidence {
        kind: kind.into(),
        command: command.into(),
        exit_code: code,
        commit,
        ts: base::now_iso(),
    };
    append_once(mk(
            "run",
            model,
            if status == "completed" { 0 } else { 1 },
            base_tree,
        ))?;
    let dir = store.join("reports");
    crate::storage::ensure_dir(&home, &dir, crate::storage::Class::Evidence, &owner)?;
    let md = dir.join(format!("{unit}.md"));
    base::atomic_write(
        &md,
        report
            .get("final_message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .as_bytes(),
    )
    .map_err(|e| Failure::new("io", e.to_string()))?;
    let mut saved_report = report.clone();
    saved_report["brief_sha256"] = serde_json::json!(cp.brief_sha256);
    let json = serde_json::to_vec_pretty(&saved_report)
        .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
    base::atomic_write(&dir.join(format!("{unit}.json")), &json)
        .map_err(|e| Failure::new("io", e.to_string()))?;
    append_inbox(store, role, unit, status, Some(&md.to_string_lossy()))?;
    let tree: BTreeSet<String> = dirty(repo)?.difference(&before).cloned().collect();
    let mut paths: BTreeSet<String> = report_paths(report, repo).into_iter().collect();
    if !had_peers {
        paths.extend(tree.iter().cloned());
    }
    let changed: Vec<_> = paths.into_iter().collect();
    if let Ok(bytes) = serde_json::to_vec(&changed) {
        let _ = base::atomic_write(&dir.join(format!("{unit}.changed.json")), &bytes);
    }
    let ignored: Vec<_> = changed
        .iter()
        .filter_map(|p| ignored_reason(repo, p).map(|reason| (p.clone(), reason.to_owned())))
        .collect();
    let outside_scope: Vec<_> = changed
        .iter()
        .filter(|p| !ignored.iter().any(|(path, _)| path == *p) && !covers(&brief.scope, p))
        .cloned()
        .collect();
    let unattributed: Vec<_> = if had_peers {
        tree.into_iter()
            .filter(|p| {
                !changed.contains(p)
                    && !covers(&brief.scope, p)
                    && ignored_reason(repo, p).is_none()
            })
            .collect()
    } else {
        vec![]
    };
    append_once(mk(
            "scope",
            &outside_scope.join(" "),
            if outside_scope.is_empty() { 0 } else { 1 },
            String::new(),
        ))?;
    if !ignored.is_empty() {
        let command = ignored
            .iter()
            .map(|(path, reason)| format!("{path} ({reason})"))
            .collect::<Vec<_>>()
            .join("; ");
        append_once(mk("scope-ignored", &command, 0, String::new()))?;
    }
    if !unattributed.is_empty() {
        append_once(mk(
                "scope-unattributed",
                &unattributed.join(" "),
                0,
                String::new(),
            ))?;
    }
    let scope_json = serde_json::json!({"outside": outside_scope, "ignored": ignored.iter().map(|(path, reason)| serde_json::json!({"path": path, "reason": reason})).collect::<Vec<_>>(), "unattributed": unattributed});
    let bytes = serde_json::to_vec_pretty(&scope_json)
        .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
    base::atomic_write(&dir.join(format!("{unit}.scope.json")), &bytes)
        .map_err(|e| Failure::new("io", e.to_string()))?;
    let mut verify_output = None;
    let mut verify_exit = None;
    let mut verify_tail = String::new();
    let mut verify_error = None;
    let mut pack = None;
    let mut pack_error = None;
    if status == "completed" && outside_scope.is_empty() {
        let verified_tree = snapshot(repo, &brief.scope);
        let existing = evidence(store, unit)?.into_iter().skip(cp.evidence_start)
            .rev().find(|r| r.kind == "verify" && r.command == brief.verify && r.commit == verified_tree);
        let output_path = dir.join(format!("{unit}.verify.txt"));
        if let Some(check) = existing.filter(|_| output_path.is_file()) {
            verify_exit = Some(check.exit_code);
            verify_tail = std::fs::read_to_string(&output_path).unwrap_or_default();
            verify_output = Some(output_path);
            if check.exit_code == 0 {
                match hooks::reviewer_start(store, &hooks::UnitId::new(unit), repo) {
                    Ok(info) => pack = Some(info.path),
                    Err(e) => pack_error = Some(e.message),
                }
            }
        } else {
        super::evidence::guard_verify(store, unit, repo)?;
        let verify_scratch = scratch_dir(store, &[unit, attempt_id, "verify"]);
        crate::storage::ensure_dir(
            &home,
            &verify_scratch,
            crate::storage::Class::Scratch,
            &owner,
        )?;
        let verify_cleanup = ScratchCleanup(verify_scratch.clone(), home.clone(), owner.clone());
        let lease = crate::storage::Ledger::open(&home)?.lease(&verify_scratch)?;
        let mut verify_env = base::proc::scratch_env(&verify_scratch)
            .map_err(|e| Failure::new("io", e.to_string()))?;
        let lane = super::evidence::unit_lane(store, unit, repo)?;
        verify_env.extend(lane.iter().flat_map(|l| l.env()));
        let verify_result =
            base::proc::run_shell_env(&brief.verify, repo, Duration::from_secs(1800), &verify_env);
        drop(lane);
        drop(lease);
        drop(verify_cleanup);
        match verify_result {
            Ok(result) => {
                verify_exit = Some(result.exit_code);
                let path = dir.join(format!("{unit}.verify.txt"));
                base::atomic_write(&path, result.output.as_bytes())
                    .map_err(|e| Failure::new("io", e.to_string()))?;
                verify_output = Some(path);
                verify_tail = result
                    .output
                    .chars()
                    .rev()
                    .take(2000)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                super::evidence::append_check(
                    store,
                    unit,
                    repo,
                    &mk(
                        "verify",
                        &brief.verify,
                        result.exit_code,
                        snapshot(repo, &brief.scope),
                    ),
                )?;
                if result.exit_code == 0 {
                    match hooks::reviewer_start(store, &hooks::UnitId::new(unit), repo) {
                        Ok(info) => pack = Some(info.path),
                        Err(e) => pack_error = Some(e.message),
                    }
                }
            }
            Err(e) => verify_error = Some(e.message),
        }
        }
    }
    let temp = repo.join(TEMP_DIR);
    let _ = std::fs::remove_dir_all(temp.join(unit));
    let _ = std::fs::remove_dir(&temp);
    let line = match (&verify_output, verify_exit) {
        (Some(path), Some(code)) => format!("BRIDGE VERIFY exit={code} output={}", path.display()),
        _ if verify_error.is_some() => format!("BRIDGE VERIFY not run: {}", verify_error.unwrap()),
        _ if status != "completed" => "BRIDGE VERIFY not run: worker did not complete".to_string(),
        _ => "BRIDGE VERIFY not run: changes outside scope".to_string(),
    };
    let message = report
        .get("final_message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .replace("\r\n", "\n");
    base::atomic_write(
        &md,
        format!(
            "{}{}{}\n",
            message,
            if message.is_empty() || message.ends_with('\n') {
                ""
            } else {
                "\n"
            },
            line
        )
        .as_bytes(),
    )
    .map_err(|e| Failure::new("io", e.to_string()))?;
    let state = update_unit_state(store, unit)?;
    let finished = Finished {
        state,
        verify_exit,
        verify_tail,
        verify_output,
        outside_scope,
        ignored,
        unattributed,
        changed,
        pack,
        pack_error,
    };
    let settled = cp.finished.is_some();
    cp.finished = Some(finished.clone());
    cp.finished_tree = snapshot(repo, &brief.scope);
    cp.stage = if finished.verify_exit.is_some() { "verified" } else { "worker_done" }.into();
    cp.updated = base::now_iso();
    with_lock(store, false, || {
        check_owner(store, unit, attempt_id)?;
        write_checkpoint(store, &cp)?;
        if !settled { hooks::on_settle(store, attempt_id, hooks::finish_end(&finished), &attempts::Usage::default())?; }
        Ok(())
    })?;
    Ok(finished)
}


#[path = "lifecycle/core/matrix.rs"]
mod matrix;
pub use matrix::*;
