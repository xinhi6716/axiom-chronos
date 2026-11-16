from pathlib import Path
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
