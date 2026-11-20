"""Stdlib engine benchmark; synthetic stores and fake workers only."""

import argparse
from bisect import bisect_right
from concurrent.futures import ThreadPoolExecutor
import copy
import csv
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import platform
import re
import signal
from statistics import median
import subprocess
import sys
import tempfile
import threading
import time


HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
CALL_LOCK = threading.Lock()
CARGO_NAME = r"cargo(?:\.exe|\.cmd|\.bat)?"
CARGO_TOKEN = re.compile(rf"""(?:^|[\\/\s"'&|;()<>]){CARGO_NAME}(?=$|[\s"'&|;()<>])""", re.IGNORECASE)
FRACTION_FIELDS = ("serial_fraction", "end_to_end_share")
TIMING_METRICS = {"component_ms": "orch_accept_ms", "end_to_end_ms": "end_to_end_ms"}


def now():
    return time.time()


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def harness_script():
    paths = [HERE / name for name in ("bench.py", "gate.py", "compiler.py")]
    paths.append(REPO / "tests/fakes/fake_codex.py")
    content = b"".join(path.name.encode() + b"\0" + path.read_bytes() + b"\0" for path in paths)
    return {"path": "tools/bench/bench.py", "files": [path.relative_to(REPO).as_posix() for path in paths],
            "sha256": sha256(content)}


def write_json(path, data):
    Path(path).write_text(json.dumps(data, indent=2, allow_nan=False) + "\n", encoding="utf-8")


def command(path):
    path = Path(path).resolve()
    return [sys.executable, str(path)] if path.suffix == ".py" else [str(path)]


def summarize(samples, unit):
    values = sorted(samples)
    if not values or any(isinstance(x, bool) or not isinstance(x, (int, float)) or not math.isfinite(x) for x in values):
        raise ValueError("nonempty finite samples required")
    return {"samples": list(samples), "unit": unit,
            **{f"p{p}": values[math.ceil(p / 100 * len(values)) - 1] for p in (50, 95, 99)},
            "spread": values[-1] - values[0]}


def number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def measured_fractions(runs):
    fractions = []
    for run in runs:
        if not isinstance(run, dict):
            break
        serial, component, total = (run.get(field) for field in ("serial_ms", "component_ms", "end_to_end_ms"))
        if not all(number(value) for value in (serial, component, total)) or not 0 < component <= serial <= total:
            break
        fractions.append((serial / total, component / total))
    if not fractions or len(fractions) != len(runs):
        return dict.fromkeys(FRACTION_FIELDS)
    return dict(zip(FRACTION_FIELDS, map(median, zip(*fractions))))


def windows_cpu_times():
    import ctypes
    from ctypes import wintypes

    idle, kernel, user = (wintypes.FILETIME() for _ in range(3))
    get_times = ctypes.WinDLL("kernel32", use_last_error=True).GetSystemTimes
    if not get_times(ctypes.byref(idle), ctypes.byref(kernel), ctypes.byref(user)):
        raise ctypes.WinError(ctypes.get_last_error())
    return tuple((value.dwHighDateTime << 32) | value.dwLowDateTime for value in (idle, kernel, user))


def host_record():
    cores = os.cpu_count()
    if os.name == "nt":
        record = {"cpu_busy_cores": None, "cores": cores}
        if cores and cores > 64:
            record["cpu_load_unavailable"] = "multiple Windows processor groups"
            return record
        if not cores:
            return record
        try:
            start = time.monotonic()
            idle, kernel, user = windows_cpu_times()
            time.sleep(0.1)
            end_idle, end_kernel, end_user = windows_cpu_times()
            total = (end_kernel - kernel) + (end_user - user)
            idle_delta = end_idle - idle
            if total > 0 and 0 <= idle_delta <= total:
                record.update(cpu_busy_cores=(total - idle_delta) / total * cores,
                              cpu_sample_seconds=time.monotonic() - start)
        except OSError:
            pass
        return record
    try:
        load = os.getloadavg()[0]
    except (AttributeError, OSError):
        load = None
    return {"load_1m": load, "cores": cores}


