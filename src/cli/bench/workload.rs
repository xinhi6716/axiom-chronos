use super::{
    proc_exec::{execute, isolated_env, python_exe, strip_verbatim_prefix, CallRow},
    stats::{write_json, TIMING_METRICS},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Instant,
};

pub const UNIT_COUNT: usize = 150;
pub const ORCH_READS: [(&str, &[&str]); 4] = [
    ("status", &["status"]),
    ("unit_list", &["unit", "list"]),
    ("unit_counts", &["unit", "counts"]),
    ("ready", &["ready"]),
];

pub fn report_error(errors: &Mutex<Vec<Value>>, command: &str, error: String) -> String {
    errors
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(json!({
            "command": command,
            "error": error,
        }));
    error
}

pub struct WorkloadOutput {
    pub store: PathBuf,
    pub env: BTreeMap<String, String>,
    pub samples: BTreeMap<String, (Vec<f64>, String)>,
    pub serial_ms: f64,
    pub component_ms: f64,
    pub end_to_end_ms: f64,
}

fn generate_store(
    root: &Path,
    axiom: &[String],
    fake_model: &str,
    errors: &Mutex<Vec<Value>>,
    deadline: Option<Instant>,
) -> Result<(PathBuf, PathBuf, BTreeMap<String, String>, PathBuf), String> {
    let home = root.join("home");
    let repo = root.join("repo");
    let store = home.join("orchestrate/bench");
    let setup_error = |operation: &str, path: &Path, e: std::io::Error| {
        report_error(
            errors,
            "setup",
            format!("{operation} {}: {e}", path.display()),
        )
    };
    let make_dir =
        |path: &Path| fs::create_dir_all(path).map_err(|e| setup_error("create", path, e));
    let write =
        |path: &Path, data: &str| fs::write(path, data).map_err(|e| setup_error("write", path, e));
    make_dir(&repo.join("src"))?;
    for name in ["reports", "receipts", "briefs"] {
        make_dir(&store.join(name))?;
    }
    let env = isolated_env(&home, &store, fake_model);
    let calls = root.join("calls.jsonl");
    let call = |argv: &[String], label: &str| -> Result<(), String> {
        let row = execute(argv, &repo, &env, &calls, errors, label, None, deadline);
        if row.status == "timeout" {
            Err("timeout".into())
        } else if row.exit_code != 0 {
            Err(format!("{label} failed"))
        } else {
            Ok(())
        }
    };
    let mut init_argv = axiom.to_vec();
    init_argv.extend([
        "orch".into(),
        "--store".into(),
        strip_verbatim_prefix(&store),
        "--json".into(),
        "init".into(),
    ]);
    call(&init_argv, "init")?;

    let check_script = repo.join("check.py");
    write(
        &check_script,
        "import pathlib,sys\npaths = [pathlib.Path(sys.argv[1])] if len(sys.argv)>1 else sorted(pathlib.Path('src').glob('u*.rs'))\nassert paths\nassert all(p.read_text(encoding='utf-8') == 'fake-written\\n' for p in paths)\nprint('verified',len(paths))\n",
    )?;
    let verify = format!(
        "\"{}\" \"{}\"",
        python_exe(),
        strip_verbatim_prefix(&check_script)
    );
    let mut rows = vec!["id\ttrack\tstate\tbranch\tpr\tsha\tbrief".to_owned()];
    let mut lib_mods = Vec::with_capacity(UNIT_COUNT);
    for index in 0..UNIT_COUNT {
        let unit = format!("u{index:03}");
        write(
            &repo.join(format!("src/{unit}.rs")),
            &format!("pub fn {unit}() -> u32 {{ {index} }}\n"),
        )?;
        let brief = store.join("briefs").join(format!("{unit}.md"));
        write(
            &brief,
            &format!(
                "GOAL verify synthetic {unit}\nRISK trivial\nSCOPE src/{unit}.rs\nVERIFY {verify} src/{unit}.rs\nFAKE_WRITE src/{unit}.rs\nFAKE_DELAY_MS 10\n"
            ),
        )?;
        rows.push(format!(
            "{unit}\tbench\tpending\t\t\t\t{}",
            strip_verbatim_prefix(&brief)
        ));
        lib_mods.push(format!("mod {unit};"));
    }
    write(&store.join("units.tsv"), &(rows.join("\n") + "\n"))?;
    write(
        &repo.join("modules.md"),
        &format!(
            "# Synthetic benchmark\n\n## bench\nPURPOSE verify synthetic work\nPATHS src/\nDEPENDS none\nCONTRACT 150 synthetic units\nACCEPT check.py `{verify}`\n"
        ),
    )?;
    write(
        &repo.join("Cargo.toml"),
        "[package]\nname=\"bench-coupled\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
    )?;
    write(&repo.join("src/lib.rs"), &(lib_mods.join("\n") + "\n"))?;
    for git_args in [
        vec!["git", "init", "-q"],
        vec!["git", "add", "."],
        vec![
            "git",
            "-c",
            "user.name=Bench",
            "-c",
            "user.email=bench@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "synthetic workload",
        ],
    ] {
        let argv: Vec<String> = git_args.into_iter().map(str::to_owned).collect();
        call(&argv, "setup_git")?;
    }
    Ok((repo, store, env, calls))
}

