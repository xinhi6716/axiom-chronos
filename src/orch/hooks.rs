use super::{
    attempts::{self, AttemptEnd, AttemptOpen, Usage},
    brief_gate, dag, lifecycle, proof, registry, supervise,
    validation::{self, ValidationKey},
    watch,
    worktrees::{self, Writer},
};
use crate::base::{proc::ShellRun, Failure, Res};
pub use crate::seams::contracts::FixRoute;
pub use crate::seams::contracts::{ModuleId, TreeSha, UnitId};
use crate::orch::report::PackInfo;
use serde_json::{json, Value};
use std::path::Path;

pub fn on_unit_add(store: &Path, module: &str, text: &str) -> Res<()> {
    on_unit_add_for(store, module, &UnitId::new(""), text)
}
pub fn on_unit_add_for(store: &Path, module: &str, unit: &UnitId, text: &str) -> Res<()> {
    let _ = unit;
    brief_gate::check_brief(store, module, text)
}
pub fn before_fix_route(
    store: &Path,
    unit: &UnitId,
    fix_round: u32,
    findings: &[Value],
) -> Res<FixRoute> {
    brief_gate::fix_route(store, unit, fix_round, findings)
}
pub fn reviewer_start(store: &Path, unit: &UnitId, repo: &Path) -> Res<PackInfo> {
    reviewer_start_checked(store, unit, repo, None)
}
/// `reviewer_start` for a caller that just found the scope at `checked` with nothing run since.
pub(crate) fn reviewer_start_checked(store: &Path, unit: &UnitId, repo: &Path, checked: Option<&str>) -> Res<PackInfo> {
    let tree = review_ready(store, unit.as_str(), repo, checked)?;
    let pack = crate::orch::report::review_pack(store, unit.as_str(), repo)?;
    if pack.tree != tree {
        return Err(Failure::new("stale_review", "VERIFY changed while producing the review pack"));
    }
    Ok(pack)
}
pub fn on_claim(store: &Path, a: &AttemptOpen) -> Res<()> {
    #[cfg(test)]
    if review_fixes::record_claim(a) {
        return Err(Failure::new("claim_hook_failed", "injected on_claim error"));
    }
    attempts::open(store, a)
}
pub fn on_settle(store: &Path, attempt: &str, end: AttemptEnd, u: &Usage) -> Res<()> {
    attempts::settle(store, attempt, end, u)
}
#[cfg(test)]
#[path = "lifecycle/core/recovery_tests.rs"]
pub(crate) mod recovery_tests;
pub fn before_review(store: &Path, unit: &str, repo: &Path) -> Res<Vec<Value>> {
    #[cfg(test)]
    if let Some(rows) = review_fixes::review_rows(unit) {
        return Ok(rows);
    }
    let rows = brief_gate::pre_review_lint(store, unit, repo)?;
    if rows.is_empty() {
        proof::gate_with_repo(store, unit, Some(repo))?;
    }
    Ok(rows)
}
pub(crate) fn require_review_ready(store: &Path, unit: &str, repo: &Path) -> Res<String> {
    review_ready(store, unit, repo, None)
}
/// The VERIFY tree a review may start on. The scope is snapshotted before the pre-review lint,
/// unless `checked` is that tree (the caller's own snapshot, with nothing run since), and always after it.
fn review_ready(store: &Path, unit: &str, repo: &Path, checked: Option<&str>) -> Res<String> {
    let brief = super::unit_brief(store, unit)?;
    proof::check_selfcheck(store, unit, &brief)?;
    let verify = || {
        let rows = super::evidence(store, unit)?;
        rows.iter().rev().enumerate()
            .find(|(_, row)| matches!(row.kind.as_str(), "run" | "verify"))
            .filter(|(_, row)| row.kind == "verify" && row.exit_code == 0 && row.commit.starts_with("tree:"))
            .map(|(offset, row)| (rows.len() - offset - 1, row.clone()))
            .ok_or_else(|| Failure::new("not_built", format!("unit {unit} has no current passing VERIFY")))
    };
    let before = verify()?;
    let current = || super::snapshot(repo, &brief.scope) == before.1.commit;
    if checked != Some(before.1.commit.as_str()) && !current() {
        return Err(Failure::new("stale_review", "working tree no longer matches VERIFY"));
    }
    refuse_lint(before_review(store, unit, repo)?)?;
    if !current() || verify()? != before || super::unit_brief(store, unit)?.text != brief.text {
        return Err(Failure::new("stale_review", "candidate changed during pre-review lint"));
    }
    Ok(before.1.commit)
}
pub(crate) fn current_review_pack(store: &Path, unit: &str, tree: &str) -> Res<String> {
    let pack = std::fs::read_to_string(super::pack_path(store, unit))
        .map_err(|e| Failure::new("no_review_pack", e.to_string()))?;
    let mut lines = pack.lines();
    if lines.next() != Some(format!("# Review pack for unit {unit}").as_str())
        || lines.nth(1).and_then(|line| line.strip_prefix("Tree reviewed: ")) != Some(tree)
    {
        return Err(Failure::new("no_review_pack", "review pack is not current"));
    }
    Ok(pack)
}
pub fn on_registry_change(repo: &Path, change: &Value) -> Res<()> {
    registry::check_change(repo, change)
}

