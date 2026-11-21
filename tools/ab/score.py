"""One stdlib-only scorer for both A/B arms. Times in inputs are milliseconds."""

import argparse
from bisect import bisect_right
import csv
from dataclasses import dataclass
import json
import math
from pathlib import Path
import sys


SCORER_PYTHON = (3, 12)


class UnknownModel(ValueError):
    """Usage cannot be priced because its model is absent from the tariff."""


def jsonl(path):
    """Stream records, including large assistant logs, without loading a file."""
    if path.is_file():
        with path.open(encoding="utf-8") as stream:
            for line in stream:
                if line.strip():
                    yield json.loads(line)


def max_fields(target, incoming):
    """Merge nested usage counters independently, not by record arrival order."""
    for key, value in incoming.items():
        if isinstance(value, dict):
            max_fields(target.setdefault(key, {}), value)
        elif isinstance(value, (int, float)) and not isinstance(value, bool):
            target[key] = max(target.get(key, 0), value)


@dataclass
class Run:
    events: list
    receipts: list
    reports: list
    units: dict
    interventions: list
    budget: dict
    messages: dict


MIXED_MODEL = "<mixed-model-session>"


def evidence_attempts(root, logs_dir, receipts):
    """Recover only explicitly linked attempts; cumulative sessions cannot be split."""
    paths = set((root / "sessions").rglob("*.jsonl"))
    if logs_dir is not None:
        paths.update(Path(logs_dir).rglob("*.jsonl"))
    evidence = []
    for path in sorted(paths):
        session, model, usage, observed = None, None, {}, False
        candidates = []
        for line, record in enumerate(jsonl(path), 1):
            payload = record.get("payload") or {}
            if record.get("type") == "session_meta":
                session = payload.get("id")
            elif record.get("type") == "turn_context":
                incoming_model = payload.get("model")
                if incoming_model is None:
                    continue
                if model is not None and incoming_model != model:
                    model = MIXED_MODEL
                else:
                    model = incoming_model
            elif record.get("type") == "event_msg" and payload.get("type") == "token_count":
                total = (payload.get("info") or {}).get("total_token_usage")
                if total is not None:
                    observed = True
                    max_fields(usage, total)
            elif record.get("type") == "result" and record.get("usage") is not None:
                candidates.append((f":{line}", record.get("session_id", session),
                                   record.get("model", model), record["usage"],
                                   record.get("run_started_ms")))
        if observed:
            candidates.append(("", session, model, usage, None))
        relative = path.relative_to(root).as_posix() if path.is_relative_to(root) else (
            "logs/" + path.relative_to(Path(logs_dir)).as_posix())
        for suffix, sid, resolved_model, counters, started in candidates:
            if resolved_model is None or resolved_model == MIXED_MODEL:
                continue
            matches = [r for r in receipts if (
                (r["started_ms"] == started and
                 (sid is None or r.get("session_id", sid) == sid)) if started is not None
                else sid is not None and r.get("session_id") == sid)]
            if len(matches) != 1:
                continue
            evidence.append((relative + suffix, {"run_started_ms": matches[0]["started_ms"],
                "model": resolved_model, "usage": {
                    "inputTokens": counters.get("input_tokens", counters.get("inputTokens", 0)),
                    "cachedInputTokens": counters.get("cached_input_tokens", counters.get("cachedInputTokens", 0)),
                    "outputTokens": counters.get("output_tokens", counters.get("outputTokens", 0)),
                }}))
    return evidence


