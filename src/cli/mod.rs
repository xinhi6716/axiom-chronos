mod status;
pub mod compose;
pub(crate) mod doctor;
mod modes; // 2c modes
// p5b-cli begin
mod workshop;
mod extreme;
pub mod research_budget;
// p5b-cli end
mod launch;
mod storage;
mod sessions;
use crate::base::{self, Failure, Res};
use crate::{bridge, evolve, hook, memory::Memory, orch, session};
use serde_json::Value;
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

fn usage(message: impl std::fmt::Display) -> i32 {
    eprintln!("axiom: {message}");
    2
}
fn value(args: &[String], i: &mut usize, name: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{name} requires a value"))
}
fn orch_command(args: &[String]) -> i32 {
    let mut store = std::env::var_os("ORCH_STORE")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let (mut json, mut force, mut i) = (false, false, 0);
    while i < args.len() {
        match args[i].as_str() {
            "--store" => match value(args, &mut i, "--store") {
                Ok(v) => store = Some(v.into()),
                Err(e) => return usage(e),
            },
            "--json" => json = true,
            "--force" => force = true,
            "--" => {
                i += 1;
                break;
            }
            s if s.starts_with('-') => return usage(format!("unrecognized option: {s}")),
            _ => break,
        }
        i += 1;
    }
    let Some(store) = store else {
        return usage("orch: --store or ORCH_STORE is required");
    };
    if i == args.len() {
        return usage("orch: missing command");
    }
    let args = &args[i..];
    let out = match orch_upper(&store, args) {
        Some(Ok(value)) => orch::Output {
            exit_code: 0,
            stdout: if !json && args[0] == "policy" {
                format!("{value:#}\n")
            } else {
                format!("{value}\n")
            },
            stderr: String::new(),
        },
        Some(Err(e)) => orch::Output {
            exit_code: if e.kind == "not_found" { 2 } else { 1 },
            stdout: String::new(),
            stderr: format!("error: {}\n", e.message),
        },
        None => orch::run(&store, args, json, force),
    };
    print!("{}", out.stdout);
    eprint!("{}", out.stderr);
    out.exit_code
}
fn orch_upper(store: &Path, args: &[String]) -> Option<Res<Value>> {
    let cmd = args.first()?.as_str();
    if !matches!(cmd, "policy" | "setup") {
        return None;
    }
    let _call = orch::call_scope(&format!("orch {}", args.join(" ")));
    let invalid = |message| Failure::new("invalid_argument", message);
    Some((|| {
        if cmd == "policy" {
            use crate::engine::policy;
            let policy = match args {
                [_, sub] if sub == "show" => policy::load(store)?,
                [_, sub, key, value] if sub == "set" => policy::set(store, key, value)?,
                _ => return Err(invalid("expected policy show or policy set <key> <value>")),
            };
            return Ok(serde_json::to_value(policy).expect("policy serializes"));
        }
        use crate::setup;
        let ids = args.get(2..).unwrap_or_default();
        let statuses = match args.get(1).map(String::as_str) {
            Some("start" | "prove") => {
                let i = args
                    .iter()
                    .position(|arg| arg == "--repo")
                    .ok_or_else(|| invalid("missing --repo"))?;
                let repo = args
                    .get(i + 1)
                    .filter(|arg| !arg.starts_with("--"))
                    .ok_or_else(|| invalid("--repo requires a value"))?;
                if args[1] == "prove" {
                    let status = setup::prove(store, Path::new(repo))?;
                    return Ok(serde_json::to_value(status).expect("setup proof serializes"));
                }
                setup::start(store, Path::new(repo))?
            }
            Some("status") => setup::status(store)?,
            Some("keep") if !ids.is_empty() => setup::keep(store, ids)?,
            Some("cancel") => {
                setup::cancel(store, (!ids.is_empty()).then_some(ids), "cancelled by core")?
            }
            _ => return Err(invalid("expected setup start, status, keep or cancel")),
        };
        Ok(serde_json::to_value(statuses).expect("setup statuses serialize"))
    })())
}
fn memory_command(args: &[String]) -> i32 {
    let Some(command) = args.first().map(String::as_str) else {
        return usage("memory: missing command");
    };
    let mut query = Vec::new();
    let mut project = None;
    let mut limit = 10i64;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--project" if command == "search" => match value(args, &mut i, "--project") {
                Ok(v) => project = Some(v),
                Err(e) => return usage(e),
            },
            "--limit" if command == "search" => match value(args, &mut i, "--limit").and_then(|v| {
                v.parse::<i64>()
                    .map_err(|_| "--limit requires an integer".into())
            }) {
                Ok(v) => limit = v,
                Err(e) => return usage(e),
            },
            s if s.starts_with('-') => return usage(format!("unrecognized option: {s}")),
            _ => query.push(args[i].clone()),
        }
        i += 1;
    }
    if query.is_empty() || (command != "search" && query.len() != 1) {
        return usage("memory: invalid arguments");
    }
    let id = if command == "get" {
        match query[0].parse::<i64>() {
            Ok(n) => Some(n),
            Err(_) => return usage("memory get: id must be an integer"),
        }
    } else {
        None
    };
    if !matches!(command, "search" | "get" | "digest") {
        return usage(format!("memory: unknown command {command}"));
    }
    let result = base::axiom_home().and_then(|home| Memory::open(&home)).and_then(|m| match command {
        "search" => m.search(&query.join(" "), project.as_deref(), limit),
        "get" => m.get(id.unwrap()),
        _ => m.digest(&query[0], None),
    });
    match result {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap());
            0
        }
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            1
        }
    }
}
fn lint_command(args: &[String]) -> i32 {
    let mut project = match std::env::current_dir() {
        Ok(p) => p,
        Err(e) => return usage(e),
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--project" => match value(args, &mut i, "--project") {
                Ok(v) => project = v.into(),
                Err(e) => return usage(e),
            },
            s => {
                if let Some(code) = crate::orch::ext::axiom("lint", args) { return code; }
                return usage(format!("lint: unrecognized argument: {s}"));
            }
        }
        i += 1;
    }
    if !project.is_absolute() {
        project = match std::env::current_dir() {
            Ok(p) => p.join(project),
            Err(e) => return usage(e),
        };
    }
    if !project.is_dir() {
        return usage(format!("--project is not a directory: {}", project.display()));
    }
    let slug = base::slug_for_dir(&project);
    match base::axiom_home().and_then(|home| Memory::open(&home)).and_then(|m| m.lint(&slug, &project)) {
        Ok(problems) if problems.is_empty() => {
            println!("axiom lint: no problems ({slug})");
            0
        }
        Ok(problems) => {
            for p in &problems {
                println!("{}: {}", p.kind, p.message);
            }
            eprintln!("axiom lint: {} problem(s) in {slug}", problems.len());
            1
        }
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            1
        }
    }
}
fn usage_command(args: &[String]) -> i32 {
    let (mut session, mut as_json, mut i) = (None, false, 0);
    while i < args.len() {
        match args[i].as_str() {
            "--session" => match value(args, &mut i, "--session") {
                Ok(v) => session = Some(v),
                Err(e) => return usage(e),
            },
            "--json" => as_json = true,
            s => return usage(format!("unrecognized option: {s}")),
        }
        i += 1;
    }
    match crate::usage::Locations::from_env().and_then(|locations| crate::usage::ledger(&locations, session.as_deref())) {
        // laya: begin
        Ok(ledger) if as_json => {
            let laya = crate::laya::home_from_env().ok()
                .and_then(|home| crate::usage::laya::cli_json(&home).ok().flatten());
            if let Some(laya) = laya {
                let mut value = serde_json::to_value(&ledger).unwrap();
                value.as_object_mut().unwrap().insert("laya".into(), laya);
                println!("{}", serde_json::to_string_pretty(&value).unwrap());
            } else {
                println!("{}", serde_json::to_string_pretty(&ledger).unwrap());
            }
            0
        }
        Ok(ledger) => {
            print!("{}", crate::usage::render(&ledger));
            if let Ok(home) = crate::laya::home_from_env() {
                if let Ok(text) = crate::usage::laya::cli_text(&home) {
                    print!("{text}");
                }
            }
            0
        }
        // laya: end
        Err(e) if e.kind == "invalid_argument" => usage(e.message),
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            1
        }
    }
}
fn evolve_command(args: &[String]) -> i32 {
    let (mut since, mut repo, mut dry_run, mut i) = (evolve::DEFAULT_SINCE_DAYS, None, false, 0);
    while i < args.len() {
        match args[i].as_str() {
            "--since" => match value(args, &mut i, "--since") {
                Ok(v) => match v.parse::<u32>() {
                    Ok(days) if (1..=evolve::MAX_SINCE_DAYS).contains(&days) => since = days,
                    _ => {
                        return usage(format!(
                            "--since must be an integer between 1 and {}",
                            evolve::MAX_SINCE_DAYS
                        ))
                    }
                },
                Err(e) => return usage(e),
            },
            "--repo" => match value(args, &mut i, "--repo") {
                Ok(v) => repo = Some(PathBuf::from(v)),
                Err(e) => return usage(e),
            },
            "--dry-run" => dry_run = true,
            s => return usage(format!("evolve: unrecognized argument: {s}")),
        }
        i += 1;
    }
    let inputs = match evolve::Inputs::from_env(since) {
        Ok(inputs) => inputs,
        Err(e) => return usage(e),
    };
    if dry_run {
        return match evolve::preview(&inputs) {
            Ok(preview) => {
                print!("{}", preview.text);
                0
            }
            Err(e) if e.kind == "invalid_argument" => usage(e.message),
            Err(e) => {
                eprintln!("axiom: {}", e.message);
                1
            }
        };
    }
    if let Some(path) = &mut repo {
        if !path.is_absolute() {
            *path = match std::env::current_dir() {
                Ok(cwd) => cwd.join(&*path),
                Err(e) => {
                    eprintln!("axiom: {e}");
                    return 1;
                }
            };
        }
    }
    match evolve::start(
        &inputs,
        repo.as_deref(),
        &session::Config::with_home(inputs.home.clone()),
        Box::new(io::BufReader::new(io::stdin())),
        &mut io::stdout(),
    ) {
        Ok(evolve::StartOutcome::NoOp { reason }) => {
            println!("{reason}");
            0
        }
        Ok(evolve::StartOutcome::Ran { exit_code, .. }) => exit_code,
        Err(e) if e.kind == "invalid_argument" => usage(e.message),
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            1
        }
    }
}
fn graph_command(args: &[String]) -> i32 {
    use crate::graph::{self, query::{ExploreRequest, View}, types::Direction, GraphStore};
    let Some(command) = args.first().map(String::as_str) else { return usage("graph: missing command") };
    if !matches!(command, "refresh" | "explore") { return usage("graph: unknown command") }
    let mut dir = match std::env::current_dir() { Ok(p) => p, Err(e) => { eprintln!("axiom: {e}"); return 1; } };
    let (mut json, mut project, mut view, mut budget, mut query) = (false, None, View::Mixed, graph::query::DEFAULT_BUDGET, Vec::new());
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" => match value(args, &mut i, "--dir") { Ok(v) => dir = v.into(), Err(e) => return usage(e) },
            "--json" if command == "refresh" => json = true,
            "--project" if command == "explore" => match value(args, &mut i, "--project") { Ok(v) => project = Some(v), Err(e) => return usage(e) },
            "--view" if command == "explore" => match value(args, &mut i, "--view").as_deref() { Ok("code") => view = View::Code, Ok("memory") => view = View::Memory, Ok("mixed") => view = View::Mixed, _ => return usage("--view must be code, memory, or mixed") },
            "--budget" if command == "explore" => match value(args, &mut i, "--budget").ok().and_then(|v| v.parse::<usize>().ok()) { Some(n) if n > 0 => budget = n, _ => return usage("--budget requires a positive integer") },
            s if s.starts_with('-') => return usage(format!("unrecognized option: {s}")),
            s if command == "explore" => query.push(s.to_owned()),
            _ => return usage("graph refresh: unexpected argument"),
        }
        i += 1;
    }
    if !dir.is_absolute() || !dir.is_dir() { return usage("--dir must be an absolute directory") }
    if project.as_deref().is_some_and(|s| base::require_slug("project", s).is_err()) { return usage("--project must be a valid slug") }
    let home = match base::axiom_home() {
        Ok(home) => home,
        Err(e) => return usage(e),
    };
    if command == "explore" {
        if query.is_empty() || query.join(" ").trim().is_empty() { return usage("graph explore: missing query") }
        let req = ExploreRequest { project_dir: dir, worktree: None, project, query: Some(query.join(" ")), node: None, view, direction: Direction::Both, hops: graph::query::MAX_HOPS, budget, refresh: false };
        return match graph::query::explore(&home, &req) {
            Ok(payload) => { println!("{}", serde_json::to_string_pretty(&payload).unwrap()); 0 }
            Err(e) => { eprintln!("axiom: {}", e.message); 1 }
        };
    }
    let result = (|| -> crate::base::Res<_> {
        let store = GraphStore::open(&home)?;
        let report = graph::code::sync(&store, &dir, None, &Default::default())?;
        let wish_store = if let Some(path) = std::env::var_os("ORCH_STORE").filter(|s| !s.is_empty()) {
            Some(PathBuf::from(path))
        } else {
            let slug = base::slug_for_dir(&dir);
            orch::current_wish(&home, &slug)?.map(|id| orch::wish_store(&home, &slug, Some(&id))).transpose()?.filter(|path| path.is_dir())
        };
        let orch_report = wish_store.map(|path| graph::ingest::orch::sync_orch(&store, &path, &dir)).transpose()?;
        Ok((report, orch_report))
    })();
    match result {
        Ok((report, orch_report)) => {
            if json { println!("{}", serde_json::json!({"code": report, "orch": orch_report})); }
            else { println!("graph refreshed: {} files; revision {}", report.files_seen, report.revision); }
            0
        }
        Err(e) => { eprintln!("axiom: {}", e.message); 1 }
    }
}
fn person_command(command: &str, args: &[String]) -> i32 {
    let (op, id) = match args {
        [op, id, ..] if !id.is_empty() && !id.starts_with('-') => (op.as_str(), id.as_str()),
        _ => return usage(format!("{command}: missing operation or id")),
    };
    if !matches!(
        (command, op),
        ("approval", "approve" | "deny") | ("adjudication", "overturn")
    ) {
        return usage(format!("{command}: unknown operation {op}"));
    }
    let (mut project, mut digest, mut wish, mut reason) = (None, None, None, None);
    let mut i = 2;
    while i < args.len() {
        let slot = match args[i].as_str() {
            "--project" => &mut project,
            "--digest" if command == "approval" => &mut digest,
            "--wish" if command == "approval" => &mut wish,
            "--reason" => &mut reason,
            flag => return usage(format!("{command}: unknown option {flag}")),
        };
        if slot.is_some() {
            return usage(format!("{command}: duplicate option {}", args[i]));
        }
        let name = &args[i];
        i += 1;
        let Some(v) = args.get(i).filter(|v| !v.is_empty() && !v.starts_with('-')) else {
            return usage(format!("{name} requires a value"));
        };
        *slot = Some(v.as_str());
        i += 1;
    }
    let Some(project) = project else {
        return usage(format!("{command}: --project is required"));
    };
    if command == "approval" && digest.is_none() {
        return usage("approval: --digest is required");
    }
    if (command == "adjudication" || op == "deny") && reason.is_none_or(|r| r.trim().is_empty()) {
        return usage(format!("{command}: --reason is required"));
    }
    let home = match base::data_home() {
        Ok(home) => home,
        Err(e) => return usage(e.message),
    };
    let store = match wish {
        Some(wish) => orch::wish_store(&home, project, Some(wish)),
        None => orch::store_for(&home, project),
    };
    let store = match store {
        Ok(store) => store,
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            return 1;
        }
    };
    if command == "adjudication" {
        return match crate::engine::adjudicator::overturn(&store, id, reason.unwrap()) {
            Ok(event) => {
                println!("{}", serde_json::to_string(&event).unwrap());
                0
            }
            Err(e) => {
                eprintln!("axiom: {}", e.message);
                1
            }
        };
    }
    let store_wish = orch::wish_of_store(&store);
    let reply = crate::engine::approvals::reply(
        &home,
        &store,
        id,
        op == "approve",
        digest.unwrap(),
        &store_wish,
        reason,
        crate::engine::approvals::Origin::Person,
    );
    match reply {
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            1
        }
        Ok(event) if op == "deny" => {
            println!("{}", serde_json::to_string(&event).unwrap());
            0
        }
        Ok(_) => match crate::engine::approvals::execute(&store, id) {
            Ok(executed) => {
                print!("{}", executed.output_tail);
                executed.exit_code
            }
            Err(e) => {
                eprintln!("axiom: {}", e.message);
                1
            }
        },
    }
}
pub fn main(args: Vec<OsString>) -> i32 {
    compose::compose();
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{SetConsoleCP, SetConsoleOutputCP};
        SetConsoleCP(65001);
        SetConsoleOutputCP(65001);
    }
    let args: Vec<String> = match args
        .into_iter()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| ()))
        .collect()
    {
        Ok(a) => a,
        Err(_) => return usage("arguments must be UTF-8"),
    };
    let Some(cmd) = args.first().map(String::as_str) else {
        return usage("missing command");
    };
    let rest = &args[1..];
    match cmd {
        "--version" if rest.is_empty() => {
            println!("axiom-chronos {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "serve" => {
            compose::compose();
            crate::service::serve_command(rest)
        }
        "storage" => storage::command(rest),
        "launch" => launch::command(rest),
        "wish" | "research" => sessions::session_command(cmd, rest),
        "do" => modes::do_command(rest), // 2c modes
        "modes" => modes::modes_command(rest), // 2c modes
        // p5b-cli begin
        "workshop" => workshop::command(rest),
        "extreme" => extreme::command(rest),
        "research-budget" => research_budget::command(rest),
        // p5b-cli end
        "wait" => sessions::wait_command(rest),
        #[cfg(feature = "app")]
        "app" => match crate::desktop::parse_options(rest) {
            Ok(options) => crate::desktop::run(options),
            Err(message) => usage(message),
        },
        #[cfg(not(feature = "app"))]
        "app" => usage("this build has no desktop app; build with --features app"),
        "doctor" if rest.is_empty() => doctor::doctor(&mut io::stdout()),
        "bridge" if rest.is_empty() => match bridge::Config::from_env() {
            Ok(config) => bridge::serve(config, io::BufReader::new(io::stdin()), io::stdout()),
            Err(e) => usage(e),
        },
        "hook" if rest.is_empty() => hook::main_stdin(),
        "status" => status::command(rest),
        "supervise" | "forensics" | "pause" | "resume" => scaffold_command(cmd, rest),
        "orch" => orch_command(rest),
        "bench" => usage("bench: not implemented"),
        "memory" => memory_command(rest),
        "lint" => lint_command(rest),
        "usage" => usage_command(rest),
        // laya: begin
        "laya" => crate::laya::pipeline::cli(rest),
        // laya: end
        "evolve" => evolve_command(rest),
        "dream" => crate::graph::dream::command(rest),
        "graph" => graph_command(rest),
        "review" => crate::review::command(rest),
        "stats" => match base::data_home() {
            Ok(home) => crate::usage::review_stats::command(&home, rest),
            Err(e) => usage(e.message),
        },
        "approval" | "adjudication" => person_command(cmd, rest),
        _ => crate::orch::ext::axiom(cmd, rest).unwrap_or_else(|| usage(format!("unknown command or arguments: {cmd}"))),
    }
}