def load_scorer(path):
    spec = importlib.util.spec_from_file_location("axiom_bench_ab_score", path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def isolated_env(home, store):
    env = os.environ.copy()
    for key in list(env):
        if key.startswith(("AXIOM_", "CLAUDE_", "FAKE_")) or key in ("ORCH_STORE", "CODEX_HOME"):
            env.pop(key)
    for key in ("AXIOM_HOME", "AXIOM_DATA_HOME", "HOME", "USERPROFILE", "CODEX_HOME"):
        env[key] = str(home)
    env["ORCH_STORE"] = str(store)
    fake = json.dumps([sys.executable, "-I", str(REPO / "tests/fakes/fake_codex.py"),
                       "--fake-version=codex-cli 0.159.3"])
    for key in ("AXIOM_CODEX_CMD", "AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD"):
        env[key] = fake
    return env


def wait_for_command(proc, deadline):
    while proc.poll() is None:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return False
        try:
            proc.wait(timeout=min(remaining, 1))
        except subprocess.TimeoutExpired:
            continue
    return True


def stop_command(proc):
    try:
        if os.name == "nt":
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(proc.pid)], capture_output=True,
                           creationflags=subprocess.CREATE_NO_WINDOW, timeout=5)
        else:
            os.killpg(proc.pid, signal.SIGKILL)
    except (OSError, subprocess.TimeoutExpired):
        pass
    if proc.poll() is None:
        proc.kill()
    proc.wait()


def execute(argv, cwd, env, calls, errors, label, input_text=None, deadline=None):
    started_at, started = now(), time.perf_counter_ns()
    pid, code, stdout, stderr, status = None, -1, "", "", "error"
    options = {"creationflags": subprocess.CREATE_NO_WINDOW} if os.name == "nt" else {"start_new_session": True}
    try:
        if deadline is None:
            stdin = subprocess.PIPE if input_text is not None else subprocess.DEVNULL
            proc = subprocess.Popen(argv, cwd=cwd, env=env, stdin=stdin,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                    encoding="utf-8", errors="replace", **options)
            pid = proc.pid
            stdout, stderr = proc.communicate(input_text)
            code = proc.returncode
        elif time.monotonic() >= deadline:
            status, stderr = "timeout", "repeat deadline expired before command start"
        else:
            with tempfile.TemporaryFile() as stdin, tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
                if input_text is not None:
                    stdin.write(input_text.encode("utf-8"))
                    stdin.seek(0)
                proc = subprocess.Popen(argv, cwd=cwd, env=env, stdin=stdin, stdout=out, stderr=err, **options)
                pid = proc.pid
                if wait_for_command(proc, deadline):
                    code = proc.returncode
                else:
                    status = "timeout"
                    stop_command(proc)
                out.seek(0)
                err.seek(0)
                stdout, stderr = (stream.read().decode("utf-8", errors="replace") for stream in (out, err))
    except OSError as exc:
        stderr = f"{stderr}\n{exc}".strip()
    if code == 0:
        status = "completed"
    elapsed = (time.perf_counter_ns() - started) / 1e6
    row = {"command": label, "argv": argv, "started_at": started_at, "elapsed_ms": elapsed,
           "pid": pid, "status": status, "exit_code": code, "stdout": stdout, "stderr": stderr}
    with CALL_LOCK, calls.open("a", encoding="utf-8") as stream:
        stream.write(json.dumps(row) + "\n")
    if code != 0:
        errors.append(row)
    return row


