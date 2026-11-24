use super::{
    base, failure, lock, lock_file, proc, read_state, remove_file, reserve_step, storage_context, write_state,
    Failure, Res, StepStatus,
};
use crate::{
    storage::{self, preflight::Kind, Class, Ledger},
    verify_harness::{self, DriverControl, DriverExit, Execution},
};
use serde_json::Value;
use std::{
    fs::TryLockError,
    path::Path,
    process::{Child, Command},
    time::{Duration, Instant},
};

mod recovery;
use recovery::Interrupted;

pub(super) const ID: &str = "verify-harness";
const TEMPLATE: &[u8] =
    include_bytes!("../../engine/pstack/skills/create-verification-skill/SKILL.md");

struct Verification<'a> {
    store: &'a Path,
    cleanup: Option<&'a Verification<'a>>,
}

impl Verification<'_> {
    fn state(&self) -> Res<StepStatus> {
        read_state(self.store, ID)?
            .ok_or_else(|| Failure::new("setup_state", "verification setup state is missing"))
    }

    fn active(&self) -> Res<StepStatus> {
        let state = self.state()?;
        match state.state.as_str() {
            "running" => Ok(state),
            "cancelled" if self.cleanup.is_none() => Ok(state),
            "cancelled" => Err(Failure::new(
                "setup_cancelled",
                "verification setup was cancelled",
            )),
            _ => Err(Failure::new(
                "setup_state",
                "verification setup is not active",
            )),
        }
    }

    fn finish(
        &self,
        mut state: StepStatus,
        outcome: &str,
        reason: Option<String>,
    ) -> Res<StepStatus> {
        state.state = outcome.into();
        state.pid = None;
        state.ended_at = Some(base::now_iso());
        state.reason = reason;
        write_state(self.store, &state)?;
        Ok(state)
    }
}

impl DriverControl for Verification<'_> {
    fn begin_replay(&self, repo: &Path, dir: &Path, feature: &str, cleanup: &[String]) -> Res<()> {
        let _lock = lock(self.store, ID)?;
        self.active()?;
        Interrupted::begin(self.store, repo, dir, feature, cleanup)
    }

    fn cleanup_control(&self) -> Option<&dyn DriverControl> {
        self.cleanup.map(|control| control as &dyn DriverControl)
    }

    fn cleanup_failed(&self) -> Res<()> {
        let _lock = lock(self.store, ID)?;
        self.active()?;
        Interrupted::mark_cleanup_failed(self.store)
    }

    fn spawn(&self, command: &mut Command) -> Res<std::io::Result<Child>> {
        let _lock = lock(self.store, ID)?;
        let mut state = self.active()?;
        let mut interrupted = Interrupted::read(self.store)?
            .ok_or_else(|| Failure::new("setup_state", "verification recovery record is missing"))?;
        let mut child = match proc::spawn_group(command) {
            Ok(child) => child,
            Err(err) => return Ok(Err(err)),
        };
        state.pid = Some(child.id());
        let recorded = interrupted
            .record_driver(self.store, &child)
            .and_then(|()| write_state(self.store, &state));
        if let Err(err) = recorded {
            if proc::terminate_tree(&mut child).is_ok() || child.kill().is_ok() {
                child.wait().map_err(failure)?;
            }
            return Err(err);
        }
        Ok(Ok(child))
    }

    fn poll(&self, child: &mut Child, expired: bool) -> Res<Option<DriverExit>> {
        let _lock = lock(self.store, ID)?;
        let mut state = self.active()?;
        if state.pid != Some(child.id()) {
            return Err(Failure::new(
                "setup_state",
                "verification driver PID has changed",
            ));
        }
        let exit = verify_harness::poll_child(child, expired)?;
        if exit.is_some() {
            if self.cleanup.is_none()
                && matches!(&exit, Some(DriverExit::Exited(status)) if status.success())
            {
                Interrupted::clear(self.store)?;
            }
            state.pid = None;
            write_state(self.store, &state)?;
        }
        Ok(exit)
    }

    fn publish(&self, proof: &Value, write: &mut dyn FnMut() -> Res<()>) -> Res<()> {
        let _lock = lock(self.store, ID)?;
        let state = self.active()?;
        let timed_out = proof["e04_proof"]["checks"]
            .as_array()
            .is_some_and(|checks| checks.iter().any(|check| check["reason"] == "timeout"));
        let (outcome, reason) = match proof["e04_proof"]["status"].as_str() {
            Some("PASS") => ("succeeded", None),
            Some("FAIL") if timed_out => ("timeout", Some("verification driver timed out")),
            Some("FAIL") => ("failed", Some("verification proof failed")),
            _ => ("skipped", Some("missing verification check")),
        };
        write()?;
        self.finish(state, outcome, reason.map(str::to_owned))?;
        Ok(())
    }
}