pub fn measure_workload(
    axiom: &[String],
    root: &Path,
    workers: usize,
    fake_model: &str,
    errors: &Mutex<Vec<Value>>,
    deadline: Option<Instant>,
) -> Result<WorkloadOutput, String> {
    let started = Instant::now();
    let (repo, store, env, calls) = generate_store(root, axiom, fake_model, errors, deadline)?;
    let store_str = strip_verbatim_prefix(&store);
    let repo_str = strip_verbatim_prefix(&repo);
    let mut samples: BTreeMap<String, (Vec<f64>, String)> = BTreeMap::new();

    let run_orch = |extra: &[&str], label: &str| -> Result<CallRow, String> {
        let mut argv = axiom.to_vec();
        argv.extend([
            "orch".into(),
            "--store".into(),
            store_str.clone(),
            "--json".into(),
        ]);
        argv.extend(extra.iter().map(|s| (*s).to_owned()));
        let row = execute(&argv, &repo, &env, &calls, errors, label, None, deadline);
        if row.status == "timeout" {
            Err("timeout".into())
        } else {
            Ok(row)
        }
    };

    let map_args = ["map", "--repo", repo_str.as_str()];
    for (name, extra) in ORCH_READS.into_iter().chain([("map", map_args.as_slice())]) {
        let row = run_orch(extra, name)?;
        samples
            .entry(format!("orch_{name}_ms"))
            .or_insert_with(|| (Vec::new(), "ms".into()))
            .0
            .push(row.elapsed_ms);
    }
    if run_orch(&["schedule", "claim", "bench"], "claim")?.exit_code != 0 {
        return Err("claim failed".into());
    }

    let parallel_started = Instant::now();
    let timed_out = AtomicBool::new(false);
    dispatch_batches(
        axiom, workers, &repo, &repo_str, &env, &calls, errors, deadline, &timed_out,
    );
    if timed_out.load(Ordering::SeqCst) {
        return Err("timeout".into());
    }
    let reviewed = review_units(
        axiom, workers, &repo, &store, &store_str, &repo_str, &env, &calls, errors, deadline,
        &timed_out,
    );
    if timed_out.load(Ordering::SeqCst) {
        return Err("timeout".into());
    }
    let parallel_dur = parallel_started.elapsed();
    if reviewed != UNIT_COUNT {
        return Err(report_error(
            errors,
            "scripted_review",
            format!("only {reviewed} of {UNIT_COUNT} required scripted reviews completed"),
        ));
    }
    write_json(
        &store.join("scripted-review.json"),
        &json!({
            "units": reviewed,
            "model_calls": 0,
            "method": "deterministic synthetic passing verdicts; no Claude inference"
        }),
    )
    .map_err(|e| report_error(errors, "scripted_review", e))?;
    let accept_row = run_orch(&["accept", "bench", "--repo", repo_str.as_str()], "accept")?;
    if accept_row.exit_code != 0 {
        return Err("accept failed".into());
    }
    let total_dur = started.elapsed();
    let serial_ms = total_dur.saturating_sub(parallel_dur).as_secs_f64() * 1000.0;
    let component_ms = accept_row.elapsed_ms;
    let end_to_end_ms = total_dur.as_secs_f64() * 1000.0;
    samples.insert(
        TIMING_METRICS[0].1.into(),
        (vec![component_ms], "ms".into()),
    );
    samples.insert(
        TIMING_METRICS[1].1.into(),
        (vec![end_to_end_ms], "ms".into()),
    );
    if deadline.is_some_and(|dl| Instant::now() >= dl) {
        errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(json!({
                "command": "run",
                "status": "timeout"
            }));
        return Err("timeout".into());
    }
    Ok(WorkloadOutput {
        store,
        env,
        samples,
        serial_ms,
        component_ms,
        end_to_end_ms,
    })
}