pub(super) fn on_registry_change_at(repo: &Path, base: &str, change: &Value) -> Res<()> {
    registry::check_change_at(repo, base, change)
}

pub(super) fn check_registry_candidate(repo: &Path, base: &str) -> Res<()> {
    let path = "engine/registry/gates.json";
    let original = super::report::git(repo, &["ls-tree", "--name-only", base, "--", path])?;
    if !original.is_empty()
        || repo.join(path).try_exists().map_err(|e| Failure::new("io", e.to_string()))?
    {
        on_registry_change_at(repo, base, &json!({"op":"diff"}))?;
    }
    Ok(())
}

pub fn accept_once(
    store: &Path,
    k: &ValidationKey,
    run: &mut dyn FnMut() -> Res<Value>,
) -> Res<Value> {
    accept_once_checked(store, k, &|_| Ok(true), run)
}
pub fn accept_once_checked(
    store: &Path,
    k: &ValidationKey,
    still_valid: &dyn Fn(&ValidationKey) -> Res<bool>,
    run: &mut dyn FnMut() -> Res<Value>,
) -> Res<Value> {
    validation::run_once_checked(store, k, still_valid, run)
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
    fn land(&self, _store: &Path, _repo: &Path) -> Res<()> {
        Ok(())
    }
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
    fn land(&self, store: &Path, repo: &Path) -> Res<()> {
        worktrees::supervise_land(store, repo)
    }
}
pub trait SupervisorCtl: Send + Sync {
    fn start(&self, store: &Path, repo: &Path) -> Res<u32>;
    fn status(&self, store: &Path) -> Res<Value>;
    fn stop(&self, store: &Path) -> Res<()>;
}
pub struct RealSupervisor;
impl RealSupervisor {
    pub(crate) fn start_configured(&self, store: &Path, repo: &Path, bin: &Path) -> Res<u32> {
        supervise::start_with_bin(store, repo, bin)
    }
}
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
    let running = std::cell::Cell::new(false);
    let value = validation::run_once_with_reuse(
        store,
        &k,
        &|k| Ok(if running.get() {
            validation::key_for(store, module, repo)? == *k
        } else {
            validation::key_with_toolchain(store, module, repo, &k.toolchain)? == *k
        }),
        &|value| super::evidence::reuse_accept(store, module, repo, &k, value),
        &mut || {
            running.set(true);
            let (result, lane) =
                super::evidence::record_accept_with_lane(store, module, repo, Some(&k.tree))?;
            let value = json!({
                "exit_code": result.exit_code, "output": result.output,
                "timed_out": result.timed_out, "lane": lane
            });
            ran = Some(result);
            Ok(value)
        },
    )?;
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
    on_unit_add_for(store, &row.track, &UnitId::new(&row.id), &text)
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
    unit: &str,
    role: &str,
    attempt_id: &str,
    stage: &str,
    updated: &str,
) -> Res<AttemptOpen> {
    let claimed_ms = super::receipts::parse_timestamp(updated)
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(|| Failure::new("invalid_timestamp", "invalid claim timestamp"))?;
    Ok(AttemptOpen {
        unit: Some(unit.into()),
        attempt_id: attempt_id.into(),
        stage: stage.into(),
        role: if role.is_empty() { "unknown" } else { role }.into(),
        model: "unknown".into(),
        effort: "unknown".into(),
        reason: "unknown".into(),
        claimed_ms,
    })
}
pub(crate) fn finish_end(finished: &super::Finished) -> AttemptEnd {
    if matches!(finished.state.as_str(), "built" | "verified") {
        AttemptEnd::Completed
    } else {
        AttemptEnd::Failed
    }
}

#[cfg(test)]
mod review_fixes {
    use super::*;
    use crate::orch::{self, Begin};
    use std::{cell::{Cell, RefCell}, fs, path::PathBuf};

    thread_local! {
        static FAIL_OPEN: Cell<bool> = const { Cell::new(false) };
        static OPENED: RefCell<Vec<AttemptOpen>> = const { RefCell::new(Vec::new()) };
        static REVIEWED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    }

    pub(super) fn record_claim(attempt: &AttemptOpen) -> bool {
        OPENED.with_borrow_mut(|opened| opened.push(attempt.clone()));
        FAIL_OPEN.replace(false)
    }

    pub(super) fn review_rows(unit: &str) -> Option<Vec<Value>> {
        REVIEWED.with_borrow_mut(|reviewed| {
            reviewed.as_mut().map(|visited| {
                visited.push(unit.into());
                if unit == "b" { vec![json!("unit b failed lint")] } else { vec![] }
            })
        })
    }

