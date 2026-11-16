use super::{
    attempts::{self, AttemptEnd, AttemptOpen, Usage},
    brief_gate, dag, lifecycle, proof, registry, supervise,
    validation::{self, ValidationKey},
    watch,
    worktrees::{self, Writer},
};
use crate::base::{proc::ShellRun, Failure, Res};
pub use crate::seams::contracts::{ModuleId, TreeSha, UnitId};
use crate::orch::report::PackInfo;
use serde_json::{json, Value};
use std::path::Path;

pub fn on_unit_add(store: &Path, module: &str, text: &str) -> Res<()> {
    brief_gate::check_brief(store, module, text)
}
pub fn reviewer_start(store: &Path, unit: &UnitId, repo: &Path) -> Res<PackInfo> {
    proof::gate(store, unit.as_str())?;
    crate::orch::report::review_pack(store, unit.as_str(), repo)
}
pub fn on_claim(store: &Path, a: &AttemptOpen) -> Res<()> {
    attempts::open(store, a)
}
pub fn on_settle(store: &Path, attempt: &str, end: AttemptEnd, u: &Usage) -> Res<()> {
    attempts::settle(store, attempt, end, u)
}
pub fn before_review(store: &Path, unit: &str, repo: &Path) -> Res<Vec<Value>> {
    let rows = brief_gate::pre_review_lint(store, unit, repo)?;
    proof::gate(store, unit)?;
    Ok(rows)
}
pub fn on_registry_change(repo: &Path, change: &Value) -> Res<()> {
    registry::check_change(repo, change)
}
pub fn accept_once(
    store: &Path,
    k: &ValidationKey,
    run: &mut dyn FnMut() -> Res<Value>,
) -> Res<Value> {
    validation::run_once(store, k, run)
}
pub trait Neighbours: Send + Sync {
    fn ready_units(&self, store: &Path, free: usize) -> Res<Vec<String>>;
    fn brief(&self, store: &Path, unit: &str) -> Res<String>;
    fn check_brief(&self, store: &Path, module: &str, text: &str) -> Res<()>;
    fn writer_for(&self, store: &Path, repo: &Path, unit: &str) -> Res<Writer>;
    fn release_writer(&self, store: &Path, repo: &Path, unit: &str) -> Res<()>;
    fn accept(&self, store: &Path, repo: &Path, unit: &str) -> Res<Value>;
    fn open(&self, store: &Path, a: &AttemptOpen) -> Res<()>;
    fn settle(&self, store: &Path, attempt: &str, end: AttemptEnd, u: &Usage) -> Res<()>;
    fn tick(&self, store: &Path) -> Res<Vec<Value>>;
}
pub struct RealNeighbours;
impl Neighbours for RealNeighbours {
    fn ready_units(&self, store: &Path, free: usize) -> Res<Vec<String>> {
        dag::ready_units(store, free)
    }
    fn brief(&self, store: &Path, unit: &str) -> Res<String> {
        Ok(super::unit_brief(store, unit)?.text)
    }
    fn check_brief(&self, store: &Path, module: &str, text: &str) -> Res<()> {
        brief_gate::check_brief(store, module, text)
    }
    fn writer_for(&self, store: &Path, repo: &Path, unit: &str) -> Res<Writer> {
        worktrees::writer_for(store, repo, unit)
    }
    fn release_writer(&self, store: &Path, repo: &Path, unit: &str) -> Res<()> {
        worktrees::release_writer(store, repo, unit)
    }
    fn accept(&self, store: &Path, repo: &Path, unit: &str) -> Res<Value> {
        serde_json::to_value(lifecycle::accept_if_ready(store, unit, repo)?)
            .map_err(|e| Failure::new("serialization", e.to_string()))
    }
    fn open(&self, store: &Path, a: &AttemptOpen) -> Res<()> {
        attempts::open(store, a)
    }
    fn settle(&self, store: &Path, attempt: &str, end: AttemptEnd, u: &Usage) -> Res<()> {
        attempts::settle(store, attempt, end, u)
    }
    fn tick(&self, store: &Path) -> Res<Vec<Value>> {
        watch::tick(store)
    }
}
pub trait SupervisorCtl: Send + Sync {
    fn start(&self, store: &Path, repo: &Path) -> Res<u32>;
    fn status(&self, store: &Path) -> Res<Value>;
    fn stop(&self, store: &Path) -> Res<()>;
}
pub struct RealSupervisor;
impl SupervisorCtl for RealSupervisor {
    fn start(&self, store: &Path, repo: &Path) -> Res<u32> {
        supervise::start(store, repo)
    }
    fn status(&self, store: &Path) -> Res<Value> {
        supervise::status(store)
    }
    fn stop(&self, store: &Path) -> Res<()> {
        supervise::stop(store)
    }
}
pub(crate) fn accept_run(store: &Path, module: &str, repo: &Path) -> Res<ShellRun> {
    let k = validation::key_for(store, module, repo)?;
    let mut ran = None;
    let value = accept_once(store, &k, &mut || {
        let result = super::record_accept(store, module, repo)?;
        let value = json!({"exit_code": result.exit_code, "output": result.output, "timed_out": result.timed_out});
        ran = Some(result);
        Ok(value)
    })?;
    if let Some(result) = ran {
        return Ok(result);
    }
    let invalid = || Failure::new("invalid_validation", "invalid reused ACCEPT result");
    Ok(ShellRun {
        exit_code: value["exit_code"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(invalid)?,
        output: value["output"].as_str().ok_or_else(invalid)?.to_string(),
        timed_out: value["timed_out"].as_bool().ok_or_else(invalid)?,
    })
}
pub(crate) fn refuse_lint(rows: Vec<Value>) -> Res<()> {
    if rows.is_empty() {
        Ok(())
    } else {
        Err(Failure::new(
            "pre_review_lint",
            Value::Array(rows).to_string(),
        ))
    }
}
pub(crate) fn add_brief(store: &Path, row: &super::Unit) -> Res<()> {
    let text = if row.brief.is_empty() {
        String::new()
    } else {
        std::fs::read_to_string(&row.brief).map_err(|e| Failure::new("io", e.to_string()))?
    };
    on_unit_add(store, &row.track, &text)
}
pub(crate) fn registry_change(args: &[String], kind: &str, mut change: Value) -> Res<()> {
    let repo = if let Some(i) = args.iter().position(|s| s == "--repo") {
        args.get(i + 1)
            .filter(|s| !s.starts_with("--"))
            .map(std::path::PathBuf::from)
            .ok_or_else(|| Failure::new("invalid_argument", "--repo requires a value"))?
    } else {
        std::env::current_dir().map_err(|e| Failure::new("io", e.to_string()))?
    };
    change["kind"] = json!(kind);
    on_registry_change(&repo, &change)
}
pub(crate) fn attempt_open(
    store: &Path,
    unit: &str,
    role: &str,
    attempt_id: &str,
) -> Res<AttemptOpen> {
    let cp = checkpoint(store, unit)?
        .ok_or_else(|| Failure::new("not_found", "claim checkpoint not found"))?;
    let known = |v: &Value| {
        v.as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .to_string()
    };
    let claimed_ms = cp["updated"]
        .as_str()
        .and_then(super::receipts::parse_timestamp)
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(|| Failure::new("invalid_timestamp", "invalid claim timestamp"))?;
    Ok(AttemptOpen {
        unit: Some(unit.into()),
        attempt_id: attempt_id.into(),
        stage: known(&cp["stage"]),
        role: if role.is_empty() { "unknown" } else { role }.into(),
        model: known(&cp["routing"]["model"]),
        effort: known(&cp["routing"]["effort"]),
        reason: known(&cp["routing"]["reason"]),
        claimed_ms,
    })
}
fn checkpoint(store: &Path, unit: &str) -> Res<Option<Value>> {
    match std::fs::read(store.join("checkpoints").join(format!("{unit}.json"))) {
        Ok(data) => serde_json::from_slice(&data)
            .map(Some)
            .map_err(|e| Failure::new("io", e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Failure::new("io", e.to_string())),
    }
}
pub(crate) fn finished_attempt(store: &Path, unit: &str) -> Res<bool> {
    Ok(checkpoint(store, unit)?.is_some_and(|cp| !cp["finished"].is_null()))
}
pub(crate) fn finish_end(finished: &super::Finished) -> AttemptEnd {
    if matches!(finished.state.as_str(), "built" | "verified") {
        AttemptEnd::Completed
    } else {
        AttemptEnd::Failed
    }
}
