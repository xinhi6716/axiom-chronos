use super::{
    provenance::{alternating_runs, scoring_fingerprint, validate_unit_sources},
    stats::{
        exact_u64, finite_number, measured_fractions, now_unix_secs, sha256_hex, summarize,
        to_posix, write_json,
    },
    validate::validate,
};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub const LIMITS_PATH: &str = "tools/bench/limits.json";

pub fn repeat_order_len(repeats: usize) -> Result<usize, String> {
    if repeats < 5 {
        return Err("at least five repeats are required".into());
    }
    let count = repeats.checked_mul(2).ok_or("repeat count overflow")?;
    std::alloc::Layout::array::<String>(count)
        .and_then(|_| std::alloc::Layout::array::<Value>(repeats))
        .map_err(|e| format!("repeats cannot be represented: {e}"))?;
    Ok(count)
}

pub fn inconclusive(reasons: Vec<String>) -> Value {
    json!({
        "verdict": "inconclusive",
        "passed": false,
        "reasons": reasons,
    })
}

pub fn compare(base: &Value, change: &Value, limits: &Value, require_faster: bool) -> Value {
    let mut reasons: Vec<String> = validate(base)
        .into_iter()
        .map(|x| format!("base: {x}"))
        .chain(validate(change).into_iter().map(|x| format!("change: {x}")))
        .collect();
    if !reasons.is_empty() {
        return inconclusive(reasons);
    }

    for field in [
        "scenario",
        "unit_count",
        "workers",
        "warm_or_cold",
        "host",
        "os",
        "cpu",
        "disk",
        "run_timeout_s",
    ] {
        let bv = base["method"].get(field).unwrap_or(&Value::Null);
        let cv = change["method"].get(field).unwrap_or(&Value::Null);
        if bv != cv {
            reasons.push(format!("unlike scenarios: {field}"));
        }
    }
    if base["script"]["sha256"] != change["script"]["sha256"] {
        reasons.push("script differs between sides".into());
    }
    if base["claim"]["text"] != change["claim"]["text"] {
        reasons.push("claim differs between sides".into());
    }
    if limits.get("version") != Some(&json!(1))
        || !limits.get("metrics").is_some_and(Value::is_object)
    {
        reasons.push("invalid frozen limits".into());
    }
    let base_metrics = base["metrics"].as_object().unwrap();
    let change_metrics = change["metrics"].as_object().unwrap();
    if base_metrics.keys().any(|k| !change_metrics.contains_key(k)) {
        reasons.push("change dropped a baseline metric".into());
    }

    let mut claims: Vec<(String, f64)> = Vec::new();
    for side in [&base["method"], &change["method"]] {
        if let Some(c) = finite_number(side.get("claimed_speedup")) {
            let kind = side
                .get("speedup_kind")
                .and_then(Value::as_str)
                .unwrap_or("parallel")
                .to_owned();
            claims.push((kind, c));
        }
    }
    let mut claimed: Option<f64> = None;
    if !claims.is_empty() {
        if claims.len() == 2 && (claims[0].0 != claims[1].0 || claims[0].1 != claims[1].1) {
            reasons.push("speedup claim differs between sides".into());
        }
        let (kind, val) = claims.last().unwrap().clone();
        claimed = Some(val);
        let serial = base["method"]["serial_fraction"].as_f64().unwrap();
        let share = base["method"]["end_to_end_share"].as_f64().unwrap();
        let workers = change["method"]["workers"].as_f64().unwrap();
        let fraction = if kind == "component" {
            1.0 - share
        } else {
            serial + (1.0 - serial) / workers
        };
        if fraction > 0.0 && val > 1.0 / fraction + 1e-12 {
            reasons.push(format!(
                "claimed {kind} speedup exceeds Amdahl bound {}",
                1.0 / fraction
            ));
        }
    }

    let mut details = Map::new();
    let mut faster = false;
    let mut slower = false;
    let limit_metrics = limits.get("metrics").and_then(Value::as_object);
    let base_noise_floor = base["method"]["noise_floor"].as_f64().unwrap();
    let change_noise_floor = change["method"]["noise_floor"].as_f64().unwrap();
    let base_threshold = base["method"]["decision_threshold"].as_f64().unwrap();
    let change_threshold = change["method"]["decision_threshold"].as_f64().unwrap();

    for (name, current) in change_metrics {
        let Some(rule) = limit_metrics
            .and_then(|m| m.get(name))
            .and_then(Value::as_object)
        else {
            reasons.push(format!("{name}: no frozen direction/budget"));
            continue;
        };
        let Some(dir) = rule.get("direction").and_then(Value::as_str) else {
            reasons.push(format!("{name}: no frozen direction/budget"));
            continue;
        };
        if dir != "lower" && dir != "higher" {
            reasons.push(format!("{name}: no frozen direction/budget"));
            continue;
        }
        let higher = dir == "higher";
        let cur_p95 = current["p95"].as_f64().unwrap();
        if !base_metrics.contains_key(name) {
            let Some(budget) = finite_number(rule.get("absolute")) else {
                reasons.push(format!("{name}: new work requires an absolute budget"));
                continue;
            };
            if (higher && cur_p95 < budget) || (!higher && cur_p95 > budget) {
                slower = true;
            }
            details.insert(
                name.clone(),
                json!({"absolute": rule.get("absolute").cloned().unwrap(), "change": cur_p95}),
            );
            continue;
        }
        let previous = &base_metrics[name];
        if previous["unit"] != current["unit"] {
            reasons.push(format!("{name}: unlike units"));
            continue;
        }
        let before = previous["p50"].as_f64().unwrap();
        let after = current["p50"].as_f64().unwrap();
        let ratio = if before != 0.0 {
            Some(after / before)
        } else if after == 0.0 {
            Some(1.0)
        } else {
            None
        };
        let prev_spread = previous["spread"].as_f64().unwrap();
        let cur_spread = current["spread"].as_f64().unwrap();
        let noise = prev_spread
            .max(cur_spread)
            .max(before * base_noise_floor.max(change_noise_floor));
        let improvement = if higher {
            after - before
        } else {
            before - after
        };
        let threshold = before * base_threshold.max(change_threshold);
        let prev_samples: Vec<f64> = previous["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let cur_samples: Vec<f64> = current["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let base_min = prev_samples.iter().copied().fold(f64::INFINITY, f64::min);
        let base_max = prev_samples
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let change_min = cur_samples.iter().copied().fold(f64::INFINITY, f64::min);
        let change_max = cur_samples
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let separated = if higher {
            change_min > base_max
        } else {
            change_max < base_min
        };
        let improved = separated && improvement > noise.max(threshold);
        faster |= improved;
        if name == "end_to_end_ms" {
            if let Some(c) = claimed {
                if higher || !improved || after <= 0.0 || c > before / after + 1e-12 {
                    reasons.push("claimed speedup lacks measured end-to-end support".into());
                }
            }
        }
        let limit = finite_number(rule.get(if higher { "min_ratio" } else { "max_ratio" }));
        match limit {
            None => reasons.push(format!("{name}: invalid frozen ratio limit")),
            Some(l) if l <= 0.0 => reasons.push(format!("{name}: invalid frozen ratio limit")),
            Some(l) => match ratio {
                None => slower = true,
                Some(r) if (higher && r < l) || (!higher && r > l) => slower = true,
                _ => {}
            },
        }
        if let Some(abs_budget) = finite_number(rule.get("absolute")) {
            if (higher && cur_p95 < abs_budget) || (!higher && cur_p95 > abs_budget) {
                slower = true;
            }
        }
        details.insert(
            name.clone(),
            json!({
                "base": before,
                "change": after,
                "ratio": ratio,
                "noise": noise,
                "base_range": [base_min, base_max],
                "change_range": [change_min, change_max],
            }),
        );
    }

    if !reasons.is_empty() {
        return inconclusive(reasons);
    }
    let verdict = if slower {
        "slower"
    } else if faster {
        "faster"
    } else {
        "no measurable difference"
    };
    json!({
        "verdict": verdict,
        "passed": !slower && (faster || !require_faster),
        "claim": change["claim"]["text"],
        "metrics": Value::Object(details),
        "reasons": [],
    })
}

pub fn combine(parts: &[Value], order: &[String]) -> Result<Value, String> {
    if parts.is_empty() {
        return Err("cannot combine empty parts".into());
    }
    let mut data = parts[0].clone();
    let mut runs = Vec::new();
    let mut errors = Vec::new();
    let mut unknown_usage = Vec::new();
    let mut work_count: u64 = 0;
    let mut min_written = f64::INFINITY;
    let mut metric_names = BTreeSet::new();

    for part in parts {
        if scoring_fingerprint(part) != scoring_fingerprint(&data) {
            return Err("scoring inputs changed between repeats".into());
        }
        if let Some(r) = part.get("runs").and_then(Value::as_array) {
            runs.extend(r.iter().cloned());
        }
        if let Some(e) = part.get("errors").and_then(Value::as_array) {
            errors.extend(e.iter().cloned());
        }
        if let Some(u) = part.get("unknown_usage").and_then(Value::as_array) {
            unknown_usage.extend(u.iter().cloned());
        }
        let part_work = exact_u64(part.get("method").and_then(|m| m.get("work_count")))
            .ok_or_else(|| "invalid work_count in part".to_owned())?;
        work_count = work_count
            .checked_add(part_work)
            .ok_or_else(|| "work_count overflow while combining runs".to_owned())?;
        if let Some(w) = finite_number(part.get("claim").and_then(|c| c.get("written_at"))) {
            min_written = min_written.min(w);
        }
        if let Some(m) = part.get("metrics").and_then(Value::as_object) {
            for k in m.keys() {
                metric_names.insert(k.clone());
            }
        }
    }

    let (serial_frac, share_frac) = measured_fractions(&runs);
    let run_count = runs.len();
    let error_count = errors.len();
    data["runs"] = Value::Array(runs);
    data["errors"] = Value::Array(errors);
    data["unknown_usage"] = Value::Array(unknown_usage);
    if let Some(method) = data.get_mut("method").and_then(Value::as_object_mut) {
        method.insert("repeats".into(), json!(run_count));
        method.insert("interleaved".into(), json!(true));
        method.insert("error_count".into(), json!(error_count));
        method.insert("work_count".into(), json!(work_count));
        method.insert(
            "serial_fraction".into(),
            serial_frac.map(Value::from).unwrap_or(Value::Null),
        );
        method.insert(
            "end_to_end_share".into(),
            share_frac.map(Value::from).unwrap_or(Value::Null),
        );
        method.insert("order".into(), json!(order));
    }
    if min_written.is_finite() {
        if let Some(claim) = data.get_mut("claim").and_then(Value::as_object_mut) {
            claim.insert("written_at".into(), json!(min_written));
        }
    }

    let mut metrics = Map::new();
    for name in metric_names {
        let mut combined_samples = Vec::new();
        let mut unit: Option<String> = None;
        for part in parts {
            if let Some(m) = part
                .get("metrics")
                .and_then(Value::as_object)
                .and_then(|ms| ms.get(&name))
                .and_then(Value::as_object)
            {
                if unit.is_none() {
                    unit = m.get("unit").and_then(Value::as_str).map(str::to_owned);
                }
                if let Some(arr) = m.get("samples").and_then(Value::as_array) {
                    for v in arr {
                        let n = finite_number(Some(v))
                            .ok_or_else(|| format!("{name}: non-finite sample"))?;
                        combined_samples.push(n);
                    }
                }
            }
        }
        let u = unit.unwrap_or_default();
        metrics.insert(name, summarize(&combined_samples, &u)?);
    }
    data["metrics"] = Value::Object(metrics);
    Ok(data)
}

pub fn run_gate_with<F>(
    base: &[String],
    change: &[String],
    base_tree: &Path,
    out: &Path,
    repeats: usize,
    method: &Value,
    mut measure_fn: F,
) -> Result<Value, String>
where
    F: FnMut(&[String], &Path, usize, &Value, &Value) -> Result<Value, String>,
{
    let order_len = repeat_order_len(repeats)?;
    let mut base_parts = Vec::new();
    let mut change_parts = Vec::new();
    let mut order = Vec::new();
    base_parts
        .try_reserve_exact(repeats)
        .map_err(|e| format!("cannot allocate base repeats: {e}"))?;
    change_parts
        .try_reserve_exact(repeats)
        .map_err(|e| format!("cannot allocate change repeats: {e}"))?;
    order
        .try_reserve_exact(order_len)
        .map_err(|e| format!("cannot allocate repeat order: {e}"))?;
    let limits_path = base_limits_path(base_tree)?;
    let frozen = fs::read(&limits_path).map_err(|e| format!("{}: {e}", limits_path.display()))?;
    let limits: Value =
        serde_json::from_slice(&frozen).map_err(|e| format!("invalid base limits.json: {e}"))?;

    let mut settings = method.as_object().cloned().unwrap_or_default();
    let claim_text = settings
        .remove("claim")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "compare equal engine work against frozen baseline limits".into());
    let claim = json!({"text": claim_text, "written_at": now_unix_secs()});
    let settings_val = Value::Object(settings);

    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;

    for index in 0..repeats {
        for (side, cmd_argv) in [("base", base), ("change", change)] {
            order.push(side.to_owned());
            let sub_name = format!("{index:03}-{side}");
            let mut part = measure_fn(cmd_argv, &out.join(&sub_name), 1, &settings_val, &claim)?;
            if let Some(runs) = part.get_mut("runs").and_then(Value::as_array_mut) {
                for run in runs {
                    if let Some(art) = run
                        .get("artifacts")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                    {
                        run["artifacts"] = json!(to_posix(&Path::new(&sub_name).join(art)));
                    }
                }
            }
            if let Some(m) = part.get_mut("method").and_then(Value::as_object_mut) {
                m.insert("interleaved".into(), json!(true));
            }
            if side == "base" {
                base_parts.push(part);
            } else {
                change_parts.push(part);
            }
        }
    }

    let combined_base = combine(&base_parts, &order)?;
    let combined_change = combine(&change_parts, &order)?;
    let pair_reasons = alternating_runs(&combined_base, &combined_change);
    let mut result = if pair_reasons.is_empty() {
        compare(&combined_base, &combined_change, &limits, false)
    } else {
        inconclusive(pair_reasons)
    };
    let after_bytes = base_limits_path(base_tree).and_then(|path| {
        if path != limits_path {
            return Err("base limits moved during run".into());
        }
        fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    });
    if after_bytes.as_ref() != Ok(&frozen) {
        result = inconclusive(vec!["base limits changed during run".into()]);
    }
    if let Some(obj) = result.as_object_mut() {
        obj.insert("limits_sha256".into(), json!(sha256_hex(&frozen)));
        obj.insert("order".into(), json!(order));
    }
    write_json(&out.join("base.json"), &combined_base)?;
    write_json(&out.join("change.json"), &combined_change)?;
    write_json(&out.join("gate.json"), &result)?;
    Ok(result)
}

