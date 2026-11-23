mod gate;
mod host;
mod measure;
mod probe;
mod proc_exec;
mod provenance;
mod scorer;
mod stats;
mod validate;
mod workload;

pub use gate::{combine, compare, find_tree, performance_unit, run_gate_with, LIMITS_PATH};
pub use host::{host_record, host_record_with};
pub use measure::{measure, MeasureOptions};
pub use probe::{parallel_builds, validate_cargo_build_command};
pub use stats::{measured_fractions, summarize};
pub use validate::validate;

use serde_json::{json, Value};
use std::{fs, path::PathBuf};

fn arg_value(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn read_json_file(path: &PathBuf) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn command(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("gate") => gate_command(&args[1..]),
        Some("rustc-wrapper") => probe::rustc_wrapper_command(&args[1..]),
        Some("measure") => measure_command(&args[1..]),
        _ => measure_command(args),
    }
}

fn measure_command(args: &[String]) -> i32 {
    let run = || -> Result<i32, String> {
        let mut axiom_path: Option<PathBuf> = None;
        let mut out: Option<PathBuf> = None;
        let mut repeats: usize = 30;
        let mut workers: usize = 4;
        let mut method_path: Option<PathBuf> = None;
        let mut scorer_path: Option<PathBuf> = None;
        let mut tariff_path: Option<PathBuf> = None;
        let mut build_command: Option<Vec<String>> = None;

        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--axiom" => axiom_path = Some(PathBuf::from(arg_value(args, &mut i, "--axiom")?)),
                "--out" => out = Some(PathBuf::from(arg_value(args, &mut i, "--out")?)),
                "--repeats" => {
                    repeats = arg_value(args, &mut i, "--repeats")?
                        .parse()
                        .map_err(|_| "--repeats requires a positive integer".to_owned())?;
                }
                "--workers" => {
                    workers = arg_value(args, &mut i, "--workers")?
                        .parse()
                        .map_err(|_| "--workers requires a positive integer".to_owned())?;
                }
                "--method" => {
                    method_path = Some(PathBuf::from(arg_value(args, &mut i, "--method")?))
                }
                "--scorer" => {
                    scorer_path = Some(PathBuf::from(arg_value(args, &mut i, "--scorer")?))
                }
                "--tariff" => {
                    tariff_path = Some(PathBuf::from(arg_value(args, &mut i, "--tariff")?))
                }
                "--build-command" => {
                    let raw = arg_value(args, &mut i, "--build-command")?;
                    build_command =
                        Some(serde_json::from_str::<Vec<String>>(&raw).map_err(|e| {
                            format!("--build-command must be a JSON string array: {e}")
                        })?);
                }
                flag => return Err(format!("unrecognized option: {flag}")),
            }
            i += 1;
        }
        let axiom_path = axiom_path.ok_or_else(|| "--axiom is required".to_owned())?;
        let out = out.ok_or_else(|| "--out is required".to_owned())?;
        let method = match method_path {
            Some(ref p) => read_json_file(p)?,
            None => json!({}),
        };
        let repo_root = proc_exec::default_repo_root();
        let mut data = measure(&MeasureOptions {
            axiom: proc_exec::resolve_command(&axiom_path),
            out: out.clone(),
            repeats,
            workers,
            method,
            scorer_path,
            tariff_path,
            claim: None,
            repo_root: repo_root.clone(),
        })?;
        if let Some(build_argv) = build_command {
            let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
            let probe = parallel_builds(
                &build_argv,
                &out.join("build-probe"),
                workers,
                &exe,
                repo_root.as_deref(),
            )?;
            if let Some(obj) = data.as_object_mut() {
                obj.insert("build_probe".into(), probe);
            }
            stats::write_json(&out.join("results.json"), &data)?;
        }
        let error_count = data
            .get("errors")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let probe_failed = data
            .get("build_probe")
            .and_then(|p| p.get("passed"))
            .and_then(Value::as_bool)
            == Some(false);
        println!(
            "{}",
            json!({
                "results": out.join("results.json").to_string_lossy(),
                "errors": error_count,
            })
        );
        Ok(if error_count > 0 || probe_failed {
            1
        } else {
            0
        })
    };
    match run() {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("axiom bench: {msg}");
            2
        }
    }
}

