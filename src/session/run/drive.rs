use super::*;

fn wait_until(config: &Config, at: i64, stop: &AtomicBool, disk_stop: &AtomicBool) -> bool {
    loop {
        if stop.load(Ordering::SeqCst) || disk_stop.load(Ordering::SeqCst) {
            return false;
        }
        let remaining = at - (config.clock.now)();
        if remaining <= 0 {
            return true;
        }
        (config.clock.sleep)(Duration::from_secs(remaining.min(1) as u64));
    }
}

/// Runs the session to its end: renders to `out`, hands every parsed event to `observe`,
/// keeps an active goal going, and kills the process tree once `stop` is set. When claude
/// reports a usage limit with a reset time, waits for it (interruptible through `stop`),
/// resumes the same session into the same writer, and tells `observe` with a
/// `{"type":"chronos","subtype":"limit_wait","session":..,"until":..}` event.
pub fn drive(
    spawned: Spawned,
    config: &Config,
    out: &mut dyn Write,
    stop: &AtomicBool,
    observe: &mut dyn FnMut(&Value),
) -> Res<i32> {
    std::thread::scope(|scope| {
        let session = Arc::clone(&spawned.session);
        let paused = Arc::new(Mutex::new(None::<(String, String)>));
        let disk_error = Arc::new(Mutex::new(None::<Failure>));
        let disk_stop = Arc::new(AtomicBool::new(false));
        let heartbeat = Heartbeats::start(
            scope,
            config,
            spawned.project.clone(),
            Arc::clone(&session),
            Arc::clone(&paused),
            Arc::clone(&disk_error),
            Arc::clone(&disk_stop),
        );
        let mut result = drive_inner(
            spawned,
            config,
            out,
            stop,
            observe,
            &session,
            &paused,
            &disk_error,
            &disk_stop,
        );
        drop(heartbeat);
        if disk_stop.load(Ordering::SeqCst) && !matches!(result, Ok(75) | Err(_)) {
            result = disk_outcome(out, observe, &paused, &disk_error);
        }
        if let Some(store) = session_store(&config.home, &session) {
            close_session(&store);
        }
        result
    })
}

fn close_session(store: &Path) {
    let _ = orch::events::close_open_activities(store, None, "exit");
    let _ = setup::cancel_all(store, "session_end");
}

pub(super) fn task_store(home: &Path, session: &str) -> Res<Option<PathBuf>> {
    goal::load(home, session)?
        .filter(|g| g.project.is_some() && g.wish_id.is_some())
        .map(|g| orch::store_for_goal(home, &g))
        .transpose()
}

pub(super) fn task_switch(
    home: &Path,
    session: &Mutex<Option<String>>,
    store: &Path,
) -> Res<Option<(String, goal::Goal)>> {
    let id = session.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(id) = id else { return Ok(None) };
    Ok(goal::committed_switch(home, &id, store)?.map(|g| (id, g)))
}

pub(super) fn session_store(home: &Path, session: &Mutex<Option<String>>) -> Option<PathBuf> {
    let id = session.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    let goal = goal::load(home, &id).ok()??;
    let store = orch::store_for_goal(home, &goal).ok()?;
    store.is_dir().then_some(store)
}

// Checks both volumes, cleans once, then records the pause before returning its line.
// The wait path only stops registered managed writers; a heartbeat also stops the goal batch.
pub(in crate::session) fn pause_for_low_disk(
    home: &Path,
    project: &Path,
    session: &str,
    now_ms: i64,
    kill_batch: bool,
) -> Res<Option<String>> {
    let policy = Policy::load(home)?;
    let probe = preflight::os_probe();
    let check = |path: &Path| preflight::low_disk(home, &*probe, &policy, path);
    let project_low = check(project)?;
    let home_low = check(home)?;
    if project_low.is_none() && home_low.is_none() {
        return Ok(None);
    }
    let outcome = retention::pressure_cleanup(home, &policy, now_ms, &crate::engine::build_id())?;
    let Some(low) = check(project)?.or(check(home)?) else {
        return Ok(None);
    };
    let batch = if kill_batch {
        goal::load(home, session)?.and_then(|g| g.batch)
    } else {
        None
    };
    crate::session::launch::stop_managed(home, session)?;
    if let Some(batch) = batch {
        let _ = base::proc::kill_pid_tree(batch.pid);
    }
    let line = low.owner_line();
    if let Some(goal) = goal::disk_pause(home, session, &line)? {
        if let Ok(store) = orch::store_for_goal(home, &goal) {
            if store.is_dir() {
                preflight::notify_paused(
                    &store,
                    preflight::EVENT_DISK_PAUSE,
                    &low,
                    json!({"freed_bytes": outcome.freed_bytes, "records": outcome.records.len()}),
                )?;
            }
        }
    }
    Ok(Some(line))
}

