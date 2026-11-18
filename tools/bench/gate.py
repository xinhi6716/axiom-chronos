"""Frozen-baseline regression gate and reusable performance-evidence validator."""

import argparse
import copy
import json
import math
from pathlib import Path
import sys

import bench
from bench import number


CHECKLIST_FIELDS = {
    "limiter": ("method.limiter", "method.profile_artifact"),
    "tuning": ("method.tuning", "method.toolchain", "method.warm_or_cold"),
    "limits": ("method.serial_fraction", "method.workers"),
    "errors": ("method.error_count", "errors"),
    "repeats": ("method.repeats", "method.interleaved", "method.order", "runs"),
    "end_to_end": ("method.end_to_end_share", "metrics.end_to_end_ms.samples"),
    "work": ("method.work_count", "method.unit_count"),
}
LIMITS_PATH = Path("tools/bench/limits.json")


def pointer(data, path):
    for key in path.split("."):
        if not isinstance(data, dict) or key not in data:
            return None
        data = data[key]
    return data


def validate(data):
    reasons = []
    if not isinstance(data, dict):
        return ["result must be an object"]
    if data.get("version") != 1:
        reasons.append("unsupported result version")
    method = data.get("method", {})
    if not isinstance(method, dict):
        return reasons + ["method must be an object"]
    for field in ("host", "os", "cpu", "disk", "toolchain", "warm_or_cold", "limiter",
                  "tuning", "profile_artifact", "scenario"):
        if not isinstance(method.get(field), str) or not method[field].strip():
            reasons.append(f"method.{field} is required")
        elif method[field].strip().lower() == "unknown":
            reasons.append(f"method.{field} is unknown")
    repeats = method.get("repeats")
    if not isinstance(repeats, int) or isinstance(repeats, bool) or repeats < 5:
        reasons.append("at least five repeats are required")
    for field in ("error_count", "work_count", "decision_threshold", "noise_floor",
                  "serial_fraction", "workers", "unit_count", "end_to_end_share"):
        if not number(method.get(field)):
            reasons.append(f"method.{field} is required and finite")
    if method.get("error_count") != 0 or not isinstance(data.get("errors"), list) or data.get("errors"):
        reasons.append("errors are missing or nonzero")
    if not number(method.get("work_count")) or method["work_count"] <= 0:
        reasons.append("no confirmed work inside timed region")
    if data.get("unknown_usage", []) or not isinstance(data.get("unknown_usage", []), list):
        reasons.append("unknown usage is unbounded")
    for field in ("decision_threshold", "noise_floor"):
        if number(method.get(field)) and not 0 <= method[field] <= 1:
            reasons.append(f"invalid {field}")
    workers = method.get("workers")
    if not number(workers) or workers < 1 or int(workers) != workers:
        reasons.append("Amdahl needs integer workers >= 1")
    if "speedup_kind" in method and method["speedup_kind"] not in ("parallel", "component"):
        reasons.append("speedup_kind must be parallel or component")
    if "speedup_kind" in method or "claimed_speedup" in method:
        claimed = method.get("claimed_speedup")
        if not number(claimed) or claimed <= 1:
            reasons.append("a speedup claim requires a finite claimed_speedup greater than 1")
    checklist = data.get("checklist", {})
    for question, fields in CHECKLIST_FIELDS.items():
        answer = checklist.get(question, {}) if isinstance(checklist, dict) else {}
        if not isinstance(answer, dict) or not isinstance(answer.get("answer"), str) or not answer["answer"].strip():
            reasons.append(f"checklist.{question} lacks an answer")
            continue
        evidence = answer.get("evidence")
        if not isinstance(evidence, list) or fields[0] not in evidence or any(
                item not in fields or pointer(data, item) is None for item in evidence):
            reasons.append(f"checklist.{question} requires evidence for {fields[0]}")
    metrics = data.get("metrics")
    if not isinstance(metrics, dict) or not metrics:
        reasons.append("metrics are missing")
    else:
        for name, metric in metrics.items():
            if not isinstance(metric, dict):
                reasons.append(f"{name}: metric must be an object")
                continue
            samples = metric.get("samples")
            if not isinstance(samples, list) or not samples or any(not number(x) or x < 0 for x in samples):
                reasons.append(f"{name}: finite nonnegative raw samples required")
                continue
            if isinstance(repeats, int) and len(samples) < repeats:
                reasons.append(f"{name}: missing raw samples")
            expected = bench.summarize(samples, metric.get("unit"))
            for field in ("p50", "p95", "p99", "spread"):
                if not number(metric.get(field)) or not math.isclose(metric[field], expected[field], rel_tol=1e-12, abs_tol=1e-12):
                    reasons.append(f"{name}: inconsistent or missing {field}")
            if not isinstance(metric.get("unit"), str) or not metric["unit"]:
                reasons.append(f"{name}: unit required")
    claim, script = data.get("claim", {}), data.get("script", {})
    if not isinstance(claim, dict) or not isinstance(script, dict):
        return reasons + ["claim and script must be objects"]
    if not isinstance(claim.get("text"), str) or not claim["text"].strip() or not number(claim.get("written_at")):
        reasons.append("preregistered claim is missing")
    digest = script.get("sha256")
    if not isinstance(digest, str) or len(digest) != 64 or any(c not in "0123456789abcdef" for c in digest):
        reasons.append("script sha256 is missing or malformed")
    runs = data.get("runs")
    if not isinstance(runs, list) or not runs:
        return reasons + ["runs are missing"]
    if len(runs) != repeats:
        reasons.append("run count disagrees with repeats")
    declared = data.get("declared", [])
    if not isinstance(declared, list) or any(not isinstance(item, str) for item in declared):
        return reasons + ["declared evidence paths must be a list of strings"]
    for field, measured in bench.measured_fractions(runs).items():
        if (f"method.{field}" in declared or measured is None or not number(method.get(field))
                or not math.isclose(method[field], measured, rel_tol=1e-12, abs_tol=1e-12)):
            reasons.append(f"method.{field} requires measured per-run timing evidence")
    if all(isinstance(run, dict) for run in runs):
        for field, metric in bench.TIMING_METRICS.items():
            if (pointer(data, f"metrics.{metric}.unit") != "ms"
                    or pointer(data, f"metrics.{metric}.samples") != [run.get(field) for run in runs]):
                reasons.append(f"{metric}: samples must match per-run timing evidence")
    for run in runs:
        if not isinstance(run, dict):
            reasons.append("run must be an object")
            continue
        if run.get("status") == "timeout":
            reasons.append("benchmark repeat timed out")
        start = run.get("started_at")
        if not number(start) or not number(claim.get("written_at")) or claim["written_at"] > start:
            reasons.append("claim written after first sample")
        if run.get("claim_text") != claim.get("text"):
            reasons.append("claim changed after preregistration")
        if run.get("script_sha256") != digest:
            reasons.append("script hash changed between runs")
        host = run.get("host", {})
        if not isinstance(host, dict) or not number(host.get("cores")) or host["cores"] < 1:
            reasons.append("host load or core count is unknown")
            continue
        windows_load = "cpu_busy_cores" in host
        load = host.get("cpu_busy_cores" if windows_load else "load_1m")
        window = host.get("cpu_sample_seconds")
        if (not number(load) or load < 0
                or (windows_load and (load > host["cores"] or not number(window) or window <= 0))):
            unavailable = host.get("cpu_load_unavailable")
            reasons.append(f"host load unavailable: {unavailable}" if unavailable
                           else "host load or core count is unknown")
        elif load > host["cores"] / 2 and method.get("interleaved") is not True:
            reasons.append("busy machine")
    return list(dict.fromkeys(reasons))


