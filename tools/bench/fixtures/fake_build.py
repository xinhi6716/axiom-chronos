import json
import os
from pathlib import Path
import subprocess
import sys
import time

root = Path(os.environ["BENCH_BUILD_LOG"]).parent
if len(sys.argv) > 1:
    (root / f"ready-{os.getpid()}").write_text("ready", encoding="utf-8")
    deadline = time.monotonic() + 10
    while len(list(root.glob("ready-*"))) < int(os.environ["BENCH_WORKERS"]):
        if time.monotonic() >= deadline:
            sys.exit(8)
        time.sleep(.005)
    time.sleep(.1)
else:
    wrapper = json.loads(os.environ["BENCH_RUSTC_WRAPPER"])
    sys.exit(subprocess.call(wrapper + [sys.executable, __file__, "rustc"]))