fn scaffold_command(cmd: &str, args: &[String]) -> i32 {
    let result = (|| -> base::Res<serde_json::Value> {
        let invalid = |s: &str| base::Failure::new("invalid_argument", s);
        let mut store = std::env::var_os("ORCH_STORE").filter(|s| !s.is_empty()).map(PathBuf::from);
        let mut repo = None;
        let mut i = 0;
        if cmd == "forensics" {
            if args.first().map(String::as_str) != Some("capture") { return Err(invalid("expected forensics capture")); }
            i = 1;
        }
        while i < args.len() {
            let flag = args[i].as_str();
            match flag {
                "--store" | "--repo" => {
                    let v = value(args, &mut i, flag).map_err(|e| invalid(&e))?;
                    if flag == "--store" { store = Some(PathBuf::from(v)); } else { repo = Some(PathBuf::from(v)); }
                }
                _ => return Err(invalid(&format!("unrecognized option: {flag}"))),
            }
            i += 1;
        }
        let store = store.ok_or_else(|| invalid("--store or ORCH_STORE is required"))?;
        match cmd {
            "supervise" => {
                let repo = repo.ok_or_else(|| invalid("--repo is required"))?;
                orch::supervise::run(&store, &repo)?;
                Ok(serde_json::Value::Null)
            }
            "forensics" => Ok(serde_json::json!(orch::forensics::capture(&store)?)),
            "pause" => orch::pause::pause(&store),
            "resume" => orch::pause::resume(&store),
            _ => Err(invalid("unknown scaffold command")),
        }
    })();
    match result {
        Ok(value) => { println!("{value}"); 0 }
        Err(e) => { eprintln!("axiom: {}", e.message); 1 }
    }
}
