"""Analyse messages using the A/B scorer's deduplicated usage."""

from collections import Counter, defaultdict
import json
from pathlib import Path
import re
import statistics

from logs import blocks, records, milliseconds


def activity(blocks):
    labels = []
    for block in blocks:
        if block.get("type") != "tool_use":
            continue
        name = block.get("name", "").lower()
        inp = block.get("input") or {}
        args = inp.get("args") or []
        command = str(inp.get("command", "")).strip().lower()
        if name in ("bash", "powershell") and re.fullmatch(r"(?:sleep|start-sleep)\s+(?:-seconds\s+)?\d+(?:\.\d+)?", command):
            labels.append("wait")
        elif name == "sendmessage" or (name == "agent" and inp.get("resume")):
            labels.append("unclassified")
        elif ("orch" in name and args[:1] in (["status"], ["next"], ["claims"], ["events"])) or re.fullmatch(r"(?:\S+\s+)?orch\s+(?:status|next|claims|events)(?:\s+[^;&|]+)?", command):
            labels.append("status")
        elif "orch" in name and args[:1] in (["unit"], ["review"], ["accept"], ["claim"], ["release"], ["require"], ["map"]):
            labels.append("decision")
        elif re.search(r"\borch\s+(?:unit add|review |accept |claim |release |map )", command) or name in ("write", "edit") or "codex_run" in name:
            labels.append("decision")
        else:
            labels.append("unclassified")
    if "decision" in labels:
        return "decision"
    if labels and set(labels) == {"wait"}:
        return "wait"
    if labels and set(labels) <= {"wait", "status"}:
        return "status"
    return "unclassified"


def tokens(usage):
    write = usage.get("cache_creation_input_tokens")
    if write is None:
        write = sum((usage.get("cache_creation") or {}).get(k, 0)
                    for k in ("ephemeral_5m_input_tokens", "ephemeral_1h_input_tokens"))
    return dict(input=usage.get("input_tokens", 0), cached=usage.get("cache_read_input_tokens", 0),
                write=write, output=usage.get("output_tokens", 0))


def analyse(run, logs):
    metadata = {}
    session_files = defaultdict(set)
    for path in sorted(Path(logs).glob("*.jsonl")):
        for line, record in records(path):
            if record.get("type") != "assistant" or not isinstance(record.get("message"), dict):
                continue
            message = record["message"]
            key = (record.get("session_id"), message.get("id"))
            if key not in run.messages:
                continue
            session_files[key[0]].add(path.name)
            entry = metadata.setdefault(key, dict(blocks={}, time=None, sources=set(), parent=False))
            for block in blocks(record):
                entry["blocks"][json.dumps(block, sort_keys=True)] = block
            timestamp = milliseconds(record.get("timestamp"))
            if timestamp is not None:
                entry["time"] = min(entry["time"], timestamp) if entry["time"] is not None else timestamp
            entry["sources"].add(f"logs/{path.name}:{line}")
            entry["parent"] |= bool(record.get("parent_tool_use_id"))
    messages, summaries = [], defaultdict(lambda: dict(messages=0, input=0, cached=0, write=0, output=0))
    for key, value in run.messages.items():
        info = metadata.get(key, dict(blocks={}, sources=set(), time=None, parent=False))
        label = activity(list(info["blocks"].values()))
        counters = tokens(value["usage"]) if value.get("usage_known", True) else None
        row = dict(session=key[0], message=key[1], model=value["model"], activity=label,
            decision_pending=value.get("decision_pending"), tokens=counters, ts_ms=info["time"],
            source=value["source"], parent=info["parent"])
        messages.append(row)
        summaries[label]["messages"] += 1
        if counters is not None:
            for name, count in counters.items():
                summaries[label][name] += count
    waits = []
    grouped = defaultdict(list)
    for row in messages:
        grouped[(row["session"], row["parent"])].append(row)
    for rows in grouped.values():
        rows.sort(key=lambda x: (x["ts_ms"] is None, x["ts_ms"] or 0))
        for previous, following in zip(rows, rows[1:]):
            if previous["ts_ms"] is not None and following["ts_ms"] is not None:
                gap = following["ts_ms"] - previous["ts_ms"]
                if gap >= 300_000 and previous["activity"] in ("wait", "status"):
                    waits.append(dict(previous=previous["source"], following=following["source"], gap_ms=gap,
                        following_cache_write_tokens=(following["tokens"] or {}).get("write"),
                        attribution="observed_after_gap_not_causal", status="hypothesis"))
    decisions = summaries["decision"]["messages"]
    decision_tokens = sum(v for k, v in summaries["decision"].items() if k != "messages")
    total = len(messages)
    return dict(messages=sorted(messages, key=lambda x: (str(x["session"]), str(x["message"]))),
        summary=dict(activity=dict(summaries), messages=total, sessions=len(session_files),
            files_per_session={k: len(v) for k, v in sorted(session_files.items())},
            status_share=summaries["status"]["messages"] / total if total else None,
            observed_tokens_per_decision_message=decision_tokens / decisions if decisions else None,
            true_tokens_per_decision=None, causal_wait_rewrite_cost=None,
            unknown_usage_messages=sum(row["tokens"] is None for row in messages)), wait_gaps=waits)

