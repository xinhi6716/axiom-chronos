mod common;

use axiom::cli::bench::{self, MeasureOptions};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

fn axiom_bin() -> &'static Path {
    static SNAPSHOT: std::sync::OnceLock<(tempfile::TempDir, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    let (_, path) = SNAPSHOT.get_or_init(|| {
        let dir = common::temp();
        let src = Path::new(env!("CARGO_BIN_EXE_axiom"));
        let dst = dir.path().join(src.file_name().unwrap());
        fs::copy(src, &dst).expect("snapshot axiom binary");
        (dir, dst)
    });
    path.as_path()
}

fn json_numeric_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(xf), Some(yf)) => (xf - yf).abs() <= 1e-12,
            _ => x == y,
        },
        (Value::Array(xs), Value::Array(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys.iter()).all(|(x, y)| json_numeric_eq(x, y))
        }
        (Value::Object(xm), Value::Object(ym)) => {
            xm.len() == ym.len()
                && xm
                    .iter()
                    .all(|(k, v)| ym.get(k).is_some_and(|yv| json_numeric_eq(v, yv)))
        }
        _ => a == b,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn vetted() -> Value {
    let mut data: Value =
        serde_json::from_str(include_str!("../tools/bench/fixtures/vetted.json")).unwrap();
    let units: Vec<_> = (0..150).map(|index| format!("u{index:03}")).collect();
    data["method"]["work_count"] = json!(750);
    data["script"]["scoring_inputs"] = json!({
        "scorer": {"sha256": sha256_hex(b"fixture scorer")},
        "tariff": {"sha256": sha256_hex(b"fixture tariff")},
    });
    for run in data["runs"].as_array_mut().unwrap() {
        run["verified_units"] = json!(units);
        run["score"] = json!({"finished": true});
    }
    for (name, value, unit) in [
        ("orch_unit_list_ms", 100.0, "ms"),
        ("orch_unit_counts_ms", 100.0, "ms"),
        ("orch_ready_ms", 100.0, "ms"),
        ("orch_map_ms", 100.0, "ms"),
        ("accept_throughput", 1.0, "accepts/s"),
        ("ready_to_start_p95_s", 0.1, "s"),
        ("ready_to_start_s", 0.1, "s"),
        ("codex_busy_share", 0.5, "ratio"),
        ("codex_mean_concurrency", 2.0, "workers"),
        ("codex_tokens_per_verified_unit", 20.0, "tokens/unit"),
        ("claude_tokens_per_verified_unit", 10.0, "tokens/unit"),
    ] {
        data["metrics"][name] = metric(&[value; 5]);
        data["metrics"][name]["unit"] = json!(unit);
    }
    data
}

fn metric(samples: &[f64]) -> Value {
    let mut ordered = samples.to_vec();
    ordered.sort_by(f64::total_cmp);
    let pick = |p: f64| -> f64 {
        let idx = ((p * ordered.len() as f64).ceil() as usize).saturating_sub(1);
        ordered[idx]
    };
    json!({
        "samples": samples,
        "p50": pick(0.50),
        "p95": pick(0.95),
        "p99": pick(0.99),
        "spread": ordered[ordered.len() - 1] - ordered[0],
        "unit": "ms",
    })
}

fn limits() -> Value {
    serde_json::from_str(include_str!("../tools/bench/limits.json")).unwrap()
}

fn write_limits(tree: &Path, rules: &Value) -> Vec<u8> {
    let path = tree.join("tools/bench/limits.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let bytes = serde_json::to_vec_pretty(rules).unwrap();
    fs::write(&path, &bytes).unwrap();
    bytes
}

fn run_axiom_bench(args: &[&str], home: &Path) -> (i32, Value, String) {
    common::enable_sandbox_fixtures();
    let mut cmd = axiom::base::proc::cmd(axiom_bin());
    common::set_home(&mut cmd, home);
    cmd.env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .arg("bench")
        .args(args);
    let output = cmd.output().expect("spawn axiom bench");
    let code = output.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let parsed = serde_json::from_slice::<Value>(&output.stdout)
        .unwrap_or_else(|_| json!({"verdict": "non_json", "passed": false, "stderr": stderr}));
    (code, parsed, stderr)
}

fn write_unit_evidence(root: &Path, mut baseline: Value, mut after: Value, profile: bool) {
    for (name, data, offset) in [("base", &mut baseline, 0), ("after", &mut after, 2)] {
        data["method"]["profile_artifact"] = json!("profile.txt");
        let registration = json!({
            "source": {"command": [name]},
            "method": {"scenario": data["method"]["scenario"]},
            "claim": data["claim"],
            "script": data["script"],
        });
        let dir = root.join(format!("{name}-measurements"));
        fs::create_dir_all(dir.join("scoring-inputs")).unwrap();
        fs::write(dir.join("scoring-inputs/scorer.py"), "fixture scorer").unwrap();
        fs::write(dir.join("scoring-inputs/tariff.json"), "fixture tariff").unwrap();
        let registration = registration.to_string();
        let digest = sha256_hex(registration.as_bytes());
        fs::write(dir.join("registration.json"), registration).unwrap();
        for (index, run) in data["runs"].as_array_mut().unwrap().iter_mut().enumerate() {
            let run_name = format!("run-{index:03}");
            let store = dir.join(&run_name).join("home/orchestrate/bench");
            fs::create_dir_all(&store).unwrap();
            let units = (0..150).map(|i| format!("u{i:03}\tverified\n")).collect::<String>();
            fs::write(store.join("units.tsv"), format!("id\tstate\n{units}")).unwrap();
            fs::write(dir.join(&run_name).join("score.json"), run["score"].to_string()).unwrap();
            run["artifacts"] = json!(format!("{name}-measurements/{run_name}"));
            run["registration_sha256"] = json!(digest);
            run["measurement_id"] = json!(sha256_hex(format!("{digest}/{run_name}").as_bytes()));
            let start = 101 + index * 4 + offset;
            run["started_at"] = json!(start);
            run["finished_at"] = json!(start + 1);
        }
        fs::write(root.join(format!("{name}.json")), data.to_string()).unwrap();
    }
    if profile {
        let bytes = fs::read(root.join("base.json")).unwrap();
        fs::write(root.join("profile.txt"), json!({
            "version": 1,
            "baseline_results_sha256": sha256_hex(&bytes),
            "limiter": baseline["method"]["limiter"],
            "evidence": {"source": "fixture profile", "observation": "parser dominates sampled stacks"},
        }).to_string()).unwrap();
    }
}

fn check_unit(baseline: Value, after: Value, profile: bool) -> (i32, Value) {
    let temp = common::temp();
    let root = temp.path();
    write_unit_evidence(root, baseline, after, profile);
    let unit_path = root.join("unit.json");
    fs::write(
        &unit_path,
        json!({"baseline": "base.json", "after": "after.json", "profile": "profile.txt"})
            .to_string(),
    )
    .unwrap();
    let repo = common::repo_root();
    let (code, val, _) = run_axiom_bench(
        &[
            "gate",
            "--validate-unit",
            unit_path.to_str().unwrap(),
            "--base-tree",
            repo.to_str().unwrap(),
        ],
        &root.join("home"),
    );
    (code, val)
}

fn write_fake_bench_scripts(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let fake_axiom = dir.join("fake_axiom.py");
    fs::write(
        &fake_axiom,
        r#"import csv, json, os, sys
from pathlib import Path
home = Path(os.environ["AXIOM_HOME"])
assert home == Path(os.environ["AXIOM_DATA_HOME"])
store = Path(os.environ["ORCH_STORE"])
args = sys.argv[1:]
if args == ["--version"]:
    print("axiom fake")
elif args == ["bridge"]:
    for line in sys.stdin:
        request = json.loads(line)
        print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": {
            "structuredContent": {"status": "completed", "state": "built"}}}), flush=True)
else:
    command = args[args.index("--json") + 1:]
    if command[0] == "init":
        store.mkdir(parents=True, exist_ok=True)
    if command[0] == "ready":
        print("deliberate fake failure", file=sys.stderr)
        sys.exit(7)
    if command[0] == "review-pack":
        print(json.dumps({"tree": "tree:fake"}))
        sys.exit(0)
    if command[0] == "accept":
        assert len(list((store / "reports").glob("*.scripted-verdict.json"))) == 150
        rows = list(csv.DictReader((store / "units.tsv").open(encoding="utf-8"), delimiter="\t"))
        for row in rows:
            row["state"] = "verified"
        with (store / "units.tsv").open("w", encoding="utf-8", newline="") as stream:
            writer = csv.DictWriter(stream, fieldnames=rows[0].keys(), delimiter="\t", lineterminator="\n")
            writer.writeheader()
            writer.writerows(rows)
    print(json.dumps({"status": "completed", "exit_code": 0}))
"#,
    )
    .unwrap();
    let fake_score = dir.join("fake_score.py");
    fs::write(
        &fake_score,
        r#"from pathlib import Path
from types import SimpleNamespace
def load_run(store_dir, logs_dir=None):
    root = Path(store_dir)
    assert len((root / "units.tsv").read_text(encoding="utf-8").splitlines()) == 151
    assert (root / "receipts").is_dir()
    events = [{"kind": "module_claimed", "module": "bench", "ts_ms": 1000}]
    events += [{"kind": "unit_state", "module": "bench", "unit": f"u{i:03}", "ts_ms": 1000} for i in range(150)]
    receipts = [{"unit": f"u{i:03}", "started_ms": 1100} for i in range(150)]
    return SimpleNamespace(events=events, receipts=receipts)
def score(run, tariff):
    assert tariff["models"] == {}
    return {"finished": True, "codex_busy_share": .5, "codex_mean_concurrency": 2,
            "ready_to_start_p95_s": .1, "accept_runs": 1, "wall_clock_s": 1,
            "codex_tokens": {"cached": 1000, "uncached": 1000, "output": 1000},
            "claude_tokens_per_verified_module": 10,
            "claude_tokens": {"input": 1500}, "unknown_usage": []}
"#,
    )
    .unwrap();
    let fake_build = dir.join("fake_build.py");
    fs::write(
        &fake_build,
        r#"import json, os, subprocess, sys, time
from pathlib import Path
root = Path(os.environ["BENCH_BUILD_LOG"]).parent
if len(sys.argv) > 1:
    (root / f"ready-{os.getpid()}").write_text("ready", encoding="utf-8")
    deadline = time.monotonic() + 10
    while len(list(root.glob("ready-*"))) < int(os.environ["BENCH_WORKERS"]):
        if time.monotonic() >= deadline:
            sys.exit(8)
        time.sleep(.005)
    time.sleep(.1)
else:
    wrapper = json.loads(os.environ["BENCH_RUSTC_WRAPPER"])
    sys.exit(subprocess.call(wrapper + [sys.executable, __file__, "rustc"]))
"#,
    )
    .unwrap();
    let tariff = dir.join("tariff.json");
    fs::write(&tariff, r#"{"models":{}}"#).unwrap();
    (fake_axiom, fake_score, fake_build, tariff)
}