fn gate_command(args: &[String]) -> i32 {
    let mut base: Option<PathBuf> = None;
    let mut change: Option<PathBuf> = None;
    let mut base_tree: Option<PathBuf> = None;
    let mut out = PathBuf::from("bench-results");
    let mut repeats: usize = 30;
    let mut workers: Option<usize> = None;
    let mut method_path: Option<PathBuf> = None;
    let mut scorer_path: Option<PathBuf> = None;
    let mut tariff_path: Option<PathBuf> = None;
    let mut validate_unit: Option<PathBuf> = None;

    let parse = (|| -> Result<(), String> {
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--base" => base = Some(PathBuf::from(arg_value(args, &mut i, "--base")?)),
                "--change" => change = Some(PathBuf::from(arg_value(args, &mut i, "--change")?)),
                "--base-tree" => {
                    base_tree = Some(PathBuf::from(arg_value(args, &mut i, "--base-tree")?))
                }
                "--out" => out = PathBuf::from(arg_value(args, &mut i, "--out")?),
                "--repeats" => {
                    repeats = arg_value(args, &mut i, "--repeats")?
                        .parse()
                        .map_err(|_| "--repeats requires an integer".to_owned())?;
                }
                "--workers" => {
                    workers = Some(
                        arg_value(args, &mut i, "--workers")?
                            .parse()
                            .map_err(|_| "--workers requires an integer".to_owned())?,
                    );
                }
                "--method" => {
                    method_path = Some(PathBuf::from(arg_value(args, &mut i, "--method")?))
                }
                "--scorer" => {
                    scorer_path = Some(PathBuf::from(arg_value(args, &mut i, "--scorer")?))
                }
                "--tariff" => {
                    tariff_path = Some(PathBuf::from(arg_value(args, &mut i, "--tariff")?))
                }
                "--validate-unit" => {
                    validate_unit = Some(PathBuf::from(arg_value(args, &mut i, "--validate-unit")?))
                }
                flag => return Err(format!("unrecognized option: {flag}")),
            }
            i += 1;
        }
        Ok(())
    })();

    if let Err(msg) = parse {
        eprintln!("axiom bench gate: {msg}");
        return 2;
    }

    let result = if let Some(unit_path) = validate_unit {
        match read_json_file(&unit_path) {
            Ok(unit) => {
                let root = unit_path
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("."));
                performance_unit(&unit, root, base_tree.as_deref())
            }
            Err(e) => gate::inconclusive(vec![e]),
        }
    } else {
        let (Some(base_path), Some(change_path)) = (base, change) else {
            eprintln!("axiom bench gate: --base, --change and at least five repeats are required");
            return 2;
        };
        if let Err(e) = gate::repeat_order_len(repeats) {
            eprintln!("axiom bench gate: {e}");
            return 2;
        }
        if let Some(workers) = workers {
            if let Err(e) = measure::validate_workers(workers) {
                eprintln!("axiom bench gate: {e}");
                return 2;
            }
        }
        let run = || -> Result<Value, String> {
            let tree = match base_tree {
                Some(t) => t,
                None => find_tree(&base_path)?,
            };
            let method = match method_path {
                Some(ref p) => read_json_file(p)?,
                None => json!({}),
            };
            let w = workers
                .or_else(|| {
                    method
                        .get("workers")
                        .and_then(Value::as_u64)
                        .and_then(|n| usize::try_from(n).ok())
                })
                .unwrap_or(4);
            measure::validate_workers(w)?;
            let repo_root = proc_exec::default_repo_root().or_else(|| Some(tree.clone()));
            let base_cmd = proc_exec::resolve_command(&base_path);
            let change_cmd = proc_exec::resolve_command(&change_path);
            run_gate_with(
                &base_cmd,
                &change_cmd,
                &tree,
                &out,
                repeats,
                &method,
                |cmd_argv, sub_out, sub_repeats, sub_method, claim| {
                    measure(&MeasureOptions {
                        axiom: cmd_argv.to_vec(),
                        out: sub_out.to_path_buf(),
                        repeats: sub_repeats,
                        workers: w,
                        method: sub_method.clone(),
                        scorer_path: scorer_path.clone(),
                        tariff_path: tariff_path.clone(),
                        claim: Some(claim.clone()),
                        repo_root: repo_root.clone(),
                    })
                },
            )
        };
        match run() {
            Ok(v) => v,
            Err(e) => gate::inconclusive(vec![e]),
        }
    };

    println!("{result}");
    if result.get("passed") == Some(&Value::Bool(true)) {
        0
    } else {
        1
    }
}
