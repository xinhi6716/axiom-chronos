#[path = "accept.rs"]
mod accept;
#[cfg(test)]
#[path = "busy_settle_tests.rs"]
mod busy_settle_tests;

use super::{
    cycle, io, now_ms, process,
    state::{self, Lease, Stage},
    UnitLint,
};
use crate::{
    base::{self, Failure, Res},
    codex::{self, AppServer, RunRequest},
    orch::{
        self,
        attempts::{AttemptEnd, AttemptOpen, Usage},
        hooks::Neighbours,
        lifecycle,
        worktrees::Writer,
        Begin,
    },
};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

struct Task {
    stop: AtomicBool,
    codex_running: AtomicBool,
}

struct Running(BTreeMap<String, Arc<Task>>);
impl Drop for Running {
    fn drop(&mut self) {
        for task in self.0.values() {
            task.stop.store(true, Ordering::Release);
        }
    }
}

enum Wake {
    Slot,
    Finished(String, Res<()>),
    Decision(Res<()>),
    Landed(Res<()>),
}

struct Resources {
    writers: Mutex<HashSet<PathBuf>>,
    idle: Mutex<(Vec<String>, Vec<Arc<AppServer>>)>,
    lint: UnitLint,
}

impl Resources {
    fn checkout(&self, home: &Path, command: &[String]) -> Arc<AppServer> {
        let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        if idle.0 != command {
            let previous = std::mem::replace(&mut *idle, (command.to_vec(), Vec::new()));
            drop(idle);
            drop(previous);
        } else if let Some(server) = idle.1.pop() {
            return server;
        }
        Arc::new(AppServer::new(command.to_vec()).with_slots_home(home.into()))
    }

    fn checkin(&self, command: &[String], server: Arc<AppServer>) {
        let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        if idle.0 == command {
            idle.1.push(server);
        }
    }
}