#[test]
fn performance_unit_not_done_without_vetted_results() {
    let mut after = vetted();
    after["checklist"]["limiter"]["evidence"] = json!([]);
    let (code, got) = check_unit(vetted(), after, true);
    assert_eq!(got["verdict"], "inconclusive", "unvetted performance unit must refuse done");
    assert_eq!(got["passed"], false);
    assert_eq!(code, 1);
}

#[test]
fn performance_unit_without_profile_artifact_refused() {
    let (code, got) = check_unit(vetted(), vetted(), false);
    assert_eq!(got["verdict"], "inconclusive", "missing profile artifact must refuse done");
    assert_eq!(got["passed"], false);
    assert_eq!(code, 1);
}

#[test]
fn performance_unit_with_vetted_results_accepted() {
    let (code, got) = check_unit(vetted(), vetted(), true);
    assert_eq!(got["passed"], true, "complete performance evidence must pass");
    assert_eq!(code, 0);
}

#[test]
fn amdahl_claim_above_measured_bound_refused() {
    let mut after = vetted();
    after["method"]["claimed_speedup"] = json!(10);
    let (code, got) = check_unit(vetted(), after, true);
    assert_eq!(got["verdict"], "inconclusive", "impossible Amdahl speedup must be refused");
    assert_eq!(code, 1);
}

#[test]
fn checklist_without_evidence_refused() {
    let mut after = vetted();
    after["checklist"]["end_to_end"]["evidence"] = json!([]);
    let (code, got) = check_unit(vetted(), after, true);
    assert_eq!(got["verdict"], "inconclusive", "checklist text alone is insufficient");
    assert_eq!(code, 1);
}

#[test]
fn component_claim_above_amdahl_bound_refused() {
    let base = vetted();
    let mut change = vetted();
    change["method"]["speedup_kind"] = json!("component");
    change["method"]["claimed_speedup"] = json!(1.2);
    let (code, got) = check_unit(base.clone(), change.clone(), true);
    assert_eq!(
        got["verdict"], "inconclusive",
        "a component taking 10% cannot explain a 1.2x total speedup"
    );
    assert_eq!(code, 1);
    assert!(
        got["reasons"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| x.as_str().is_some_and(|s| s.contains("Amdahl")))),
        "component refusal must cite the Amdahl bound: {got}"
    );

    change["method"]["claimed_speedup"] = json!(1.0 / 0.9);
    let (_, got) = check_unit(base.clone(), change.clone(), true);
    assert!(
        got["reasons"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| x == "claimed speedup lacks measured end-to-end support")),
        "unmeasured component claim must fail support check: {got}"
    );

    for run in change["runs"].as_array_mut().unwrap() {
        run["serial_ms"] = json!(450);
        run["component_ms"] = json!(90);
        run["end_to_end_ms"] = json!(900);
    }
    change["metrics"]["orch_accept_ms"] = metric(&[90.0; 5]);
    change["metrics"]["end_to_end_ms"] = metric(&[900.0; 5]);
    let (code, got) = check_unit(base, change, true);
    assert_eq!(
        got["passed"], true,
        "a measured improvement at the component bound must pass: {got}"
    );
    assert_eq!(code, 0);
}

#[test]
fn gate_ignores_limits_in_change_tree() {
    let temp = common::temp();
    let root = temp.path();
    let base_tree = root.join("base");
    let change_tree = root.join("change");
    let mut full_limits: Value =
        serde_json::from_str(include_str!("../tools/bench/limits.json")).unwrap();
    let metric_name = "codex_tokens_per_verified_unit";
    full_limits["metrics"][metric_name]["max_ratio"] = json!(1.05);
    let frozen = write_limits(&base_tree, &full_limits);
    full_limits["metrics"][metric_name]["max_ratio"] = json!(99.0);
    write_limits(&change_tree, &full_limits);

    let make_fake_cli = |dir: &Path, output_tokens: u64| {
        let script = dir.join("fake_axiom.py");
        fs::write(
            &script,
            format!(
                r#"import csv, json, os, sys
from pathlib import Path
store = Path(os.environ["ORCH_STORE"])
args = sys.argv[1:]
if args == ["bridge"]:
    for line in sys.stdin:
        req = json.loads(line)
        print(json.dumps({{"jsonrpc":"2.0","id":req["id"],"result":{{"structuredContent":{{"status":"completed","state":"built"}}}}}}), flush=True)
else:
    cmd = args[args.index("--json") + 1:]
    if cmd[0] == "init":
        store.mkdir(parents=True, exist_ok=True)
        (store / "fake-codex-output.txt").write_text("{output_tokens}", encoding="utf-8")
    elif cmd[0] == "review-pack":
        print(json.dumps({{"tree":"tree:fake"}}))
        sys.exit(0)
    elif cmd[0] == "accept":
        rows = list(csv.DictReader((store / "units.tsv").open(encoding="utf-8"), delimiter="\t"))
        for r in rows:
            r["state"] = "verified"
        with (store / "units.tsv").open("w", encoding="utf-8", newline="") as s:
            w = csv.DictWriter(s, fieldnames=rows[0].keys(), delimiter="\t", lineterminator="\n")
            w.writeheader()
            w.writerows(rows)
    print(json.dumps({{"status":"completed","exit_code":0}}))
"#
            ),
        )
        .unwrap();
        script
    };

    let base_exe = make_fake_cli(&base_tree, 1000);
    let change_exe = make_fake_cli(&change_tree, 4000);
    let (_, fake_score, _, tariff) = write_fake_bench_scripts(root);
    let scorer = fs::read_to_string(&fake_score).unwrap();
    fs::write(
        &fake_score,
        scorer
            + r#"
fixture_load_run = load_run
fixture_score = score

def load_run(store_dir, logs_dir=None):
    run = fixture_load_run(store_dir, logs_dir)
    run.output_tokens = int((store_dir / "fake-codex-output.txt").read_text(encoding="utf-8"))
    return run

def score(run, tariff):
    result = fixture_score(run, tariff)
    result["codex_tokens"]["output"] = run.output_tokens
    return result
"#,
    )
    .unwrap();
    let mut method = vetted()["method"].clone();
    method["checklist"] = vetted()["checklist"].clone();
    method["claim"] = json!("compare base vs change");
    let method_path = root.join("method.json");
    fs::write(&method_path, serde_json::to_string_pretty(&method).unwrap()).unwrap();

    let out_dir = root.join("out");
    let (code, got, stderr) = run_axiom_bench(
        &[
            "gate",
            "--base",
            base_exe.to_str().unwrap(),
            "--change",
            change_exe.to_str().unwrap(),
            "--out",
            out_dir.to_str().unwrap(),
            "--repeats",
            "5",
            "--workers",
            "4",
            "--method",
            method_path.to_str().unwrap(),
            "--scorer",
            fake_score.to_str().unwrap(),
            "--tariff",
            tariff.to_str().unwrap(),
        ],
        &root.join("home"),
    );
    assert_eq!(
        got["verdict"], "slower",
        "change-tree limits must not excuse a regression: {got} stderr={stderr}"
    );
    assert_eq!(
        got["metrics"][metric_name]["ratio"], json!(2.0),
        "the fake scorer must provide a stable twofold token regression"
    );
    assert_eq!(code, 1, "slower verdict must exit 1");
    assert_eq!(
        got["limits_sha256"],
        json!(sha256_hex(&frozen)),
        "gate must pin the base tree limits SHA-256"
    );
    let order = got["order"].as_array().cloned().unwrap_or_default();
    let expected_order: Vec<Value> = (0..5)
        .flat_map(|_| [json!("base"), json!("change")])
        .collect();
    assert_eq!(order, expected_order, "gate must alternate base and change");
}