def inconclusive(reasons):
    return {"verdict": "inconclusive", "passed": False, "reasons": reasons}


def compare(base, change, limits, require_faster=False):
    reasons = [f"base: {x}" for x in validate(base)] + [f"change: {x}" for x in validate(change)]
    if reasons:
        return inconclusive(reasons)
    for field in ("scenario", "unit_count", "workers", "warm_or_cold", "host", "os", "cpu", "disk", "run_timeout_s"):
        if base["method"].get(field) != change["method"].get(field):
            reasons.append(f"unlike scenarios: {field}")
    if base["script"]["sha256"] != change["script"]["sha256"]:
        reasons.append("script differs between sides")
    if base["claim"]["text"] != change["claim"]["text"]:
        reasons.append("claim differs between sides")
    if limits.get("version") != 1 or not isinstance(limits.get("metrics"), dict):
        reasons.append("invalid frozen limits")
    if set(base["metrics"]) - set(change["metrics"]):
        reasons.append("change dropped a baseline metric")
    claims = [(method.get("speedup_kind", "parallel"), method["claimed_speedup"])
              for method in (base["method"], change["method"]) if "claimed_speedup" in method]
    claimed = None
    if claims:
        if len(set(claims)) > 1:
            reasons.append("speedup claim differs between sides")
        kind, claimed = claims[-1]
        serial = base["method"]["serial_fraction"]
        share = base["method"]["end_to_end_share"]
        workers = change["method"]["workers"]
        fraction = 1 - share if kind == "component" else serial + (1 - serial) / workers
        if fraction > 0 and claimed > 1 / fraction + 1e-12:
            reasons.append(f"claimed {kind} speedup exceeds Amdahl bound {1 / fraction}")
    details, faster, slower = {}, False, False
    for name, current in change["metrics"].items():
        rule = limits.get("metrics", {}).get(name)
        if not isinstance(rule, dict) or rule.get("direction") not in ("lower", "higher"):
            reasons.append(f"{name}: no frozen direction/budget")
            continue
        higher = rule["direction"] == "higher"
        if name not in base["metrics"]:
            budget = rule.get("absolute")
            if not number(budget):
                reasons.append(f"{name}: new work requires an absolute budget")
            elif (current["p95"] < budget if higher else current["p95"] > budget):
                slower = True
            details[name] = {"absolute": budget, "change": current["p95"]}
            continue
        previous = base["metrics"][name]
        if previous["unit"] != current["unit"]:
            reasons.append(f"{name}: unlike units")
            continue
        before, after = previous["p50"], current["p50"]
        ratio = after / before if before else (1 if not after else None)
        noise = max(previous["spread"], current["spread"],
                    before * max(base["method"]["noise_floor"], change["method"]["noise_floor"]))
        improvement = after - before if higher else before - after
        threshold = before * max(base["method"]["decision_threshold"], change["method"]["decision_threshold"])
        base_range = [min(previous["samples"]), max(previous["samples"])]
        change_range = [min(current["samples"]), max(current["samples"])]
        separated = change_range[0] > base_range[1] if higher else change_range[1] < base_range[0]
        improved = separated and improvement > max(noise, threshold)
        faster |= improved
        if name == "end_to_end_ms" and claimed is not None and (
                higher or not improved or claimed > before / after + 1e-12):
            reasons.append("claimed speedup lacks measured end-to-end support")
        limit = rule.get("min_ratio") if higher else rule.get("max_ratio")
        if not number(limit) or limit <= 0:
            reasons.append(f"{name}: invalid frozen ratio limit")
        elif ratio is None or (ratio < limit if higher else ratio > limit):
            slower = True
        if number(rule.get("absolute")) and (current["p95"] < rule["absolute"] if higher else current["p95"] > rule["absolute"]):
            slower = True
        details[name] = {"base": before, "change": after, "ratio": ratio, "noise": noise,
                         "base_range": base_range, "change_range": change_range}
    if reasons:
        return inconclusive(reasons)
    verdict = "slower" if slower else "faster" if faster else "no measurable difference"
    return {"verdict": verdict, "passed": not slower and (faster or not require_faster),
            "claim": change["claim"]["text"], "metrics": details, "reasons": []}