pub(super) fn start(
    store: &Path,
    repo: &Path,
    timeout_s: u64,
    clock: &dyn Fn() -> Instant,
    require_pass: bool,
) -> Res<StepStatus> {
    let run_lock = lock_file(store, "verify-harness-run")?;
    let cleanup = Verification {
        store,
        cleanup: None,
    };
    let control = Verification {
        store,
        cleanup: Some(&cleanup),
    };
    let (interrupted, _reservation) = {
        let _lock = lock(store, ID)?;
        match run_lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return active_run(control.state()?, require_pass),
            Err(TryLockError::Error(err)) => return Err(failure(err)),
        }
        let interrupted = Interrupted::read(store)?;
        if interrupted.as_ref().is_some_and(|run| run.repo != repo) {
            return Err(Failure::new(
                "setup_state",
                "interrupted verification belongs to another project",
            ));
        }
        let state = read_state(store, ID)?;
        recovery::check_unrecorded_pid(state.as_ref(), interrupted.as_ref())?;
        if let Some(run) = &interrupted {
            run.stop()?;
        }
        let mut state = StepStatus {
            id: ID.into(),
            state: "running".into(),
            pid: None,
            started_at: None,
            ended_at: None,
            exit_code: None,
            scratch: store.join("verify"),
            reason: None,
        };
        let (home, owner) = storage_context(store)?;
        let Some(reservation) = reserve_step(store, repo, &home, &owner, Kind::SetupStep, &mut state)? else {
            return if require_pass {
                Err(Failure::new("disk_space", state.reason.unwrap_or_default()))
            } else {
                Ok(state)
            };
        };
        state.started_at = Some(base::now_iso());
        write_state(store, &state)?;
        (interrupted.filter(Interrupted::started), reservation)
    };
    let result = (|| {
        let lease = |path: &Path| {
            let (home, owner) = storage_context(store)?;
            storage::ensure_dir(&home, path, Class::Evidence, &owner)?;
            Ledger::open(&home)?.lease(path)
        };
        let execution = Execution {
            timeout: Duration::from_secs(timeout_s),
            clock,
            lease: &lease,
            control: &control,
        };
        if let Some(mut run) = interrupted {
            if run.cleanup_failed {
                let argv = verify_harness::recovery_cleanup(repo, &run.dir)?;
                let _lock = lock(store, ID)?;
                cleanup.active()?;
                run.retry_cleanup(store, argv)?;
            }
            verify_harness::cleanup_interrupted(
                store,
                repo,
                &run.dir,
                &run.feature,
                &run.cleanup,
                &Execution {
                    control: &cleanup,
                    ..execution
                },
            )?;
        }
        verify_harness::setup_with_policy(store, repo, Some(TEMPLATE), require_pass, &execution)
    })();
    let _lock = lock(store, ID)?;
    let mut state = control.state()?;
    let mut recorded = None;
    if state.state != "cancelled" {
        match result {
            Ok(Some(proof)) => recorded = Some(proof),
            Ok(None) => {
                state = control.finish(
                    state,
                    "missing",
                    Some("no verification skill or end-to-end harness detected".into()),
                )?;
            }
            Err(err) => state = control.finish(state, "failed", Some(err.to_string()))?,
        }
    }
    if require_pass
        && (state.state != "succeeded"
            || !recorded
                .as_ref()
                .is_some_and(|row| row["e04_proof"]["status"] == "PASS")
            || verify_harness::proof(store)? != recorded)
    {
        let reason = state.reason.as_deref().unwrap_or("no retained PASS proof");
        return Err(Failure::new(
            "missing_check",
            format!("{ID} {}: {reason}", state.state),
        ));
    }
    Ok(state)
}

pub(super) fn stop_driver(store: &Path, state: &StepStatus) -> Res<()> {
    let interrupted = Interrupted::read(store)?;
    recovery::check_unrecorded_pid(Some(state), interrupted.as_ref())?;
    if let Some(run) = interrupted {
        run.stop()?;
    }
    Ok(())
}

fn active_run(state: StepStatus, require_pass: bool) -> Res<StepStatus> {
    if require_pass {
        return Err(Failure::new(
            "missing_check",
            "verify-harness setup is active",
        ));
    }
    Ok(state)
}
