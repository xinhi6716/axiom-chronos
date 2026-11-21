"""Recompute investigation tables from explicit, read-only evidence directories."""

import argparse
from collections import Counter
from dataclasses import replace
import hashlib
import json
from pathlib import Path
import re
import subprocess

import events
import layers
import logs
import scorer
import sessions
import timings
import xcheck


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write(directory, name, value):
    text = json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False) + "\n"
    if len(text.encode("utf-8")) >= 1_000_000:
        raise ValueError(f"derived table exceeds 1 MB: {name}")
    if re.search(r"[A-Za-z]:[/\\]|/(?:home|Users|mnt)/", text):
        raise ValueError(f"machine path in derived table: {name}")
    (directory / name).write_text(text, encoding="utf-8")


def audit(matrix):
    result = []
    for line, text in enumerate(Path(matrix).read_text(encoding="utf-8").splitlines(), 1):
        if text.startswith("## 3."):
            break
        if not re.match(r"\| (?:PL-\d+|PR-\d+) \|", text):
            continue
        parts = [x.strip() for x in text.split("|")[1:-1]]
        today = parts[3]
        result.append(dict(id=parts[0], item=parts[1],
            classification="engine mechanism" if today in ("mechanism", "partial") else
                ("prompt text only" if today in ("prompt", "prompt only") else "absent"),
            baseline_status=today, owner=parts[-2], source=f"pstack-adoption.md:{line}"))
    return result


def observed_timings(calls, wish, inventory):
    rows = []
    for call in calls:
        if "orch" not in call["name"] or wish not in call["text"]:
            continue
        args = call["input"].get("args") or []
        if not args or call["start_ms"] is None or call["end_ms"] is None:
            continue
        try:
            result = json.loads(call["text"])
        except ValueError:
            continue
        if "exit_code" not in result:
            continue
        command = " ".join(args[:2]) if " ".join(args[:2]) in inventory else args[0]
        rows.append(dict(command=command,
            elapsed_ms=call["end_ms"] - call["start_ms"], exit_code=result["exit_code"],
            source=call["result_source"], call_source=call["source"],
            population="historical_fin_variable_size", measure="stream_tool_round_trip_not_cpu_profile"))
    return rows