def generate_store(root, axiom, call):
    home, repo = root / "home", root / "repo"
    store = home / "orchestrate/bench"
    home.mkdir(parents=True)
    repo.mkdir()
    store.mkdir(parents=True)
    (repo / "src").mkdir()
    for name in ("reports", "receipts", "briefs"):
        (store / name).mkdir()
    env = isolated_env(home, store)
    calls = root / "calls.jsonl"
    call(axiom + ["orch", "--store", str(store), "--json", "init"], repo, env, calls, "init")
    check_script = repo / "check.py"
    check_script.write_text("import pathlib,sys\npaths = [pathlib.Path(sys.argv[1])] if len(sys.argv)>1 else sorted(pathlib.Path('src').glob('u*.rs'))\nassert paths\nassert all(p.read_text(encoding='utf-8') == 'fake-written\\n' for p in paths)\nprint('verified',len(paths))\n", encoding="utf-8")
    verify = f'"{sys.executable}" "{check_script}"'
    rows = ["id\ttrack\tstate\tbranch\tpr\tsha\tbrief"]
    for index in range(150):
        unit = f"u{index:03}"
        (repo / f"src/{unit}.rs").write_text(f"pub fn {unit}() -> u32 {{ {index} }}\n", encoding="utf-8")
        brief = store / "briefs" / f"{unit}.md"
        brief.write_text(f"GOAL verify synthetic {unit}\nRISK trivial\nSCOPE src/{unit}.rs\nVERIFY {verify} src/{unit}.rs\nFAKE_WRITE src/{unit}.rs\nFAKE_DELAY_MS 10\n", encoding="utf-8")
        rows.append(f"{unit}\tbench\tpending\t\t\t\t{brief}")
    (store / "units.tsv").write_text("\n".join(rows) + "\n", encoding="utf-8")
    (repo / "modules.md").write_text("# Synthetic benchmark\n\n## bench\nPURPOSE verify synthetic work\nPATHS src/\nDEPENDS none\nCONTRACT 150 synthetic units\nACCEPT check.py `" + verify + "`\n", encoding="utf-8")
    (repo / "Cargo.toml").write_text('[package]\nname="bench-coupled"\nversion="0.0.0"\nedition="2021"\n', encoding="utf-8")
    (repo / "src/lib.rs").write_text("\n".join(f"mod u{i:03};" for i in range(150)) + "\n", encoding="utf-8")
    for args in (["init", "-q"], ["add", "."], ["-c", "user.name=Bench", "-c", "user.email=bench@example.invalid", "commit", "-qm", "synthetic workload"]):
        call(["git"] + args, repo, env, calls, "setup_git")
    return repo, store, env, calls


def score_metrics(scorer, store, tariff, errors):
    run = scorer.load_run(store, store / "logs")
    scored = scorer.score(run, tariff)
    with (store / "units.tsv").open(encoding="utf-8") as stream:
        rows = list(csv.DictReader(stream, delimiter="\t"))
    verified = sum(row["state"] == "verified" for row in rows)
    metrics = {}
    for key in ("codex_busy_share", "codex_mean_concurrency", "ready_to_start_p95_s"):
        if key in scored:
            metrics[key] = (scored[key], "s" if key.endswith("_s") else "ratio" if key.endswith("share") else "workers")
    if hasattr(run, "events") and hasattr(run, "receipts"):
        claims, briefs, modules = {}, {}, {}
        for event in run.events:
            kind, module = event["kind"], event.get("module")
            if kind == "module_claimed":
                claims.setdefault(module, event["ts_ms"])
            elif kind == "unit_state":
                modules[event["unit"]] = module
            elif kind == "activity_finish" and event.get("data", {}).get("phase") == "brief":
                briefs.setdefault(module, []).append(event["ts_ms"])
        waits = []
        for receipt in run.receipts:
            module, start = modules.get(receipt["unit"]), receipt["started_ms"]
            completions = sorted(briefs.get(module, []))
            index = bisect_right(completions, start)
            ready = completions[index - 1] if index else claims.get(module)
            if ready is not None:
                waits.append(max(0, start - ready) / 1000)
        if waits:
            metrics["ready_to_start_s"] = (waits, "s")
    if verified:
        if not scored.get("unknown_usage") and isinstance(scored.get("codex_tokens"), dict):
            metrics["codex_tokens_per_verified_unit"] = (sum(scored["codex_tokens"].values()) / verified, "tokens/unit")
        claude = scored.get("claude_tokens")
        if isinstance(claude, dict):
            metrics["claude_tokens_per_verified_unit"] = (sum(claude.values()) / verified, "tokens/unit")
        elif hasattr(run, "messages"):
            tokens = 0
            messages = [x for x in run.messages.values() if str(x.get("model", "")).startswith("claude-")]
            for message in messages:
                usage = message.get("usage")
                if not isinstance(usage, dict):
                    tokens = None
                    break
                creation = usage.get("cache_creation")
                writes = sum(creation.values()) if isinstance(creation, dict) else usage.get("cache_creation_input_tokens", 0)
                tokens += sum(usage.get(key, 0) for key in ("input_tokens", "cache_read_input_tokens", "output_tokens")) + writes
            if tokens is not None and (messages or (store / "scripted-review.json").is_file()):
                metrics["claude_tokens_per_verified_unit"] = (tokens / verified, "tokens/unit")
        if scored.get("wall_clock_s", 0) > 0:
            metrics["accept_throughput"] = (scored["accept_runs"] / scored["wall_clock_s"], "accepts/s")
    if not scored.get("finished") or verified != 150:
        errors.append({"command": "score", "error": "synthetic workload did not finish all 150 units"})
    required = {"codex_busy_share", "codex_mean_concurrency", "ready_to_start_p95_s",
                "ready_to_start_s", "codex_tokens_per_verified_unit",
                "claude_tokens_per_verified_unit", "accept_throughput"}
    for name in sorted(required - metrics.keys()):
        errors.append({"command": "score", "error": f"missing measurement: {name}"})
        if "tokens" in name:
            scored.setdefault("unknown_usage", []).append({"source": name, "reason": "no complete token evidence"})
    return metrics, scored, verified