pub fn performance_unit(unit: &Value, root: &Path, base_tree: Option<&Path>) -> Value {
    let run = || -> Result<Value, Vec<String>> {
        let root =
            fs::canonicalize(root).map_err(|e| vec![format!("performance evidence: {e}")])?;
        let Some(base_tree) = base_tree else {
            return Err(vec!["--base-tree is required for --validate-unit".into()]);
        };
        let Some(unit_obj) = unit.as_object() else {
            return Err(vec!["performance evidence: unit must be an object".into()]);
        };
        if unit_obj.contains_key("limits") {
            return Err(vec!["performance unit cannot supply limits".into()]);
        }
        let limits_file = base_limits_path(base_tree).map_err(|e| vec![e])?;
        if limits_file.starts_with(&root) {
            return Err(vec![
                "limits must be inside the base tree and outside the evidence root".into(),
            ]);
        }
        let frozen =
            fs::read(&limits_file).map_err(|e| vec![format!("performance evidence: {e}")])?;
        let limits: Value = serde_json::from_slice(&frozen)
            .map_err(|e| vec![format!("performance evidence: {e}")])?;

        let mut paths: BTreeMap<&str, PathBuf> = BTreeMap::new();
        for key in ["baseline", "after", "profile"] {
            let rel = unit_obj
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| vec![format!("performance evidence: missing {key}")])?;
            let resolved = fs::canonicalize(root.join(rel))
                .map_err(|_| vec![format!("{key} artifact missing or outside evidence root")])?;
            let meta = fs::metadata(&resolved)
                .map_err(|_| vec![format!("{key} artifact missing or outside evidence root")])?;
            if !resolved.starts_with(&root) || !meta.is_file() || meta.len() == 0 {
                return Err(vec![format!(
                    "{key} artifact missing or outside evidence root"
                )]);
            }
            paths.insert(key, resolved);
        }

        let read = |path: &Path| {
            fs::read(path)
                .map_err(|e| vec![format!("performance evidence {}: {e}", path.display())])
        };
        let parse = |bytes: &[u8]| {
            serde_json::from_slice::<Value>(bytes)
                .map_err(|e| vec![format!("performance evidence: {e}")])
        };
        let baseline_bytes = read(&paths["baseline"])?;
        let after_bytes = read(&paths["after"])?;
        let baseline = parse(&baseline_bytes)?;
        let after = parse(&after_bytes)?;

        let mut reasons: Vec<String> = Vec::new();
        for (side, item) in [("baseline", &baseline), ("after", &after)] {
            for r in validate(item) {
                reasons.push(format!("{side}: {r}"));
            }
        }
        if paths["baseline"] == paths["after"] || baseline_bytes == after_bytes {
            reasons.push("baseline and after must be distinct measurements".into());
        }
        reasons.extend(alternating_runs(&baseline, &after));
        for (side, item) in [("baseline", &baseline), ("after", &after)] {
            if let Err(e) = validate_unit_sources(item, &paths[side], &root) {
                reasons.push(format!("{side}: {e}"));
            }
        }
        let profile_bytes = read(&paths["profile"])?;
        let profile = serde_json::from_slice::<Value>(&profile_bytes).ok();
        if !profile.is_some_and(|value| {
            value["version"] == json!(1)
                && value["baseline_results_sha256"] == json!(sha256_hex(&baseline_bytes))
                && value["limiter"] == baseline["method"]["limiter"]
                && ["source", "observation"].into_iter().all(|key| {
                    value["evidence"][key]
                        .as_str()
                        .is_some_and(|v| !v.trim().is_empty())
                })
        }) {
            reasons.push("profile provenance must bind the limiter to the baseline results digest and name its evidence".into());
        }
        for (side, item) in [("baseline", &baseline), ("after", &after)] {
            let prof_rel = item
                .get("method")
                .and_then(|m| m.get("profile_artifact"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let prof_resolved = if prof_rel.is_empty() {
                None
            } else {
                fs::canonicalize(root.join(prof_rel)).ok()
            };
            if prof_resolved.as_ref() != Some(&paths["profile"]) {
                reasons.push(format!("{side}: profile does not match limiter artifact"));
            }
        }
        if !reasons.is_empty() {
            return Err(reasons);
        }
        let require_faster = match unit_obj.get("require_faster") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                return Err(vec![
                    "performance evidence: require_faster must be boolean".into()
                ])
            }
        };
        let mut result = compare(&baseline, &after, &limits, require_faster);
        if let Some(obj) = result.as_object_mut() {
            obj.insert("limits_sha256".into(), json!(sha256_hex(&frozen)));
            for key in ["baseline", "after", "profile"] {
                obj.insert(key.into(), unit_obj[key].clone());
            }
        }
        Ok(result)
    };
    match run() {
        Ok(val) => val,
        Err(reasons) => inconclusive(reasons),
    }
}

fn base_limits_path(base_tree: &Path) -> Result<PathBuf, String> {
    let tree = fs::canonicalize(base_tree)
        .map_err(|e| format!("base tree {}: {e}", base_tree.display()))?;
    let path = tree.join(LIMITS_PATH);
    let resolved = fs::canonicalize(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if resolved != path {
        return Err("limits must be inside the base tree at its fixed limits path".into());
    }
    Ok(resolved)
}

pub fn find_tree(executable: &Path) -> Result<PathBuf, String> {
    let abs = if executable.is_absolute() {
        executable.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(executable)
    };
    let resolved = fs::canonicalize(&abs).unwrap_or(abs);
    for parent in resolved.ancestors().skip(1) {
        if parent.join(LIMITS_PATH).is_file() {
            return Ok(parent.to_path_buf());
        }
    }
    Err("base tree cannot be located; pass --base-tree from the base checkout".into())
}
