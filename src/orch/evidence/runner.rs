use super::*;

pub fn accept_output_path(store: &Path, module: &str) -> PathBuf {
    store.join("reports").join(format!("{module}.accept.txt"))
}

pub fn scratch_dir(store: &Path, parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(store.join("scratch"), |path, part| path.join(part))
}

/// The build lane of `module` (its own Cargo target), leased while the value lives; None
/// when `repo` is not an eligible Cargo repository.
pub fn module_lane(
    store: &Path,
    module: &str,
    repo: &Path,
) -> Res<Option<crate::storage::lane::Lane>> {
    let (home, owner) = crate::orch::store::storage_context(store)?;
    crate::storage::lane::acquire(store, &home, repo, &owner, module)
}

/// The module (track) of `unit`.
pub(super) fn unit_module(store: &Path, unit: &str) -> Res<String> {
    read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .map(|u| u.track)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))
}

/// The build lane of the module of `unit`.
pub fn unit_lane(store: &Path, unit: &str, repo: &Path) -> Res<Option<crate::storage::lane::Lane>> {
    module_lane(store, &unit_module(store, unit)?, repo)
}

/// FULL TEST uses the repository's shared warm target under the same checkout protocol.
pub(in crate::orch) fn full_build_hold(
    store: &Path,
    repo: &Path,
    env: &mut Vec<(String, String)>,
) -> Res<Option<(crate::storage::lane::Hold, crate::storage::Lease)>> {
    let (home, owner) = crate::orch::store::storage_context(store)?;
    let Some(target) = crate::storage::worktree::shared_target(&home, repo, &owner)? else {
        return Ok(None);
    };
    let lease = crate::storage::Ledger::open(&home)?.lease(&target)?;
    let hold = crate::storage::lane::hold_full(store, repo, &target)?;
    env.push(("CARGO_TARGET_DIR".into(), target.to_string_lossy().into_owned()));
    Ok(Some((hold, lease)))
}

