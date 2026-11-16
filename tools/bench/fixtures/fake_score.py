from pathlib import Path


def load_run(store_dir, logs_dir=None):
    root = Path(store_dir)
    assert len((root / "units.tsv").read_text(encoding="utf-8").splitlines()) == 151
    assert (root / "receipts").is_dir()
    return root


def score(run, tariff):
    assert tariff["models"] == {}
    return {"finished": True, "codex_busy_share": .5, "codex_mean_concurrency": 2,
            "ready_to_start_p95_s": .1, "accept_runs": 1, "wall_clock_s": 1,
            "codex_tokens": {"cached": 1000, "uncached": 1000, "output": 1000},
            "claude_tokens_per_verified_module": 10,
            "claude_tokens": {"input": 1500}, "unknown_usage": []}