class RepeatTimeout(Exception):
    pass


def measure_workload(axiom, root, workers, errors, deadline):
    samples = {}

    def call(argv, cwd, env, calls, label, input_text=None):
        row = execute(argv, cwd, env, calls, errors, label, input_text, deadline=deadline)
        if row["status"] == "timeout":
            raise RepeatTimeout
        return row

    started = time.perf_counter_ns()
    repo, store, env, calls = generate_store(root, axiom, call)
    for name, args in (("status", ["status"]), ("unit_list", ["unit", "list"]),
                       ("unit_counts", ["unit", "counts"]), ("ready", ["ready"]),
                       ("map", ["map", "--repo", str(repo)])):
        row = call(axiom + ["orch", "--store", str(store), "--json"] + args,
                   repo, env, calls, name)
        samples.setdefault(f"orch_{name}_ms", ([], "ms"))[0].append(row["elapsed_ms"])
    call(axiom + ["orch", "--store", str(store), "--json", "schedule", "claim", "bench"],
         repo, env, calls, "claim")
    parallel_started = time.perf_counter_ns()
    requests = [{"jsonrpc": "2.0", "id": index, "method": "tools/call", "params": {
        "name": "codex_run", "arguments": {"project": "bench", "unit": f"u{index:03}",
                                           "cwd": str(repo), "role": "terra"}}} for index in range(150)]
    batches = [requests[offset::workers] for offset in range(workers)]

    def dispatch(batch):
        row = call(axiom + ["bridge"], repo, env, calls, "dispatch",
                   "".join(json.dumps(request) + "\n" for request in batch))
        try:
            responses = [json.loads(line) for line in row["stdout"].splitlines() if line.strip()]
            replies = {response["id"]: response for response in responses if "id" in response}
            for request in batch:
                response = replies.get(request["id"], {})
                payload = response.get("result", {}).get("structuredContent", {})
                if payload.get("status") != "completed":
                    errors.append({"command": "dispatch", "unit": request["id"], "response": response})
        except (ValueError, TypeError, KeyError) as exc:
            errors.append({"command": "dispatch", "error": str(exc)})
    with ThreadPoolExecutor(max_workers=workers) as executor:
        list(executor.map(dispatch, batches))

    def review(index):
        unit = f"u{index:03}"
        prefix = axiom + ["orch", "--store", str(store), "--json"]
        pack = call(prefix + ["review-pack", unit, "--repo", str(repo)], repo, env,
                    calls, "review_pack")
        if pack["exit_code"] != 0:
            return False
        try:
            tree = json.loads(pack["stdout"])["tree"]
            verdict = store / "reports" / f"{unit}.scripted-verdict.json"
            write_json(verdict, {"unit": unit, "tree": tree, "verdict": "pass", "findings": []})
            row = call(prefix + ["review", unit, "--repo", str(repo), "--reviewer", "chronos:reviewer",
                                 "--verdict-file", str(verdict)], repo, env, calls, "scripted_review")
            return row["exit_code"] == 0
        except (ValueError, KeyError, TypeError) as exc:
            errors.append({"command": "scripted_review", "unit": unit, "error": str(exc)})
            return False
    with ThreadPoolExecutor(max_workers=workers) as executor:
        reviewed = sum(executor.map(review, range(150)))
    parallel_finished = time.perf_counter_ns()
    if reviewed == 150:
        write_json(store / "scripted-review.json", {"units": reviewed, "model_calls": 0,
                                                   "method": "deterministic synthetic passing verdicts; no Claude inference"})
    row = call(axiom + ["orch", "--store", str(store), "--json", "accept", "bench", "--repo", str(repo)],
               repo, env, calls, "accept")
    total = time.perf_counter_ns() - started
    timings = {"serial_ms": (total - (parallel_finished - parallel_started)) / 1e6,
               "component_ms": row["elapsed_ms"], "end_to_end_ms": total / 1e6}
    for field, metric in TIMING_METRICS.items():
        samples[metric] = ([timings[field]], "ms")
    if deadline is not None and time.monotonic() >= deadline:
        errors.append({"command": "run", "status": "timeout"})
        raise RepeatTimeout
    return store, samples, timings


