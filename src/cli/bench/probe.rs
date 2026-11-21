use super::{
    proc_exec::{execute, isolated_env, strip_verbatim_prefix},
    stats::write_json,
};
use crate::base::proc::cmd;
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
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
    if workers < 1 {
        return Err("positive workers required".into());
    }
    validate_cargo_build_command(build_command)?;
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let out = fs::canonicalize(out).unwrap_or_else(|_| out.to_path_buf());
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
    let lib = (0..workers)
        .map(|i| format!("pub mod m{i};"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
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
        fs::write(&p, format!("#!/bin/sh\nexec '{escaped}' bench rustc-wrapper \"$@\"\n"))
            .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o755));
        }
        p
    };

    let errors = Mutex::new(Vec::<Value>::new());
    let targets: Vec<String> = (0..workers)
        .map(|i| strip_verbatim_prefix(&out.join(format!("target-{i}"))))
        .collect();
    let wrapper_json = json!(wrapper_argv).to_string();
    let launcher_str = strip_verbatim_prefix(&launcher);
    let log_str = strip_verbatim_prefix(&compiler_events.join("compilers.jsonl"));

    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for index in 0..workers {
            let out = &out;
            let repo = &repo;
            let targets = &targets;
            let errors = &errors;
            let launcher_str = &launcher_str;
            let log_str = &log_str;
            let wrapper_json = &wrapper_json;
            handles.push(scope.spawn(move || {
                let home = out.join(format!("home-{index}"));
                let _ = fs::create_dir_all(&home);
                let mut env = isolated_env(&home, &home.join("store"), repo_root);
                env.insert("CARGO_TARGET_DIR".into(), targets[index].clone());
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
            }));
        }
        for h in handles {
            let _ = h.join();
        }
    });

    let mut records: Vec<Value> = Vec::new();
    let entries =
        fs::read_dir(&compiler_events).map_err(|e| format!("{}: {e}", compiler_events.display()))?;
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
    let combined_text = records
        .iter()
        .map(|r| format!("{r}\n"))
        .collect::<String>();
    fs::write(&log, combined_text).map_err(|e| e.to_string())?;

    let mut sorted = records.clone();
    sorted.sort_by_key(|r| r.get("at_ns").and_then(Value::as_u64).unwrap_or(0));
    let mut active = BTreeSet::new();
    let mut peak = 0usize;
    for row in &sorted {
        let pid = row.get("pid").and_then(Value::as_u64).unwrap_or(0);
        if row.get("event").and_then(Value::as_str) == Some("start") {
            active.insert(pid);
        } else {
            active.remove(&pid);
        }
        peak = peak.max(active.len());
    }
    let final_errors = errors.into_inner().unwrap_or_else(|e| e.into_inner());
    let passed = final_errors.is_empty() && active.is_empty() && peak >= workers;
    let result = json!({
        "max_rustc": peak,
        "workers": workers,
        "targets": targets,
        "events": records,
        "errors": final_errors,
        "passed": passed,
    });
    write_json(&out.join("build-results.json"), &result)?;
    Ok(result)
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

    let record = |event: &str| {
        if let Some(path) = &per_pid_log {
            let at_ns = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            let row = json!({
                "event": event,
                "pid": pid,
                "at_ns": at_ns,
                "target": target,
                "argv": args,
            });
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{row}");
            }
        }
    };

    if measured {
        record("start");
    }
    let code = match child.wait() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("axiom bench rustc-wrapper: wait: {e}");
            1
        }
    };
    if measured {
        record("finish");
    }
    code
}