/// Where a command's Cargo builds land.
#[derive(Clone, Copy)]
pub(super) enum Build<'a> {
    /// The repository's shared warm target: FULL TEST.
    Shared,
    /// The lane of a module for unit VERIFY and TEST_MATRIX.
    Lane(&'a str),
    /// Module ACCEPT uses the portable language in the module's lane.
    Accept(&'a str),
}

pub(super) fn run_scratch(
    store: &Path,
    command: &str,
    repo: &Path,
    dir: &Path,
    build: Build,
) -> Res<(ShellRun, Option<usize>)> {
    run_scratch_with(store, command, repo, dir, build, &[])
}

/// `run_scratch` with additional environment variables.
pub(super) fn run_scratch_with(
    store: &Path,
    command: &str,
    repo: &Path,
    dir: &Path,
    build: Build,
    extra: &[(String, String)],
) -> Res<(ShellRun, Option<usize>)> {
    let (home, owner) = crate::orch::store::storage_context(store)?;
    std::fs::create_dir_all(dir).map_err(io)?;
    let lease = crate::storage::Ledger::open(&home)?.register_scratch_and_lease(dir, &owner)?;
    let result = (|| {
        let (mut env, runtime) = crate::orch::validation::scratch_environment(
            dir,
            repo,
            &home,
            std::env::var_os("AXIOM_LAYA_ORT_LIB"),
        )?;
        crate::orch::validation::append_row(
            &store.join("evidence/environment.jsonl"),
            &serde_json::json!({"command": command,"scratch":dir,"runtime":runtime}),
        )?;
        let mut full_hold = None;
        let lane = match build {
            Build::Shared => {
                full_hold = full_build_hold(store, repo, &mut env)?;
                None
            }
            Build::Lane(module) | Build::Accept(module) => {
                let lane = crate::orch::validation::lease_build_lane(store, repo, module, &mut env)?;
                if let Some((_, target)) = lane.as_ref().and(env.iter().rfind(|(key, _)| key == "CARGO_TARGET_DIR")) {
                    crate::storage::lane::clean_for_checkout(store, repo, Path::new(target))?;
                }
                lane
            }
        };
        env.extend_from_slice(extra);
        crate::orch::validation::check_build_env(repo, &env)?;
        if matches!(build, Build::Accept(_)) {
            env.push(("ORCH_STORE".into(), store.canonicalize().map_err(io)?.to_string_lossy().into_owned()));
        }
        let run = match build {
            Build::Shared | Build::Accept(_) => crate::orch::validation::run_portable_text,
            Build::Lane(_) => base::proc::run_shell_env,
        };
        let result = run(command, repo, crate::orch::validation::VALIDATION_COMMAND_TIMEOUT, &env)?;
        drop(full_hold);
        Ok((result, lane.map(|(number, _lease)| number)))
    })();
    let cleanup = lease.recycle_scratch(&home, dir, &owner);
    if cleanup.outcome != "done" {
        return Err(Failure::new("storage", cleanup.outcome));
    }
    result
}

pub fn record_accept(store: &Path, module: &str, repo: &Path) -> Res<ShellRun> {
    record_accept_with_lane(store, module, repo, None).map(|(result, _)| result)
}

pub(in crate::orch) fn record_accept_with_lane(
    store: &Path,
    module: &str,
    repo: &Path,
    checked_candidate: Option<&str>,
) -> Res<(ShellRun, Option<usize>)> {
    accept_result(store, module, repo, checked_candidate, None)?
        .ok_or_else(|| invalid("missing fresh ACCEPT result"))
}

pub(in crate::orch) fn reuse_accept(
    store: &Path,
    module: &str,
    repo: &Path,
    key: &super::super::validation::ValidationKey,
    cached: &serde_json::Value,
) -> Res<bool> {
    let output = cached["output"].as_str().ok_or_else(|| invalid("cached ACCEPT has no output"))?;
    Ok(accept_result(store, module, repo, Some(&key.tree), Some((key, output)))?.is_some())
}

fn accept_result(
    store: &Path,
    module: &str,
    repo: &Path,
    checked_candidate: Option<&str>,
    cached: Option<(&super::super::validation::ValidationKey, &str)>,
) -> Res<Option<(ShellRun, Option<usize>)>> {
    let (m, units) = with_lock(store, false, || {
        let m = map(store)?
            .modules
            .into_iter()
            .find(|m| m.id == module)
            .ok_or_else(|| Failure::new("not_found", format!("module {module} not found")))?;
        let units = read_units(store)?
            .into_iter()
            .filter(|u| u.track == module && u.superseded_by().is_none())
            .map(|unit| {
                let rows = evidence(store, &unit.id)?;
                let verify = carry::verify_rows(&rows).cloned().collect();
                Ok((unit, verify))
            })
            .collect::<Res<Vec<_>>>()?;
        Ok((m, units))
    })?;
    let briefs_and_scopes = units
        .iter()
        .map(|(u, _)| {
            crate::orch::validation::gates::check_unit_ceiling(store, repo, &u.id)?;
            if u.brief.is_empty() {
                return Err(Failure::new(
                    "no_brief",
                    format!("unit {} has no brief", u.id),
                ));
            }
            let text = std::fs::read_to_string(&u.brief).map_err(io)?;
            let brief = super::super::parse_brief(&text)
                .map_err(|why| invalid(format!("brief {} {why}", u.brief)))?;
            Ok((text, brief.scope))
        })
        .collect::<Res<Vec<_>>>()?;
    let candidate = match checked_candidate {
        Some(tree) => tree.to_owned(),
        None => required_snapshot(repo, &m.paths)?,
    };
    let (mut result, lane) = if let Some((key, output)) = cached {
        if m.accept_command != key.command || crate::seams::sha256_hex(m.contract.as_bytes()) != key.contract_rev {
            return Err(Failure::new("validation_key_stale", "ACCEPT module changed before reuse"));
        }
        (ShellRun { exit_code: 0, output: output.to_owned(), timed_out: false }, None)
    } else {
        run_scratch(
            store,
            &m.accept_command,
            repo,
            &scratch_dir(store, &[&format!("accept-{module}"), &base::unique()]),
            Build::Accept(module),
        )?
    };
    let scopes_and_module = briefs_and_scopes.iter().map(|(_, scope)| scope)
        .chain(std::iter::once(&m.paths));
    let (fence, mut trees) = snapshots::PublicationFence::capture(repo, scopes_and_module)?;
    if trees.pop().as_deref() != Some(candidate.as_str()) {
        return Err(Failure::new(
            "validation_key_stale",
            "ACCEPT changed the candidate; discarded its unit results",
        ));
    }
    if result.timed_out && result.exit_code == 0 {
        result.exit_code = 124;
    }
    if result.exit_code == 0 {
        crate::orch::validation::check_legacy_symbols(store, module, repo)?;
    }
    let checks = units
        .into_iter()
        .zip(briefs_and_scopes.into_iter().zip(trees))
        .map(|((unit, verify), ((brief, _), tree))| carry::AcceptCheck {
            unit,
            brief,
            verify,
            row: row("accept", &m.accept_command, result.exit_code, tree),
        })
        .collect::<Vec<_>>();
    if !carry::append_accept_checks(store, repo, &m, &checks, &result.output, &fence, cached.is_some())? {
        return Ok(None);
    }
    if result.exit_code != 0
        && crate::orch::validation::classify_failure(&m.paths, &result.output, result.timed_out)
            == "stale_base"
    {
        return Err(Failure::new(
            "stale_base",
            format!(
                "ACCEPT failed outside module {module}'s PATHS; rebase before fixing; see {}",
                accept_output_path(store, module).display()
            ),
        ));
    }
    Ok(Some((result, lane)))
}
pub(super) fn store_goals(store: &Path) -> Res<Vec<(String, base::goal::Goal)>> {
    let (home, owner) = crate::orch::store::storage_context(store)?;
    let mut matching = Vec::new();
    if !base::wish_store(&home, &owner.project, owner.wish.as_deref()).is_ok_and(|p| p == store) {
        return Ok(matching);
    }
    let goals = match std::fs::read_dir(home.join("goals")) {
        Ok(goals) => goals,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(matching),
        Err(e) => return Err(io(e)),
    };
    for entry in goals {
        let entry = entry.map_err(io)?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(session) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if session.is_empty()
            || session.len() > 64
            || !session
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            continue;
        }
        let Some(goal) = load_goal(&path)? else {
            continue;
        };
        if crate::orch::store::store_for_goal(&home, &goal).is_ok_and(|p| p == store) {
            matching.push((session.to_owned(), goal));
        }
    }
    Ok(matching)
}

