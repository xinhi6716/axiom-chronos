use super::{
    measure::validate_workers,
    proc_exec::{execute, fake_model_command, isolated_env, strip_verbatim_prefix},
    stats::write_json,
    workload::report_error,
};
use crate::base::proc::cmd;
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

fn cargo_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)(?:^|[\\/\s"'&|;()<>])cargo(?:\.exe|\.cmd|\.bat)?(?:$|[\s"'&|;()<>])"#)
            .expect("valid cargo token regex")
    })
}

fn cargo_basename_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^cargo(?:\.exe|\.cmd|\.bat)?$").expect("valid cargo basename regex")
    })
}

fn shell_sep_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[&|;\n\r]").expect("valid shell sep regex"))
}

pub fn validate_cargo_build_command(build_command: &[String]) -> Result<(), String> {
    if build_command.is_empty() {
        return Err("build command must not be empty".into());
    }
    for (index, arg) in build_command.iter().enumerate() {
        if !cargo_token_re().is_match(arg) {
            continue;
        }
        let mut cargo_args = BTreeSet::new();
        for option in &build_command[index + 1..] {
            if option == "--" || shell_sep_re().is_match(option) {
                break;
            }
            cargo_args.insert(option.as_str());
        }
        let base = arg.rsplit(['\\', '/']).next().unwrap_or("");
        if !cargo_basename_re().is_match(base)
            || !cargo_args.contains("--locked")
            || !cargo_args.contains("--offline")
        {
            return Err("Cargo build probes require --locked --offline in explicit argv".into());
        }
    }
    Ok(())
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return arg.to_owned();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..backslashes * 2 + 1 {
                out.push('\\');
            }
            out.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
            backslashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..backslashes * 2 {
        out.push('\\');
    }
    out.push('"');
    out
}