def measure(axiom, out, repeats=30, method=None, scorer_path=None, workers=4, claim=None, tariff_path=None):
    if repeats < 1 or workers < 1:
        raise ValueError("positive repeats and workers required")
    settings = copy.deepcopy(method or {})
    for field in FRACTION_FIELDS:
        settings.pop(field, None)
    timeout = settings.setdefault("run_timeout_s", None)
    if timeout is not None and (isinstance(timeout, bool) or not isinstance(timeout, (int, float))
                                or not 0 < timeout <= sys.float_info.max):
        raise ValueError("run_timeout_s must be a positive finite number or null")
    out = Path(out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    observed = {"host": platform.node(), "os": platform.platform(), "cpu": platform.processor() or platform.machine(),
                "disk": out.anchor, "repeats": repeats, "workers": workers, "unit_count": 150,
                "scenario": "150-unit-v1", "interleaved": False, "error_count": 0, "work_count": 0}
    settings.setdefault("toolchain", "unknown")
    settings.setdefault("warm_or_cold", "fresh store; OS cache uncontrolled")
    settings.setdefault("decision_threshold", .05)
    settings.setdefault("noise_floor", .01)
    claim_text = settings.pop("claim", "compare equal engine work against frozen baseline limits")
    claim = claim or {"text": claim_text, "written_at": now()}
    checklist = settings.pop("checklist", {})
    declared = ["claim", "checklist", *(f"method.{key}" for key in sorted(settings.keys() - observed.keys()))]
    settings.update(observed)
    script = harness_script()
    data = {"version": 1, "method": settings, "claim": claim, "script": script,
            "metrics": {}, "errors": [], "runs": [], "unknown_usage": [],
            "checklist": checklist, "declared": declared}
    write_json(out / "registration.json", {key: data[key] for key in ("claim", "script", "method", "checklist", "declared")})
    samples = {}
    try:
        scorer_file = Path(scorer_path) if scorer_path else HERE.parent / "ab/score.py"
        scorer = load_scorer(scorer_file)
        tariff_file = Path(tariff_path) if tariff_path else scorer_file.parent / "tariff.json"
        tariff = json.loads(tariff_file.read_text(encoding="utf-8"))
    except (OSError, ImportError, AttributeError) as exc:
        scorer = None
        data["errors"].append({"command": "score import", "error": str(exc)})
    for index in range(repeats):
        root = out / f"run-{index:03}"
        root.mkdir()
        host = host_record()
        record = {"started_at": now(), "host": host, "script_sha256": harness_script()["sha256"],
                  "claim_text": claim["text"], "artifacts": root.name}
        deadline = None if timeout is None else time.monotonic() + timeout
        try:
            store, run_samples, timings = measure_workload(axiom, root, workers, data["errors"], deadline)
        except RepeatTimeout:
            record["status"] = "timeout"
        else:
            record.update(timings)
            for name, (values, unit) in run_samples.items():
                samples.setdefault(name, ([], unit))[0].extend(values)
        if record.get("status") != "timeout" and scorer is not None:
            try:
                metrics, scored, verified = score_metrics(scorer, store, tariff, data["errors"])
                write_json(root / "score.json", scored)
                record["score"] = scored
                data["unknown_usage"].extend(scored.get("unknown_usage", []))
                settings["work_count"] += verified
                for name, (value, unit) in metrics.items():
                    samples.setdefault(name, ([], unit))[0].extend(value if isinstance(value, list) else [value])
            except (OSError, ValueError, TypeError, KeyError, AttributeError) as exc:
                data["errors"].append({"command": "score", "error": str(exc)})
        record["finished_at"] = now()
        if harness_script()["sha256"] != record["script_sha256"]:
            data["errors"].append({"command": "harness", "error": "script hash changed during run"})
        data["runs"].append(record)
    settings["error_count"] = len(data["errors"])
    settings.update(measured_fractions(data["runs"]))
    data["metrics"] = {name: summarize(values, unit) for name, (values, unit) in samples.items()}
    write_json(out / "results.json", data)
    return data


def parallel_builds(build_command, out, workers):
    if workers < 1:
        raise ValueError("positive workers required")
    for index, arg in enumerate(build_command):
        if not CARGO_TOKEN.search(arg):
            continue
        cargo_args = set()
        for option in build_command[index + 1:]:
            if option == "--" or re.search(r"[&|;\n\r]", option):
                break
            cargo_args.add(option)
        if not re.fullmatch(CARGO_NAME, re.split(r"[\\/]", arg)[-1], re.IGNORECASE) or not {
                "--locked", "--offline"} <= cargo_args:
            raise ValueError("Cargo build probes require --locked --offline in explicit argv")
    out = Path(out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    repo = out / "coupled"
    repo.mkdir()
    (repo / "src").mkdir()
    (repo / "Cargo.toml").write_text('[package]\nname="coupled"\nversion="0.0.0"\nedition="2021"\n', encoding="utf-8")
    (repo / "src/lib.rs").write_text("\n".join(f"pub mod m{i};" for i in range(workers)) + "\n", encoding="utf-8")
    for index in range(workers):
        (repo / f"src/m{index}.rs").write_text(f"pub fn value() -> usize {{ crate::m{(index + 1) % workers}::VALUE }}\npub const VALUE: usize = {index};\n", encoding="utf-8")
    log = out / "compilers.jsonl"
    wrapper = [sys.executable, str(HERE / "compiler.py")]
    launcher = out / ("rustc-wrapper.cmd" if os.name == "nt" else "rustc-wrapper")
    if os.name == "nt":
        launcher.write_text("@" + subprocess.list2cmdline(wrapper) + " %*\n", encoding="utf-8")
    else:
        import shlex
        launcher.write_text("#!/bin/sh\nexec " + shlex.join(wrapper) + ' "$@"\n', encoding="utf-8")
        launcher.chmod(0o755)
    errors, targets = [], [str(out / f"target-{index}") for index in range(workers)]
    def build(index):
        home = out / f"home-{index}"
        home.mkdir()
        env = isolated_env(home, home / "store")
        env.update({"CARGO_TARGET_DIR": targets[index], "RUSTC_WRAPPER": str(launcher),
                    "BENCH_BUILD_LOG": str(log), "BENCH_WORKERS": str(workers),
                    "BENCH_RUSTC_WRAPPER": json.dumps(wrapper)})
        return execute(build_command, repo, env, out / f"build-{index}.jsonl", errors, "coupled build")
    with ThreadPoolExecutor(max_workers=workers) as executor:
        list(executor.map(build, range(workers)))
    records = [json.loads(line) for path in out.glob("compilers.*.jsonl")
               for line in path.read_text(encoding="utf-8").splitlines()]
    log.write_text("".join(json.dumps(row) + "\n" for row in records), encoding="utf-8")
    active, peak = set(), 0
    for row in sorted(records, key=lambda item: item["at_ns"]):
        if row["event"] == "start":
            active.add(row["pid"])
        else:
            active.discard(row["pid"])
        peak = max(peak, len(active))
    result = {"max_rustc": peak, "workers": workers, "targets": targets, "events": records,
              "errors": errors, "passed": not errors and not active and peak >= workers}
    write_json(out / "build-results.json", result)
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--axiom", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--repeats", type=int, default=30)
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--method", type=Path)
    parser.add_argument("--scorer", type=Path)
    parser.add_argument("--tariff", type=Path)
    parser.add_argument("--build-command", help="JSON argv, e.g. cargo build --locked --offline")
    args = parser.parse_args(argv)
    method = json.loads(args.method.read_text(encoding="utf-8")) if args.method else {}
    data = measure(command(args.axiom), args.out, args.repeats, method, args.scorer, args.workers, tariff_path=args.tariff)
    if args.build_command:
        data["build_probe"] = parallel_builds(json.loads(args.build_command), args.out / "build-probe", args.workers)
        write_json(args.out / "results.json", data)
    print(json.dumps({"results": str(args.out / "results.json"), "errors": len(data["errors"])}))
    return 1 if data["errors"] or data.get("build_probe", {}).get("passed") is False else 0


if __name__ == "__main__":
    sys.exit(main())
