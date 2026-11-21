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

pub struct WorkloadOutput {
    pub store: PathBuf,
    pub samples: BTreeMap<String, (Vec<f64>, String)>,
    pub serial_ms: f64,
    pub component_ms: f64,
    pub end_to_end_ms: f64,
}

fn generate_store(
    root: &Path,
    axiom: &[String],
    repo_root: Option<&Path>,
    errors: &Mutex<Vec<Value>>,
    deadline: Option<Instant>,
) -> Result<(PathBuf, PathBuf, BTreeMap<String, String>, PathBuf), ()> {
    let home = root.join("home");
    let repo = root.join("repo");
    let store = home.join("orchestrate/bench");
    let _ = fs::create_dir_all(repo.join("src"));
    for name in ["reports", "receipts", "briefs"] {
        let _ = fs::create_dir_all(store.join(name));
    }
    let env = isolated_env(&home, &store, repo_root);
    let calls = root.join("calls.jsonl");
    let call = |argv: &[String], label: &str| -> Result<(), ()> {
        let row = execute(argv, &repo, &env, &calls, errors, label, None, deadline);
        if row.status == "timeout" {
            Err(())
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
    let _ = fs::write(
        &check_script,
        "import pathlib,sys\npaths = [pathlib.Path(sys.argv[1])] if len(sys.argv)>1 else sorted(pathlib.Path('src').glob('u*.rs'))\nassert paths\nassert all(p.read_text(encoding='utf-8') == 'fake-written\\n' for p in paths)\nprint('verified',len(paths))\n",
    );
    let verify = format!(
        "\"{}\" \"{}\"",
        python_exe(),
        strip_verbatim_prefix(&check_script)
    );
    let mut rows = vec!["id\ttrack\tstate\tbranch\tpr\tsha\tbrief".to_owned()];
    let mut lib_mods = Vec::with_capacity(150);
    for index in 0..150 {
        let unit = format!("u{index:03}");
        let _ = fs::write(
            repo.join(format!("src/{unit}.rs")),
            format!("pub fn {unit}() -> u32 {{ {index} }}\n"),
        );
        let brief = store.join("briefs").join(format!("{unit}.md"));
        let _ = fs::write(
            &brief,
            format!(
                "GOAL verify synthetic {unit}\nRISK trivial\nSCOPE src/{unit}.rs\nVERIFY {verify} src/{unit}.rs\nFAKE_WRITE src/{unit}.rs\nFAKE_DELAY_MS 10\n"
            ),
        );
        rows.push(format!(
            "{unit}\tbench\tpending\t\t\t\t{}",
            strip_verbatim_prefix(&brief)
        ));
        lib_mods.push(format!("mod {unit};"));
    }
    let _ = fs::write(store.join("units.tsv"), rows.join("\n") + "\n");
    let _ = fs::write(
        repo.join("modules.md"),
        format!(
            "# Synthetic benchmark\n\n## bench\nPURPOSE verify synthetic work\nPATHS src/\nDEPENDS none\nCONTRACT 150 synthetic units\nACCEPT check.py `{verify}`\n"
        ),
    );
    let _ = fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname=\"bench-coupled\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
    );
    let _ = fs::write(repo.join("src/lib.rs"), lib_mods.join("\n") + "\n");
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
    repo_root: Option<&Path>,
    errors: &Mutex<Vec<Value>>,
    deadline: Option<Instant>,
) -> Result<WorkloadOutput, ()> {
    let started = Instant::now();
    let (repo, store, env, calls) = generate_store(root, axiom, repo_root, errors, deadline)?;
    let store_str = strip_verbatim_prefix(&store);
    let repo_str = strip_verbatim_prefix(&repo);
    let mut samples: BTreeMap<String, (Vec<f64>, String)> = BTreeMap::new();

    let run_orch = |extra: &[&str], label: &str| -> Result<CallRow, ()> {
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
            Err(())
        } else {
            Ok(row)
        }
    };

    for (name, extra) in [
        ("status", vec!["status"]),
        ("unit_list", vec!["unit", "list"]),
        ("unit_counts", vec!["unit", "counts"]),
        ("ready", vec!["ready"]),
        ("map", vec!["map", "--repo", repo_str.as_str()]),
    ] {
        let row = run_orch(&extra, name)?;
        samples
            .entry(format!("orch_{name}_ms"))
            .or_insert_with(|| (Vec::new(), "ms".into()))
            .0
            .push(row.elapsed_ms);
    }
    run_orch(&["schedule", "claim", "bench"], "claim")?;

    let parallel_started = Instant::now();
    let timed_out = AtomicBool::new(false);
    dispatch_batches(
        axiom,
        workers,
        &repo,
        &repo_str,
        &env,
        &calls,
        errors,
        deadline,
        &timed_out,
    );
    if timed_out.load(Ordering::SeqCst) {
        return Err(());
    }
    let reviewed = review_units(
        axiom,
        workers,
        &repo,
        &store,
        &store_str,
        &repo_str,
        &env,
        &calls,
        errors,
        deadline,
        &timed_out,
    );
    if timed_out.load(Ordering::SeqCst) {
        return Err(());
    }
    let parallel_dur = parallel_started.elapsed();
    if reviewed == 150 {
        let _ = write_json(
            &store.join("scripted-review.json"),
            &json!({
                "units": reviewed,
                "model_calls": 0,
                "method": "deterministic synthetic passing verdicts; no Claude inference"
            }),
        );
    }
    let accept_row = run_orch(&["accept", "bench", "--repo", repo_str.as_str()], "accept")?;
    let total_dur = started.elapsed();
    let serial_ms = total_dur.saturating_sub(parallel_dur).as_secs_f64() * 1000.0;
    let component_ms = accept_row.elapsed_ms;
    let end_to_end_ms = total_dur.as_secs_f64() * 1000.0;
    samples.insert(TIMING_METRICS[0].1.into(), (vec![component_ms], "ms".into()));
    samples.insert(TIMING_METRICS[1].1.into(), (vec![end_to_end_ms], "ms".into()));
    if deadline.is_some_and(|dl| Instant::now() >= dl) {
        errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
            "command": "run",
            "status": "timeout"
        }));
        return Err(());
    }
    Ok(WorkloadOutput {
        store,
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
            handles.push(scope.spawn(move || {
                let batch: Vec<usize> = (0..150).filter(|i| i % workers == offset).collect();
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
                            if let Some(id) = resp.get("id").and_then(Value::as_u64) {
                                replies.insert(id as usize, resp);
                            }
                        }
                        Err(e) => {
                            errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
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
                        errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
                            "command": "dispatch",
                            "unit": idx,
                            "response": resp
                        }));
                    }
                }
            }));
        }
        for h in handles {
            let _ = h.join();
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
            handles.push(scope.spawn(move || {
                let mut local = 0usize;
                for idx in (0..150).filter(|i| i % workers == offset) {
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
                        errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
                            "command": "scripted_review",
                            "unit": unit,
                            "error": "missing tree in review-pack output"
                        }));
                        continue;
                    };
                    let verdict = store
                        .join("reports")
                        .join(format!("{unit}.scripted-verdict.json"));
                    if write_json(
                        &verdict,
                        &json!({"unit": unit, "tree": tree, "verdict": "pass", "findings": []}),
                    )
                    .is_err()
                    {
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
            }));
        }
        for h in handles {
            let _ = h.join();
        }
    });
    reviewed_total.into_inner().unwrap_or_else(|e| e.into_inner())
}