pub fn parallel_builds(
    build_command: &[String],
    out: &Path,
    workers: usize,
    wrapper_exe: &Path,
    repo_root: Option<&Path>,
) -> Result<Value, String> {
    validate_workers(workers)?;
    validate_cargo_build_command(build_command)?;
    let mut targets = Vec::new();
    targets
        .try_reserve_exact(workers)
        .map_err(|e| format!("cannot allocate workers: {e}"))?;
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let out = fs::canonicalize(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let fake_model = fake_model_command(repo_root, &out)?;
    let repo = out.join("coupled");
    fs::create_dir(&repo).map_err(|e| format!("{}: {e}", repo.display()))?;
    fs::create_dir(repo.join("src")).map_err(|e| format!("{}: {e}", repo.display()))?;
    let compiler_events = out.join("compiler-events");
    fs::create_dir(&compiler_events).map_err(|e| format!("{}: {e}", compiler_events.display()))?;
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname=\"coupled\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
    )
    .map_err(|e| e.to_string())?;
    fs::write(
        repo.join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"coupled\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|e| e.to_string())?;
    let mut lib = String::new();
    let lib_size = workers
        .checked_mul(32)
        .ok_or_else(|| "workers overflow build manifest capacity".to_owned())?;
    lib.try_reserve(lib_size)
        .map_err(|e| format!("cannot allocate worker modules: {e}"))?;
    for index in 0..workers {
        writeln!(lib, "pub mod m{index};").map_err(|e| e.to_string())?;
        targets.push(strip_verbatim_prefix(&out.join(format!("target-{index}"))));
    }
    fs::write(repo.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
    for index in 0..workers {
        let next = (index + 1) % workers;
        fs::write(
            repo.join(format!("src/m{index}.rs")),
            format!(
                "pub fn value() -> usize {{ crate::m{next}::VALUE }}\npub const VALUE: usize = {index};\n"
            ),
        )
        .map_err(|e| e.to_string())?;
    }

    let log = out.join("compilers.jsonl");
    let wrapper_bin = strip_verbatim_prefix(wrapper_exe);
    let wrapper_argv = vec![wrapper_bin.clone(), "bench".into(), "rustc-wrapper".into()];
    let launcher = if cfg!(windows) {
        let p = out.join("rustc-wrapper.cmd");
        let line = wrapper_argv
            .iter()
            .map(|a| quote_win_arg(a))
            .collect::<Vec<_>>()
            .join(" ");
        fs::write(&p, format!("@{line} %*\r\n")).map_err(|e| e.to_string())?;
        p
    } else {
        let p = out.join("rustc-wrapper");
        let escaped = wrapper_bin.replace('\'', "'\\''");
        fs::write(
            &p,
            format!("#!/bin/sh\nexec '{escaped}' bench rustc-wrapper \"$@\"\n"),
        )
        .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("{}: {e}", p.display()))?;
        }
        p
    };

    let errors = Mutex::new(Vec::<Value>::new());
    let wrapper_json = json!(wrapper_argv).to_string();
    let launcher_str = strip_verbatim_prefix(&launcher);
    let log_str = strip_verbatim_prefix(&compiler_events.join("compilers.jsonl"));

    std::thread::scope(|scope| -> Result<(), String> {
        let mut handles = Vec::new();
        handles
            .try_reserve_exact(workers)
            .map_err(|e| format!("cannot allocate worker handles: {e}"))?;
        for (index, target) in targets.iter().enumerate() {
            let out = &out;
            let repo = &repo;
            let fake_model = &fake_model;
            let errors = &errors;
            let launcher_str = &launcher_str;
            let log_str = &log_str;
            let wrapper_json = &wrapper_json;
            let handle = std::thread::Builder::new().spawn_scoped(scope, move || {
                let home = out.join(format!("home-{index}"));
                if let Err(e) = fs::create_dir_all(&home) {
                    report_error(
                        errors,
                        "coupled build",
                        format!("create {}: {e}", home.display()),
                    );
                    return;
                }
                let mut env = isolated_env(&home, &home.join("store"), fake_model);
                env.insert("CARGO_TARGET_DIR".into(), target.clone());
                env.insert("RUSTC_WRAPPER".into(), launcher_str.clone());
                env.insert("BENCH_BUILD_LOG".into(), log_str.clone());
                env.insert("BENCH_WORKERS".into(), workers.to_string());
                env.insert("BENCH_RUSTC_WRAPPER".into(), wrapper_json.clone());
                let calls = out.join(format!("build-{index}.jsonl"));
                let _ = execute(
                    build_command,
                    repo,
                    &env,
                    &calls,
                    errors,
                    "coupled build",
                    None,
                    None,
                );
            });
            match handle {
                Ok(handle) => handles.push(handle),
                Err(e) => {
                    report_error(
                        &errors,
                        "coupled build",
                        format!("spawn worker {index}: {e}"),
                    );
                    break;
                }
            }
        }
        for h in handles {
            if h.join().is_err() {
                report_error(&errors, "coupled build", "build worker panicked".into());
            }
        }
        Ok(())
    })?;

    let mut records: Vec<Value> = Vec::new();
    let entries = fs::read_dir(&compiler_events)
        .map_err(|e| format!("{}: {e}", compiler_events.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("compilers.") && name.ends_with(".jsonl") && name != "compilers.jsonl" {
            let text = fs::read_to_string(entry.path()).map_err(|e| e.to_string())?;
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                let row: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
                records.push(row);
            }
        }
    }
    let combined_text = records.iter().map(|r| format!("{r}\n")).collect::<String>();
    fs::write(&log, combined_text).map_err(|e| e.to_string())?;

    let (peak, distinct) = match compiler_overlap(&records, &targets) {
        Ok(counts) => counts,
        Err(error) => {
            report_error(&errors, "compiler evidence", error);
            (0, 0)
        }
    };
    let final_errors = errors.into_inner().unwrap_or_else(|e| e.into_inner());
    let passed = final_errors.is_empty() && distinct == workers;
    let result = json!({
        "max_rustc": peak,
        "max_distinct_targets": distinct,
        "workers": workers,
        "targets": targets,
        "events": records,
        "errors": final_errors,
        "passed": passed,
    });
    write_json(&out.join("build-results.json"), &result)?;
    Ok(result)
}

