use super::{
    host::{host_record, platform_info},
    proc_exec::default_repo_root,
    scorer::score_metrics,
    stats::{
        finite_number, measured_fractions, now_unix_secs, path_anchor, sha256_hex, summarize,
        to_posix, write_json, FRACTION_FIELDS,
    },
    workload::measure_workload,
};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default)]
pub struct MeasureOptions {
    pub axiom: Vec<String>,
    pub out: PathBuf,
    pub repeats: usize,
    pub workers: usize,
    pub method: Value,
    pub scorer_path: Option<PathBuf>,
    pub tariff_path: Option<PathBuf>,
    pub claim: Option<Value>,
    pub repo_root: Option<PathBuf>,
}

pub fn harness_script(repo_root: Option<&Path>) -> Result<Value, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut files = Vec::new();
    let mut content = Vec::new();
    let exe_bytes = fs::read(&exe).map_err(|e| format!("read {}: {e}", exe.display()))?;
    let exe_name = exe
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "axiom".into());
    content.extend_from_slice(exe_name.as_bytes());
    content.push(0);
    content.extend_from_slice(&exe_bytes);
    content.push(0);
    files.push(format!("bin/{exe_name}"));

    if let Some(root) = repo_root {
        let fake_codex = root.join("tests/fakes/fake_codex.py");
        if fake_codex.is_file() {
            let bytes =
                fs::read(&fake_codex).map_err(|e| format!("read {}: {e}", fake_codex.display()))?;
            content.extend_from_slice(b"fake_codex.py\0");
            content.extend_from_slice(&bytes);
            content.push(0);
            files.push("tests/fakes/fake_codex.py".into());
        }
    }
    Ok(json!({
        "path": "axiom bench",
        "files": files,
        "sha256": sha256_hex(&content),
    }))
}

