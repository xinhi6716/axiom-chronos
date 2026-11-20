"""Re-reduce immutable P3 captures after symbol-parser changes."""
import argparse
import hashlib
import json
from pathlib import Path
import sqlite3

from p3 import parse_gdb, summarize


def reduce_run(run, platform):
    result = json.loads((run / "result.json").read_text(encoding="utf-8"))
    raw = sqlite3.connect(f"file:{(run / 'capture.sqlite').as_posix()}?mode=ro", uri=True)
    calls = [json.loads(row[0]) for row in raw.execute("SELECT record FROM calls ORDER BY ordinal")]
    raw.close()
    gdb = run / "gdb.txt"
    frames = parse_gdb(gdb.read_text(encoding="utf-8")) if gdb.exists() else []
    with sqlite3.connect(":memory:") as db:
        db.execute("CREATE TABLE frames (thread TEXT, wait TEXT, source TEXT, symbols_absent INTEGER)")
        db.executemany("INSERT INTO frames VALUES (?, ?, ?, ?)",
                       [(r["thread"], r["wait"], r["source"], r["symbols_absent"]) for r in frames])
        frames = [dict(zip(["thread", "wait", "source", "symbols_absent"], row))
                  for row in db.execute("SELECT * FROM frames")]
    holder = (run / "store-holder.txt").read_text(encoding="utf-8")
    result.update(summarize(calls, holder, frames, platform, result["injection"]))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scratch", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    results, manifest = [], []
    for platform, directory in [("windows", "windows-2"), ("linux", "wsl-2")]:
        for injection in ["none", "slow_git", "events"]:
            run = args.scratch / directory / injection
            result = reduce_run(run, platform)
            result["capture_id"] = f"{directory}/{injection}"
            result["workload_commit"] = "8a5337a1878115789d1684454fc3e7ce7d16d816"
            results.append(result)
            for path in sorted(run.iterdir()):
                if path.is_file():
                    manifest.append({"artifact": path.relative_to(args.scratch).as_posix(),
                                     "bytes": path.stat().st_size,
                                     "sha256": hashlib.sha256(path.read_bytes()).hexdigest()})
    args.output.mkdir(parents=True, exist_ok=True)
    for name, value in [("results.json", results), ("artifacts.json", manifest)]:
        data = json.dumps(value, indent=2) + "\n"
        if len(data.encode("utf-8")) >= 1_000_000:
            raise ValueError("derived table must stay below 1 MB")
        (args.output / name).write_text(data, encoding="utf-8")
    for result in results:
        assert result["source_unchanged"], "read-only fin source must remain unchanged"
        assert result["completed_calls"] == 16 and not result["errors"], "all sixteen load calls must finish successfully"
        if result["platform"] == "linux" and result["injection"] != "none":
            assert len(result["threads"]) == 16, "every blocked workload thread must be captured"
            assert all(row["wait"] != "unknown" and row["source"] for row in result["threads"]), "every blocked acquisition must map to source"
    print(f"validated {len(results)} captures")


if __name__ == "__main__":
    main()
