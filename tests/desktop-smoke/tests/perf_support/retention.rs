use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Component, Path},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("UTC time")
            .as_millis(),
    )
    .expect("UTC milliseconds fit u64")
}

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn drop_count(bytes: &[u8]) -> Option<u64> {
    let count: u64 = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?.parse().ok()?;
    (bytes == format!("{count}\n").as_bytes()).then_some(count)
}

pub fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &dst.join(e.file_name()))?;
        } else {
            fs::copy(e.path(), dst.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn read_path(dir: &Path, value: &Value, expected: &[&str]) -> Option<Vec<u8>> {
    let rel = Path::new(value.as_str()?);
    let mut parts = rel.components();
    for item in expected {
        if !matches!(parts.next(), Some(Component::Normal(s)) if s == *item) {
            return None;
        }
    }
    if !matches!(parts.next(), Some(Component::Normal(_))) || parts.next().is_some() {
        return None;
    }
    fs::read(dir.join(rel)).ok()
}

fn jsonl(bytes: &[u8]) -> Option<Vec<Value>> {
    let records = std::str::from_utf8(bytes)
        .ok()?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (!records.is_empty()).then_some(records)
}

pub fn load_violations(dir: &Path, phase: &str, m: &Value, check_quiet: bool) -> Vec<String> {
    let Some((start, end)) = m["start_ms"]
        .as_u64()
        .zip(m["end_ms"].as_u64())
        .filter(|(start, end)| start <= end)
    else {
        return vec!["invalid load window".into()];
    };
    let Some(bytes) = read_path(dir, &m["load"], &["raw", phase]) else {
        return vec!["missing or invalid load file".into()];
    };
    let Some(samples) = jsonl(&bytes) else {
        return vec!["invalid load JSONL".into()];
    };
    let mut previous = None;
    let mut problems = Vec::new();
    for sample in samples {
        let Some(at) = sample["utc_ms"].as_u64() else {
            return vec!["invalid load timestamp".into()];
        };
        let Some(procs) = sample["plan_b"].as_array() else {
            return vec!["invalid load process list".into()];
        };
        if !sample["system_cpu_pct"]
            .as_f64()
            .is_some_and(|cpu| (0.0..=100.0).contains(&cpu))
            || !sample["app_cpu_pct"]
                .as_f64()
                .is_some_and(|cpu| cpu.is_finite() && cpu >= 0.0)
            || procs.iter().any(|p| {
                !p["pid"].as_u64().is_some_and(|pid| pid > 0)
                    || !p["name"].as_str().is_some_and(|name| !name.is_empty())
            })
        {
            problems.push("invalid load CPU or process data".into());
        }
        if let Some(prev) = previous {
            if at
                .checked_sub(prev)
                .is_none_or(|diff| diff == 0 || diff > 2000)
            {
                problems.push("load gap or timestamps out of order".into());
            }
        } else if at > start || start - at > 2000 {
            problems.push("load gap at window start".into());
        }
        if check_quiet && !procs.is_empty() {
            problems.push(format!("Plan B process in load window: {procs:?}"));
        }
        previous = Some(at);
    }
    if previous.is_none_or(|last| last < end || last - end > 2000) {
        problems.push("load gap at window end".into());
    }
    if m["load_sha256"].as_str() != Some(hash(&bytes).as_str()) {
        problems.push("load sha256 differs".into());
    }
    problems
}

pub fn log_violations(dir: &Path, gate: &str, m: &Value, raw: &[Value]) -> Vec<String> {
    let Some(refs) = m["logs"].as_array().filter(|r| !r.is_empty()) else {
        return if gate == "exe_size" {
            Vec::new()
        } else {
            vec!["missing app log".into()]
        };
    };
    let mut frames: HashMap<String, usize> = HashMap::new();
    let mut events = HashMap::new();
    let mut pixels = HashMap::new();
    let mut starts = Vec::new();
    let mut problems = Vec::new();
    let source = super::plan::event_source(m["view"].as_str().unwrap_or_default()).map(Value::from);
    for reference in refs {
        let Some(bytes) = read_path(dir, &reference["path"], &["raw", "final", "logs"]) else {
            problems.push("missing app log".into());
            continue;
        };
        if reference["sha256"].as_str() != Some(hash(&bytes).as_str()) {
            problems.push("app log sha256 differs".into());
        }
        let count_path = Path::new(reference["path"].as_str().unwrap()).with_extension("drops");
        let count_bytes = fs::read(dir.join(count_path)).ok();
        match count_bytes.as_deref().and_then(drop_count) {
            Some(0) => {}
            Some(n) => problems.push(format!("void: app log dropped {n} records; rerun F3")),
            None => problems.push("missing or invalid app drop counter".into()),
        }
        if count_bytes.as_deref().and_then(drop_count) != reference["dropped"].as_u64()
            || count_bytes.as_deref().map(hash).as_deref() != reference["drops_sha256"].as_str()
        {
            problems.push("app drop counter differs from results".into());
        }
        let Some(records) = jsonl(&bytes) else {
            problems.push("invalid app log JSONL".into());
            continue;
        };
        for v in records {
            match v["t"].as_str() {
                Some("frame") if gate == "frame" => {
                    *frames.entry(v.to_string()).or_default() += 1;
                }
                Some("event") if gate == "event_to_pixel" && v.get("source") == source.as_ref() => {
                    if let (Some(seq), Some(at)) = (v["seq"].as_u64(), v["at_us"].as_u64()) {
                        if events.insert(seq, at).is_some() {
                            problems.push(format!("duplicate event {seq} in app log"));
                        }
                    }
                }
                Some("pixel") if gate == "event_to_pixel" && v.get("source") == source.as_ref() => {
                    if let (Some(seq), Some(latency)) =
                        (v["seq"].as_u64(), v["latency_us"].as_u64())
                    {
                        if pixels.insert(seq, latency).is_some() {
                            problems.push(format!("duplicate pixel {seq} in app log"));
                        }
                    }
                }
                Some("interactive") if gate == "cold_start" => {
                    starts.push(v["since_start_us"].as_u64());
                }
                _ => {}
            }
        }
    }
    let matches = match gate {
        "frame" => raw.iter().all(|v| {
            frames.get_mut(&v.to_string()).is_some_and(|remaining| {
                if let Some(n) = remaining.checked_sub(1) {
                    *remaining = n;
                    true
                } else {
                    false
                }
            })
        }),
        "event_to_pixel" => raw.iter().all(|v| {
            v.get("source") == source.as_ref() && v["seq"].as_u64().is_some_and(|seq| {
                events.remove(&seq) == v["at_us"].as_u64()
                    && v["at_us"].is_u64()
                    && pixels.remove(&seq) == v["latency_us"].as_u64()
                    && v["latency_us"].is_u64()
            })
        }),
        "cold_start" => raw.iter().map(|v| v["since_start_us"].as_u64()).eq(starts),
        _ => true,
    };
    if !matches {
        problems.push("raw sample missing from app log".into());
    }
    problems
}

pub fn attach(
    dir: &Path,
    phase: &str,
    m: &mut Value,
    start: u64,
    end: u64,
    app_pids: &[u32],
    logs: &[String],
) {
    let monitor = std::env::var_os("AXIOM_PERF_SYSTEM_LOAD").expect("F3 load sampler is required");
    let deadline = Instant::now() + Duration::from_secs(2);
    let file = loop {
        let text = fs::read_to_string(&monitor).expect("read F3 load sampler");
        let records = text
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'))
            .map(|line| serde_json::from_str::<Value>(line).expect("parse F3 load sample"))
            .collect::<Vec<_>>();
        if records
            .last()
            .and_then(|r| r["utc_ms"].as_u64())
            .is_some_and(|at| at >= end)
        {
            break records;
        }
        assert!(
            Instant::now() < deadline,
            "load sampler has no sample at window end"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let first = file
        .iter()
        .rposition(|r| r["utc_ms"].as_u64().unwrap() <= start)
        .expect("load sampler has no sample at window start");
    let last = file
        .iter()
        .position(|r| r["utc_ms"].as_u64().unwrap() >= end)
        .unwrap();
    let samples: Vec<_> = file[first..=last]
        .iter()
        .map(|sample| {
            let app_cpu: f64 = app_pids
                .iter()
                .filter_map(|pid| sample["app_cpu"].get(pid.to_string()))
                .map(|value| value.as_f64().expect("app CPU percentage"))
                .sum();
            json!({"utc_ms":sample["utc_ms"],"system_cpu_pct":sample["system_cpu_pct"],
            "app_cpu_pct":app_cpu,"plan_b":sample["plan_b"]})
        })
        .collect();
    let scenario = m["scenario"].as_str().unwrap();
    let rel = super::results::write_raw(dir, phase, &format!("{scenario}.load.jsonl"), &samples);
    m["start_ms"] = json!(start);
    m["end_ms"] = json!(end);
    m["load_sha256"] = json!(hash(&fs::read(dir.join(&rel)).unwrap()));
    m["load"] = json!(rel);
    m["logs"] = json!(logs
        .iter()
        .map(|name| {
            let path = format!("raw/final/logs/{name}.jsonl");
            let bytes = fs::read(dir.join(&path)).unwrap_or_else(|e| panic!("{path}: {e}"));
            let drops_path = dir.join(&path).with_extension("drops");
            let drops = fs::read(&drops_path).unwrap_or_else(|e| panic!("{}: {e}", drops_path.display()));
            let count = drop_count(&drops).expect("valid archived perf drop count");
            assert_eq!(count, 0, "void: app log dropped {count} records; rerun F3");
            json!({"path":path,"sha256":hash(&bytes),"dropped":count,"drops_sha256":hash(&drops)})
        })
        .collect::<Vec<_>>());
    let mut progress = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("measurements.jsonl"))
        .expect("open performance progress trace");
    writeln!(progress, "{m}").expect("write performance progress trace");
}