def combine(parts, order):
    data = copy.deepcopy(parts[0])
    data["runs"] = [run for part in parts for run in part["runs"]]
    data["errors"] = [error for part in parts for error in part["errors"]]
    data["unknown_usage"] = [item for part in parts for item in part.get("unknown_usage", [])]
    data["method"]["repeats"] = len(data["runs"])
    data["method"]["interleaved"] = True
    data["method"]["error_count"] = len(data["errors"])
    data["method"]["work_count"] = sum(part["method"].get("work_count", 0) for part in parts)
    data["method"].update(bench.measured_fractions(data["runs"]))
    data["method"]["order"] = order
    data["claim"]["written_at"] = min(part["claim"]["written_at"] for part in parts)
    names = set().union(*(part["metrics"] for part in parts))
    data["metrics"] = {}
    for name in names:
        available = [part["metrics"][name] for part in parts if name in part["metrics"]]
        data["metrics"][name] = bench.summarize([x for metric in available for x in metric["samples"]], available[0]["unit"])
    return data


def run_gate(base, change, base_tree, out, repeats=30, method=None, measure_fn=None, **kwargs):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    limits_path = Path(base_tree) / LIMITS_PATH
    frozen = limits_path.read_bytes()
    limits = json.loads(frozen)
    measure_fn = measure_fn or bench.measure
    parts = {"base": [], "change": []}
    order = []
    settings = copy.deepcopy(method or {})
    claim = {"text": settings.pop("claim", "compare equal engine work against frozen baseline limits"),
             "written_at": bench.now()}
    for index in range(repeats):
        for side, command in (("base", base), ("change", change)):
            order.append(side)
            part = measure_fn(command, out / f"{index:03}-{side}", repeats=1, method=settings,
                              claim=claim, workers=settings.get("workers", 4), **kwargs)
            for run in part["runs"]:
                if "artifacts" in run:
                    run["artifacts"] = (Path(f"{index:03}-{side}") / run["artifacts"]).as_posix()
            part["method"]["interleaved"] = True
            parts[side].append(part)
    combined = {side: combine(values, order) for side, values in parts.items()}
    result = compare(combined["base"], combined["change"], limits)
    if limits_path.read_bytes() != frozen:
        result = inconclusive(["base limits changed during run"])
    result["limits_sha256"] = bench.sha256(frozen)
    result["order"] = order
    for side, data in combined.items():
        bench.write_json(out / f"{side}.json", data)
    bench.write_json(out / "gate.json", result)
    return result