def load_run(store_dir, logs_dir=None) -> Run:
    root = Path(store_dir)
    events = sorted(jsonl(root / "events.jsonl"), key=lambda e: e["ts_ms"])
    receipts = list(jsonl(root / "receipts" / "runs.jsonl"))
    reports = []
    for path in sorted((root / "reports").glob("*.json")):
        if not path.name.endswith(".changed.json"):
            report = json.loads(path.read_text(encoding="utf-8"))
            # Scope/verdict sidecars are not run reports. An actual report
            # with null/missing usage is still retained as unknown usage.
            if isinstance(report, dict) and "run_started_ms" in report:
                reports.append((path.relative_to(root).as_posix(), report))
    recovered = evidence_attempts(root, logs_dir, receipts)
    for receipt in receipts:
        started = receipt["started_ms"]
        matching = [(s, r) for s, r in reports if r["run_started_ms"] == started]
        if any(r.get("usage") is not None for _, r in matching):
            continue
        alternatives = [(s, r) for s, r in recovered if r["run_started_ms"] == started]
        if not alternatives:
            continue
        models = {r["model"] for _, r in alternatives}
        if len(models) != 1:
            raise ValueError("Conflicting models in attempt recovery")
        usage = {}
        for _, report in alternatives:
            max_fields(usage, report["usage"])
        reports = [(s, r) for s, r in reports if r["run_started_ms"] != started]
        reports.append((alternatives[0][0], {**alternatives[0][1], "usage": usage}))
    units = {}
    path = root / "units.tsv"
    if path.is_file():
        with path.open(encoding="utf-8", newline="") as stream:
            header = stream.readline()
            # The real fin export escapes TSV separators/newlines literally.
            # Ordinary tab-separated stores take the unchanged csv path.
            if "\t" not in header and "\\t" in header:
                lines = (line.replace("\\t", "\t")
                         for line in (header + stream.read()).split("\\n") if line)
                rows = csv.DictReader(lines, delimiter="\t")
            else:
                stream.seek(0)
                rows = csv.DictReader(stream, delimiter="\t")
            for row in rows:
                units[row["id"]] = row["state"]
    budget_path = root / "research" / "program" / "budget.json"
    budget = (json.loads(budget_path.read_text(encoding="utf-8"))
              if budget_path.is_file() else {})
    messages = {}
    if logs_dir is not None:
        for path in sorted(Path(logs_dir).rglob("*.jsonl")):
            for line, record in enumerate(jsonl(path), 1):
                if record.get("type") != "assistant":
                    continue
                message = record.get("message", {})
                if message.get("model") == "<synthetic>":
                    continue
                key = (record.get("session_id"), message["id"])
                model = message.get("model")
                entry = messages.setdefault(key, {
                    "model": model, "usage": {}, "decision_pending": record.get("decision_pending"),
                    "usage_known": False,
                    "source": "logs/" + path.relative_to(Path(logs_dir)).as_posix() + f":{line}",
                })
                if entry["model"] != model:
                    raise ValueError("Conflicting models for one assistant message")
                entry["usage_known"] |= message.get("usage") is not None
                if entry["decision_pending"] != record.get("decision_pending"):
                    entry["decision_pending"] = None
                max_fields(entry["usage"], message.get("usage") or {})
    return Run(events, receipts, reports, units,
               list(jsonl(root / "interventions.jsonl")), budget, messages)


def p95(values):
    return sorted(values)[math.ceil(0.95 * len(values)) - 1] if values else 0.0


def idle_time(window, intervals):
    """Sweep half-open intervals; each idle millisecond gets one priority tag."""
    start, end = window
    categories = ("wish_down", "hangs", "waiting_claude", "accept_queue",
                  "builds", "barriers", "other")
    totals = dict.fromkeys(categories, 0.0)
    if end <= start:
        return 0.0, totals
    changes = {start: [], end: []}
    for category, spans in intervals.items():
        for left, right in spans:
            left, right = max(start, left), min(end, right)
            if right > left:
                changes.setdefault(left, []).append((category, 1))
                changes.setdefault(right, []).append((category, -1))
    active = dict.fromkeys(intervals, 0)
    busy_ms = 0
    previous = start
    for timestamp in sorted(changes):
        duration = timestamp - previous
        if active["busy"]:
            busy_ms += duration
        else:
            category = next((name for name in categories[:-1] if active[name]), "other")
            totals[category] += duration / 1000
        for category, delta in changes[timestamp]:
            active[category] += delta
        previous = timestamp
    return busy_ms / 1000, totals


