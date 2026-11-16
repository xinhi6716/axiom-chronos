import csv
import json
import os
from pathlib import Path
import sys

home = Path(os.environ["AXIOM_HOME"])
assert home == Path(os.environ["AXIOM_DATA_HOME"])
store = Path(os.environ["ORCH_STORE"])
args = sys.argv[1:]
if args == ["--version"]:
    print("axiom fake")
elif args == ["bridge"]:
    for line in sys.stdin:
        request = json.loads(line)
        print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": {
            "structuredContent": {"status": "completed", "state": "built"}}}), flush=True)
else:
    command = args[args.index("--json") + 1:]
    if command[0] == "init":
        store.mkdir(parents=True, exist_ok=True)
    if command[0] == "ready":
        print("deliberate fake failure", file=sys.stderr)
        sys.exit(7)
    if command[0] == "review-pack":
        print(json.dumps({"tree": "tree:fake"}))
        sys.exit(0)
    if command[0] == "accept":
        assert len(list((store / "reports").glob("*.scripted-verdict.json"))) == 150
        rows = list(csv.DictReader((store / "units.tsv").open(encoding="utf-8"), delimiter="\t"))
        for row in rows:
            row["state"] = "verified"
        with (store / "units.tsv").open("w", encoding="utf-8", newline="") as stream:
            writer = csv.DictWriter(stream, fieldnames=rows[0].keys(), delimiter="\t", lineterminator="\n")
            writer.writeheader()
            writer.writerows(rows)
    print(json.dumps({"status": "completed", "exit_code": 0}))