pub(crate) fn guard_verify(store: &Path, unit: &str, repo: &Path) -> Res<()> {
    if let Some(row) = read_units(store)?.into_iter().find(|row| row.id == unit) {
        use crate::orch::lifecycle::scheduler::arms;
        let modules = arms::optional_map(store)?;
        arms::require_unit_arms(store, modules.as_ref(), &row, crate::base::arena::ArenaStage::Build)?;
    }
    use crate::storage::{preflight, Policy};

    let (home, _) = crate::orch::store::storage_context(store)?;
    let mut session_goal = None;
    for (session, goal) in store_goals(store)? {
        if !(goal.status == "active"
            || goal.status == "blocked" && goal.reason.as_deref() == Some(preflight::REASON))
        {
            continue;
        }
        let path = home.join("goals").join(format!("{session}.json"));
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).map_err(io)?;
        if session_goal
            .as_ref()
            .is_none_or(|(time, _, _)| modified > *time)
        {
            session_goal = Some((modified, session, goal));
        }
    }
    let policy = Policy::load(&home)?;
    let need = preflight::need(
        &policy,
        preflight::Kind::Wish,
        session_goal
            .as_ref()
            .and_then(|(_, _, goal)| goal.need_bytes),
        Some(repo),
        None,
    )?;
    if let Some(check) = preflight::guard(
        &home,
        &*preflight::os_probe(),
        &policy,
        &[repo, &home],
        preflight::Kind::Wish,
        need,
    )? {
        let line = check.owner_line();
        if let Some((_, session, _)) = &session_goal {
            let path = home.join("goals").join(format!("{session}.json"));
            let _guard = crate::orch::lock_store(&home.join("goals"))?;
            if let Some(mut goal) = load_goal(&path)? {
                if crate::orch::store_for_goal(&home, &goal)? == store
                    && (goal.status == "active"
                        || (goal.status == "blocked"
                            && goal.reason.as_deref() == Some(preflight::REASON)))
                {
                    goal.status = "blocked".into();
                    goal.note = Some(line.clone());
                    goal.reason = Some(preflight::REASON.into());
                    goal.interjection = None;
                    goal.batch = None;
                    base::atomic_write(
                        &path,
                        &serde_json::to_vec_pretty(&goal).map_err(|e| invalid(e.to_string()))?,
                    )
                    .map_err(io)?;
                }
            }
        }
        preflight::notify_paused(
            store,
            preflight::EVENT_DISK_PAUSE,
            &check,
            serde_json::json!({"unit": unit, "stage": "verify"}),
        )?;
        return Err(Failure::new(preflight::REASON, line));
    }
    Ok(())
}