def score(run, tariff) -> dict:
    if sys.version_info[:2] != SCORER_PYTHON:
        raise ValueError("scorer requires Python 3.12")

    events, receipts = run.events, run.receipts
    nonheartbeat = [e["ts_ms"] for e in events if e["kind"] != "heartbeat"]
    starts = nonheartbeat + [r["started_ms"] for r in receipts]
    ends = nonheartbeat + [r["ended_ms"] for r in receipts
                           if r.get("ended_ms") is not None]
    start = min(starts, default=0)
    end = max(ends, default=start)
    wall = max(0, end - start) / 1000

    claimed, verified = set(), set()
    first_claim = None
    last_verified = None
    claim_times, briefs, unit_modules = {}, {}, {}
    open_activities, activities, open_builds, builds = {}, [], {}, []
    active_modules, barrier_start, barriers = set(), start, []
    last_built, accepts, links = {}, [], {}
    accept_runs = reviews = event_resumes = 0

    for event in events:
        timestamp, kind = event["ts_ms"], event["kind"]
        module, unit = event.get("module"), event.get("unit")
        data = event.get("data") or {}
        if kind == "module_claimed":
            if module in claimed and module not in verified and data.get("by") != "supervisor":
                event_resumes += 1
            claimed.add(module)
            claim_times.setdefault(module, []).append(timestamp)
            if first_claim is None:
                first_claim = timestamp
            if not active_modules:
                barriers.append((barrier_start, timestamp))
            active_modules.add(module)
        elif kind in ("module_verified", "module_released"):
            was_active = bool(active_modules)
            active_modules.discard(module)
            if was_active and not active_modules:
                barrier_start = timestamp
            if kind == "module_verified":
                verified.add(module)
                last_verified = timestamp
        if kind == "unit_state":
            unit_modules[unit] = module
            state = data.get("state", "")
            if state in ("built", "verified"):
                last_built[module] = timestamp
            if state.startswith("superseded:"):
                links[unit] = state.partition(":")[2]
        if kind == "module_verified" or (kind == "unit_state" and data.get("state") == "accept-failed"):
            accept_runs += 1
            if module in last_built:
                accepts.append((last_built.pop(module), timestamp))
        if kind == "activity_start":
            open_activities[data["activity"]] = event
            reviews += data.get("phase") == "review"
        elif kind == "activity_finish":
            opened = open_activities.pop(data["activity"], None)
            if opened is not None:
                activities.append((opened["ts_ms"], timestamp))
            phase = data.get("phase", (opened or {}).get("data", {}).get("phase"))
            if phase == "brief":
                briefs.setdefault(module, []).append(timestamp)
        elif kind == "build_start":
            open_builds[module] = timestamp
        elif kind == "build_finish" and module in open_builds:
            builds.append((open_builds.pop(module), timestamp))

    if not active_modules:
        barriers.append((barrier_start, end))
    activities.extend((e["ts_ms"], end) for e in open_activities.values())
    finished = bool(claimed) and claimed <= verified and all(
        state == "verified" or state.startswith("superseded:")
        for state in run.units.values()
    )
    window = (first_claim if first_claim is not None else end,
              last_verified if finished else end)
    busy = [(r["started_ms"], r["ended_ms"] if r.get("ended_ms") is not None else end)
            for r in receipts]
    gaps = [(a["ts_ms"], b["ts_ms"]) for a, b in zip(events, events[1:])
            if b["ts_ms"] - a["ts_ms"] > 120_000]
    busy_s, idle_split = idle_time(window, {
        "busy": busy, "wish_down": gaps,
        "hangs": [(a + 1_800_000, b) for a, b in activities],
        "waiting_claude": activities, "accept_queue": accepts,
        "builds": builds, "barriers": barriers,
    })
    window_s = max(0, window[1] - window[0]) / 1000
    busy_share = busy_s / window_s if window_s else 0.0
    waits = []
    for receipt in receipts:
        module = unit_modules.get(receipt["unit"])
        timestamp = receipt["started_ms"]
        completions = briefs.get(module, [])
        index = bisect_right(completions, timestamp)
        if index:
            ready = completions[index - 1]
        elif module in claim_times:
            ready = claim_times[module][0]
        else:
            continue
        waits.append(max(0, timestamp - ready) / 1000)

    for unit, state in run.units.items():
        if state.startswith("superseded:"):
            links[unit] = state.partition(":")[2]
    max_chain = 0
    for unit in links:
        seen = set()
        cursor, length = unit, 0
        while cursor in links:
            if cursor in seen:
                raise ValueError("Cyclic superseded unit chain")
            seen.add(cursor)
            length += 1
            cursor = links[cursor]
        max_chain = max(max_chain, length)

    models = tariff["models"]

    def rates(model):
        if model not in models:
            raise UnknownModel(str(model))
        return models[model]

    claude_usd, unknown = {}, []
    for message in run.messages.values():
        model, usage = message["model"], message["usage"]
        price = rates(model)
        if not model.startswith("claude-"):
            continue
        if not message.get("usage_known", True):
            unknown.append({"source": message["source"], "model": model, "reason": "usage is null"})
            continue
        creation = usage.get("cache_creation")
        if creation is None:
            five, hour = usage.get("cache_creation_input_tokens", 0), 0
        else:
            five = creation.get("ephemeral_5m_input_tokens", 0)
            hour = creation.get("ephemeral_1h_input_tokens", 0)
        cost = (usage.get("input_tokens", 0) * price["input_uncached"]
                + usage.get("cache_read_input_tokens", 0) * price["input_cached"]
                + five * price["cache_write_5m"] + hour * price["cache_write_1h"]
                + usage.get("output_tokens", 0) * price["output"]) / 1_000_000
        claude_usd[model] = claude_usd.get(model, 0.0) + cost

    tokens = {"cached": 0, "uncached": 0, "output": 0}
    codex_usd = 0.0
    reported_starts = set()
    for source, report in run.reports:
        reported_starts.add(report.get("run_started_ms"))
        model, usage = report.get("model"), report.get("usage")
        if usage is None:
            unknown.append({"source": source, "model": model, "reason": "usage is null"})
            continue
        price = rates(model)
        cached = usage.get("cachedInputTokens", 0)
        uncached = usage.get("inputTokens", 0) - cached
        output = usage.get("outputTokens", 0)
        tokens["cached"] += cached
        tokens["uncached"] += uncached
        tokens["output"] += output
        codex_usd += (uncached * price["input_uncached"] + cached * price["input_cached"]
                      + output * price["output"]) / 1_000_000
    for index, receipt in enumerate(receipts, 1):
        if receipt["started_ms"] not in reported_starts:
            unknown.append({"source": f"receipts/runs.jsonl:{index}",
                            "reason": "no matching report, session record or stream usage"})
    budget_usd = 0.0
    for member, spent in run.budget.get("spent", {}).items():
        usd = spent.get("usd")
        if usd is not None:
            budget_usd += usd
        unpriced_tokens = spent.get("unpriced_tokens", 0)
        if unpriced_tokens > 0:
            unknown.append({"source": f"research/program/budget.json:spent.{member}",
                            "model": member, "reason": f"unpriced_tokens={unpriced_tokens}"})

    verified_units = {u for u, state in run.units.items() if state == "verified"}
    attempts = {}
    for receipt in receipts:
        attempts[receipt["unit"]] = attempts.get(receipt["unit"], 0) + 1
    failed = {e.get("unit") for e in events if e["kind"] == "unit_state"
              and (e.get("data") or {}).get("state") in ("accept-failed", "failed")}
    first_pass = verified_units - failed - set(links.values())
    first_pass = {u for u in first_pass if attempts.get(u, 0) == 1}
    gate_units = {r["unit"] for r in receipts for _, report in run.reports
                  if report["run_started_ms"] == r["started_ms"]
                  and report.get("work_kind") == "gate_only"}
    classified_starts = {report["run_started_ms"] for _, report in run.reports
                         if report.get("work_kind") in ("gate_only", "implementation")}
    gates_known = all(r["started_ms"] in classified_starts for r in receipts)
    claude_tokens = 0
    idle_tokens = 0
    idle_known = not unknown
    for message in run.messages.values():
        if not message["model"].startswith("claude-"):
            continue
        usage = message["usage"]
        writes = usage.get("cache_creation_input_tokens")
        if writes is None:
            writes = sum((usage.get("cache_creation") or {}).get(k, 0)
                         for k in ("ephemeral_5m_input_tokens", "ephemeral_1h_input_tokens"))
        count = writes + sum(usage.get(k, 0) for k in
                             ("input_tokens", "cache_read_input_tokens", "output_tokens"))
        claude_tokens += count
        if message.get("decision_pending") is False:
            idle_tokens += count
        elif message.get("decision_pending") is not True:
            idle_known = False
    for _, report in run.reports:
        usage = report.get("usage")
        if usage is None:
            idle_known = False
            continue
        count = usage.get("inputTokens", 0) + usage.get("outputTokens", 0)
        if report.get("decision_pending") is False:
            idle_tokens += count
        elif report.get("decision_pending") is not True:
            idle_known = False

    return {
        "wall_clock_s": wall, "finished": finished,
        "codex_busy_share": busy_share,
        "slot_idle_while_eligible_share": 1 - busy_share if window_s else 0.0,
        "codex_mean_concurrency": sum(max(0, b - a) / 1000 for a, b in busy) / wall if wall else 0.0,
        "idle_split": idle_split, "accept_runs": accept_runs,
        "accept_queue_wait_p95_s": p95([(b - a) / 1000 for a, b in accepts]),
        "ready_to_start_p95_s": p95(waits), "reviews": reviews,
        "fix_units": len(set(links.values())), "max_fix_chain": max_chain,
        "claude_usd_by_model": claude_usd, "codex_tokens": tokens,
        "priced_cost_usd": sum(claude_usd.values()) + codex_usd + budget_usd,
        "unknown_usage": unknown,
        "manual_resumes": event_resumes + sum(r.get("kind") == "resume" for r in run.interventions),
        "intervention_minutes": 2.0 * event_resumes + sum(r.get("minutes", 2.0) for r in run.interventions),
        "first_pass_rate": len(first_pass) / len(verified_units) if verified_units else None,
        "reviews_per_verified_unit": reviews / len(verified_units) if verified_units else None,
        "gate_only_units": len(gate_units) if gates_known else None,
        "codex_input_per_verified_module": (tokens["cached"] + tokens["uncached"]) / len(verified) if verified else None,
        "codex_uncached_per_verified_module": tokens["uncached"] / len(verified) if verified else None,
        "claude_tokens_per_verified_module": claude_tokens / len(verified) if verified else None,
        "idle_tokens": idle_tokens if idle_known else None,
        "provisional_tariff_models": sorted(
            model for model, price in models.items() if price.get("provisional") is True),
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path)
    parser.add_argument("--logs", type=Path)
    parser.add_argument("--tariff", type=Path, required=True)
    parser.add_argument("--json", action="store_true", help="print the metrics as JSON")
    args = parser.parse_args(argv)
    try:
        result = score(load_run(args.store, args.logs),
                       json.loads(args.tariff.read_text(encoding="utf-8")))
    except UnknownModel as exc:
        print(f"UnknownModel: {exc}", file=sys.stderr)
        return 2
    except ValueError as exc:
        print(f"Scoring refused: {exc}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2, allow_nan=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