#[test]
fn rust_bench_matches_python_on_fixtures() {
    let temp = common::temp();
    let root = temp.path();
    let repo = common::repo_root();
    for removed in [
        "tools/bench/bench.py",
        "tools/bench/gate.py",
        "tools/bench/compiler.py",
        "tools/bench/test_bench.py",
    ] {
        assert!(
            !repo.join(removed).exists(),
            "{removed} must be deleted after the Rust port"
        );
    }

    let py_ref: Value =
        serde_json::from_str(include_str!("../tools/bench/fixtures/python_reference.json"))
            .unwrap();
    let (fake_axiom, fake_score, fake_build, tariff) = write_fake_bench_scripts(root);

    let mut method = vetted()["method"].clone();
    method["checklist"] = vetted()["checklist"].clone();
    let method_path = root.join("method.json");
    fs::write(&method_path, serde_json::to_string_pretty(&method).unwrap()).unwrap();

    let rust_out = root.join("rust-out");
    let build_cmd = json!([common::python(), fake_build.to_str().unwrap()]).to_string();
    let (rust_code, rust_cli, rust_err) = run_axiom_bench(
        &[
            "--axiom",
            fake_axiom.to_str().unwrap(),
            "--out",
            rust_out.to_str().unwrap(),
            "--repeats",
            "1",
            "--workers",
            "2",
            "--method",
            method_path.to_str().unwrap(),
            "--scorer",
            fake_score.to_str().unwrap(),
            "--tariff",
            tariff.to_str().unwrap(),
            "--build-command",
            &build_cmd,
        ],
        &root.join("rust-home"),
    );
    assert_eq!(
        rust_code as i64,
        py_ref["measure_exit_code"].as_i64().unwrap(),
        "fake axiom exit code must match Python bench.py: {rust_cli} stderr={rust_err}"
    );
    assert_eq!(
        rust_cli["errors"], py_ref["measure_error_count"],
        "CLI summary must report the exact error count from Python bench.py"
    );
    let rust_results: Value = serde_json::from_str(
        &fs::read_to_string(rust_out.join("results.json")).unwrap_or_default(),
    )
    .unwrap_or(Value::Null);

    let keys = |v: &Value| -> Vec<String> {
        let mut ks: Vec<String> = v
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        ks.sort();
        ks
    };
    assert_eq!(
        json!(keys(&rust_results)),
        py_ref["measure_top_level_keys"],
        "results.json top-level schema must match Python bench.py"
    );
    assert_eq!(rust_results["version"], py_ref["measure_version"]);
    assert_eq!(
        json!(keys(&rust_results["metrics"])),
        py_ref["measure_metric_keys"],
        "results.json metric keys must match Python bench.py"
    );
    for (exact_metric, expected) in py_ref["measure_exact_metrics"].as_object().unwrap() {
        assert!(
            json_numeric_eq(&rust_results["metrics"][exact_metric], expected),
            "metric {exact_metric} must match Python bench.py: rust={} py={expected}",
            rust_results["metrics"][exact_metric]
        );
    }
    assert_eq!(
        rust_results["method"]["unit_count"], py_ref["measure_unit_count"],
        "unit_count must match Python"
    );
    assert_eq!(
        rust_results["method"]["work_count"], py_ref["measure_work_count"],
        "work_count must match Python"
    );
    assert_eq!(
        rust_results["method"]["error_count"], py_ref["measure_error_count"],
        "error_count must match Python"
    );
    assert_eq!(
        rust_results["declared"], py_ref["measure_declared"],
        "declared provenance keys must match Python"
    );
    assert_eq!(
        rust_results["build_probe"]["max_rustc"], py_ref["build_probe"]["max_rustc"],
        "coupled build probe max_rustc must match Python"
    );
    assert_eq!(
        rust_results["build_probe"]["passed"], py_ref["build_probe"]["passed"],
        "coupled build probe passed must match Python"
    );

    for (label, mutate) in [
        ("equal", None as Option<fn(&mut Value)>),
        (
            "slower",
            Some((|d: &mut Value| {
                d["metrics"]["orch_status_ms"] = metric(&[120.0; 5]);
            }) as fn(&mut Value)),
        ),
        (
            "component_amdahl",
            Some((|d: &mut Value| {
                d["method"]["speedup_kind"] = json!("component");
                d["method"]["claimed_speedup"] = json!(1.2);
            }) as fn(&mut Value)),
        ),
        (
            "parallel_amdahl",
            Some((|d: &mut Value| {
                d["method"]["claimed_speedup"] = json!(10);
            }) as fn(&mut Value)),
        ),
        (
            "missing_limiter",
            Some((|d: &mut Value| {
                d["method"]["limiter"] = json!("");
            }) as fn(&mut Value)),
        ),
    ] {
        let case_dir = root.join(format!("parity-{label}"));
        fs::create_dir_all(&case_dir).unwrap();
        let base = vetted();
        let mut after = vetted();
        if let Some(f) = mutate {
            f(&mut after);
        }
        write_unit_evidence(&case_dir, base, after, true);
        let unit_path = case_dir.join("unit.json");
        fs::write(
            &unit_path,
            json!({"baseline": "base.json", "after": "after.json", "profile": "profile.txt"})
                .to_string(),
        )
        .unwrap();
        let (r_code, r_val, r_err) = run_axiom_bench(
            &[
                "gate",
                "--validate-unit",
                unit_path.to_str().unwrap(),
                "--base-tree",
                repo.to_str().unwrap(),
            ],
            &case_dir.join("home"),
        );
        let p_val = &py_ref["gate_cases"][label];
        assert_eq!(
            r_code as i64,
            p_val["exit_code"].as_i64().unwrap(),
            "gate exit code parity for {label}: rust={r_val} stderr={r_err}"
        );
        assert_eq!(r_val["verdict"], p_val["verdict"], "verdict parity for {label}");
        assert_eq!(r_val["passed"], p_val["passed"], "passed parity for {label}");
        assert_eq!(r_val["reasons"], p_val["reasons"], "reasons parity for {label}");
        assert_eq!(
            r_val["limits_sha256"], p_val["limits_sha256"],
            "limits_sha256 parity for {label}"
        );
    }
}

#[test]
fn quantiles_keep_every_sample() {
    let samples: Vec<f64> = (1..=100).map(|x| x as f64).collect();
    let got = bench::summarize(&samples, "ms").unwrap_or_else(|e| json!({"error": e}));
    assert_eq!(got["p50"], json!(50.0), "nearest-rank p50 must be 50");
    assert_eq!(got["p95"], json!(95.0));
    assert_eq!(got["p99"], json!(99.0));
    assert_eq!(got["samples"], json!(samples));
    assert_eq!(got["spread"], json!(99.0));
}

#[test]
fn vetted_result_passes() {
    assert_eq!(
        bench::validate(&vetted()),
        Vec::<String>::new(),
        "complete evidence must pass"
    );
}

#[test]
fn missing_limiter_gives_inconclusive() {
    let mut data = vetted();
    data["method"]["limiter"] = json!("");
    let got = bench::compare(&data, &vetted(), &limits(), false);
    assert_eq!(
        got["verdict"], "inconclusive",
        "missing limiter must be inconclusive"
    );
}

#[test]
fn gap_within_range_is_no_difference() {
    let mut data = vetted();
    data["metrics"]["orch_status_ms"] = metric(&[97.0, 98.0, 99.0, 100.0, 101.0]);
    let got = bench::compare(&vetted(), &data, &limits(), false);
    assert_eq!(
        got["verdict"], "no measurable difference",
        "noise cannot prove speedup"
    );
    assert_eq!(got["passed"], true);
    let faster = bench::compare(&vetted(), &data, &limits(), true);
    assert_eq!(faster["verdict"], "no measurable difference");
    assert_eq!(faster["passed"], false);
}

#[test]
fn overlap_within_noise_is_fail() {
    let mut base = vetted();
    let mut change = vetted();
    base["metrics"]["orch_status_ms"] = metric(&[91.0, 100.0, 100.0, 100.0, 100.0]);
    change["metrics"]["orch_status_ms"] = metric(&[88.0, 88.0, 88.0, 88.0, 93.0]);
    let result = bench::compare(&base, &change, &limits(), true);
    assert_eq!(
        result["verdict"], "no measurable difference",
        "overlapping ranges must not pass an improvement claim"
    );
    assert_eq!(result["passed"], false);
    assert_eq!(
        bench::compare(&base, &change, &limits(), false)["passed"],
        true,
        "only the speedup claim must fail"
    );
    change["metrics"]["orch_status_ms"] = metric(&[88.0, 88.0, 88.0, 88.0, 90.0]);
    assert_eq!(
        bench::compare(&base, &change, &limits(), true)["passed"],
        true,
        "separated ranges with the same medians must pass the improvement gate"
    );
}

#[test]
fn error_count_required() {
    let mut data = vetted();
    data["method"].as_object_mut().unwrap().remove("error_count");
    assert_eq!(
        bench::compare(&data, &vetted(), &limits(), false)["verdict"],
        "inconclusive",
        "unknown errors must be inconclusive"
    );
}

#[test]
fn result_without_limiter_or_spread_rejected() {
    let mut data = vetted();
    data["method"]["limiter"] = json!("");
    data["metrics"]["orch_status_ms"]
        .as_object_mut()
        .unwrap()
        .remove("spread");
    let reasons = bench::validate(&data);
    assert!(
        reasons.iter().any(|x| x.contains("limiter")),
        "limiter is required: {reasons:?}"
    );
    assert!(
        reasons.iter().any(|x| x.contains("spread")),
        "spread is required: {reasons:?}"
    );
}

#[test]
fn verdict_forced_inconclusive_without_limiter_or_tuning() {
    for field in [
        "limiter",
        "tuning",
        "limits",
        "errors",
        "repeats",
        "end_to_end",
        "work",
    ] {
        let mut data = vetted();
        data["checklist"][field]["evidence"] = json!([]);
        assert_eq!(
            bench::compare(&data, &vetted(), &limits(), false)["verdict"],
            "inconclusive",
            "{field}: every checklist answer needs evidence"
        );
    }
}

#[test]
fn checklist_refuses_unrelated_evidence() {
    for question in [
        "limiter",
        "tuning",
        "limits",
        "errors",
        "repeats",
        "end_to_end",
        "work",
    ] {
        let mut data = vetted();
        data["checklist"][question]["evidence"] = json!(["method.host"]);
        let result = bench::compare(&vetted(), &data, &limits(), false);
        assert_eq!(
            result["verdict"], "inconclusive",
            "{question}: host metadata cannot substantiate this checklist answer"
        );
    }
}

#[test]
fn claim_written_after_first_sample_refused() {
    let mut data = vetted();
    data["claim"]["written_at"] = json!(200);
    let reasons = bench::validate(&data);
    assert!(
        reasons.iter().any(|x| x.contains("claim")),
        "late claim must be refused: {reasons:?}"
    );
}

#[test]
fn busy_machine_without_interleave_inconclusive() {
    let mut data = vetted();
    data["runs"][0]["host"]["load_1m"] = json!(10);
    data["method"]["interleaved"] = json!(false);
    let reasons = bench::validate(&data);
    assert!(
        reasons.iter().any(|x| x == "busy machine"),
        "busy noninterleaved runs must be refused: {reasons:?}"
    );
}

