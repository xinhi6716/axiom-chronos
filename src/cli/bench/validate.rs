use super::stats::{
    exact_u64, finite_number, is_close, json_pointer, measured_fractions, summarize, TIMING_METRICS,
};
use super::{
    scorer::SCORE_METRICS,
    workload::{ORCH_READS, UNIT_COUNT},
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const CHECKLIST_FIELDS: [(&str, &[&str]); 7] = [
    ("limiter", &["method.limiter", "method.profile_artifact"]),
    (
        "tuning",
        &["method.tuning", "method.toolchain", "method.warm_or_cold"],
    ),
    ("limits", &["method.serial_fraction", "method.workers"]),
    ("errors", &["method.error_count", "errors"]),
    (
        "repeats",
        &[
            "method.repeats",
            "method.interleaved",
            "method.order",
            "runs",
        ],
    ),
    (
        "end_to_end",
        &["method.end_to_end_share", "metrics.end_to_end_ms.samples"],
    ),
    ("work", &["method.work_count", "method.unit_count"]),
];

fn dedup(reasons: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for r in reasons {
        if seen.insert(r.clone()) {
            out.push(r);
        }
    }
    out
}

pub fn validate(data: &Value) -> Vec<String> {
    let mut reasons = Vec::new();
    let Some(root) = data.as_object() else {
        return vec!["result must be an object".into()];
    };
    if root.get("version") != Some(&json!(1)) {
        reasons.push("unsupported result version".into());
    }
    let Some(method) = root.get("method").and_then(Value::as_object) else {
        reasons.push("method must be an object".into());
        return dedup(reasons);
    };
    for field in [
        "host",
        "os",
        "cpu",
        "disk",
        "toolchain",
        "warm_or_cold",
        "limiter",
        "tuning",
        "profile_artifact",
        "scenario",
    ] {
        match method.get(field).and_then(Value::as_str) {
            Some(s) if !s.trim().is_empty() => {
                if s.trim().eq_ignore_ascii_case("unknown") {
                    reasons.push(format!("method.{field} is unknown"));
                }
            }
            _ => reasons.push(format!("method.{field} is required")),
        }
    }
    let repeats = method.get("repeats").and_then(Value::as_i64);
    if repeats.is_none_or(|r| r < 5) {
        reasons.push("at least five repeats are required".into());
    }
    for field in [
        "error_count",
        "work_count",
        "decision_threshold",
        "noise_floor",
        "serial_fraction",
        "workers",
        "unit_count",
        "end_to_end_share",
    ] {
        if finite_number(method.get(field)).is_none() {
            reasons.push(format!("method.{field} is required and finite"));
        }
    }
    let err_zero = finite_number(method.get("error_count")).is_some_and(|v| v == 0.0);
    let errors_empty = root
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    if !err_zero || !errors_empty {
        reasons.push("errors are missing or nonzero".into());
    }
    if finite_number(method.get("work_count")).is_none_or(|v| v <= 0.0) {
        reasons.push("no confirmed work inside timed region".into());
    }
    if let Some(unknown) = root.get("unknown_usage") {
        if unknown.as_array().is_none_or(|a| !a.is_empty()) {
            reasons.push("unknown usage is unbounded".into());
        }
    }
    for field in ["decision_threshold", "noise_floor"] {
        if let Some(v) = finite_number(method.get(field)) {
            if !(0.0..=1.0).contains(&v) {
                reasons.push(format!("invalid {field}"));
            }
        }
    }
    let workers_ok =
        finite_number(method.get("workers")).is_some_and(|w| w >= 1.0 && w.fract() == 0.0);
    if !workers_ok {
        reasons.push("Amdahl needs integer workers >= 1".into());
    }
    if let Some(kind) = method.get("speedup_kind") {
        if !matches!(kind.as_str(), Some("parallel" | "component")) {
            reasons.push("speedup_kind must be parallel or component".into());
        }
    }
    if method.contains_key("speedup_kind") || method.contains_key("claimed_speedup") {
        if finite_number(method.get("claimed_speedup")).is_none_or(|c| c <= 1.0) {
            reasons.push("a speedup claim requires a finite claimed_speedup greater than 1".into());
        }
    }

    validate_checklist(data, root, &mut reasons);
    validate_metrics(root, repeats, &mut reasons);

    let (Some(claim), Some(script)) = (
        root.get("claim").and_then(Value::as_object),
        root.get("script").and_then(Value::as_object),
    ) else {
        reasons.push("claim and script must be objects".into());
        return dedup(reasons);
    };
    let claim_text = claim
        .get("text")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let claim_written = finite_number(claim.get("written_at"));
    if claim_text.is_none() || claim_written.is_none() {
        reasons.push("preregistered claim is missing".into());
    }
    let digest = script.get("sha256").and_then(Value::as_str);
    let digest_ok = digest.is_some_and(|d| {
        d.len() == 64
            && d.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    if !digest_ok {
        reasons.push("script sha256 is missing or malformed".into());
    }

    let Some(runs) = root
        .get("runs")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
    else {
        reasons.push("runs are missing".into());
        return dedup(reasons);
    };
    if repeats.is_none_or(|r| runs.len() as i64 != r) {
        reasons.push("run count disagrees with repeats".into());
    }
    if method.get("scenario").and_then(Value::as_str) == Some("150-unit-v1") {
        validate_workload(data, runs, &mut reasons);
    } else {
        reasons.push("unsupported benchmark scenario".into());
    }

    let declared: Vec<&str> = match root.get("declared") {
        None => Vec::new(),
        Some(Value::Array(arr)) => {
            let Some(strs) = arr.iter().map(Value::as_str).collect::<Option<Vec<_>>>() else {
                reasons.push("declared evidence paths must be a list of strings".into());
                return dedup(reasons);
            };
            strs
        }
        Some(_) => {
            reasons.push("declared evidence paths must be a list of strings".into());
            return dedup(reasons);
        }
    };

    let (measured_serial, measured_share) = measured_fractions(runs);
    for (field, measured) in [
        ("serial_fraction", measured_serial),
        ("end_to_end_share", measured_share),
    ] {
        let path = format!("method.{field}");
        let actual = finite_number(method.get(field));
        if declared.contains(&path.as_str())
            || measured.is_none()
            || actual.is_none()
            || !is_close(actual.unwrap(), measured.unwrap())
        {
            reasons.push(format!(
                "method.{field} requires measured per-run timing evidence"
            ));
        }
    }

    if runs.iter().all(Value::is_object) {
        for (field, metric_name) in TIMING_METRICS {
            let unit_ok = json_pointer(data, &format!("metrics.{metric_name}.unit"))
                .and_then(Value::as_str)
                == Some("ms");
            let samples_ok = json_pointer(data, &format!("metrics.{metric_name}.samples"))
                .and_then(Value::as_array)
                .is_some_and(|samples| {
                    samples.len() == runs.len()
                        && samples.iter().zip(runs.iter()).all(|(s, r)| {
                            match (finite_number(Some(s)), finite_number(r.get(field))) {
                                (Some(a), Some(b)) => a == b,
                                _ => false,
                            }
                        })
                });
            if !unit_ok || !samples_ok {
                reasons.push(format!(
                    "{metric_name}: samples must match per-run timing evidence"
                ));
            }
        }
    }

    validate_runs(
        runs,
        method,
        claim_text,
        claim_written,
        digest,
        &mut reasons,
    );
    dedup(reasons)
}

fn validate_workload(data: &Value, runs: &[Value], reasons: &mut Vec<String>) {
    let expected_ids: BTreeSet<String> = (0..UNIT_COUNT)
        .map(|index| format!("u{index:03}"))
        .collect();
    let expected_work = runs
        .len()
        .checked_mul(UNIT_COUNT)
        .and_then(|n| u64::try_from(n).ok());
    if data["method"]["unit_count"].as_u64() != Some(UNIT_COUNT as u64)
        || expected_work.is_none()
        || exact_u64(data["method"].get("work_count")) != expected_work
    {
        reasons
            .push("work_count must account for 150 distinct verified units in every repeat".into());
    }
    for run in runs {
        let eligible = run["verified_units"].as_array().is_some_and(|ids| {
            ids.len() == UNIT_COUNT
                && ids
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .eq(expected_ids.iter().map(String::as_str))
        });
        if !eligible || run["score"]["finished"] != json!(true) {
            reasons.push(
                "each repeat requires 150 distinct verified units and a finished score".into(),
            );
        }
    }
    let metric_units = SCORE_METRICS
        .into_iter()
        .map(|(name, unit)| (name.to_owned(), unit))
        .chain(
            TIMING_METRICS
                .into_iter()
                .map(|(_, name)| (name.to_owned(), "ms")),
        )
        .chain(
            ORCH_READS
                .into_iter()
                .map(|(name, _)| (format!("orch_{name}_ms"), "ms")),
        )
        .chain([("orch_map_ms".to_owned(), "ms")]);
    for (name, unit) in metric_units {
        let metric = &data["metrics"][&name];
        if metric["unit"].as_str() != Some(unit)
            || !metric["samples"].as_array().is_some_and(|raw| {
                if name == "ready_to_start_s" {
                    raw.len() >= runs.len()
                } else {
                    raw.len() == runs.len()
                }
            })
        {
            reasons.push(format!(
                "{name}: required workload metric and per-repeat raw samples"
            ));
        }
    }
}

fn validate_checklist(
    data: &Value,
    root: &serde_json::Map<String, Value>,
    reasons: &mut Vec<String>,
) {
    let checklist = root.get("checklist").and_then(Value::as_object);
    for (question, fields) in CHECKLIST_FIELDS {
        let answer = checklist
            .and_then(|c| c.get(question))
            .and_then(Value::as_object);
        let text_ok = answer
            .and_then(|a| a.get("answer"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !text_ok {
            reasons.push(format!("checklist.{question} lacks an answer"));
            continue;
        }
        let evidence = answer
            .and_then(|a| a.get("evidence"))
            .and_then(Value::as_array);
        let evidence_ok = evidence.is_some_and(|items| {
            let strs: Option<Vec<&str>> = items.iter().map(Value::as_str).collect();
            strs.is_some_and(|list| {
                list.contains(&fields[0])
                    && list.iter().all(|item| {
                        fields.contains(item)
                            && json_pointer(data, item).is_some_and(|v| !v.is_null())
                    })
            })
        });
        if !evidence_ok {
            reasons.push(format!(
                "checklist.{question} requires evidence for {}",
                fields[0]
            ));
        }
    }
}

fn validate_metrics(
    root: &serde_json::Map<String, Value>,
    repeats: Option<i64>,
    reasons: &mut Vec<String>,
) {
    match root.get("metrics").and_then(Value::as_object) {
        None => reasons.push("metrics are missing".into()),
        Some(metrics) if metrics.is_empty() => reasons.push("metrics are missing".into()),
        Some(metrics) => {
            for (name, metric) in metrics {
                let Some(mobj) = metric.as_object() else {
                    reasons.push(format!("{name}: metric must be an object"));
                    continue;
                };
                let parsed_samples: Option<Vec<f64>> = mobj
                    .get("samples")
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty())
                    .and_then(|arr| {
                        arr.iter()
                            .map(|x| finite_number(Some(x)).filter(|&v| v >= 0.0))
                            .collect()
                    });
                let Some(samples) = parsed_samples else {
                    reasons.push(format!("{name}: finite nonnegative raw samples required"));
                    continue;
                };
                if let Some(rep) = repeats {
                    if (samples.len() as i64) < rep {
                        reasons.push(format!("{name}: missing raw samples"));
                    }
                }
                let unit = mobj.get("unit").and_then(Value::as_str).unwrap_or("");
                if let Ok(expected) = summarize(&samples, unit) {
                    for field in ["p50", "p95", "p99", "spread"] {
                        let actual = finite_number(mobj.get(field));
                        let exp = finite_number(expected.get(field));
                        if actual.zip(exp).is_none_or(|(a, e)| !is_close(a, e)) {
                            reasons.push(format!("{name}: inconsistent or missing {field}"));
                        }
                    }
                }
                if unit.is_empty() {
                    reasons.push(format!("{name}: unit required"));
                }
            }
        }
    }
}

fn validate_runs(
    runs: &[Value],
    method: &serde_json::Map<String, Value>,
    claim_text: Option<&str>,
    claim_written: Option<f64>,
    digest: Option<&str>,
    reasons: &mut Vec<String>,
) {
    for run in runs {
        let Some(robj) = run.as_object() else {
            reasons.push("run must be an object".into());
            continue;
        };
        match robj.get("status").and_then(Value::as_str) {
            Some("timeout") => reasons.push("benchmark repeat timed out".into()),
            Some("failed") => reasons.push("benchmark repeat failed".into()),
            _ => {}
        }
        let start = finite_number(robj.get("started_at"));
        if start.is_none() || claim_written.is_none() || claim_written.unwrap() > start.unwrap() {
            reasons.push("claim written after first sample".into());
        }
        if robj.get("claim_text").and_then(Value::as_str) != claim_text {
            reasons.push("claim changed after preregistration".into());
        }
        if robj.get("script_sha256").and_then(Value::as_str) != digest {
            reasons.push("script hash changed between runs".into());
        }
        let Some(host) = robj.get("host").and_then(Value::as_object) else {
            reasons.push("host load or core count is unknown".into());
            continue;
        };
        let Some(cores) = finite_number(host.get("cores")).filter(|&c| c >= 1.0) else {
            reasons.push("host load or core count is unknown".into());
            continue;
        };
        let windows_load = host.contains_key("cpu_busy_cores");
        let load = finite_number(host.get(if windows_load {
            "cpu_busy_cores"
        } else {
            "load_1m"
        }));
        let window = finite_number(host.get("cpu_sample_seconds"));
        let bad_load = load.is_none_or(|l| l < 0.0)
            || (windows_load
                && (load.is_none_or(|l| l > cores) || window.is_none_or(|w| w <= 0.0)));
        if bad_load {
            if let Some(unavailable) = host.get("cpu_load_unavailable").and_then(Value::as_str) {
                reasons.push(format!("host load unavailable: {unavailable}"));
            } else {
                reasons.push("host load or core count is unknown".into());
            }
        } else if load.unwrap() > cores / 2.0
            && method.get("interleaved") != Some(&Value::Bool(true))
        {
            reasons.push("busy machine".into());
        }
    }
}