    struct Fixture {
        _root: tempfile::TempDir,
        store: PathBuf,
        repo: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let store = root.path().join("orchestrate/review-fixes");
            let repo = root.path().join("repo");
            fs::create_dir_all(&store).unwrap();
            fs::create_dir(&repo).unwrap();
            for args in [
                &["init", "-q"][..],
                &["-c", "user.name=Test", "-c", "user.email=test@example.test", "commit", "--allow-empty", "-qm", "fixture"],
            ] {
                let output = crate::base::proc::cmd("git").args(args).current_dir(&repo).output().unwrap();
                assert!(output.status.success(), "{output:?}");
            }
            let mut units = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
            for (unit, track) in [("a", "m"), ("other", "n"), ("b", "m")] {
                let brief = store.join(format!("{unit}.brief"));
                fs::write(&brief, format!("GOAL test\nSCOPE {unit}.txt\nVERIFY echo ok\n")).unwrap();
                units.push_str(&format!("{unit}\t{track}\tpending\t\t\t\t{}\n", brief.display()));
            }
            fs::write(store.join("units.tsv"), units).unwrap();
            Self { _root: root, store, repo }
        }

        fn begin(&self) -> String {
            let Begin::Run { attempt_id, .. } =
                orch::begin_unit(&self.store, "a", "sol", &self.repo, false).unwrap()
            else {
                panic!("expected a runnable claim");
            };
            attempt_id
        }

        fn checkpoint(&self) -> PathBuf {
            self.store.join("checkpoints/a.json")
        }
    }

    #[test]
    fn release_and_abort_clear_unreadable_checkpoint() {
        for abort in [false, true] {
            let f = Fixture::new();
            let id = f.begin();
            fs::write(f.checkpoint(), b"{").unwrap();
            let released = if abort {
                orch::abort_unit(&f.store, "a", &id)
            } else {
                orch::release_claim(&f.store, "a", &id).is_ok()
            };
            assert!(released, "release/abort must clear a claim with an unreadable checkpoint (abort={abort})");
            assert!(orch::read_claims(&f.store).unwrap().is_empty());
            assert!(!f.checkpoint().exists());
            let next = f.begin();
            assert_ne!(next, id);
            orch::release_claim(&f.store, "a", &next).unwrap();
        }
    }

    #[test]
    fn hard_on_claim_error_rolls_back() {
        let f = Fixture::new();
        FAIL_OPEN.set(true);
        let outcome = orch::begin_unit(&f.store, "a", "sol", &f.repo, false);
        assert_eq!(outcome.err().map(|e| e.kind), Some("claim_hook_failed".into()));
        let opened = OPENED.take();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].unit.as_deref(), Some("a"));
        assert_eq!(opened[0].role, "sol");
        assert_eq!(opened[0].stage, "claimed");
        assert!(opened[0].claimed_ms > 0);
        assert!(orch::read_claims(&f.store).unwrap().is_empty(), "hard on_claim error must roll back the disk claim");
        assert!(!f.checkpoint().exists());
        let next = f.begin();
        assert_ne!(next, opened[0].attempt_id);
        orch::release_claim(&f.store, "a", &next).unwrap();
    }

    #[test]
    fn dead_claim_is_not_opened_twice() {
        let f = Fixture::new();
        let id = f.begin();
        lifecycle::suspend_claim(&f.store, "a", &id).unwrap();
        assert_eq!(f.begin(), id);
        let checkpoint: Value = serde_json::from_slice(&fs::read(f.checkpoint()).unwrap()).unwrap();
        let resumed_id = checkpoint["receipt_id"].as_str().expect("resumed accounting ID");
        assert_ne!(resumed_id, id, "each ownership period must have a distinct accounting ID");
        orch::release_claim(&f.store, "a", &id).unwrap();
        let opened = OPENED.take();
        let opened_ids: Vec<_> = opened.iter().map(|row| row.attempt_id.as_str()).collect();
        assert_eq!(opened_ids, [id.as_str(), resumed_id], "each accounting ID must open exactly once");
    }

    #[test]
    fn manual_accept_gates_each_module_unit() {
        let f = Fixture::new();
        fs::write(f.store.join("modules.md"), "## m\nPURPOSE test\nPATHS a.txt b.txt\nDEPENDS none\nCONTRACT test\nACCEPT test `echo ran-accept`\n").unwrap();
        REVIEWED.set(Some(Vec::new()));
        let args = ["accept", "m", "--repo", f.repo.to_str().unwrap()].map(str::to_owned);
        let out = orch::run_extra(&f.store, &args, false).unwrap();
        assert_eq!(REVIEWED.take().unwrap(), ["a", "b"], "manual ACCEPT must call before_review for each module unit");
        assert_eq!(out.exit_code, 1);
        assert!(out.stderr.contains("unit b failed lint"), "{}", out.stderr);
        assert!(!orch::accept_output_path(&f.store, "m").exists(), "a failed pre-review check must prevent ACCEPT from running");
    }
}