def performance_unit(unit, root, base_tree):
    root = Path(root).resolve()
    try:
        if base_tree is None:
            return inconclusive(["--base-tree is required for --validate-unit"])
        if "limits" in unit:
            return inconclusive(["performance unit cannot supply limits"])
        base_tree = Path(base_tree).resolve()
        limits_file = (base_tree / LIMITS_PATH).resolve()
        if limits_file.is_relative_to(root) or not limits_file.is_relative_to(base_tree):
            return inconclusive(["limits must be inside the base tree and outside the evidence root"])
        frozen = limits_file.read_bytes()
        paths = {}
        for key in ("baseline", "after", "profile"):
            path = (root / unit[key]).resolve()
            if not path.is_relative_to(root) or not path.is_file() or path.stat().st_size == 0:
                return inconclusive([f"{key} artifact missing or outside evidence root"])
            paths[key] = path
        data = {key: json.loads(paths[key].read_text(encoding="utf-8")) for key in ("baseline", "after")}
        reasons = [f"{side}: {reason}" for side, item in data.items() for reason in validate(item)]
        for side, item in data.items():
            profile = (root / item["method"].get("profile_artifact", "")).resolve()
            if profile != paths["profile"]:
                reasons.append(f"{side}: profile does not match limiter artifact")
        if reasons:
            return inconclusive(reasons)
        result = compare(data["baseline"], data["after"], json.loads(frozen),
                         require_faster=unit.get("require_faster", False))
        result["limits_sha256"] = bench.sha256(frozen)
        result.update({key: unit[key] for key in ("baseline", "after", "profile")})
        return result
    except (KeyError, TypeError, ValueError, OSError) as exc:
        return inconclusive([f"performance evidence: {exc}"])


def find_tree(executable):
    for parent in Path(executable).resolve().parents:
        if (parent / LIMITS_PATH).is_file():
            return parent
    raise ValueError("base tree cannot be located; pass --base-tree from the base checkout")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", type=Path)
    parser.add_argument("--change", type=Path)
    parser.add_argument("--base-tree", type=Path)
    parser.add_argument("--out", type=Path, default=Path("bench-results"))
    parser.add_argument("--repeats", type=int, default=30)
    parser.add_argument("--method", type=Path)
    parser.add_argument("--validate-unit", type=Path)
    args = parser.parse_args(argv)
    try:
        if args.validate_unit:
            result = performance_unit(json.loads(args.validate_unit.read_text(encoding="utf-8")),
                                      args.validate_unit.parent, args.base_tree)
        else:
            if args.base is None or args.change is None or args.repeats < 5:
                parser.error("--base, --change and at least five repeats are required")
            base_tree = args.base_tree or find_tree(args.base)
            method = json.loads(args.method.read_text(encoding="utf-8")) if args.method else {}
            result = run_gate(bench.command(args.base), bench.command(args.change), base_tree,
                              args.out, args.repeats, method)
    except (OSError, ValueError, TypeError, KeyError) as exc:
        result = inconclusive([str(exc)])
    print(json.dumps(result, allow_nan=False))
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
