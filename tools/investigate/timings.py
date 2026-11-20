"""Summarise recorded command timings; never launch commands."""

import math
import re


def inventory(repo):
    from pathlib import Path
    root = Path(repo)
    commands = set()
    for line in (root / "src/orch/store.rs").read_text(encoding="utf-8").splitlines():
        match = re.match(r'\s*\("([\w-]+)", (?:"([\w-]+)"|_)\)\s*=>', line)
        if match:
            commands.add(" ".join(p for p in match.groups() if p))
    for line in (root / "src/orch/commands.rs").read_text(encoding="utf-8").splitlines():
        if re.match(r'^ {12}"[\w-]+"(?: \| "[\w-]+")* =>', line):
            commands.update(re.findall(r'"([\w-]+)"', line.split("=>")[0]))
    return sorted(commands | {"schedule next", "schedule claim", "schedule release", "activity start", "activity finish"})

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


if __name__ == "__main__":
    import argparse
    import json
    from pathlib import Path
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("samples", type=Path)
    parser.add_argument("--repo", type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(summarise(json.loads(args.samples.read_text(encoding="utf-8")), inventory(args.repo)), indent=2))