pub(super) fn run(store: &Path, repo: &Path, n: &dyn Neighbours, lint: UnitLint) -> Res<()> {
    if !store.is_dir() || !repo.is_dir() {
        return Err(Failure::new(
            "invalid_argument",
            "store and repo must be directories",
        ));
    }
    let owner = process::Owner::current()?;
    let _run = process::register(store, &owner)?;
    let (home, _) = orch::store::storage_context(store)?;
    let resources = Resources {
        writers: Mutex::default(),
        idle: Mutex::default(),
        lint,
    };
    super::planning::advance(store)?;
    let (tx, rx) = mpsc::channel();
    thread::scope(|scope| {
        let mut tasks = Running(BTreeMap::new());
        let mut renew = Instant::now();
        let mut prepared = BTreeMap::new();
        let mut event_cursor = 0;
        let mut reported_adjudications = HashSet::new();
        let mut decisions = super::decisions::Queue::default();
        let mut deciding = 0usize;
        let mut landing = false;
        let mut next_landing = Instant::now();
        let mut unsettled = Vec::new();
        loop {
            let refresh = Instant::now() >= renew;
            if refresh {
                renew = Instant::now() + Duration::from_secs(10);
            }
            unsettled.extend(state::maintain(store, &owner, refresh)?
                .into_iter().map(|(_, abandoned)| (abandoned.lease.attempt_id, abandoned.usage)));
            let mut still_open = Vec::new();
            for (attempt, usage) in std::mem::take(&mut unsettled) {
                match n.settle(store, &attempt, AttemptEnd::Crashed, &usage) {
                    Err(error) if super::settle_busy(store, &error) => still_open.push((attempt, usage)),
                    result => result?,
                }
            }
            unsettled = still_open;
            let actions = match n.tick(store) {
                Err(e) if e.kind == "watch_busy" => Vec::new(),
                Err(e) if super::settle_busy(store, &e) => Vec::new(),
                other => other?,
            };
            if let Some(alert) = actions.iter().find(|a| a["why"] == "security_403") {
                state::set_stopped(store, true)?;
                orch::events::append_event(store, "supervisor_alert", None, None, alert.clone())?;
                return Err(Failure::new(
                    "security_403",
                    "watch reported a security refusal",
                ));
            }
            let mut journal = state::load(store)?;
            if journal.held || journal.stopped {
                for task in tasks.0.values() {
                    task.stop.store(true, Ordering::Release);
                }
                if journal.stopped && tasks.0.is_empty() && deciding == 0 && unsettled.is_empty() {
                    return Ok(());
                }
            } else {
                if !landing && Instant::now() >= next_landing {
                    landing = true;
                    let tx = tx.clone();
                    scope.spawn(move || {
                        let _ = tx.send(Wake::Landed(n.land(store, repo)));
                    });
                }
                for event in orch::events::read_events(store, event_cursor)? {
                    if event.kind == "tool_gap" {
                        super::gaps::handle(store, &event)?;
                    }
                    event_cursor = event.seq;
                    decisions.observe(&event);
                }
                for (unit, entry) in &mut journal.entries {
                    if entry.stage == Stage::RecoverClaim
                        && entry.lease.owner == owner && !tasks.0.contains_key(unit)
                    {
                        match n.settle(store, &entry.lease.attempt_id, AttemptEnd::Crashed, &entry.usage) {
                            Err(error) if error.kind == "attempt_not_open" && !entry.receipt_open => (),
                            Err(error) if super::settle_busy(store, &error) => continue,
                            result => result?,
                        }
                        lifecycle::clear_unsubmitted_claim(store, unit, &entry.lease.attempt_id)?;
                        n.release_writer(store, repo, unit)?;
                        state::transition(store, unit, &entry.lease, Stage::RecoverClaim, Stage::Released, None)?;
                        entry.stage = Stage::Released;
                    }
                    if !entry.needs_adjudication() || tasks.0.contains_key(unit) {
                        continue;
                    }
                    if decisions.resolved_cut(unit, &entry.lease) {
                        if entry.stage == Stage::Interrupted && entry.writer.is_some() {
                            n.release_writer(store, repo, unit)?;
                        }
                        if state::release(store, unit, entry)? {
                            entry.stage = Stage::Released;
                        }
                    } else if reported_adjudications.insert(entry.lease.fence) {
                        super::decisions::request_adjudication(
                            store,
                            unit,
                            &entry.lease,
                            entry.message.as_deref(),
                        )?;
                    }
                }
                decisions.adjudications(store)?;
                if !decisions.is_empty() {
                    match super::decisions::limit() {
                        Ok(limit) => {
                            while deciding < limit {
                                let Some(ticket) = decisions.pop() else { break };
                                let (tx, home) = (tx.clone(), &home);
                                deciding += 1;
                                scope.spawn(move || {
                                    let result = super::decisions::dispatch(
                                        store, repo, home, limit, &ticket,
                                    );
                                    let _ = tx.send(Wake::Decision(result));
                                });
                            }
                        }
                        Err(error) => {
                            while let Some(ticket) = decisions.pop() {
                                ticket.blocked(store, &error)?;
                            }
                        }
                    }
                }
                for (unit, entry) in &journal.entries {
                    if !matches!(entry.stage, Stage::ReadyAccept | Stage::RecoverAccept)
                        || entry.lease.owner != owner
                        || tasks.0.contains_key(unit)
                    {
                        continue;
                    }
                    let writer = entry.writer.clone().ok_or_else(|| {
                        Failure::new("supervisor_state", "verified unit is missing its writer")
                    })?;
                    let entry = entry.clone();
                    let unit = unit.clone();
                    let tx = tx.clone();
                    tasks.0.insert(
                        unit.clone(),
                        Arc::new(Task {
                            stop: AtomicBool::new(false),
                            codex_running: AtomicBool::new(false),
                        }),
                    );
                    scope.spawn(move || {
                        let result = if entry.stage == Stage::RecoverAccept {
                            accept::recover(store, repo, n, &unit, &writer, &entry)
                        } else {
                            accept::accept_verified(store, repo, n, &unit, &entry.lease,
                                &writer, entry.receipt_open, &entry.usage)
                        };
                        let _ = tx.send(Wake::Finished(unit, result));
                    });
                }
                let cap = codex::slots::cap(&home)?.min(usize::MAX as u64) as usize;
                let used = tasks
                    .0
                    .values()
                    .filter(|task| task.codex_running.load(Ordering::Acquire))
                    .count();
                let free = cap.saturating_sub(used);
                {
                    let unavailable = journal
                        .entries
                        .values()
                        .filter(|entry| entry.stage != Stage::Released)
                        .count();
                    let units =
                        n.ready_units(store, free.saturating_add(unavailable).saturating_add(1))?;
                    prepared.retain(|unit, _| units.contains(unit));
                    let mut launched = 0;
                    for unit in units {
                        if tasks.0.contains_key(&unit) {
                            continue;
                        }
                        if let Some(entry) = journal.entries.get(&unit) {
                            if entry.stage != Stage::Released
                                && !state::release_ready(store, &unit, entry)?
                            {
                                continue;
                            }
                        }
                        if unit.is_empty()
                            || !unit.bytes().all(|c| {
                                c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.')
                            })
                            || matches!(unit.as_str(), "." | "..")
                        {
                            return Err(Failure::new(
                                "invalid_argument",
                                format!("invalid unit: {unit}"),
                            ));
                        }
                        if launched == free {
                            if !prepared.contains_key(&unit) {
                                let next = n.brief(store, &unit).ok();
                                prepared.insert(unit, next);
                            }
                            break;
                        }
                        let cached = prepared.remove(&unit).flatten();
                        let brief = n.brief(store, &unit).map(|brief| {
                            cached.filter(|cached| cached == &brief).unwrap_or(brief)
                        });
                        let Some(lease) = state::claim(store, &unit, &owner, now_ms(store)?)?
                        else {
                            continue;
                        };
                        let task = Arc::new(Task {
                            stop: AtomicBool::new(false),
                            codex_running: AtomicBool::new(true),
                        });
                        tasks.0.insert(unit.clone(), task.clone());
                        let tx = tx.clone();
                        let (home, resources) = (&home, &resources);
                        scope.spawn(move || {
                            let slot_activity = |running| {
                                let was_running = task.codex_running.swap(running, Ordering::AcqRel);
                                if !running && was_running {
                                    let _ = tx.send(Wake::Slot);
                                }
                            };
                            let result =
                                cycle::observed(store, &unit, Some(&lease.attempt_id), || {
                                    unit_cycle(
                                        store, repo, n, home, resources, &unit, brief, &lease,
                                        &task.stop, slot_activity,
                                    )
                                });
                            slot_activity(false);
                            let _ = tx.send(Wake::Finished(unit, result));
                        });
                        launched += 1;
                    }
                }
            }
            if let Ok(event) = rx.recv_timeout(Duration::from_millis(250)) {
                match event {
                    Wake::Slot => (),
                    Wake::Landed(result) => {
                        landing = false;
                        next_landing = Instant::now() + Duration::from_secs(1);
                        if let Err(error) = result {
                            process::log_failure(store, &error);
                        }
                    }
                    Wake::Decision(result) => {
                        deciding -= 1;
                        if let Err(error) = result.and_then(|()| super::planning::advance(store)) {
                            process::log_failure(store, &error);
                        }
                    }
                    Wake::Finished(unit, result) => {
                        tasks.0.remove(&unit);
                        if let Err(e) = result {
                            if e.kind != "conflict" {
                                return Err(e);
                            }
                        }
                    }
                }
            }
        }
    })
}