#[allow(clippy::too_many_arguments)]
fn dispatch_batches(
    axiom: &[String],
    workers: usize,
    repo: &Path,
    repo_str: &str,
    env: &BTreeMap<String, String>,
    calls: &Path,
    errors: &Mutex<Vec<Value>>,
    deadline: Option<Instant>,
    timed_out: &AtomicBool,
) {
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for offset in 0..workers {
            let handle = std::thread::Builder::new().spawn_scoped(scope, move || {
                let batch: Vec<usize> = (0..UNIT_COUNT).filter(|i| i % workers == offset).collect();
                if batch.is_empty() {
                    return;
                }
                let mut input = String::new();
                for &idx in &batch {
                    let req = json!({
                        "jsonrpc": "2.0",
                        "id": idx,
                        "method": "tools/call",
                        "params": {
                            "name": "codex_run",
                            "arguments": {
                                "project": "bench",
                                "unit": format!("u{idx:03}"),
                                "cwd": repo_str,
                                "role": "terra"
                            }
                        }
                    });
                    input.push_str(&req.to_string());
                    input.push('\n');
                }
                let mut argv = axiom.to_vec();
                argv.push("bridge".into());
                let row = execute(
                    &argv,
                    repo,
                    env,
                    calls,
                    errors,
                    "dispatch",
                    Some(&input),
                    deadline,
                );
                if row.status == "timeout" {
                    timed_out.store(true, Ordering::SeqCst);
                    return;
                }
                let mut replies = BTreeMap::new();
                for line in row.stdout.lines().filter(|l| !l.trim().is_empty()) {
                    match serde_json::from_str::<Value>(line) {
                        Ok(resp) => {
                            if let Some(id) = resp
                                .get("id")
                                .and_then(Value::as_u64)
                                .and_then(|id| usize::try_from(id).ok())
                            {
                                if replies.insert(id, resp).is_some() {
                                    report_error(
                                        errors,
                                        "dispatch",
                                        format!("duplicate response ID {id}"),
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            errors
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push(json!({
                                    "command": "dispatch",
                                    "error": e.to_string()
                                }));
                        }
                    }
                }
                for idx in batch {
                    let resp = replies.get(&idx).cloned().unwrap_or(json!({}));
                    let status = resp
                        .get("result")
                        .and_then(|r| r.get("structuredContent"))
                        .and_then(|c| c.get("status"))
                        .and_then(Value::as_str);
                    if status != Some("completed") {
                        errors
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(json!({
                                "command": "dispatch",
                                "unit": idx,
                                "response": resp
                            }));
                    }
                }
            });
            match handle {
                Ok(handle) => handles.push(handle),
                Err(e) => {
                    report_error(errors, "dispatch", format!("spawn worker {offset}: {e}"));
                    break;
                }
            }
        }
        for h in handles {
            if h.join().is_err() {
                report_error(errors, "dispatch", "dispatch worker panicked".into());
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn review_units(
    axiom: &[String],
    workers: usize,
    repo: &Path,
    store: &Path,
    store_str: &str,
    repo_str: &str,
    env: &BTreeMap<String, String>,
    calls: &Path,
    errors: &Mutex<Vec<Value>>,
    deadline: Option<Instant>,
    timed_out: &AtomicBool,
) -> usize {
    let reviewed_total = Mutex::new(0usize);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for offset in 0..workers {
            let reviewed_total = &reviewed_total;
            let handle = std::thread::Builder::new().spawn_scoped(scope, move || {
                let mut local = 0usize;
                for idx in (0..UNIT_COUNT).filter(|i| i % workers == offset) {
                    if timed_out.load(Ordering::SeqCst) {
                        break;
                    }
                    let unit = format!("u{idx:03}");
                    let mut pack_argv = axiom.to_vec();
                    pack_argv.extend([
                        "orch".into(),
                        "--store".into(),
                        store_str.to_owned(),
                        "--json".into(),
                        "review-pack".into(),
                        unit.clone(),
                        "--repo".into(),
                        repo_str.to_owned(),
                    ]);
                    let pack = execute(
                        &pack_argv,
                        repo,
                        env,
                        calls,
                        errors,
                        "review_pack",
                        None,
                        deadline,
                    );
                    if pack.status == "timeout" {
                        timed_out.store(true, Ordering::SeqCst);
                        break;
                    }
                    if pack.exit_code != 0 {
                        continue;
                    }
                    let tree = serde_json::from_str::<Value>(&pack.stdout)
                        .ok()
                        .and_then(|v| v.get("tree").and_then(Value::as_str).map(str::to_owned));
                    let Some(tree) = tree else {
                        errors
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(json!({
                                "command": "scripted_review",
                                "unit": unit,
                                "error": "missing tree in review-pack output"
                            }));
                        continue;
                    };
                    let verdict = store
                        .join("reports")
                        .join(format!("{unit}.scripted-verdict.json"));
                    if let Err(error) = write_json(
                        &verdict,
                        &json!({"unit": unit, "tree": tree, "verdict": "pass", "findings": []}),
                    ) {
                        report_error(errors, "scripted_review", error);
                        continue;
                    }
                    let mut rev_argv = axiom.to_vec();
                    rev_argv.extend([
                        "orch".into(),
                        "--store".into(),
                        store_str.to_owned(),
                        "--json".into(),
                        "review".into(),
                        unit,
                        "--repo".into(),
                        repo_str.to_owned(),
                        "--reviewer".into(),
                        "chronos:reviewer".into(),
                        "--verdict-file".into(),
                        strip_verbatim_prefix(&verdict),
                    ]);
                    let rev = execute(
                        &rev_argv,
                        repo,
                        env,
                        calls,
                        errors,
                        "scripted_review",
                        None,
                        deadline,
                    );
                    if rev.status == "timeout" {
                        timed_out.store(true, Ordering::SeqCst);
                        break;
                    }
                    if rev.exit_code == 0 {
                        local += 1;
                    }
                }
                *reviewed_total.lock().unwrap_or_else(|e| e.into_inner()) += local;
            });
            match handle {
                Ok(handle) => handles.push(handle),
                Err(e) => {
                    report_error(
                        errors,
                        "scripted_review",
                        format!("spawn worker {offset}: {e}"),
                    );
                    break;
                }
            }
        }
        for h in handles {
            if h.join().is_err() {
                report_error(errors, "scripted_review", "review worker panicked".into());
            }
        }
    });
    reviewed_total
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
}