struct Heartbeats<'scope> {
    stop: mpsc::Sender<()>,
    thread: Option<std::thread::ScopedJoinHandle<'scope, ()>>,
}
impl<'scope> Heartbeats<'scope> {
    fn start(
        scope: &'scope std::thread::Scope<'scope, '_>,
        config: &'scope Config,
        project: PathBuf,
        session: Arc<Mutex<Option<String>>>,
        paused: Arc<Mutex<Option<(String, String)>>>,
        disk_error: Arc<Mutex<Option<Failure>>>,
        disk_stop: Arc<AtomicBool>,
    ) -> Self {
        let home = config.home.clone();
        let interval = std::env::var("AXIOM_HEARTBEAT_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(30_000)
            .max(100);
        let (stop, rx) = mpsc::channel();
        let thread = scope.spawn(move || {
            let mut last_announce: Option<std::time::Instant> = None;
            while matches!(
                rx.recv_timeout(Duration::from_millis(interval)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                let now = (config.clock.now)().saturating_mul(1000);
                if last_announce.is_none_or(|last| last.elapsed() >= Duration::from_secs(600)) {
                    let _ = storage::worktree::announce_merged(&home, now);
                    last_announce = Some(std::time::Instant::now());
                }
                if let Some(store) = session_store(&home, &session) {
                    let _ = orch::events::heartbeat(&store);
                }
                let id = session.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(id) = id {
                    let current = goal::load(&home, &id);
                    let disk = current.and_then(|goal| {
                        let cwd = goal.as_ref().and_then(|g| g.cwd.as_deref()).map(Path::new);
                        pause_for_low_disk(&home, cwd.unwrap_or(&project), &id, now, true)
                    });
                    match disk {
                        Ok(None) => {}
                        Ok(Some(line)) => {
                            *paused.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, line));
                            disk_stop.store(true, Ordering::SeqCst);
                            break;
                        }
                        Err(error) => {
                            *disk_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
                            disk_stop.store(true, Ordering::SeqCst);
                            break;
                        }
                    }
                }
            }
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}
impl Drop for Heartbeats<'_> {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn drive_inner(
    spawned: Spawned,
    config: &Config,
    out: &mut dyn Write,
    stop: &AtomicBool,
    observe: &mut dyn FnMut(&Value),
    shared_session: &Arc<Mutex<Option<String>>>,
    paused: &Mutex<Option<(String, String)>>,
    disk_error: &Mutex<Option<Failure>>,
    disk_stop: &AtomicBool,
) -> Res<i32> {
    let writer = Arc::clone(&spawned.writer);
    let (skill, max_turns) = (spawned.skill.clone(), spawned.max_turns);
    let codex_max_parallel = spawned.codex_max_parallel;
    let mut spawned = spawned;
    loop {
        let project = spawned.project.clone();
        let outcome = drive_once(
            spawned,
            config,
            out,
            stop,
            observe,
            max_turns,
            shared_session,
            paused,
            disk_error,
            disk_stop,
        )?;
        if let Some((id, goal)) = outcome.task {
            if disk_stop.load(Ordering::SeqCst) {
                return disk_outcome(out, observe, paused, disk_error);
            }
            if stop.load(Ordering::SeqCst) {
                return Ok(130);
            }
            let cwd = goal.cwd.as_deref().map(Path::new).ok_or_else(|| {
                Failure::new("invalid_argument", "new_task has no project directory")
            })?;
            let launch = Launch {
                codex_max_parallel: Some(codex_max_parallel),
                ..Launch::default()
            };
            let prompt = format!("/chronos:wish {}", goal.wish);
            let next = spawn_internal(config, &skill, &prompt, cwd, max_turns, Some(&id), &launch, true)?;
            spawned = rebind_writer(next, shared_session, &writer);
            continue;
        }
        if let Some(request) = outcome.switch {
            if stop.load(Ordering::SeqCst) || disk_stop.load(Ordering::SeqCst) { return Ok(130); }
            let launch = Launch { model: Some(request.want), codex_max_parallel: Some(codex_max_parallel), ..Launch::default() };
            let mut next = match spawn_internal(config, &skill, &request.prompt, &project, max_turns, Some(&request.session), &launch, false) {
                Ok(next) => next,
                Err(error) => { stage::log_turn(&config.home, &request.session, &request.failed)?; return Err(error); }
            };
            next.pending_switch = Some(request.failed);
            spawned = rebind_writer(next, shared_session, &writer);
            continue;
        }
        let Some((session, reset)) = outcome.limit else {
            return Ok(outcome.code);
        };
        let now = (config.clock.now)();
        let at = reset.max(now) + LIMIT_MARGIN_SECS;
        let wait = at - now;
        let _ = writeln!(
            out,
            "usage limit: continuing at {} (in {}h{:02}m); Ctrl-C to stop",
            clock_time(at, local_offset_secs(at)),
            wait / 3600,
            wait / 60 % 60
        );
        let _ = out.flush();
        observe(&json!({"type":"chronos","subtype":"limit_wait","session":session,"until":at}));
        if !wait_until(config, at, stop, disk_stop) {
            if disk_stop.load(Ordering::SeqCst) {
                return disk_outcome(out, observe, paused, disk_error);
            }
            let _ = writeln!(out, "interrupted; resume: axiom wish --resume {session}");
            let _ = out.flush();
            return Ok(130);
        }
        let prompt = continue_prompt(config, &session)?;
        let launch = Launch {
            codex_max_parallel: Some(codex_max_parallel),
            ..Launch::default()
        };
        let next = spawn_internal(
            config,
            &skill,
            &prompt,
            &project,
            max_turns,
            Some(&session),
            &launch,
            false,
        )?;
        spawned = rebind_writer(next, shared_session, &writer);
    }
}

fn rebind_writer(
    mut next: Spawned,
    session: &Arc<Mutex<Option<String>>>,
    writer: &Writer,
) -> Spawned {
    next.session = Arc::clone(session);
    let mut stdin = next.writer.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(stdin) = &mut stdin {
        stdin.session = Arc::clone(session);
    }
    *writer.lock().unwrap_or_else(|e| e.into_inner()) = stdin;
    next.writer = Arc::clone(writer);
    next
}
fn disk_outcome(
    out: &mut dyn Write,
    observe: &mut dyn FnMut(&Value),
    paused: &Mutex<Option<(String, String)>>,
    error: &Mutex<Option<Failure>>,
) -> Res<i32> {
    if let Some(error) = error.lock().unwrap_or_else(|e| e.into_inner()).take() {
        return Err(error);
    }
    if let Some((id, line)) = paused.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
        observe(&json!({"type":"chronos", "subtype":"disk_pause", "session":id, "line":line}));
    }
    Ok(75)
}
struct Outcome {
    code: i32,
    limit: Option<(String, i64)>,
    switch: Option<ModelSwitch>,
    task: Option<(String, goal::Goal)>,
}
fn drive_once(
    spawned: Spawned,
    config: &Config,
    out: &mut dyn Write,
    stop: &AtomicBool,
    observe: &mut dyn FnMut(&Value),
    max_turns: Option<u32>,
    shared_session: &Mutex<Option<String>>,
    paused: &Mutex<Option<(String, String)>>,
    disk_error: &Mutex<Option<Failure>>,
    disk_stop: &AtomicBool,
) -> Res<Outcome> {
    let Spawned {
        mut child,
        tree,
        writer,
        lines: rx,
        mut log,
        log_path,
        provenance,
        advanced_research,
        mut live_model,
        resumed,
        mut pending_switch,
        start_need,
        mut wish_store,
        pending_turns,
        ..
    } = spawned;
    let mut switch = None;
    let mut task = None;
    let mut via = if resumed { stage::Via::Resume } else { stage::Via::Initial };
    let mut initialized = false;
    let mut renderer = Renderer::new();
    let mut background = crate::session::background::BackgroundTasks::default();
    let mut session = None::<String>;
    let mut final_result = false;
    let mut max_turns_cut_off = false;
    let mut goal_error = None;
    let mut cause = None;
    let mut reset = None;
    let mut last_refusal = None::<String>;
    let mut turn_denial = None;
    let mut idle_denial = None;
    let mut need_recorded = start_need.is_none();
    let mut previous_cost = 0.0;
    let mut model = String::from("unknown");
    let idle_limit = goal::progress::idle_limit();
    let result: Res<i32> = loop {
        if !need_recorded {
            let id = shared_session.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(id) = id {
                match goal::record_need(&config.home, &id, start_need.unwrap()) {
                    Ok(goal) => need_recorded = goal.is_some(),
                    Err(e) if e.kind == "invalid_json" => need_recorded = true,
                    Err(e) => return Err(e),
                }
            }
        }
        if disk_stop.load(Ordering::SeqCst) {
            tree.kill(&mut child);
            break disk_outcome(out, observe, paused, disk_error);
        }
        if stop.load(Ordering::SeqCst) {
            tree.kill(&mut child);
            cause = Some("interrupted by the user".to_string());
            break Ok(130);
        }
        let received = rx.recv_timeout(Duration::from_millis(50));
        if let Some(store) = &wish_store {
            match task_switch(&config.home, shared_session, store) {
                Ok(None) => {}
                Err(e) => {
                    tree.kill(&mut child);
                    break Err(e);
                }
                Ok(Some(next)) => {
                    writer.lock().unwrap_or_else(|e| e.into_inner()).take();
                    tree.kill(&mut child);
                    close_session(store);
                    for bytes in received.into_iter().chain(rx) {
                        log.write_all(&bytes).map_err(failure)?;
                        if let Ok(event) = serde_json::from_slice::<Value>(&bytes) {
                            if event["type"] == "result" {
                                super::output::settle_result(
                                    Some(store), &event, &model, &mut previous_cost, &pending_turns,
                                )?;
                            }
                        }
                    }
                    if pending_turns.load(Ordering::Relaxed) > 0 {
                        super::output::record_spend(store, &Value::Null, &model, previous_cost)?;
                    }
                    task = Some(next);
                    break Ok(0);
                }
            }
        }
        match received {
            Ok(bytes) => {
                if let Err(e) = log.write_all(&bytes) {
                    tree.kill(&mut child);
                    break Err(failure(e));
                }
                let Ok(event) = serde_json::from_slice::<Value>(&bytes) else {
                    continue;
                };
                background.observe(&event);
                if event["type"] == "system" && event["subtype"] == "init" {
                    if let Some(name) = event["model"].as_str() {
                        model = name.to_owned();
                    }
                    session = event["session_id"].as_str().map(str::to_owned);
                    if session.is_some() {
                        *shared_session.lock().unwrap_or_else(|e| e.into_inner()) = session.clone();
                    }
                    if !initialized {
                        if let Some(id) = session.as_deref() {
                            if wish_store.is_none() {
                                wish_store = match task_store(&config.home, id) {
                                    Ok(store) => store,
                                    Err(e) => {
                                        tree.kill(&mut child);
                                        goal_error = Some(e);
                                        break Ok(1);
                                    }
                                };
                                if let Some(stdin) = writer.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                                    stdin.wish_store.clone_from(&wish_store);
                                }
                            }
                            let control_error = pending_switch.take().and_then(|r| r.control_error);
                            record_turn(config, id, if resumed { stage::current(&config.home, id) } else { stage::Stage::Planning }, &live_model, &via, control_error)?;
                            initialized = true;
                        }
                    }
                    if let (true, Some(id)) = (advanced_research, session.as_deref()) {
                        council::remember_switch(&config.home, id);
                    }
                }
                if event["type"] != "result" {
                    if let Err(e) = super::output::render(&mut renderer, &event, out, &config.home, shared_session) {
                        tree.kill(&mut child);
                        break Err(e);
                    }
                    observe(&event);
                }
                if let Some(denial) = crate::session::render::permission_denial(&event) {
                    if event["type"] != "result" || turn_denial.is_none() {
                        turn_denial = Some(denial);
                    }
                }
                if event["parent_tool_use_id"].is_null() {
                    if let Some(blocks) = event["message"]["content"].as_array() {
                        for block in blocks {
                            if block["type"] == "tool_result" && block["is_error"] == true {
                                let text =
                                    block["content"].as_str().map(str::to_owned).or_else(|| {
                                        block["content"].as_array().map(|blocks| {
                                            blocks
                                                .iter()
                                                .filter_map(|b| b["text"].as_str())
                                                .collect::<Vec<_>>()
                                                .join("\n")
                                        })
                                    });
                                if let Some(text) = text.filter(|s| !s.trim().is_empty()) {
                                    last_refusal = Some(text.chars().take(300).collect());
                                }
                            }
                        }
                    }
                }
                if event["type"] != "result" {
                    continue;
                }
                {
                    let _guard = writer.lock().unwrap_or_else(|e| e.into_inner());
                    let store = wish_store.clone().filter(|store| store.is_dir())
                        .or_else(|| session_store(&config.home, shared_session));
                    if let Err(e) = super::output::settle_result(
                        store.as_deref(), &event, &model, &mut previous_cost, &pending_turns,
                    ) {
                        tree.kill(&mut child);
                        break Err(e);
                    }
                }
                if let Err(e) = super::output::render(&mut renderer, &event, out, &config.home, shared_session) {
                    tree.kill(&mut child);
                    break Err(e);
                }
                observe(&event);
                // Account for usage above and let the provider deliver the child completion.
                // Session heartbeats alone do not make an otherwise idle goal busy.
                if event["is_error"] != true && event["subtype"] != "error_max_turns" && background.busy() {
                    if let Some(store) = session_store(&config.home, shared_session) {
                        if let Err(e) = budgets::check(&store, Role::Core, "session") {
                            if e.kind == "budget_exceeded" {
                                let _ = writeln!(out, "{e}");
                                writer.lock().unwrap_or_else(|e| e.into_inner()).take();
                                final_result = true;
                            } else {
                                tree.kill(&mut child);
                                break Err(e);
                            }
                        }
                    }
                    continue;
                }
                if max_turns_cut_off {
                    continue;
                }
                if event["subtype"] == "error_max_turns" {
                    let turns = max_turns
                        .or_else(|| {
                            event["num_turns"]
                                .as_u64()
                                .and_then(|n| u32::try_from(n).ok())
                        })
                        .unwrap_or(0);
                    if let Some(id) = session.as_deref() {
                        if let Err(e) = goal::cut_off(&config.home, id, turns) {
                            goal_error = Some(e);
                        }
                        observe(
                            &json!({"type":"chronos","subtype":"max_turns","session":id,"turn_limit":turns}),
                        );
                        let _ = writeln!(
                            out,
                            "wish cut off at {turns} turns; resume: axiom wish --resume {id}"
                        );
                    }
                    max_turns_cut_off = true;
                    final_result = true;
                } else if event["is_error"].as_bool().unwrap_or(false) {
                    let message = event["result"].as_str().unwrap_or("");
                    let now = (config.clock.now)();
                    reset = limit_reset(message, now, local_offset_secs(now));
                    cause = Some(format!(
                        "claude reported an error: {}",
                        message.chars().take(200).collect::<String>()
                    ));
                    final_result = true;
                } else if let Some(id) = session.as_deref() {
                    match goal::load(&config.home, id) {
                        Ok(Some(g)) if g.status == "active" => {
                            let reason = hook::stop_reason_in(&config.home, id, &g);
                            let idle = match goal::progress::idle_continues(&config.home, id, background.take_progress()) {
                                Ok(idle) => idle,
                                Err(e) => {
                                    tree.kill(&mut child);
                                    cause = Some(format!("could not track goal progress: {e}"));
                                    break Err(e);
                                }
                            };
                            if idle == 0 || turn_denial.is_some() {
                                idle_denial = turn_denial.take();
                            }
                            if idle >= idle_limit {
                                let quote: String = last_refusal
                                    .as_deref()
                                    .unwrap_or(&reason)
                                    .chars()
                                    .take(300)
                                    .collect();
                                let note = format!("core made no progress for {idle} continues; last refusal or stop reason: \"{quote}\"");
                                let blocked = match &idle_denial {
                                    Some(denial) => goal::interrupt_permission(&config.home, id, &format!("permission denied after {idle} idle continues: {denial}")),
                                    None => goal::interrupt(&config.home, id, &note),
                                };
                                match blocked {
                                    Ok(Some(blocked)) => {
                                        let _ = writeln!(
                                            out,
                                            "goal blocked: {}",
                                            blocked.note.as_deref().unwrap_or("")
                                        );
                                    }
                                    Ok(None) => (),
                                    Err(e) => goal_error = Some(e),
                                }
                            } else {
                                let boundary_stage = stage::current(&config.home, id);
                                let want = stage::model_for(&config.home, id, boundary_stage)?;
                                let prompt = format!("{CONTINUE_TAG} {reason}");
                                let mut guard = writer.lock().unwrap_or_else(|e| e.into_inner());
                                if want != live_model {
                                    static REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                                    let request = format!("model-{}-{}", std::process::id(), REQUEST.fetch_add(1, Ordering::SeqCst));
                                    let sent = match guard.as_mut() {
                                        Some(stdin) => stdin.stdin.write_all(stage::set_model_request(&request, &want).as_bytes()).and_then(|_| stdin.stdin.flush()).map_err(|e| e.to_string()),
                                        None => Err("closed".into()),
                                    };
                                    let response = sent.and_then(|_| await_control_response_logged(&rx, &request, stage::CONTROL_TIMEOUT, stop, |bytes| log.write_all(bytes).map_err(|e| e.to_string())));
                                    match response {
                                        Ok(()) => { live_model = want; via = stage::Via::Control; }
                                        Err(error) => {
                                            guard.take();
                                            drop(guard);
                                            if disk_stop.load(Ordering::SeqCst) {
                                                tree.kill(&mut child);
                                                break disk_outcome(out, observe, paused, disk_error);
                                            }
                                            if stop.load(Ordering::SeqCst) {
                                                tree.kill(&mut child);
                                                cause = Some("interrupted by the user".into());
                                                break Ok(130);
                                            }
                                            switch = Some(ModelSwitch { session: id.to_owned(), prompt, want,
                                                failed: stage::TurnRecord { turn: stage::read_turns(&config.home, id)?.len() as u64 + 1,
                                                    stage: boundary_stage.as_str().into(), model: live_model.clone(), via: stage::Via::Resume, ok: false, control_error: Some(error) } });
                                            // Closing stdin lets the old process flush its final output before resume.
                                            let deadline = std::time::Instant::now() + stage::CONTROL_TIMEOUT;
                                            loop {
                                                match rx.recv_timeout(Duration::from_millis(50)) {
                                                    Ok(bytes) => { log.write_all(&bytes).map_err(failure)?; }
                                                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                                                        if child.try_wait().map_err(failure)?.is_some() { break; }
                                                        std::thread::sleep(Duration::from_millis(50));
                                                    }
                                                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                                                }
                                                if stop.load(Ordering::SeqCst) || disk_stop.load(Ordering::SeqCst) || std::time::Instant::now() >= deadline {
                                                    tree.kill(&mut child); break;
                                                }
                                            }
                                            if disk_stop.load(Ordering::SeqCst) {
                                                switch = None;
                                                break disk_outcome(out, observe, paused, disk_error);
                                            }
                                            if stop.load(Ordering::SeqCst) {
                                                switch = None;
                                                cause = Some("interrupted by the user".into());
                                                break Ok(130);
                                            }
                                            break Ok(0);
                                        }
                                    }
                                }
                                if let Some(stdin) = guard.as_mut() {
                                    if let Err(e) = send(stdin, &prompt)
                                    {
                                        if e.kind() == std::io::ErrorKind::WouldBlock {
                                            guard.take();
                                            continue;
                                        }
                                        if e.to_string().starts_with("budget_exceeded:") {
                                            let _ = writeln!(out, "{e}");
                                            guard.take();
                                            final_result = true;
                                            continue;
                                        }
                                        if !pipe_closed(&e) {
                                            tree.kill(&mut child);
                                            break Err(failure(e));
                                        }
                                        // claude is already exiting; its end is handled below
                                        // when its output closes, as if the message had been read.
                                        guard.take();
                                    } else {
                                        record_turn(config, id, boundary_stage, &live_model, &via, None)?;
                                    }
                                }
                                continue;
                            }
                        }
                        Ok(Some(g)) if g.status == "blocked" || g.status == "waiting" => {
                            let _ = writeln!(
                                out,
                                "goal {}: {}",
                                g.status,
                                g.note.as_deref().unwrap_or("")
                            );
                        }
                        Ok(_) => {}
                        Err(e) => {
                            goal_error = Some(e);
                        }
                    }
                    final_result = true;
                } else {
                    final_result = true;
                }
                if final_result {
                    writer.lock().unwrap_or_else(|e| e.into_inner()).take();
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let status = match child.wait() {
                    Ok(s) => s,
                    Err(e) => break Err(failure(e)),
                };
                if final_result {
                    break Ok(if max_turns_cut_off {
                        MAX_TURNS_EXIT
                    } else if renderer.is_error() {
                        1
                    } else {
                        0
                    });
                }
                let code = status.code().filter(|c| *c != 0).unwrap_or(1);
                cause = Some(format!("claude exited {code} without a result"));
                let _ = writeln!(
                    out,
                    "\nclaude exited {code} without a result; raw events are in {}",
                    log_path.display()
                );
                break Ok(code);
            }
        }
    };
    writer.lock().unwrap_or_else(|e| e.into_inner()).take();
    if final_result {
        renderer.summary(out);
    }
    let mut limit = None;
    if let (Some(id), Some(cause)) = (session.as_deref(), cause.as_deref()) {
        match goal::interrupt(&config.home, id, cause) {
            Ok(Some(g)) => {
                let _ = writeln!(out, "goal blocked: {}", g.note.unwrap_or_default());
                match reset {
                    Some(at) => limit = Some((id.to_owned(), at)),
                    None => {
                        let _ = writeln!(out, "resume: axiom wish --resume {id}");
                    }
                }
            }
            Ok(None) => (),
            Err(e) => goal_error = Some(e),
        }
    }
    let _ = writeln!(out, "\nlog: {}", log_path.display());
    let _ = writeln!(out, "provenance: {}", provenance.line());
    let mut result = result;
    if let Some(e) = goal_error {
        let _ = writeln!(out, "goal error: {}: {}", e.kind, e.message);
        if matches!(result, Ok(0)) {
            result = Ok(1);
        }
    }
    let _ = out.flush();
    if !initialized {
        if let Some(rec) = pending_switch {
            if let Some(id) = shared_session.lock().unwrap_or_else(|e| e.into_inner()).as_deref() {
                stage::log_turn(&config.home, id, &rec)?;
            }
        }
    }
    result.map(|code| Outcome { code, limit, switch, task })
}