struct WriterSeat<'a> {
    paths: &'a Mutex<HashSet<PathBuf>>,
    path: PathBuf,
}
impl<'a> WriterSeat<'a> {
    fn new(paths: &'a Mutex<HashSet<PathBuf>>, path: &Path) -> Res<Self> {
        let path = path.canonicalize().map_err(io)?;
        if !paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.clone())
        {
            return Err(Failure::new(
                "writer_busy",
                "another unit owns this writer worktree",
            ));
        }
        Ok(Self { paths, path })
    }
}
impl Drop for WriterSeat<'_> {
    fn drop(&mut self) {
        self.paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.path);
    }
}

fn unit_cycle(
    store: &Path,
    repo: &Path,
    n: &dyn Neighbours,
    home: &Path,
    resources: &Resources,
    unit: &str,
    input: Res<String>,
    lease: &Lease,
    stop: &AtomicBool,
    slot_activity: impl Fn(bool),
) -> Res<()> {
    let mut stage = Stage::Claimed;
    let mut usage = Usage::default();
    let mut opened = false;
    let mut writer = None;
    let result = (|| {
        let input = input?;
        super::preflight(&[("brief", &input)])?;
        state::transition(store, unit, lease, stage, Stage::PrepareWriter, None)?;
        stage = Stage::PrepareWriter;
        let mut seat = None;
        let begin = lifecycle::begin_supervised(store, unit, "sol", &lease.attempt_id, || {
            let w = n.writer_for(store, repo, unit)?;
            writer = Some(w.clone());
            seat = Some(WriterSeat::new(&resources.writers, &w.path)?);
            n.check_brief(store, &w.module, &input)?;
            state::writer_ready(store, unit, lease, w.clone())?;
            stage = Stage::Worker;
            Ok(w.path)
        })?;
        let w = writer
            .as_ref()
            .ok_or_else(|| Failure::new("supervisor_state", "supervised claim has no writer"))?;
        let mut step = |to| -> Res<()> {
            state::transition(store, unit, lease, stage, to, None)?;
            stage = to;
            Ok(())
        };
        {
            let report = worker(
                store,
                unit,
                home,
                resources,
                w,
                begin,
                lease,
                &input,
                stop,
                &mut |model, effort, reason| {
                    n.open(
                        store,
                        &AttemptOpen {
                            unit: Some(unit.into()),
                            attempt_id: lease.attempt_id.clone(),
                            stage: "codex".into(),
                            role: "engineer".into(),
                            model,
                            effort,
                            reason,
                            claimed_ms: lease.expires_ms.saturating_sub(super::LEASE_MS),
                        },
                    )?;
                    opened = true;
                    state::checkpoint(store, unit, lease, Stage::Worker, |entry| {
                        entry.receipt_open = true
                    })?;
                    Ok(())
                },
                &mut usage,
                &slot_activity,
                &mut || step(Stage::Verify),
            )?;
            slot_activity(false);
            state::checkpoint(store, unit, lease, Stage::Verify, |entry| {
                entry.usage = usage.clone()
            })?;
            step(Stage::ReadyAccept)?;
            Ok(report)
        }
    })();
    slot_activity(false);
    if result.is_ok() {
        return accept::accept_verified(
            store,
            repo,
            n,
            unit,
            lease,
            writer.as_ref().unwrap(),
            opened,
            &usage,
        );
    }
    settle(
        store,
        repo,
        n,
        unit,
        lease,
        stage,
        opened,
        &usage,
        writer.is_some(),
        result.map(|_| ()),
    )
}