fn load_goal(path: &Path) -> Res<Option<base::goal::Goal>> {
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| Failure::new("invalid_json", e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}

pub type RequiredReviews = fn(&Path) -> Res<Vec<&'static str>>;
pub static REQUIRED_REVIEWS: std::sync::OnceLock<RequiredReviews> = std::sync::OnceLock::new();

fn required_reviews(store: &Path) -> Res<Vec<&'static str>> {
    if let Some(load) = REQUIRED_REVIEWS.get() {
        return load(store);
    }
    if store.join("policy.json").try_exists().map_err(io)? {
        return Err(Failure::new(
            "seam_not_installed",
            "Install the engine reviewer policy projection before VERIFY",
        ));
    }
    Ok(if crate::orch::brief_gate::routed_store(store)? {
        vec!["engine-astra:"]
    } else {
        vec![]
    })
}

pub fn record_verify(store: &Path, unit: &str, repo: &Path) -> Res<ShellRun> {
    record_verify_tree(store, unit, repo).map(|(result, _)| result)
}

/// VERIFY, and the scope tree it found unchanged after the run (the tree its row records).
pub(crate) fn record_verify_tree(store: &Path, unit: &str, repo: &Path) -> Res<(ShellRun, String)> {
    if let Some(u) = read_units(store)?.iter().find(|u| u.id == unit) {
        u.refuse_superseded()?;
    }
    let rows = evidence(store, unit)?;
    let run_index = rows.iter().rposition(|r| r.kind == "run")
        .filter(|&index| rows[index].exit_code == 0)
        .ok_or_else(|| {
            invalid(format!(
                "unit {unit} has no completed worker run to verify; dispatch it with codex_run"
            ))
        })?;
    let base = rows[run_index].commit.as_str();
    let brief = unit_brief(store, unit)?;
    guard_verify(store, unit, repo)?;
    let module = unit_module(store, unit)?;
    let tree = required_snapshot(repo, &brief.scope)?;
    use crate::orch::lifecycle::proof_inputs;
    let attempt = current_attempt_in(store, unit, &rows)?;
    let journey = proof_inputs::surface_required(&brief);
    let cached = if !journey && store.join("evidence/accept.jsonl").is_file() && needs_accept(store, unit)? {
        crate::orch::validation::verify_reuse_for_tree(
            store,
            &module,
            repo,
            &brief.verify,
            Some(&tree),
        )?
    } else {
        None
    };
    let run = |command: &str| {
        run_scratch(
            store,
            command,
            repo,
            &scratch_dir(store, &[unit, &format!("verify-{}", base::unique())]),
            Build::Lane(&module),
        )
        .map(|(result, _)| result)
    };
    let mut result = match cached {
        Some(pass) => ShellRun {
            exit_code: 0,
            output: pass["output"]
                .as_str()
                .ok_or_else(|| invalid("cached ACCEPT has no output"))?
                .into(),
            timed_out: false,
        },
        None if journey => proof_inputs::run_journey(store, unit, repo, &brief)?,
        None => run(&brief.verify)?,
    };
    if result.exit_code == 0
        && !result.timed_out
        && base.starts_with("tree:")
        && tree.starts_with("tree:")
        && base != tree
    {
        let targets =
            crate::orch::validation::caller_verify_targets(repo, base, &tree, &brief.scope)?;
        if !targets.is_empty() {
            let mut command = String::from("cargo test --locked --offline --no-fail-fast");
            for name in targets {
                if name.contains('"') {
                    return Err(invalid(format!(
                        "unrepresentable Cargo test target: {name}"
                    )));
                }
                command.push_str(&format!(" --test \"{name}\""));
            }
            crate::orch::validation::parse_portable(&command)?;
            let callers = run(&command)?;
            result
                .output
                .push_str(&format!("\n$ {command}\n{}", callers.output));
            result.exit_code = callers.exit_code;
            result.timed_out = callers.timed_out;
        }
    }
    if result.exit_code == 0 && !result.timed_out && !brief.test_matrix.is_empty() {
        let behavior = brief
            .test_matrix
            .iter()
            .filter(|r| {
                matches!(
                    r.kind.as_str(),
                    "new" | "repro" | "behaviour" | "failure" | "edge"
                )
            })
            .cloned()
            .collect::<Vec<_>>();
        let outcomes = if base.starts_with("tree:") && tree.starts_with("tree:") {
            mutation::probe(store, unit, repo, base, &tree, &behavior)?
        } else {
            vec![serde_json::json!({"status":"NOT_RUN","reason":"missing run or VERIFY tree"})]
        };
        for mut outcome in outcomes {
            outcome["unit"] = serde_json::json!(unit);
            outcome["tree"] = serde_json::json!(tree);
            outcome["attempt_id"] = serde_json::json!(current_attempt(store, unit)?);
            if outcome["status"] == "FAIL" {
                result.exit_code = 1;
                result
                    .output
                    .push_str(&format!("\nmutation probe: {outcome}\n"));
            }
            crate::orch::validation::append_row(&store.join("evidence/mutations.jsonl"), &outcome)?;
        }
    }
    if required_snapshot(repo, &brief.scope)? != tree {
        return Err(Failure::new(
            "validation_key_stale",
            "candidate changed during VERIFY",
        ));
    }
    let dir = store.join("reports");
    let (home, owner) = crate::orch::store::storage_context(store)?;
    crate::storage::ensure_dir(
        &home,
        &dir,
        crate::storage::Class::Evidence,
        &owner,
    )?;
    let required = required_reviews(store)?;
    let check = row("verify", &brief.verify, result.exit_code, tree.clone());
    let binding = proof_inputs::manual_binding(store, unit, attempt.clone(), run_index)?;
    let observed = proof_inputs::prepare(store, unit, repo, (&binding.0, binding.1), &check, result.output.as_bytes())?;
    append_check_with_requirements(
        store,
        unit,
        repo,
        &check,
        &required,
        || if result.exit_code == 0 && !result.timed_out {
            super::quality::pool_quality_rows(store, unit, repo, &tree)
        } else {
            Ok(Vec::new())
        },
        || {
            let current = evidence(store, unit)?;
            let establishes_verify = |r: &&Evidence| matches!(r.kind.as_str(), "run" | "scope" | "verify");
            if current.iter().filter(establishes_verify).ne(rows.iter().filter(establishes_verify))
                || current_attempt_in(store, unit, &current)? != attempt
                || unit_brief(store, unit)?.text != brief.text
            {
                return Err(Failure::new("conflict", "unit build inputs changed during VERIFY"));
            }
            proof_inputs::publish_locked(store, unit, &observed, result.output.as_bytes())
        },
    )?;
    if journey {
        proof_inputs::record_journey(store, unit, result.exit_code)?;
    }
    Ok((result, tree))
}
