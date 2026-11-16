"""Summarise recorded command timings; never launch commands."""

import math

def summarise(rows, commands):
    output = {}
    for command in sorted(set(commands) | {r["command"] for r in rows}):
        samples = [r for r in rows if r["command"] == command]
        good = sorted(r["elapsed_ms"] for r in samples if r["exit_code"] == 0)
        output[command] = dict(status="observed" if good else "NOT_RUN", n=len(good),
            failed=sum(r["exit_code"] != 0 for r in samples),
            min_ms=min(good) if good else None, max_ms=max(good) if good else None,
            p95_ms=good[math.ceil(len(good) * .95) - 1] if good else None,
            p99_ms=good[math.ceil(len(good) * .99) - 1] if good else None)
    return output