fn settle(
    store: &Path,
    repo: &Path,
    n: &dyn Neighbours,
    unit: &str,
    lease: &Lease,
    stage: Stage,
    opened: bool,
    usage: &Usage,
    writer: bool,
    result: Res<()>,
) -> Res<()> {
    let security = result
        .as_ref()
        .err()
        .filter(|e| {
            e.kind == "security_403"
                || (e.kind == "codex_rpc"
                    && (e.message.split(": ").nth(1) == Some("403")
                        || e.message.contains("403 Forbidden")))
        })
        .map(|e| Failure::new("security_403", e.message.clone()));
    let (target, end) = match &result {
        Ok(()) => (Stage::Done, AttemptEnd::Completed),
        Err(e) if e.kind == "worker_bootstrap_exited" => {
            (Stage::WaitingExpiry, AttemptEnd::Crashed)
        }
        Err(e) if e.kind == "writer_busy" => (Stage::Released, AttemptEnd::Interrupted),
        Err(e) if e.kind == "interrupted" && stage == Stage::Claimed => {
            (Stage::Held, AttemptEnd::Interrupted)
        }
        Err(e) if e.kind == "interrupted" => {
            (Stage::Interrupted, AttemptEnd::Interrupted)
        }
        Err(e) if e.kind == "timeout" => (Stage::Interrupted, AttemptEnd::Timeout),
        Err(_) => (Stage::Failed, AttemptEnd::Failed),
    };
    let retryable = security.is_none()
        && result.as_ref().is_err_and(|e| {
            (matches!(stage, Stage::Worker | Stage::Verify)
                && matches!(e.kind.as_str(), "codex_rpc" | "transport" | "codex_exited"))
                || (stage == Stage::Verify && e.kind == "verify_failed")
        });
    let message = result.as_ref().err().map(|e| {
        if target == Stage::Failed && !retryable {
            e.to_string()
        } else {
            e.message.clone()
        }
    });
    state::transition(store, unit, lease, stage, Stage::Settling, message.clone())?;
    if let Some(error) = &security {
        state::set_stopped(store, true)?;
        orch::events::append_event(store, "supervisor_alert", None, Some(unit), error.to_json())?;
    }
    if opened {
        super::settle_until_free(store, n, &lease.attempt_id, end, usage)?;
    }
    if writer
        && matches!(
            target,
            Stage::Done | Stage::Failed | Stage::Released | Stage::WaitingExpiry
        )
    {
        n.release_writer(store, repo, unit)?;
    }
    if target == Stage::Failed {
        state::record_failure(store, unit, lease, retryable)?;
    }
    if target == Stage::Interrupted || (target == Stage::Failed && !retryable && security.is_none()) {
        super::decisions::request_adjudication(store, unit, lease, message.as_deref())?;
    }
    if target != Stage::Failed {
        state::transition(store, unit, lease, Stage::Settling, target, message)?;
    }
    security.map_or(Ok(()), Err)
}

