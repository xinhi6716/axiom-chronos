use super::*;
use crate::session::launch::{register_worktree, worktree_owner, worktree_root};

pub(super) fn fresh_session_id() -> String {
    let hex = base::unique();
    format!(
        "{}-{}-4{}-8{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..]
    )
}

pub fn spawn(
    config: &Config,
    skill: &str,
    text: &str,
    project: &Path,
    max_turns: Option<u32>,
    resume: Option<&str>,
) -> Res<Spawned> {
    spawn_with(
        config,
        skill,
        text,
        project,
        max_turns,
        resume,
        &Launch::default(),
    )
}

pub fn spawn_with(
    config: &Config,
    skill: &str,
    text: &str,
    project: &Path,
    max_turns: Option<u32>,
    resume: Option<&str>,
    launch: &Launch,
) -> Res<Spawned> {
    spawn_internal(
        config, skill, text, project, max_turns, resume, launch, true,
    )
}

pub(super) fn spawn_internal(
    config: &Config,
    skill: &str,
    text: &str,
    project: &Path,
    max_turns: Option<u32>,
    resume: Option<&str>,
    launch: &Launch,
    preflight_start: bool,
) -> Res<Spawned> {
    base::require_slug("skill", skill)?;
    let session = Arc::new(Mutex::new(resume.map(str::to_owned)));
    if let Some(store) = session_store(&config.home, &session) {
        budgets::check(&store, Role::Core, "session")?;
    }
    let start_need = if preflight_start && skill == "wish" {
        Some(check_wish_start(config, project, resume, launch)?)
    } else {
        None
    };
    if let (Some(id), Some(need)) = (resume, start_need) {
        goal::record_need(&config.home, id, need)?;
    }
    let codex_max_parallel = match launch.codex_max_parallel {
        Some(n) => crate::codex::slots::parse(Some(n.to_string())).map_err(Failure::from)?,
        None => crate::codex::slots::cap(&config.home)?,
    };
    let advanced_research = launch.advanced_research
        || resume.is_some_and(|id| council::switch_remembered(&config.home, id));
    let budgets = if advanced_research {
        Some(match launch.council_budgets {
            Some(b) => b.validate()?,
            None => council::Budgets::from_env()?,
        })
    } else {
        None
    };
    let plugin = engine::plugin_dir(&config.home).map_err(failure)?;
    let live_model = match &launch.model {
        Some(model) => model.clone(),
        None => stage::model_for(
            &config.home,
            resume.unwrap_or(""),
            resume.map_or(stage::Stage::Planning, |id| {
                stage::current(&config.home, id)
            }),
        )?,
    };
    let mut argv = command_with_model(config, &plugin, max_turns, false, &live_model)?;
    if advanced_research {
        if let Some(tools) = argv
            .iter()
            .position(|a| a == "--allowedTools")
            .map(|i| i + 1)
        {
            argv[tools] = format!("{},{}", argv[tools], council::TOOL);
        }
        argv.extend([
            "--append-system-prompt".into(),
            council::SYSTEM_PROMPT.into(),
        ]);
    }
    let root = worktree_root(project)?;
    let policy_launch = goal::wish_land(text.trim(), launch.land).is_some();
    let fresh = (skill == "wish" && resume.is_none() && (root.is_some() || policy_launch))
        .then(fresh_session_id);
    if let Some(id) = resume {
        argv.extend(["--resume".into(), id.into()]);
    } else if let Some(id) = &fresh {
        argv.extend(["--session-id".into(), id.clone()]);
    }
    let logs = config.home.join("logs");
    let system_owner = Owner {
        project: storage::SYSTEM_PROJECT.into(),
        wish: None,
    };
    storage::ensure_dir(&config.home, &logs, Class::Logs, &system_owner)?;
    if let Some(root) = root {
        let existing = storage::Ledger::open(&config.home)?.get(root)?;
        let scoped = existing
            .as_ref()
            .is_some_and(|entry| entry.owner.project != storage::SYSTEM_PROJECT);
        if fresh.is_some() && scoped {
            return Err(Failure::new(
                "ownership_conflict",
                format!("ownership conflict: {}", root.display()),
            ));
        }
        if let Some(id) = resume {
            let goal = goal::load(&config.home, id)?;
            register_worktree(&config.home, root, &worktree_owner(goal.as_ref()))?;
        } else if fresh.is_none() && !scoped {
            register_worktree(&config.home, root, &system_owner)?;
        }
    }
    let now = (config.clock.now)();
    let stamp = log_stamp(now, local_offset_secs(now));
    let (log_path, mut log) = (0u64..)
        .find_map(|n| {
            let suffix = if n == 0 {
                String::new()
            } else {
                format!("-{n}")
            };
            let path = logs.join(format!("{stamp}-{skill}{suffix}.jsonl"));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => Some(Ok((path, file))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(failure(e))),
            }
        })
        .unwrap()?;
    if let Some(id) = &fresh {
        let cwd = project
            .to_str()
            .ok_or_else(|| failure("project path is not UTF-8"))?;
        let g = goal::open_with_land(&config.home, id, text.trim(), Some(cwd), launch.land)?;
        let bind = (|| -> Res<()> {
            if let Some(need) = start_need {
                goal::record_need(&config.home, id, need)?;
            }
            if let Some(root) = root {
                register_worktree(&config.home, root, &worktree_owner(Some(&g)))?;
            }
            Ok(())
        })();
        if let Err(error) = bind {
            goal::interrupt(&config.home, id, &error.message)?;
            return Err(error);
        }
        *session.lock().unwrap_or_else(|e| e.into_inner()) = Some(id.clone());
    }
    let wish_store = match resume.or(fresh.as_deref()) {
        Some(id) => drive::task_store(&config.home, id)?,
        None => None,
    };
    let provenance = provenance::of_session(
        config.claude.as_deref().unwrap_or(&[]),
        &config.bin,
        &plugin,
        project,
    );
    if let Err(error) = log.write_all(provenance.log_line().as_bytes()) {
        if let Some(id) = &fresh {
            goal::interrupt(&config.home, id, &error.to_string())?;
        }
        return Err(failure(error));
    }
    let mut child = base::proc::command(&argv);
    if base::test_home_guard() {
        child
            .env_remove("AXIOM_DATA_HOME")
            .env("CLAUDE_PLUGIN_DATA", &config.home);
    } else {
        child.env("AXIOM_DATA_HOME", &config.home);
    }
    child
        .current_dir(project)
        .env(crate::codex::slots::ENV, codex_max_parallel.to_string())
        .env("AXIOM_HEADLESS", "1")
        .env("AXIOM_BIN", &config.bin)
        .envs(CACHE_TTL_ENV)
        .env(provenance::ENV, provenance.to_value().to_string())
        .env_remove("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS")
        .env_remove("AXIOM_PYTHON")
        .env_remove(council::ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if advanced_research {
        child.env(council::ENV, "1");
        if let Some(budgets) = budgets {
            child.envs(budgets.env());
            eprintln!("axiom: {}", budgets.notice());
        }
    }
    if let Some(need) = start_need {
        child.env("AXIOM_WISH_START_NEED_BYTES", need.to_string());
    } else {
        child.env_remove("AXIOM_WISH_START_NEED_BYTES");
    }
    let mut child = match child.spawn() {
        Ok(child) => child,
        Err(error) => {
            if let Some(id) = &fresh {
                goal::interrupt(&config.home, id, &error.to_string())?;
            }
            return Err(Failure::new("process", error.to_string()));
        }
    };
    let tree = ProcessTree::of(&child);
    let pending_turns = Arc::new(AtomicUsize::new(1));
    let mut stdin = BudgetStdin {
        stdin: child.stdin.take().unwrap(),
        home: config.home.clone(),
        session: Arc::clone(&session),
        wish_store: wish_store.clone(),
        pending_turns: Arc::clone(&pending_turns),
    };
    if let Err(e) = stdin
        .stdin
        .write_all(
            user_message(&if resume.is_some() {
                text.to_owned()
            } else if text.is_empty() {
                format!("/chronos:{skill}")
            } else {
                format!("/chronos:{skill} {text}")
            })
            .as_bytes(),
        )
        .and_then(|_| stdin.stdin.flush())
    {
        tree.kill(&mut child);
        if let Some(id) = &fresh {
            goal::interrupt(&config.home, id, &e.to_string())?;
        }
        return Err(failure(e));
    }
    let stdout = child.stdout.take().unwrap();
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut bytes = Vec::new();
            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) => break,
                Ok(_) => {
                    if tx.send(bytes).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    Ok(Spawned {
        child,
        tree,
        writer: Arc::new(Mutex::new(Some(stdin))),
        lines,
        log,
        log_path,
        provenance,
        live_model,
        resumed: resume.is_some(),
        pending_switch: None,
        skill: skill.to_owned(),
        project: project.to_path_buf(),
        max_turns,
        advanced_research,
        codex_max_parallel,
        session,
        start_need,
        wish_store,
        pending_turns,
    })
}

pub(super) fn check_wish_start(
    config: &Config,
    project: &Path,
    resume: Option<&str>,
    launch: &Launch,
) -> Res<u64> {
    let (need, check) = start_check(config, project, launch)?;
    if let Some(check) = check {
        record_start_pause(config, resume, &check)?;
        return Err(Failure::new(preflight::REASON, check.owner_line()));
    }
    Ok(need.bytes)
}