pub fn measure(opts: &MeasureOptions) -> Result<Value, String> {
    if opts.repeats < 1 || opts.workers < 1 {
        return Err("positive repeats and workers required".into());
    }
    let mut settings = opts.method.as_object().cloned().unwrap_or_default();
    for field in FRACTION_FIELDS {
        settings.remove(field);
    }
    let timeout_error =
        || "run_timeout_s must be null or a positive representable duration".to_owned();
    let timeout = match settings
        .entry("run_timeout_s".to_owned())
        .or_insert(Value::Null)
    {
        Value::Null => None,
        other => Some(
            finite_number(Some(other))
                .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
                .filter(|duration| {
                    !duration.is_zero() && Instant::now().checked_add(*duration).is_some()
                })
                .ok_or_else(timeout_error)?,
        ),
    };

    fs::create_dir_all(&opts.out).map_err(|e| format!("{}: {e}", opts.out.display()))?;
    let out = fs::canonicalize(&opts.out).unwrap_or_else(|_| opts.out.clone());
    let repo_root = opts.repo_root.clone().or_else(default_repo_root);
    let (host, os, cpu) = platform_info();
    let observed: Map<String, Value> = [
        ("host", json!(host)),
        ("os", json!(os)),
        ("cpu", json!(cpu)),
        ("disk", json!(path_anchor(&out))),
        ("repeats", json!(opts.repeats)),
        ("workers", json!(opts.workers)),
        ("unit_count", json!(150)),
        ("scenario", json!("150-unit-v1")),
        ("interleaved", json!(false)),
        ("error_count", json!(0)),
        ("work_count", json!(0)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();

    settings
        .entry("toolchain")
        .or_insert_with(|| json!("unknown"));
    settings
        .entry("warm_or_cold")
        .or_insert_with(|| json!("fresh store; OS cache uncontrolled"));
    settings
        .entry("decision_threshold")
        .or_insert_with(|| json!(0.05));
    settings
        .entry("noise_floor")
        .or_insert_with(|| json!(0.01));

    let claim_text = settings
        .remove("claim")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "compare equal engine work against frozen baseline limits".into());
    let claim = opts
        .claim
        .clone()
        .unwrap_or_else(|| json!({"text": claim_text, "written_at": now_unix_secs()}));
    let checklist = settings.remove("checklist").unwrap_or_else(|| json!({}));

    let observed_keys: BTreeSet<&str> = observed.keys().map(String::as_str).collect();
    let mut declared = vec![json!("claim"), json!("checklist")];
    let mut extra_keys: Vec<String> = settings
        .keys()
        .filter(|k| !observed_keys.contains(k.as_str()))
        .cloned()
        .collect();
    extra_keys.sort();
    for key in extra_keys {
        declared.push(json!(format!("method.{key}")));
    }
    for (k, v) in observed {
        settings.insert(k, v);
    }

    let script = harness_script(repo_root.as_deref())?;
    let registration = json!({
        "claim": claim,
        "script": script,
        "method": Value::Object(settings.clone()),
        "checklist": checklist,
        "declared": declared,
    });
    let registration_path = out.join("registration.json");
    {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&registration_path)
            .map_err(|e| format!("{}: {e}", registration_path.display()))?;
        serde_json::to_writer_pretty(&mut file, &registration)
            .map_err(|e| format!("{}: {e}", registration_path.display()))?;
        file.write_all(b"\n")
            .map_err(|e| format!("{}: {e}", registration_path.display()))?;
    }

    let errors = Mutex::new(Vec::<Value>::new());
    let scorer_file = opts
        .scorer_path
        .clone()
        .or_else(|| repo_root.as_ref().map(|r| r.join("tools/ab/score.py")));
    let tariff_file = opts.tariff_path.clone().or_else(|| {
        scorer_file
            .as_ref()
            .and_then(|p| p.parent())
            .map(|dir| dir.join("tariff.json"))
    });
    let scorer_ready = match (&scorer_file, &tariff_file) {
        (Some(sf), Some(tf)) if sf.is_file() && tf.is_file() => true,
        (Some(sf), _) if !sf.is_file() => {
            errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
                "command": "score import",
                "error": format!("missing scorer: {}", sf.display())
            }));
            false
        }
        (_, Some(tf)) if !tf.is_file() => {
            errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
                "command": "score import",
                "error": format!("missing tariff: {}", tf.display())
            }));
            false
        }
        _ => {
            errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
                "command": "score import",
                "error": "scorer path could not be resolved"
            }));
            false
        }
    };

    let mut samples: BTreeMap<String, (Vec<f64>, String)> = BTreeMap::new();
    let mut runs = Vec::with_capacity(opts.repeats);
    let mut unknown_usage = Vec::new();
    let mut work_count: u64 = 0;

    for index in 0..opts.repeats {
        let run_dir = out.join(format!("run-{index:03}"));
        fs::create_dir(&run_dir).map_err(|e| format!("{}: {e}", run_dir.display()))?;
        let host = host_record();
        let current_hash = harness_script(repo_root.as_deref())?
            .get("sha256")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mut record = Map::new();
        record.insert("started_at".into(), json!(now_unix_secs()));
        record.insert("host".into(), host);
        record.insert("script_sha256".into(), json!(current_hash));
        record.insert(
            "claim_text".into(),
            claim.get("text").cloned().unwrap_or(Value::Null),
        );
        record.insert(
            "artifacts".into(),
            json!(to_posix(Path::new(&format!("run-{index:03}")))),
        );

        let deadline = timeout
            .map(|duration| {
                Instant::now()
                    .checked_add(duration)
                    .ok_or_else(timeout_error)
            })
            .transpose()?;
        match measure_workload(
            &opts.axiom,
            &run_dir,
            opts.workers,
            repo_root.as_deref(),
            &errors,
            deadline,
        ) {
            Err(()) => {
                record.insert("status".into(), json!("timeout"));
            }
            Ok(workload) => {
                record.insert("serial_ms".into(), json!(workload.serial_ms));
                record.insert("component_ms".into(), json!(workload.component_ms));
                record.insert("end_to_end_ms".into(), json!(workload.end_to_end_ms));
                for (name, (vals, unit)) in workload.samples {
                    samples
                        .entry(name)
                        .or_insert_with(|| (Vec::new(), unit))
                        .0
                        .extend(vals);
                }
                if scorer_ready {
                    let sf = scorer_file.as_ref().unwrap();
                    let tf = tariff_file.as_ref().unwrap();
                    match score_metrics(sf, tf, &workload.store, &errors) {
                        Ok((scored_metrics, scored, verified)) => {
                            let _ = write_json(&run_dir.join("score.json"), &scored);
                            if let Some(arr) = scored.get("unknown_usage").and_then(Value::as_array)
                            {
                                unknown_usage.extend(arr.iter().cloned());
                            }
                            record.insert("score".into(), scored);
                            work_count = work_count
                                .checked_add(verified)
                                .ok_or_else(|| "work_count overflow".to_owned())?;
                            for (name, (vals, unit)) in scored_metrics {
                                samples
                                    .entry(name)
                                    .or_insert_with(|| (Vec::new(), unit))
                                    .0
                                    .extend(vals);
                            }
                        }
                        Err(e) => {
                            errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
                                "command": "score",
                                "error": e
                            }));
                        }
                    }
                }
            }
        }
        record.insert("finished_at".into(), json!(now_unix_secs()));
        let after_hash = harness_script(repo_root.as_deref())?
            .get("sha256")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if after_hash != record.get("script_sha256").and_then(Value::as_str).unwrap_or("") {
            errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
                "command": "harness",
                "error": "script hash changed during run"
            }));
        }
        runs.push(Value::Object(record));
    }

    let final_errors = errors.into_inner().unwrap_or_else(|e| e.into_inner());
    settings.insert("work_count".into(), json!(work_count));
    settings.insert("error_count".into(), json!(final_errors.len()));
    let (serial_frac, share_frac) = measured_fractions(&runs);
    settings.insert(
        "serial_fraction".into(),
        serial_frac.map(Value::from).unwrap_or(Value::Null),
    );
    settings.insert(
        "end_to_end_share".into(),
        share_frac.map(Value::from).unwrap_or(Value::Null),
    );

    let mut metrics_obj = Map::new();
    for (name, (vals, unit)) in samples {
        metrics_obj.insert(name, summarize(&vals, &unit)?);
    }
    let data = json!({
        "version": 1,
        "method": Value::Object(settings),
        "claim": claim,
        "script": script,
        "metrics": Value::Object(metrics_obj),
        "errors": final_errors,
        "runs": runs,
        "unknown_usage": unknown_usage,
        "checklist": checklist,
        "declared": declared,
    });
    write_json(&out.join("results.json"), &data)?;
    Ok(data)
}