#[cfg(windows)]
#[test]
fn windows_host_load_is_measured() {
    let mut host = bench::host_record();
    let busy = host["cpu_busy_cores"].as_f64();
    assert!(
        busy.is_some(),
        "Windows host load must come from a native CPU counter: {host}"
    );
    let cores = host["cores"].as_f64().unwrap();
    let busy = busy.unwrap();
    assert!(
        (0.0..=cores).contains(&busy),
        "busy cores must be within machine capacity"
    );
    let mut data = vetted();
    data["runs"][0]["host"] = host.clone();
    assert_eq!(
        bench::validate(&data),
        Vec::<String>::new(),
        "the numbers gate must accept Windows load evidence"
    );
    data["method"]["interleaved"] = json!(false);
    host["cpu_busy_cores"] = json!(cores);
    data["runs"][0]["host"] = host;
    assert!(
        bench::validate(&data).iter().any(|x| x == "busy machine"),
        "Windows load must use the busy-machine threshold"
    );
}

#[test]
fn windows_multiple_processor_groups_report_blocker() {
    let mut called = false;
    let host = bench::host_record_with(true, Some(96), || {
        called = true;
        Ok((0, 0, 0, 0, 1, 1, 0.1))
    });
    assert_eq!(
        host["cpu_load_unavailable"], "multiple Windows processor groups",
        "Windows multi-group hosts must report why load is unavailable"
    );
    assert!(host["cpu_busy_cores"].is_null());
    assert!(!called, "sampler must not be called for >64 logical processors");
    let mut data = vetted();
    data["runs"][0]["host"] = host;
    let result = bench::compare(&vetted(), &data, &limits(), false);
    assert_eq!(result["verdict"], "inconclusive");
    assert!(
        result["reasons"].as_array().is_some_and(|r| r.iter().any(|x| {
            x == "change: host load unavailable: multiple Windows processor groups"
        })),
        "multi-group blocker reason missing: {result}"
    );
}

#[test]
fn script_hash_change_refused() {
    let mut data = vetted();
    data["runs"][1]["script_sha256"] = json!("b".repeat(64));
    let reasons = bench::validate(&data);
    assert!(
        reasons.iter().any(|x| x.contains("script")),
        "changed harness must be refused: {reasons:?}"
    );
}

#[test]
fn claim_change_refused() {
    let mut data = vetted();
    data["runs"][1]["claim_text"] = json!("new claim");
    let reasons = bench::validate(&data);
    assert!(
        reasons.iter().any(|x| x.contains("claim")),
        "changed claim must be refused: {reasons:?}"
    );
}

#[test]
fn single_process_improvement_can_exceed_worker_bound() {
    let mut data = vetted();
    data["metrics"]["orch_status_ms"] = metric(&[50.0; 5]);
    let got = bench::compare(&vetted(), &data, &limits(), true);
    assert_eq!(
        got["verdict"], "faster",
        "a 2x status improvement must pass the 1.6x worker bound"
    );
    assert_eq!(got["passed"], true);
}

#[test]
fn claimed_speedup_requires_magnitude() {
    let mut data = vetted();
    data["method"]["speedup_kind"] = json!("parallel");
    let got = bench::compare(&vetted(), &data, &limits(), false);
    assert_eq!(
        got["verdict"], "inconclusive",
        "an explicit speedup claim needs claimed_speedup"
    );
    assert!(
        got["reasons"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| x.as_str().is_some_and(|s| s.contains("claimed_speedup")))),
        "missing claimed_speedup reason: {got}"
    );
}

#[test]
fn declared_timing_cannot_back_speedup() {
    let serial = "method.serial_fraction requires measured per-run timing evidence";
    let share = "method.end_to_end_share requires measured per-run timing evidence";
    for (field, expected) in [
        ("serial_ms", serial),
        ("component_ms", share),
        ("end_to_end_ms", serial),
    ] {
        let mut data = vetted();
        data["runs"][0].as_object_mut().unwrap().remove(field);
        let reasons = bench::validate(&data);
        assert!(
            reasons.iter().any(|x| x == expected),
            "declared fractions cannot replace missing {field} evidence: {reasons:?}"
        );
    }
    let mut data = vetted();
    data["method"]["serial_fraction"] = json!(0.1);
    data["method"]["end_to_end_share"] = json!(0.9);
    let reasons = bench::validate(&data);
    assert!(
        reasons.iter().any(|x| x == serial),
        "declared serial fraction must match measured run timings"
    );
    assert!(
        reasons.iter().any(|x| x == share),
        "declared end-to-end share must match measured run timings"
    );
    let mut data = vetted();
    data["declared"]
        .as_array_mut()
        .unwrap()
        .push(json!("method.serial_fraction"));
    assert!(
        bench::validate(&data).iter().any(|x| x == serial),
        "a declared fraction cannot stand in for measured evidence"
    );
    let mut data = vetted();
    data["metrics"]["end_to_end_ms"] = metric(&[900.0; 5]);
    assert!(
        bench::validate(&data)
            .iter()
            .any(|x| x == "end_to_end_ms: samples must match per-run timing evidence"),
        "the end-to-end metric must agree with the repeat timings"
    );
    let mut data = vetted();
    data["metrics"]["orch_accept_ms"] = metric(&[900.0; 5]);
    assert!(
        bench::validate(&data)
            .iter()
            .any(|x| x == "orch_accept_ms: samples must match per-run timing evidence"),
        "the ACCEPT metric must agree with the repeat timings"
    );
    assert_eq!(
        bench::validate(&vetted()),
        Vec::<String>::new(),
        "untampered evidence must validate cleanly"
    );
}

#[test]
fn slower_change_fails_equal_passes() {
    let mut data = vetted();
    data["metrics"]["orch_status_ms"] = metric(&[120.0; 5]);
    let slower = bench::compare(&vetted(), &data, &limits(), false);
    assert_eq!(slower["verdict"], "slower", "20 percent slower must fail");
    assert_eq!(slower["passed"], false);
    assert_eq!(
        bench::compare(&vetted(), &vetted(), &limits(), false)["passed"],
        true,
        "equal must pass regression gate"
    );
}

#[test]
fn inconsistent_summary_and_missing_work_refused() {
    let mutations: Vec<Box<dyn Fn(&mut Value)>> = vec![
        Box::new(|d| d["metrics"]["orch_status_ms"]["p50"] = json!(1)),
        Box::new(|d| {
            d["method"].as_object_mut().unwrap().remove("work_count");
        }),
        Box::new(|d| {
            d["runs"].as_array_mut().unwrap().pop();
        }),
        Box::new(|d| d["method"]["error_count"] = json!(1)),
        Box::new(|d| d["unknown_usage"] = json!([{"reason": "missing report"}])),
    ];
    for mutate in mutations {
        let mut data = vetted();
        mutate(&mut data);
        assert_eq!(
            bench::compare(&vetted(), &data, &limits(), false)["verdict"],
            "inconclusive",
            "invalid evidence cannot support a claim"
        );
    }
}

#[test]
fn new_work_requires_absolute_budget() {
    let mut data = vetted();
    data["metrics"]["new_ms"] = metric(&[10.0; 5]);
    let missing = bench::compare(&vetted(), &data, &limits(), false);
    assert_eq!(missing["verdict"], "inconclusive", "new work needs an absolute budget");
    assert_eq!(missing["passed"], false);
    let mut budget = limits();
    budget["metrics"]["new_ms"] = json!({"direction": "lower", "absolute": 11});
    assert_eq!(
        bench::compare(&vetted(), &data, &budget, false)["passed"],
        true,
        "new work within absolute budget must pass"
    );
}

#[test]
fn removed_metric_and_unlike_work_refused() {
    let mut dropped = vetted();
    dropped["metrics"].as_object_mut().unwrap().clear();
    assert_eq!(
        bench::compare(&vetted(), &dropped, &limits(), false)["verdict"],
        "inconclusive",
        "dropped metrics cannot pass"
    );
    let mut unlike = vetted();
    unlike["method"]["scenario"] = json!("different");
    assert_eq!(
        bench::compare(&vetted(), &unlike, &limits(), false)["verdict"],
        "inconclusive",
        "unlike work cannot pass"
    );
}

#[test]
fn performance_unit_needs_vetted_files() {
    let base_tree = common::repo_root();
    let temp = common::temp();
    let root = temp.path();
    let missing = bench::performance_unit(&json!({}), root, Some(&base_tree));
    assert_eq!(missing["verdict"], "inconclusive", "missing evidence must refuse done");
    assert_eq!(missing["passed"], false);
    write_unit_evidence(root, vetted(), vetted(), true);
    let unit = json!({"baseline": "base.json", "after": "after.json", "profile": "profile.txt"});
    assert_eq!(
        bench::performance_unit(&unit, root, Some(&base_tree))["passed"],
        true,
        "vetted baseline/after/profile must pass"
    );
    fs::remove_file(root.join("profile.txt")).unwrap();
    let missing_profile = bench::performance_unit(&unit, root, Some(&base_tree));
    assert_eq!(missing_profile["verdict"], "inconclusive");
    assert_eq!(missing_profile["passed"], false);
}