def run(args):
    output = args.output.resolve()
    for root in (args.fin, args.beta, args.logs, args.evidence, args.ab_dir):
        if output.is_relative_to(root.resolve()):
            raise ValueError("output must be outside read-only input trees")
    output.mkdir(parents=True, exist_ok=True)
    score_hash = digest(args.ab_dir / "score.py")
    tariff_hash = digest(args.ab_dir / "tariff.json")
    ab = scorer.load(args.ab_dir)
    tariff = json.loads((args.ab_dir / "tariff.json").read_text(encoding="utf-8"))
    fin = ab.load_run(args.fin, args.logs)
    beta = ab.load_run(args.beta)
    fin_score, beta_score = ab.score(fin, tariff), ab.score(beta, tariff)
    if digest(args.ab_dir / "score.py") != score_hash or digest(args.ab_dir / "tariff.json") != tariff_hash:
        raise ValueError("scorer changed during recomputation; rerun against stable dependency")
    review_bytes = events.REVIEW_FILE.read_bytes()
    classes_bytes = events.RELEASE_CLASSES_FILE.read_bytes()
    releases = events.release_table(args.beta, json.loads(review_bytes), json.loads(classes_bytes)["rows"])
    write(output, "fin-score.json", fin_score)
    write(output, "beta-score.json", beta_score)
    log_calls = logs.calls(args.logs)
    p5 = events.failures(args.fin, log_calls)
    write(output, "p5-failures.json", p5)
    counts = Counter(row["state"] for row in p5)
    classes = Counter({name: 0 for name in ("missing_contract", "scope_architecture", "real_defect", "flaky_environment", "unknown")})
    classes.update(row["class"] for row in p5)
    write(output, "p5-summary.json", dict(transitions=dict(counts), classes=dict(classes),
        shares={key: value / len(p5) for key, value in sorted(classes.items())},
        cause_counts=dict(Counter(row["cause"] for row in p5)),
        by_state={state: dict(Counter(row["class"] for row in p5 if row["state"] == state)) for state in counts},
        lint_observed_transitions=sum(row["pre_review_lint_candidate"] for row in p5),
        lint_distinct_diagnostics=len({tuple(row["diagnostic_sources"]) for row in p5 if row["pre_review_lint_candidate"]}),
        lint_distinct_matched_gates=len({row["matched_gate"] for row in p5 if row["pre_review_lint_candidate"]}),
        caveat="transitions may share one ACCEPT failure; diagnostic rule classes are hypotheses, not capability labels"))
    write(output, "beta-releases.json", releases)
    wishes = {e.get("wish") for e in fin.events if e.get("wish")}
    if len(wishes) != 1:
        raise ValueError("fin evidence must identify exactly one wish")
    claude = sessions.analyse(fin, args.logs)
    message_rows = claude.pop("messages")
    costs = {}
    for label in ("decision", "status", "wait", "unclassified"):
        keys = {(r["session"], r["message"]) for r in message_rows if r["activity"] == label}
        subset = replace(fin, messages={k: v for k, v in fin.messages.items() if k in keys}, reports=[], receipts=[], budget={})
        costs[label] = ab.score(subset, tariff)["priced_cost_usd"]
    claude["summary"]["priced_cost_usd_by_observed_activity"] = costs
    following = {row["following"] for row in claude["wait_gaps"]}
    subset = {}
    for key, value in fin.messages.items():
        if value["source"] in following:
            usage = {**value["usage"], "input_tokens": 0, "cache_read_input_tokens": 0, "output_tokens": 0}
            subset[key] = {**value, "usage": usage}
    claude["summary"]["observed_after_gap_cache_write_usd"] = ab.score(
        replace(fin, messages=subset, reports=[], receipts=[], budget={}), tariff)["priced_cost_usd"]
    claude["summary"]["session_context"] = []
    for sid in sorted({r["session"] for r in message_rows if r["session"]}):
        rows = [r for r in message_rows if r["session"] == sid]
        claude["summary"]["session_context"].append(dict(session=sid, messages=len(rows),
            max_context=max((r["tokens"]["input"] + r["tokens"]["cached"] + r["tokens"]["write"]
                            for r in rows if r["tokens"] is not None), default=None),
            source=rows[0]["source"]))
    attribution = sessions.attribute_sessions(args.logs, next(iter(wishes)))
    session_costs = {}
    for sid in attribution:
        subset = replace(fin, messages={k: v for k, v in fin.messages.items() if k[0] == sid}, reports=[], receipts=[], budget={})
        session_costs[(sid, "*")] = ab.score(subset, tariff)["priced_cost_usd"]
    claude["summary"]["attribution"] = dict(wish=next(iter(wishes)),
        sessions=[dict(session=sid, priced_cost_usd=session_costs[(sid, "*")], **row) for sid, row in attribution.items()],
        cost_usd=sessions.cost_by_attribution(session_costs, attribution))
    non_claude = fin_score["priced_cost_usd"] - sum(fin_score["claude_usd_by_model"].values())
    claude["summary"]["attribution"]["non_claude_store_priced_usd"] = non_claude
    claude["summary"]["attribution"]["fin_attributable_known_usd"] = (
        claude["summary"]["attribution"]["cost_usd"]["attributed_usd"] + non_claude)
    claude["summary"]["attribution"]["populations"] = dict(
        all_supplied_logs_and_store="priced_cost_usd in fin-score.json: fin store plus all supplied logs, multi-wish",
        claude_all_supplied_logs="cost_usd.total_usd",
        fin_attributable="attributed sessions plus the non-Claude spend recorded in the fin store itself")
    write(output, "p6-claude.json", claude)
    write(output, "p7-codex.json", sessions.codex_analysis(fin, args.fin))
    command_inventory = timings.inventory(args.repo)
    samples = observed_timings(log_calls, next(iter(wishes)), command_inventory)
    write(output, "p9-timings.json", dict(samples=samples, commands=timings.summarise(samples, command_inventory),
        inventory=command_inventory, inventory_source=["src/orch/store.rs:1686", "src/orch/commands.rs:78"],
        controlled_150_unit_profile="NOT_RUN", preserved_architect_ranges_ms={"status": [58, 71],
            "frontier show": [50, 65], "module-context": [161, 184]},
        preserved_source="planb/investigation.md:192", preserved_raw_samples="NOT_PRESENT_IN_EVIDENCE_COPY"))
    measured = xcheck.measure(args.repo)
    write(output, "source-crosscheck.json", measured)
    write(output, "ruled-layer-crosscheck.json", layers.classify(measured,
        {m: rank for rank, mods in enumerate(layers.RULED_LAYERS) for m in mods}))
    write(output, "p11-audit.json", audit(args.matrix))
    hashes = []
    inputs = [("fin", args.fin), ("logs", args.logs), ("beta", args.beta), ("scratch", args.evidence)]
    for label, root in inputs:
        if label in ("logs", "scratch"):
            candidates = root.iterdir()
        else:
            candidates = [root / "events.jsonl", root / "units.tsv", root / "receipts/runs.jsonl",
                          root / "interventions.jsonl", root / "research/program/budget.json",
                          *(root / "reports").glob("*.json"), *(root / "briefs").glob("*.md")]
        for path in sorted(candidates):
            if path.is_file() and path.suffix in (".json", ".jsonl", ".md", ".tsv", ".txt", ".py", ".out"):
                hashes.append(dict(source=label + "/" + path.relative_to(root).as_posix(), sha256=digest(path)))
    write(output, "inputs.json", dict(inputs=hashes, scorer_sha256=score_hash,
        tariff_sha256=tariff_hash, matrix_sha256=digest(args.matrix),
        tool_sha256={p.name: digest(p) for p in sorted(Path(__file__).parent.glob("*.py"))},
        review_file_sha256=hashlib.sha256(review_bytes).hexdigest(),
        release_classes_sha256=hashlib.sha256(classes_bytes).hexdigest(),
        repo_commit=subprocess.check_output(["git", "-C", str(args.repo), "rev-parse", "HEAD"], text=True).strip(),
        evidence_kind="descriptive_reconstruction_no_independent_causal_validation"))
    print(json.dumps(dict(p5=dict(counts), p5_classes=dict(classes), beta_releases=len(releases["rows"]),
        unknown_usage=fin_score["unknown_usage"], p7_ratio=sessions.codex_analysis(fin, args.fin)["input_output_ratio"],
        p9_samples=len(samples)), indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("fin", "beta", "logs", "evidence", "ab-dir", "repo", "matrix", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    run(parser.parse_args())