fn compiler_overlap(records: &[Value], targets: &[String]) -> Result<(usize, usize), String> {
    let assigned: BTreeSet<&str> = targets.iter().map(String::as_str).collect();
    let mut sorted = Vec::new();
    for row in records {
        let fields = row["at_ns"]
            .as_u64()
            .filter(|&at| at != 0)
            .zip(
                row["pid"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|&pid| pid != 0),
            )
            .zip(
                row["target"]
                    .as_str()
                    .filter(|target| assigned.contains(target)),
            );
        let Some(((timestamp, pid), target)) = fields else {
            return Err("compiler event needs a valid time, PID and assigned target".into());
        };
        let start = match row["event"].as_str() {
            Some("start") => true,
            Some("finish") => false,
            _ => return Err("compiler event needs a start or finish".into()),
        };
        sorted.push((timestamp, start, pid, target, &row["argv"]));
    }
    sorted.sort_by_key(|&(timestamp, start, ..)| (timestamp, start));
    let mut active = BTreeMap::new();
    let mut active_targets = BTreeMap::<&str, usize>::new();
    let (mut peak, mut distinct) = (0, 0);
    for (timestamp, start, pid, target, argv) in sorted {
        if start {
            if active.insert(pid, (timestamp, target, argv)).is_some() {
                return Err(format!("compiler PID {pid} already started"));
            }
            let count = active_targets.entry(target).or_default();
            *count = count.checked_add(1).ok_or("compiler count overflow")?;
        } else {
            if !active
                .remove(&pid)
                .is_some_and(|(began, assigned, command)| {
                    began < timestamp && assigned == target && command == argv
                })
            {
                return Err(format!("compiler PID {pid} has no matching start"));
            }
            let count = active_targets
                .get_mut(target)
                .ok_or("compiler target not active")?;
            *count = count
                .checked_sub(1)
                .ok_or("compiler target count underflow")?;
            if *count == 0 {
                active_targets.remove(target);
            }
        }
        peak = peak.max(active.len());
        distinct = distinct.max(active_targets.len());
    }
    if !active.is_empty() {
        return Err("compiler start without a matching finish".into());
    }
    Ok((peak, distinct))
}

pub fn rustc_wrapper_command(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("axiom bench rustc-wrapper: missing compiler command");
        return 2;
    }
    let measured = args[1..]
        .iter()
        .any(|a| a == "--crate-name" || a == "rustc");
    let log_base = std::env::var_os("BENCH_BUILD_LOG").map(std::path::PathBuf::from);
    let target = std::env::var("CARGO_TARGET_DIR").unwrap_or_default();

    let mut child = match cmd(&args[0]).args(&args[1..]).spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("axiom bench rustc-wrapper: spawn {}: {e}", args[0]);
            return 1;
        }
    };
    let pid = child.id();
    let per_pid_log = log_base.as_ref().map(|base| {
        let stem = base
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "compilers".into());
        base.with_file_name(format!("{stem}.{pid}.jsonl"))
    });

    let record = |event: &str| -> Result<(), String> {
        if measured {
            let path = per_pid_log.as_ref().ok_or("missing compiler log path")?;
            let at_ns = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos();
            let at_ns = u64::try_from(at_ns).map_err(|e| e.to_string())?;
            let row = json!({
                "event": event,
                "pid": pid,
                "at_ns": at_ns,
                "target": target,
                "argv": args,
            });
            let result = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{row}"));
            result.map_err(|e| format!("write {}: {e}", path.display()))?;
        }
        Ok(())
    };

    let start = record("start");
    let code = match child.wait() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("axiom bench rustc-wrapper: wait: {e}");
            1
        }
    };
    if let Err(e) = start.and(record("finish")) {
        eprintln!("axiom bench rustc-wrapper: {e}");
        return 1;
    }
    code
}