ATTRIBUTION_FLOOR = 0.01


def attribute_sessions(logs, wish):
    counts = defaultdict(lambda: [0, 0])
    for path in sorted(Path(logs).glob("*.jsonl")):
        with path.open(encoding="utf-8") as stream:
            for text in stream:
                if not text.strip():
                    continue
                session = json.loads(text).get("session_id")
                if session is None:
                    continue
                counts[session][0] += 1
                counts[session][1] += wish in text
    result = {}
    for session, (records_seen, with_wish) in sorted(counts.items()):
        share = with_wish / records_seen
        label = "attributed" if share >= ATTRIBUTION_FLOOR else ("mention_only" if with_wish else "unrelated")
        result[session] = dict(attribution=label, records=records_seen, records_with_wish=with_wish, share=share,
            rule=f"attributed when the wish id is in at least {ATTRIBUTION_FLOOR:.0%} of the session's records; "
                 "any lower mention is mention_only; none is unrelated")
    return result


def cost_by_attribution(costs, attribution):
    totals = dict(attributed_usd=0.0, mention_only_usd=0.0, unrelated_usd=0.0)
    for (session, _), usd in costs.items():
        totals[attribution[session]["attribution"] + "_usd"] += usd
    totals["total_usd"] = sum(totals.values())
    return totals


def codex_analysis(run, store):
    total_input = total_output = total_cached = 0
    reports = {r["run_started_ms"]: (source, r) for source, r in run.reports}
    seen, attempts = set(), []
    fixes = {state.split(":", 1)[1] for state in run.units.values() if state.startswith("superseded:")}
    for receipt in sorted(run.receipts, key=lambda r: r["started_ms"]):
        source, report = reports.get(receipt["started_ms"], (None, {}))
        usage = report.get("usage")
        session = report.get("session_id") or report.get("thread_id")
        kind = "unknown" if session is None else ("resumed_observed" if session in seen else "fresh_observed")
        if session is not None:
            seen.add(session)
        brief = Path(store) / "briefs" / (receipt["unit"] + ".md")
        row = dict(unit=receipt["unit"], started_ms=receipt["started_ms"], session_kind=kind,
                   fix=receipt["unit"] in fixes, source=source, receipt_source=f"receipts/runs.jsonl:{run.receipts.index(receipt)+1}",
                   brief_bytes=brief.stat().st_size if brief.is_file() else None, input_per_turn=None,
                   cached=None, input=None, output=None)
        if usage is not None:
            row.update(input=usage.get("inputTokens", 0), cached=usage.get("cachedInputTokens", 0), output=usage.get("outputTokens", 0))
            total_input += row["input"]
            total_cached += row["cached"]
            total_output += row["output"]
        attempts.append(row)
    groups = {}
    for kind in ("fresh_observed", "resumed_observed", "unknown"):
        rows = [a for a in attempts if a["session_kind"] == kind and a["fix"]]
        known = [a for a in rows if a["input"] is not None]
        groups[kind] = dict(fix_attempts=len(rows), known_usage=len(known),
                           input_per_attempt=sum(a["input"] for a in known) / len(known) if known else None,
                           output_per_attempt=sum(a["output"] for a in known) / len(known) if known else None)
    sizes = [a["brief_bytes"] for a in attempts if a["brief_bytes"] is not None]
    return dict(input_output_ratio=total_input / total_output if total_output else None,
        cached_input_share=total_cached / total_input if total_input else None,
        input_tokens=total_input, cached_tokens=total_cached, output_tokens=total_output,
        unknown_attempts=sum(a["input"] is None for a in attempts), attempts=attempts, groups=groups,
        brief_bytes=dict(n=len(sizes), median=statistics.median(sizes) if sizes else None, max=max(sizes) if sizes else None),
        interpretation="observational_first_seen_session_not_randomized_freshness; per-turn records absent")


if __name__ == "__main__":
    import argparse
    import scorer
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path)
    parser.add_argument("--logs", type=Path, required=True)
    parser.add_argument("--ab-dir", type=Path, required=True)
    args = parser.parse_args()
    run = scorer.load(args.ab_dir).load_run(args.store, args.logs)
    result = analyse(run, args.logs)
    result.pop("messages")
    print(json.dumps(dict(claude=result, codex=codex_analysis(run, args.store)), indent=2))