#[test]
fn performance_unit_uses_only_base_limits() {
    let temp = common::temp();
    let root = temp.path();
    let base = root.join("base");
    let evidence = root.join("change");
    let mut frozen_rules = limits();
    frozen_rules["metrics"]["orch_status_ms"]["max_ratio"] = json!(1.01);
    let frozen = write_limits(&base, &frozen_rules);
    let mut relaxed = limits();
    relaxed["metrics"]["orch_status_ms"]["max_ratio"] = json!(99);
    write_limits(&evidence, &relaxed);

    let mut after = vetted();
    after["metrics"]["orch_status_ms"] = metric(&[103.0; 5]);
    write_unit_evidence(&evidence, vetted(), after, true);
    let unit_path = evidence.join("unit.json");
    let home = root.join("home");

    let run_case = |tree: Option<&Path>, extra: Option<(&str, Value)>| {
        let mut unit = json!({"baseline": "base.json", "after": "after.json", "profile": "profile.txt"});
        if let Some((k, v)) = extra {
            unit[k] = v;
        }
        fs::write(&unit_path, unit.to_string()).unwrap();
        let mut args = vec!["gate", "--validate-unit", unit_path.to_str().unwrap()];
        if let Some(t) = tree {
            args.push("--base-tree");
            args.push(t.to_str().unwrap());
        }
        run_axiom_bench(&args, &home)
    };

    let (status, result, _) = run_case(Some(&base), None);
    assert_eq!(
        result["verdict"], "slower",
        "base limits must override the running gate's sibling limits"
    );
    assert_eq!(status, 1);
    assert_eq!(result["limits_sha256"], json!(sha256_hex(&frozen)));

    let (status, result, _) = run_case(Some(&base), Some(("limits", json!("tools/bench/limits.json"))));
    assert_eq!(
        result["verdict"], "inconclusive",
        "a performance unit cannot select its own limits"
    );
    assert_eq!(status, 1);

    let (status, result, _) = run_case(None, None);
    assert_eq!(
        result["verdict"], "inconclusive",
        "validation requires an explicit base tree"
    );
    assert_eq!(status, 1);

    let (status, result, _) = run_case(Some(&evidence), None);
    assert_eq!(
        result["verdict"], "inconclusive",
        "base limits inside the evidence root must be refused"
    );
    assert_eq!(status, 1);
}

#[test]
fn alternating_runs_and_base_limits() {
    let temp = common::temp();
    let root = temp.path();
    let base = root.join("base");
    let change = root.join("change");
    let mut budgets = limits();
    budgets["metrics"]["new_ms"] = json!({"direction": "lower", "absolute": 11});
    write_limits(&base, &budgets);
    budgets["metrics"]["new_ms"]["absolute"] = json!(9);
    write_limits(&change, &budgets);

    let calls: Arc<Mutex<Vec<(String, usize)>>> = Arc::new(Mutex::new(Vec::new()));
    let calls_ref = calls.clone();
    let base_exe = base.join("axiom.exe").to_string_lossy().into_owned();
    let change_exe = change.join("axiom.exe").to_string_lossy().into_owned();
    let change_exe_clone = change_exe.clone();

    let got = bench::run_gate_with(
        &[base_exe.clone()],
        &[change_exe.clone()],
        &base,
        &root.join("out"),
        5,
        &json!({}),
        move |cmd, out, repeats, _method, claim| {
            calls_ref.lock().unwrap().push((cmd[0].clone(), repeats));
            let mut data = vetted();
            data["claim"] = claim.clone();
            data["method"]["repeats"] = json!(repeats);
            data["method"]["work_count"] = json!(150);
            data["runs"] = json!([data["runs"][0].clone()]);
            data["runs"][0]["claim_text"] = claim["text"].clone();
            stamp_fake_gate_repeat(&mut data["runs"][0], out, claim);
            data["runs"][0]["artifacts"] = json!("run-000");
            let mut metrics = serde_json::Map::new();
            for (k, v) in data["metrics"].as_object().unwrap() {
                let mut summary = metric(&[v["samples"][0].as_f64().unwrap()]);
                summary["unit"] = v["unit"].clone();
                metrics.insert(k.clone(), summary);
            }
            if cmd[0] == change_exe_clone {
                metrics.insert("new_ms".into(), metric(&[10.0]));
            }
            data["metrics"] = Value::Object(metrics);
            Ok(data)
        },
    )
    .unwrap_or_else(|e| json!({"error": e}));

    let expected_calls: Vec<(String, usize)> = (0..5)
        .flat_map(|_| [(base_exe.clone(), 1), (change_exe.clone(), 1)])
        .collect();
    assert_eq!(
        *calls.lock().unwrap(),
        expected_calls,
        "measurement calls must alternate A/B one run at a time"
    );
    assert_eq!(
        got["passed"], true,
        "new work must use the base tree's absolute budget: {got}"
    );
    assert_eq!(got["metrics"]["new_ms"], json!({"absolute": 11, "change": 10.0}));
    let base_recorded: Value =
        serde_json::from_str(&fs::read_to_string(root.join("out/base.json")).unwrap()).unwrap();
    assert_eq!(
        base_recorded["runs"][0]["artifacts"], "000-base/run-000",
        "combined result must preserve each run's evidence location"
    );
}