fn worker(
    store: &Path,
    unit: &str,
    home: &Path,
    resources: &Resources,
    writer: &Writer,
    begin: Option<Begin>,
    lease: &Lease,
    input: &str,
    stop: &AtomicBool,
    open: &mut dyn FnMut(String, String, String) -> Res<()>,
    usage: &mut Usage,
    slot_activity: &dyn Fn(bool),
    verifying: &mut dyn FnMut() -> Res<()>,
) -> Res<Value> {
    let role = "sol";
    let repo = &writer.path;
    let Some(Begin::Run {
        brief,
        attempt_id: attempt,
        ..
    }) = begin
    else {
        verifying()?;
        return Ok(json!({"status":"resumed"}));
    };
    struct Release<'a>(&'a Path, &'a str, &'a str, bool);
    impl Drop for Release<'_> {
        fn drop(&mut self) {
            if self.3 {
                let _ = orch::abort_unit(self.0, self.1, self.2);
            }
        }
    }
    let mut release = Release(store, unit, &attempt, true);
    state::checkpoint(store, unit, lease, Stage::Worker, |entry| entry.turn_started = Some(false))?;
    let mut before_turn = || state::checkpoint(store, unit, lease, Stage::Worker,
        |entry| entry.turn_started = Some(true));
    let command = cycle::worker_command(home)?;
    let server = resources.checkout(home, &command);
    let returned = Cell::new(false);
    let activity = |running: bool| {
        if !running && !returned.replace(true) {
            resources.checkin(&command, server.clone());
        }
        slot_activity(running);
    };
    let protected = AppServer::in_home(command.clone(), home.to_owned());
    let routing = orch::brief_gate::for_attempt(
        &server,
        store,
        unit,
        &attempt,
        role,
        &brief,
        None,
        || (cycle::services()?.model_settings_version)(home, store),
    )
    .map_err(|e| {
        if e.kind == "codex_exited"
            || (!server.alive()
                && e.message
                    .contains("handshake: codex app-server exited during initialize"))
        {
            Failure::new("worker_bootstrap_exited", e.message)
        } else {
            e
        }
    })?;
    lifecycle::checkpoint_routing(store, unit, &routing)?;
    let effort = routing.effort.map(|v| format!("{v:?}").to_lowercase());
    open(
        routing.model.clone(),
        effort.clone().unwrap_or_else(|| "unknown".into()),
        routing.reason.clone(),
    )?;
    let mut req = RunRequest {
        brief: input.into(),
        cwd: repo.to_string_lossy().into_owned(),
        model: routing.model,
        sandbox: "workspace-write".into(),
        effort,
        output_schema: None,
        developer_instructions: None,
        timeout_s: 1800,
        lean: true,
        keep_plugins: vec![],
        web_search: false,
    };
    let price = cycle::services()?.worker_price;
    cycle::add_skills(&mut req, &brief, role, true)?;
    cycle::request_preflight(&req)?;
    let scratch = orch::scratch_dir(store, &[unit, &attempt]);
    let mut roots = vec![scratch.clone()];
    let mut env = base::proc::scratch_env(&scratch).map_err(io)?;
    let lane = orch::unit_lane(store, unit, repo)?;
    if let Some(lane) = &lane {
        env.extend(lane.env());
        roots.push(lane.dir.clone());
    }
    let implementation = cycle::tests_first(store, unit, &attempt, repo, &mut req, |req| {
        let report =
            cycle::run_worker_turns(&server, req, store, Some(stop), &env, &roots, lane.as_ref(), &mut |report| {
                if report.is_none() {
                    before_turn()?;
                }
                Ok(None)
            })?;
        *usage = meter(&req.model, &report, price);
        Ok(report)
    })
    .and_then(|()| {
        *usage = Usage::default();
        cycle::implementation_with_lint(&server, &req, store, Some(stop), &env, &roots, lane.as_ref(),
            &mut before_turn, &mut || (resources.lint)(store, unit, repo), &mut |_| {}, Some(&activity))
    });
    if let Err(error) = &implementation {
        if error.kind == "interrupted"
            || (error.kind == codex::version::PROTOCOL_MISMATCH
                && (error.message.contains("Raw error: turn/start: missing turn id")
                    || error.message.contains("Raw error: turn/start: missing result")))
        {
            release.3 = false;
            let mut reason = error.message.clone();
            if let Err(e) = lifecycle::suspend_claim(store, unit, &attempt) {
                reason.push_str(&format!("; could not suspend claim: {e}"));
            }
            return Err(Failure::new("interrupted", reason));
        }
    }
    let mut report = implementation?;
    if report["status"] == "completed" {
        activity(false);
    }
    report["usage"] = cycle::worker_usage(store, unit, &attempt, &report)?;
    *usage = meter(&req.model, &report, price);
    if report["error"]["kind"] == "codex_exited" {
        lifecycle::suspend_claim(store, unit, &attempt)?;
        release.3 = false;
        return Err(Failure::new(
            "interrupted",
            "Codex exited during a submitted turn; outcome requires adjudication",
        ));
    }
    if report["status"] == "interrupted" || stop.load(Ordering::Acquire) {
        lifecycle::suspend_claim(store, unit, &attempt)?;
        release.3 = false;
        return Err(Failure::new("interrupted", "Codex worker was interrupted"));
    }
    let failure = (!report["error"].is_null() || report["status"] != "completed")
        .then(|| cycle::reported_worker_failure(&report));
    if let Some(error) = failure
        .as_ref()
        .filter(|error| matches!(error.kind.as_str(), "security_403" | "transport"))
    {
        return Err(error.clone());
    }
    lifecycle::checkpoint_worker(store, unit, &attempt, Some(&report))?;
    verifying()?;
    let finished = cycle::finish(store, unit, &attempt, repo, role, &req.model, &report)?;
    if let Some(error) = failure {
        return Err(error);
    }
    if !finished.outside_scope.is_empty() {
        return Err(Failure::new(
            "outside_scope",
            format!("changes outside {unit}'s scope: {}", finished.outside_scope.join(", ")),
        ));
    }
    let verify_exit = finished.verify_exit.ok_or_else(|| {
        Failure::new("verify_not_run", format!("VERIFY produced no exit result for {unit}"))
    })?;
    if verify_exit != 0 {
        return Err(Failure::new(
            "verify_failed",
            format!("VERIFY did not pass for {unit}"),
        ));
    }
    cycle::final_matrix(store, unit, repo, &attempt)?;
    cycle::run_selfcheck(&protected, home, store, unit, &attempt, repo)?;
    lifecycle::release_claim(store, unit, &attempt)?;
    release.3 = false;
    Ok(report)
}

fn meter(model: &str, report: &Value, price: fn(&str, u64, u64, u64) -> Option<f64>) -> Usage {
    let read = |key: &str| report["usage"][key].as_u64();
    let input = read("inputTokens");
    let cached_input = read("cachedInputTokens");
    let output = read("outputTokens");
    let usd = input
        .zip(cached_input)
        .zip(output)
        .and_then(|((input, cached_input), output)| price(model, input, cached_input, output));
    Usage {
        input_cached: cached_input,
        input_uncached: input
            .zip(cached_input)
            .and_then(|(input, cached)| input.checked_sub(cached)),
        output,
        usd,
        price_version: None,
    }
}
