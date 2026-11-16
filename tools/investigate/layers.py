"""Classify dependency edges using the round-2 ruled order."""

import argparse
import json
from pathlib import Path

RULED_LAYERS = [
    ["base", "seams"], ["linux", "codegraph", "storage", "usage"], ["codex"], ["orch"],
    ["engine", "goal", "setup", "memory", "routines"], ["council", "graph", "hook", "laya", "review", "provenance"],
    ["paper", "research_program", "research_workspace"], ["evolve", "session", "modes", "board", "compute", "workshop"],
    ["bridge", "host", "service", "app"], ["desktop"], ["cli"],
]

def classify(metrics, ranks):
    upward, same = [], []
    for edge in metrics["edges"]:
        a, b = edge.get("source", edge.get("from")), edge.get("target", edge.get("to"))
        if a in ranks and b in ranks:
            if ranks[a] < ranks[b]:
                upward.append(edge)
            elif ranks[a] == ranks[b]:
                same.append(edge)
    return dict(upward=upward, same=same, unranked=sorted(set(metrics["top_modules"]) - ranks.keys()))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("metrics", type=Path)
    args = parser.parse_args()
    print(json.dumps(classify(json.loads(args.metrics.read_text(encoding="utf-8")),
        {m: rank for rank, mods in enumerate(RULED_LAYERS) for m in mods}), indent=2))
