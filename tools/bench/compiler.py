"""RUSTC_WRAPPER: retain real compiler PID intervals, excluding metadata queries."""

import json
import os
from pathlib import Path
import subprocess
import sys
import time


def main():
    child = subprocess.Popen(sys.argv[1:])
    measured = any(arg in ("--crate-name", "rustc") for arg in sys.argv[2:])
    combined = Path(os.environ["BENCH_BUILD_LOG"])
    path = combined.with_name(f"{combined.stem}.{child.pid}.jsonl")
    def record(event):
        row = {"event": event, "pid": child.pid, "at_ns": time.time_ns(),
               "target": os.environ["CARGO_TARGET_DIR"], "argv": sys.argv[1:]}
        with path.open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(row) + "\n")
    if measured:
        record("start")
    code = child.wait()
    if measured:
        record("finish")
    return code


if __name__ == "__main__":
    sys.exit(main())