#[test]
fn runs_alternate_ab() {
    let temp = common::temp();
    let root = temp.path();
    write_limits(root, &limits());
    let calls: Arc<Mutex<Vec<(String, usize)>>> = Arc::new(Mutex::new(Vec::new()));
    let calls_ref = calls.clone();
    let got = bench::run_gate_with(
        &["A".into()],
        &["B".into()],
        root,
        &root.join("out"),
        5,
        &json!({}),
        move |cmd, out, repeats, _method, claim| {
            calls_ref.lock().unwrap().push((cmd[0].clone(), repeats));
            let mut data = vetted();
            data["claim"] = claim.clone();
            data["method"]["repeats"] = json!(repeats);
            data["method"]["work_count"] = json!(150);
            data["runs"] = json!([data["runs"][0].clone()]);
            data["runs"][0]["claim_text"] = claim["text"].clone();
            stamp_fake_gate_repeat(&mut data["runs"][0], out, claim);
            let mut metrics = serde_json::Map::new();
            for (k, v) in data["metrics"].as_object().unwrap() {
                let mut summary = metric(&[v["samples"][0].as_f64().unwrap()]);
                summary["unit"] = v["unit"].clone();
                metrics.insert(k.clone(), summary);
            }
            data["metrics"] = Value::Object(metrics);
            Ok(data)
        },
    )
    .unwrap_or_else(|e| json!({"error": e}));
    assert_eq!(got["passed"], true, "equal alternating runs must pass: {got}");
    let expected: Vec<(String, usize)> = (0..5)
        .flat_map(|_| [("A".into(), 1), ("B".into(), 1)])
        .collect();
    assert_eq!(
        *calls.lock().unwrap(),
        expected,
        "measurement calls must alternate A/B one run at a time"
    );
    let expected_order: Vec<Value> = (0..5)
        .flat_map(|_| [json!("base"), json!("change")])
        .collect();
    for side in ["base", "change"] {
        let recorded: Value = serde_json::from_str(
            &fs::read_to_string(root.join(format!("out/{side}.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(recorded["method"]["order"], Value::Array(expected_order.clone()));
        assert_eq!(recorded["runs"].as_array().unwrap().len(), 5);
    }
}

#[test]
fn fake_axiom_keeps_errors_and_imports_scorer() {
    let temp = common::temp();
    let root = temp.path();
    let (fake_axiom, fake_score, _, tariff) = write_fake_bench_scripts(root);
    let out = root.join("out");
    let result = bench::measure(&MeasureOptions {
        axiom: vec![common::python(), fake_axiom.to_string_lossy().into_owned()],
        out: out.clone(),
        repeats: 1,
        workers: 2,
        method: vetted()["method"].clone(),
        scorer_path: Some(fake_score),
        tariff_path: Some(tariff),
        claim: None,
        repo_root: Some(common::repo_root()),
    })
    .unwrap_or_else(|e| json!({"error": e}));
    assert_eq!(result["version"], 1, "fake axiom must produce versioned results");
    assert_eq!(result["method"]["unit_count"], 150);
    assert!(
        result["metrics"]["orch_status_ms"]["samples"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );
    assert_eq!(result["metrics"]["codex_busy_share"]["samples"], json!([0.5]));
    assert_eq!(result["metrics"]["codex_mean_concurrency"]["samples"], json!([2.0]));
    assert_eq!(result["metrics"]["codex_tokens_per_verified_unit"]["samples"], json!([20.0]));
    assert_eq!(result["metrics"]["claude_tokens_per_verified_unit"]["samples"], json!([10.0]));
    assert_eq!(result["method"]["error_count"], 1);
    assert!(result["errors"].to_string().contains("deliberate"));
    assert!(out.join("results.json").is_file());
    assert!(out.join("run-000/calls.jsonl").is_file());
}

#[test]
fn harness_measures_fractions_and_labels_declarations() {
    let temp = common::temp();
    let root = temp.path();
    let (fake_axiom, fake_score, _, tariff) = write_fake_bench_scripts(root);
    let settings = json!({
        "serial_fraction": 0.0,
        "end_to_end_share": 1.0,
        "limiter": "profiled",
        "profile_artifact": "profile.txt",
        "tuning": "release",
        "claimed_speedup": 1.2,
        "checklist": {"limiter": {"answer": "profiled", "evidence": ["method.limiter"]}}
    });
    let out = root.join("out");
    let result = bench::measure(&MeasureOptions {
        axiom: vec![common::python(), fake_axiom.to_string_lossy().into_owned()],
        out: out.clone(),
        repeats: 1,
        workers: 2,
        method: settings,
        scorer_path: Some(fake_score),
        tariff_path: Some(tariff),
        claim: None,
        repo_root: Some(common::repo_root()),
    })
    .unwrap_or_else(|e| json!({"error": e}));
    let run = &result["runs"][0];
    assert!(
        run.get("serial_ms").is_some()
            && run.get("component_ms").is_some()
            && run.get("end_to_end_ms").is_some(),
        "the harness must record both fractions' raw timing evidence: {result}"
    );
    assert_eq!(run["component_ms"], result["metrics"]["orch_accept_ms"]["samples"][0]);
    assert_eq!(run["end_to_end_ms"], result["metrics"]["end_to_end_ms"]["samples"][0]);
    let s = run["serial_ms"].as_f64().unwrap();
    let c = run["component_ms"].as_f64().unwrap();
    let t = run["end_to_end_ms"].as_f64().unwrap();
    assert!((result["method"]["serial_fraction"].as_f64().unwrap() - s / t).abs() < 1e-12);
    assert!((result["method"]["end_to_end_share"].as_f64().unwrap() - c / t).abs() < 1e-12);
    let declared: Vec<String> = result["declared"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    for expected in [
        "method.limiter",
        "method.profile_artifact",
        "method.tuning",
        "method.claimed_speedup",
        "checklist",
    ] {
        assert!(
            declared.contains(&expected.to_string()),
            "unmeasured method input {expected} must be labelled declared"
        );
    }
    assert!(!declared.contains(&"method.serial_fraction".to_string()));
    assert!(!declared.contains(&"method.end_to_end_share".to_string()));
    let registration: Value =
        serde_json::from_str(&fs::read_to_string(out.join("registration.json")).unwrap()).unwrap();
    assert!(registration["method"].get("serial_fraction").is_none());
    assert!(registration["method"].get("end_to_end_share").is_none());
}

#[test]
fn command_without_deadline_is_unbounded() {
    let temp = common::temp();
    let root = temp.path();
    let (fake_axiom, fake_score, _, tariff) = write_fake_bench_scripts(root);
    let original = fs::read_to_string(&fake_axiom).unwrap();
    fs::write(
        &fake_axiom,
        format!(
            r#"import sys, time
if sys.argv[-1] == "init":
    time.sleep(75)
    print("finished uncapped init", file=sys.stderr, flush=True)
{original}"#
        ),
    )
    .unwrap();
    let out = root.join("out");
    run_axiom_bench(
        &[
            "--axiom", fake_axiom.to_str().unwrap(),
            "--out", out.to_str().unwrap(),
            "--repeats", "1",
            "--workers", "1",
            "--scorer", fake_score.to_str().unwrap(),
            "--tariff", tariff.to_str().unwrap(),
        ],
        &root.join("home"),
    );
    let calls = fs::read_to_string(out.join("run-000/calls.jsonl")).unwrap();
    let init: Value = serde_json::from_str(calls.lines().next().unwrap()).unwrap();
    assert_eq!(init["command"], "init");
    assert_eq!(
        init["status"], "completed",
        "default bench must let a fake command finish past the former 60-second cap: {init}"
    );
    assert_eq!(init["exit_code"], 0, "uncapped init must exit successfully");
    assert_eq!(init["stderr"].as_str().unwrap().trim(), "finished uncapped init");
}

#[test]
fn configured_deadline_stops_child_and_excludes_partial_run() {
    let temp = common::temp();
    let root = temp.path();
    let slow_axiom = root.join("slow_axiom.py");
    fs::write(
        &slow_axiom,
        r#"import os, sys, time
from pathlib import Path
if sys.argv[-1] == "init":
    print(os.getpid(), flush=True)
    print("init started", file=sys.stderr, flush=True)
    time.sleep(12)
    Path("finished-naturally").touch()
"#,
    )
    .unwrap();
    let (_, fake_score, _, tariff) = write_fake_bench_scripts(root);
    let out = root.join("out");
    let result = bench::measure(&MeasureOptions {
        axiom: vec![common::python(), slow_axiom.to_string_lossy().into_owned()],
        out: out.clone(),
        repeats: 1,
        workers: 1,
        method: json!({"run_timeout_s": 3.0}),
        scorer_path: Some(fake_score),
        tariff_path: Some(tariff),
        claim: None,
        repo_root: Some(common::repo_root()),
    })
    .unwrap_or_else(|e| json!({"error": e}));
    assert_eq!(
        result["runs"][0]["status"], "timeout",
        "the frozen repeat deadline must record an explicit timeout: {result}"
    );
    let registration: Value =
        serde_json::from_str(&fs::read_to_string(out.join("registration.json")).unwrap()).unwrap();
    assert_eq!(registration["method"]["run_timeout_s"], json!(3.0));
    assert!(
        result["errors"]
            .as_array()
            .is_some_and(|e| e.iter().any(|row| row["status"] == "timeout")),
        "timeout must be recorded in errors"
    );
    assert_eq!(
        result["metrics"],
        json!({}),
        "a timed-out repeat cannot contribute any measurement"
    );
    let calls = fs::read_to_string(out.join("run-000/calls.jsonl")).unwrap();
    let call: Value = serde_json::from_str(calls.lines().next().unwrap()).unwrap();
    assert_eq!(call["command"], "init");
    assert_eq!(call["status"], "timeout");
    let pid = call["stdout"].as_str().unwrap().trim().parse::<u32>();
    assert!(
        pid.as_ref().is_ok_and(|pid| *pid > 0 && call["pid"] == json!(pid)),
        "timeout log must preserve the PID printed to stdout by the timed-out child: {call}"
    );
    assert_eq!(call["stderr"].as_str().unwrap().trim(), "init started");
    let pid = pid.unwrap();
    assert!(!axiom::base::proc::pid_alive(pid), "timed-out child {pid} must be gone");
    assert!(
        !out.join("run-000/repo/finished-naturally").exists(),
        "bench must terminate the timed-out child before it finishes naturally"
    );
}

#[test]
fn invalid_deadline_is_a_cli_error() {
    let temp = common::temp();
    let root = temp.path();
    let fake_axiom = root.join("not_started.py");
    fs::write(&fake_axiom, "raise AssertionError('invalid deadline started work')\n").unwrap();
    let method = root.join("method.json");
    for value in [1e100, 1e-20] {
        fs::write(&method, json!({"run_timeout_s": value}).to_string()).unwrap();
        let out = root.join("out");
        let (exit, _, stderr) = run_axiom_bench(
            &[
                "--axiom", fake_axiom.to_str().unwrap(),
                "--out", out.to_str().unwrap(),
                "--method", method.to_str().unwrap(),
                "--repeats", "1",
            ],
            &root.join("home"),
        );
        assert_eq!(
            exit, 2,
            "an unrepresentable deadline must return a CLI configuration error: {value}, {stderr}"
        );
        assert!(stderr.contains("run_timeout_s"), "{stderr}");
        assert!(!out.exists(), "invalid deadline must fail before starting work");
    }
}

#[test]
fn measure_preserves_existing_registration() {
    let temp = common::temp();
    let root = temp.path();
    let (fake_axiom, fake_score, _, tariff) = write_fake_bench_scripts(root);
    let out = root.join("out");
    fs::create_dir(&out).unwrap();
    let registration = out.join("registration.json");
    fs::write(&registration, "{}\n").unwrap();
    let result = bench::measure(&MeasureOptions {
        axiom: vec![common::python(), fake_axiom.to_string_lossy().into_owned()],
        out: out.clone(),
        repeats: 1,
        workers: 1,
        method: json!({"run_timeout_s": 0.01}),
        scorer_path: Some(fake_score),
        tariff_path: Some(tariff),
        claim: None,
        repo_root: Some(common::repo_root()),
    });
    assert_eq!(
        fs::read_to_string(&registration).unwrap(), "{}\n",
        "an output retry must preserve the previous benchmark registration"
    );
    assert!(result.is_err());
    assert!(!out.join("run-000").exists());
}

#[test]
fn measure_reports_call_log_write_failure() {
    let temp = common::temp();
    let root = temp.path();
    let (fake_axiom, fake_score, _, tariff) = write_fake_bench_scripts(root);
    let original = fs::read_to_string(&fake_axiom).unwrap();
    fs::write(
        &fake_axiom,
        format!(
            r#"import sys
from pathlib import Path
if sys.argv[-1] == "init":
    (Path.cwd().parent / "calls.jsonl").mkdir()
{original}"#
        ),
    )
    .unwrap();
    let result = bench::measure(&MeasureOptions {
        axiom: vec![common::python(), fake_axiom.to_string_lossy().into_owned()],
        out: root.join("out"),
        repeats: 1,
        workers: 1,
        method: json!({}),
        scorer_path: Some(fake_score),
        tariff_path: Some(tariff),
        claim: None,
        repo_root: Some(common::repo_root()),
    })
    .unwrap();
    assert!(
        result["errors"].as_array().unwrap().iter().any(|row| {
            row["command"] == "init"
                && row["error"].as_str().is_some_and(|e| e.contains("calls.jsonl"))
        }),
        "an unwritable call log must be reported against the affected command"
    );
}

#[test]
fn missing_scorer_is_explicit() {
    let temp = common::temp();
    let root = temp.path();
    let (fake_axiom, _, _, _) = write_fake_bench_scripts(root);
    let result = bench::measure(&MeasureOptions {
        axiom: vec![common::python(), fake_axiom.to_string_lossy().into_owned()],
        out: root.join("out"),
        repeats: 1,
        workers: 1,
        method: json!({}),
        scorer_path: Some(root.join("missing.py")),
        tariff_path: None,
        claim: None,
        repo_root: Some(common::repo_root()),
    })
    .unwrap_or_else(|e| json!({"error": e}));
    assert!(
        result["errors"]
            .as_array()
            .is_some_and(|e| e.iter().any(|row| row.to_string().contains("score"))),
        "missing scorer must be recorded: {result}"
    );
    assert!(
        result["metrics"].get("codex_busy_share").is_none(),
        "missing usage cannot become zero"
    );
}

#[test]
fn parallel_coupled_builds_observe_distinct_compilers() {
    let temp = common::temp();
    let root = temp.path();
    let (_, _, fake_build, _) = write_fake_bench_scripts(root);
    let out = root.join("probe");
    let got = bench::parallel_builds(
        &[common::python(), fake_build.to_string_lossy().into_owned()],
        &out,
        3,
        axiom_bin(),
        Some(&common::repo_root()),
    )
    .unwrap_or_else(|e| json!({"error": e}));
    assert_eq!(
        got["max_rustc"], 3,
        "three coupled units must have three simultaneous compiler PIDs: {got}"
    );
    let targets: std::collections::BTreeSet<_> = got["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(targets.len(), 3);
    assert_eq!(got["passed"], true);
}

#[test]
fn compiler_probe_refuses_previous_run_evidence() {
    let temp = common::temp();
    let root = temp.path();
    let (_, _, fake_build, _) = write_fake_bench_scripts(root);
    let out = root.join("probe");
    let repo = common::repo_root();
    let first = bench::parallel_builds(
        &[common::python(), fake_build.to_string_lossy().into_owned()],
        &out,
        2,
        axiom_bin(),
        Some(&repo),
    )
    .unwrap();
    assert_eq!(first["passed"], true, "the first probe must record real fake compiler activity");

    let second = bench::parallel_builds(
        &[common::python(), "-c".into(), "pass".into()],
        &out,
        2,
        axiom_bin(),
        Some(&repo),
    );
    assert!(
        second.as_ref().map_or(true, |result| result["passed"] == false),
        "a probe with no new compiler activity must not pass on a prior run: {second:?}"
    );
}

#[test]
fn compiler_probe_supplies_lockfile_for_generated_crate() {
    let temp = common::temp();
    let root = temp.path();
    let (_, _, fake_build, _) = write_fake_bench_scripts(root);
    let out = root.join("probe");
    let manifest_check = r#"
import runpy, sys, tomllib
from pathlib import Path
manifest = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))
lock = tomllib.loads(Path("Cargo.lock").read_text(encoding="utf-8"))
assert lock["version"] == 4
assert lock["package"] == [{key: manifest["package"][key] for key in ("name", "version")}]
sys.argv = sys.argv[1:]
runpy.run_path(sys.argv[0], run_name="__main__")
"#;
    let result = bench::parallel_builds(
        &[common::python(), "-c".into(), manifest_check.into(), fake_build.to_string_lossy().into_owned()],
        &out,
        2,
        axiom_bin(),
        Some(&common::repo_root()),
    )
    .unwrap();
    assert_eq!(
        result["passed"], true,
        "a locked probe must provide a lockfile matching the generated crate before spawning: {result}"
    );
}

#[test]
fn cargo_probe_and_wrapped_cargo_require_locked_offline() {
    let bad_cases: &[&[&str]] = &[
        &["cargo", "build"],
        &["rustup", "run", "stable", "cargo", "build"],
        &["cmd", "/c", "cargo build"],
        &["cmd", "/c", "cargo build && echo --locked --offline"],
        &["rustup", "run", "stable", "cargo.exe", "build", "--", "--locked", "--offline"],
    ];
    for case in bad_cases {
        let argv: Vec<String> = case.iter().map(|s| (*s).to_owned()).collect();
        let res = bench::validate_cargo_build_command(&argv);
        assert!(
            res.as_ref().is_err_and(|e| e.contains("locked") && e.contains("offline")),
            "probe must refuse unfrozen Cargo argv {argv:?}, got {res:?}"
        );
    }
    let good: Vec<String> = ["rustup", "run", "stable", "cargo", "build", "--locked", "--offline"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert!(
        bench::validate_cargo_build_command(&good).is_ok(),
        "locked offline rustup-wrapped Cargo must be accepted"
    );
}

#[test]
fn checked_arithmetic_refuses_overflowing_counts() {
    let mut part1 = vetted();
    let mut part2 = vetted();
    part1["method"]["work_count"] = json!(u64::MAX);
    part2["method"]["work_count"] = json!(1);
    let combined = bench::combine(&[part1, part2], &["base".into(), "base".into()]);
    assert!(
        combined.as_ref().is_err_and(|e| e.contains("overflow")),
        "overflowing work_count must fail closed instead of wrapping: {combined:?}"
    );
}

fn measure_fake_variant(
    axiom_script: &str,
    scorer_script: &str,
    deadline: Option<f64>,
) -> (tempfile::TempDir, Value) {
    let temp = common::temp();
    let root = temp.path();
    let (fake_axiom, scorer, _, tariff) = write_fake_bench_scripts(root);
    for (path, extra) in [(&fake_axiom, axiom_script), (&scorer, scorer_script)] {
        let original = fs::read_to_string(path).unwrap();
        fs::write(path, format!("{original}\n{extra}")).unwrap();
    }
    let value = bench::measure(&MeasureOptions {
        axiom: vec![common::python(), fake_axiom.to_string_lossy().into_owned()],
        out: root.join("out"),
        repeats: 1,
        workers: 4,
        method: json!({"run_timeout_s": deadline}),
        scorer_path: Some(scorer),
        tariff_path: Some(tariff),
        claim: None,
        repo_root: Some(common::repo_root()),
    }).unwrap_or_else(|e| json!({"error": e}));
    (temp, value)
}

fn stamp_fake_gate_repeat(run: &mut Value, out: &Path, claim: &Value) {
    let name = out.file_name().unwrap().to_str().unwrap();
    let (index, side) = name.split_once('-').unwrap();
    let offset = index.parse::<u64>().unwrap() * 4 + if side == "base" { 0 } else { 2 };
    let start = claim["written_at"].as_f64().unwrap() + offset as f64 + 1.0;
    run["started_at"] = json!(start);
    run["finished_at"] = json!(start + 1.0);
    run["measurement_id"] = json!(name);
}

#[test]
fn round3_outside_checkout_requires_fake_before_spawn() {
    let temp = common::temp();
    let root = temp.path();
    let fake = root.join("instrumented.py");
    fs::write(&fake, r#"import os
from pathlib import Path
Path.cwd().joinpath("launched").touch()
assert all(os.environ.get(key) for key in ("AXIOM_CODEX_CMD", "AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD"))
"#).unwrap();
    let mut command = axiom::base::proc::cmd(axiom_bin());
    common::set_home(&mut command, &root.join("home"));
    let out = root.join("out");
    let output = command.current_dir(root).args(["bench", "--axiom"]).arg(&fake)
        .arg("--out").arg(&out).args(["--repeats", "1", "--workers", "1"]).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.code() == Some(2) && stderr.contains("fake model CLI")
            && !out.join("run-000/repo/launched").exists(),
        "outside checkout without a fake must refuse before launch: {stderr}"
    );
}

#[test]
fn round3_requires_150_distinct_verified_units_per_repeat() {
    let (temp, mut data) = measure_fake_variant("", "", None);
    assert_eq!(data["method"]["work_count"], 150);
    let _ = temp;
    let mut aggregate_only = vetted();
    aggregate_only["method"]["work_count"] = json!(150);
    assert!(
        bench::validate(&aggregate_only).iter().any(|s| s.contains("150 distinct verified units")),
        "150 aggregate units cannot stand in for 150 distinct verified units in every repeat"
    );
    let file = data["runs"][0]["verified_units"].as_array_mut().unwrap();
    file[1] = file[0].clone();
    assert!(bench::validate(&data).iter().any(|s| s.contains("150 distinct verified units")));
}

#[test]
fn round3_requires_workload_metrics_and_samples() {
    let mut data = vetted();
    data["metrics"].as_object_mut().unwrap().remove("codex_busy_share");
    assert!(
        bench::validate(&data).iter().any(|s| s.contains("codex_busy_share") && s.contains("required")),
        "the 150-unit scenario must require each workload metric and its raw samples"
    );
}

#[test]
fn round3_duplicate_units_in_store_are_refused() {
    let (_, data) = measure_fake_variant(
        r#"if args[-1] != "init" and "accept" in args:
    tsv = store / "units.tsv"
    text = tsv.read_text(encoding="utf-8").replace("u001\t", "u000\t")
    tsv.write_text(text, encoding="utf-8")"#, "", None,
    );
    assert!(
        data["errors"].as_array().is_some_and(|rows| rows.iter().any(|r|
            r["error"].as_str().is_some_and(|s| s.contains("duplicate verified unit u000")))),
        "scoring must refuse duplicate verified IDs in the actual store: {data}"
    );
}

#[test]
fn round3_claude_unknown_is_never_reported_as_zero() {
    let (_, data) = measure_fake_variant("", r#"
fixture_load = load_run
fixture_score = score
def load_run(*args):
    run = fixture_load(*args)
    run.messages = {"invalid": {"model": "claude-test", "usage": {"input_tokens": "missing"}}}
    return run
def score(run, tariff):
    result = fixture_score(run, tariff)
    del result["claude_tokens"]
    return result
"#, None);
    assert!(
        data["metrics"].get("claude_tokens_per_verified_unit").is_none()
            && data["unknown_usage"].as_array().is_some_and(|rows| rows.iter().any(|r|
                r["source"] == "claude_tokens_per_verified_unit")),
        "unknown Claude usage must stay unknown: {}", data["unknown_usage"]
    );
}

#[test]
fn round3_scripted_zero_requires_marker_content() {
    let (_, data) = measure_fake_variant(
        r#"if "accept" in args:
    (store / "scripted-review.json").write_text("{}", encoding="utf-8")"#,
        r#"
fixture_load = load_run
fixture_score = score
def load_run(*args):
    run = fixture_load(*args)
    run.messages = {}
    return run
def score(run, tariff):
    result = fixture_score(run, tariff)
    del result["claude_tokens"]
    return result
"#, None);
    assert!(
        data["metrics"].get("claude_tokens_per_verified_unit").is_none(),
        "an empty marker cannot attest to 150 scripted reviews and zero model calls"
    );
}

#[test]
fn round3_live_gate_refuses_limits_resolving_to_change_tree() {
    let temp = common::temp();
    let root = temp.path();
    let base = root.join("base");
    let change = root.join("change");
    write_limits(&change, &limits());
    fs::create_dir_all(base.join("tools")).unwrap();
    let link = base.join("tools").join("bench");
    let target = change.join("tools").join("bench");
    #[cfg(windows)]
    {
        let output = axiom::base::proc::cmd("cmd.exe").args(["/d", "/c", "mklink", "/J"])
            .arg(&link).arg(&target).output().unwrap();
        assert!(output.status.success(), "junction fixture: {:?}", output);
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    let result = bench::run_gate_with(
        &["base".into()], &["change".into()], &base, &root.join("out"), 5, &json!({}),
        |_, _, _, _, _| Err("measurement launched".into()),
    );
    assert!(
        result.as_ref().is_err_and(|s| s.contains("limits must be inside the base tree")),
        "limits linked into the change tree must be rejected before measuring: {result:?}"
    );
}

#[test]
fn round3_registration_freezes_scorer_and_tariff_before_sampling() {
    let (temp, data) = measure_fake_variant(
        r#"if args[-1] == "init":
    inputs = Path(__file__).parent
    (inputs / "fake_score.py").write_text("raise RuntimeError('changed scorer')", encoding="utf-8")
    (inputs / "tariff.json").write_text("{}", encoding="utf-8")"#, "", None,
    );
    let read = |name| -> Value {
        serde_json::from_slice(&fs::read(temp.path().join(name)).unwrap()).unwrap()
    };
    let registered = read("out/registration.json");
    for name in ["scorer", "tariff"] {
        assert_eq!(
            registered["script"]["scoring_inputs"][name]["sha256"],
            json!(sha256_hex(&fs::read(temp.path().join(format!("out/scoring-inputs/{name}.{}", if name == "scorer" { "py" } else { "json" }))).unwrap_or_default())),
            "{name} bytes must be frozen in registration before any repeat"
        );
    }
    assert!(data["errors"].as_array().unwrap().iter().any(|r|
        r["error"].as_str().is_some_and(|s| s.contains("scoring inputs changed"))),
        "changed inputs must invalidate the run");
}

#[test]
fn round3_unit_gate_refuses_same_measurement_for_both_sides() {
    let temp = common::temp();
    let root = temp.path();
    fs::write(root.join("same.json"), vetted().to_string()).unwrap();
    fs::write(root.join("profile.txt"), "some text").unwrap();
    let unit = json!({"baseline":"same.json","after":"same.json","profile":"profile.txt"});
    let result = bench::performance_unit(&unit, root, Some(&common::repo_root()));
    assert!(
        result["reasons"].as_array().is_some_and(|rows| rows.iter().any(|r|
            r.as_str().is_some_and(|s| s.contains("distinct measurements")))),
        "a measurement cannot serve as its own baseline and after: {result}"
    );
}

#[test]
fn round3_unit_gate_refuses_unbound_profile() {
    let temp = common::temp();
    let root = temp.path();
    write_unit_evidence(root, vetted(), vetted(), true);
    fs::write(root.join("profile.txt"), "separate profiling run").unwrap();
    let unit = json!({"baseline":"base.json","after":"after.json","profile":"profile.txt"});
    let result = bench::performance_unit(&unit, root, Some(&common::repo_root()));
    assert!(
        result["reasons"].as_array().is_some_and(|rows| rows.iter().any(|r|
            r.as_str().is_some_and(|s| s.contains("profile provenance")))),
        "a path match and arbitrary profile text do not bind the limiter: {result}"
    );
}

#[test]
fn round3_gate_refuses_self_declared_alternation_at_any_load() {
    let temp = common::temp();
    let root = temp.path();
    for load in [0, 8] {
        let mut base = vetted();
        let mut after = vetted();
        for (side, data, start) in [("base", &mut base, 101), ("after", &mut after, 111)] {
            for (idx, run) in data["runs"].as_array_mut().unwrap().iter_mut().enumerate() {
                run["started_at"] = json!(start + idx * 2);
                run["finished_at"] = json!(start + idx * 2 + 1);
                run["host"]["load_1m"] = json!(load);
            }
            fs::write(root.join(format!("{side}.json")), data.to_string()).unwrap();
        }
        fs::write(root.join("profile.txt"), "some text").unwrap();
        let unit = json!({"baseline":"base.json","after":"after.json","profile":"profile.txt"});
        let result = bench::performance_unit(&unit, root, Some(&common::repo_root()));
        assert!(
            result["reasons"].as_array().is_some_and(|rows| rows.iter().any(|r|
                r.as_str().is_some_and(|s| s.contains("alternating")))),
            "recalling an interleaved flag cannot prove ordered pairs at load {load}: {result}"
        );
    }
}

#[test]
fn round3_deadline_covers_descendant_held_pipes() {
    let (_, result) = measure_fake_variant(
        r#"if args[-1] == "init":
    import subprocess
    child = subprocess.Popen([sys.executable, "-I", "-c", "import time;time.sleep(9)"], close_fds=False)
    print(f"holder:{child.pid}", flush=True)"#, "", Some(3.0),
    );
    let call = result["errors"].as_array().and_then(|rows| rows.iter().find(|r|
        r["command"] == "init" && r["status"] == "timeout"));
    assert!(call.is_some(), "the repeat deadline must include pipe draining after root exit");
    let pid = call.unwrap()["stdout"].as_str().unwrap().split_whitespace()
        .find_map(|word| word.strip_prefix("holder:")?.parse::<u32>().ok()).unwrap();
    assert!(!axiom::base::proc::pid_alive(pid), "the inherited-pipe holder must be gone");
}

#[test]
fn round3_probe_requires_paired_events_for_distinct_targets() {
    let temp = common::temp();
    let root = temp.path();
    let (_, _, build, _) = write_fake_bench_scripts(root);
    let fake = fs::read_to_string(&build).unwrap().replace(
        "wrapper = json.loads", "os.environ['CARGO_TARGET_DIR'] = str(root / 'shared-target')\n    wrapper = json.loads");
    fs::write(&build, fake).unwrap();
    let result = bench::parallel_builds(
        &[common::python(), build.to_string_lossy().into_owned()],
        &root.join("probe"), 2, axiom_bin(), Some(&common::repo_root()),
    ).unwrap();
    assert_eq!(result["passed"], false,
        "overlapping compilers for a single target cannot prove isolated builds");
}

#[test]
fn round3_workload_reports_required_artifact_write_failures() {
    let (_, result) = measure_fake_variant(
        r#"if args[-1] == "init":
    (store / "reports" / "u001.scripted-verdict.json").mkdir()
    (Path.cwd().parent / "score.json").mkdir()"#, "", None,
    );
    assert!(
        result["errors"].as_array().unwrap().iter().any(|r|
            r["error"].as_str().is_some_and(|s| s.contains("u001.scripted-verdict.json"))),
        "a scripted verdict write failure must name the path: {}", result["errors"]
    );
}

#[test]
fn round3_overflowing_cli_parameters_return_structured_errors() {
    let temp = common::temp();
    let root = temp.path();
    let (fake, _, _, _) = write_fake_bench_scripts(root);
    write_limits(root, &limits());
    let max = usize::MAX.to_string();
    let (code, _, stderr) = run_axiom_bench(&[
        "gate", "--base", fake.to_str().unwrap(), "--change", fake.to_str().unwrap(),
        "--out", root.join("gate").to_str().unwrap(), "--repeats", &max,
    ], &root.join("home"));
    assert!(
        code == 2 && stderr.contains("repeat") && !stderr.contains("panicked"),
        "unrepresentable repeats must be a CLI error: code={code}, {stderr}"
    );
}

#[test]
fn round3_overflowing_workers_is_a_cli_error() {
    let temp = common::temp();
    let root = temp.path();
    let (fake, _, _, _) = write_fake_bench_scripts(root);
    let max = usize::MAX.to_string();
    let (code, _, stderr) = run_axiom_bench(&[
        "--axiom", fake.to_str().unwrap(), "--out", root.join("measure").to_str().unwrap(),
        "--repeats", "1", "--workers", &max,
    ], &root.join("home"));
    assert!(
        code == 2 && stderr.contains("workers") && !stderr.contains("panicked"),
        "unrepresentable workers must be a CLI error: code={code}, {stderr}"
    );
}

#[test]
fn round3_score_write_failure_cannot_contribute_work() {
    let (_, result) = measure_fake_variant(
        r#"if args[-1] == "init":
    (Path.cwd().parent / "score.json").mkdir()"#, "", None,
    );
    assert!(
        result["errors"].as_array().unwrap().iter().any(|row|
            row["command"] == "score artifact" &&
            row["error"].as_str().is_some_and(|text| text.contains("score.json")))
            && result["method"]["work_count"] == 0,
        "an unwritable score must name its path and contribute no confirmed work"
    );
}

#[test]
fn round3_setup_io_failure_names_path_and_blocks_dispatch() {
    let (temp, result) = measure_fake_variant(
        r#"if args[-1] == "init":
    Path("check.py").mkdir()"#, "", None,
    );
    let calls = fs::read_to_string(temp.path().join("out/run-000/calls.jsonl")).unwrap();
    assert!(
        result["errors"].as_array().unwrap().iter().any(|row|
            row["command"] == "setup" &&
            row["error"].as_str().is_some_and(|text| text.contains("check.py")))
            && !calls.lines().any(|line| {
                serde_json::from_str::<Value>(line).unwrap()["command"] == "dispatch"
            }),
        "setup write failure must name the required artifact and stop before dispatch"
    );
}

#[test]
fn round3_probe_rejects_malformed_compiler_events() {
    let temp = common::temp();
    let root = temp.path();
    let (_, _, build, _) = write_fake_bench_scripts(root);
    let fake = fs::read_to_string(&build).unwrap().replace(
        "wrapper = json.loads",
        r#"target = os.environ["CARGO_TARGET_DIR"]
    path = root / f"compilers.invalid-{os.getpid()}.jsonl"
    path.write_text(''.join(json.dumps({"event": e, "target": target}) + '\n'
                            for e in ["start", "finish"]), encoding="utf-8")
    wrapper = json.loads"#,
    );
    fs::write(&build, fake).unwrap();
    let result = bench::parallel_builds(
        &[common::python(), build.to_string_lossy().into_owned()],
        &root.join("probe"), 2, axiom_bin(), Some(&common::repo_root()),
    ).unwrap();
    assert!(
        result["passed"] == false && result["errors"].as_array().unwrap().iter().any(|row|
            row["error"].as_str().is_some_and(|text| text.contains("valid time, PID"))),
        "bad PIDs or timestamps must invalidate otherwise sufficient compiler overlap"
    );
}
