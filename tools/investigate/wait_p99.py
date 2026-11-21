"""Replay wait events from a captured store to compute per-site p99s."""

import argparse
from collections import defaultdict
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import re


START = "wait_started"
FINISH = "wait_finished"
EXIT = "wait_exit"


@dataclass
class Wait:
    site: str
    started_at: int
    finished_at: int | None = None
    exited: bool = False


def record_wait(event, kind, waits):
    at = event.get("ts_ms")
    if type(at) is not int or not 0 <= at < 2**63:
        raise ValueError("ts_ms must be a nonnegative i64")
    data = event.get("data")
    if not isinstance(data, dict):
        raise ValueError("wait data must be an object")
    wait_id, attempt = data.get("id"), data.get("attempt")
    if not all(isinstance(value, str) and value for value in (wait_id, attempt)):
        raise ValueError("wait id and attempt must be nonempty strings")
    unit = event.get("unit")
    if unit is not None and not isinstance(unit, str):
        raise ValueError("wait unit must be a string or null")
    key = (unit, wait_id, attempt)
    if kind == START:
        site = data.get("site")
        if not isinstance(site, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", site):
            raise ValueError("wait site must be a site identifier")
        if key in waits:
            raise ValueError("duplicate wait_started")
        waits[key] = Wait(site, at)
        return
    if key not in waits:
        raise ValueError(f"{kind} without matching wait_started")
    wait = waits[key]
    if kind == FINISH and at < wait.started_at:
        raise ValueError("wait timestamp precedes its start")
    if kind == FINISH:
        if wait.finished_at is not None:
            raise ValueError("duplicate wait_finished")
        wait.finished_at = at
    else:
        if wait.exited:
            raise ValueError("duplicate wait_exit")
        wait.exited = True


def replay(journal):
    digest = hashlib.sha256()
    waits = {}
    previous_seq = 0
    with journal.open("rb") as stream:
        for line_number, raw in enumerate(stream, start=1):
            digest.update(raw)
            try:
                event = json.loads(raw.decode("utf-8"))
            except (UnicodeError, json.JSONDecodeError) as error:
                raise ValueError(f"line {line_number}: invalid JSON") from error
            try:
                if not raw.endswith(b"\n"):
                    raise ValueError("missing event newline")
                if not isinstance(event, dict) or not isinstance(event.get("kind"), str):
                    raise ValueError("expected an event object with a kind")
                seq = event.get("seq")
                if type(seq) is not int or not previous_seq < seq < 2**64:
                    raise ValueError("event sequence must increase within u64")
                if seq != line_number:
                    raise ValueError("event sequence must be contiguous")
                previous_seq = seq
                kind = event["kind"]
                if kind in (START, FINISH, EXIT):
                    record_wait(event, kind, waits)
            except ValueError as error:
                raise ValueError(f"line {line_number}: {error}") from error

    if not waits:
        raise ValueError("no wait_started records")
    by_site = defaultdict(list)
    for wait in waits.values():
        by_site[wait.site].append(wait)
    sites = {}
    for site, site_waits in sorted(by_site.items()):
        durations = sorted(
            wait.finished_at - wait.started_at for wait in site_waits if wait.finished_at is not None
        )
        exited = sum(wait.exited for wait in site_waits if wait.finished_at is None)
        completed = len(durations)
        rank = (99 * completed + 99) // 100
        sites[site] = {
            "completed": completed,
            "exited": exited,
            "open": len(site_waits) - completed - exited,
            "p99_ms": durations[rank - 1] if completed else None,
        }
    return {"version": 1, "events_sha256": digest.hexdigest(), "sites": sites}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path, help="directory containing the captured events.jsonl")
    args = parser.parse_args()
    try:
        result = replay(args.store / "events.jsonl")
    except OSError as error:
        parser.exit(1, f"cannot read events.jsonl: {error.strerror}\n")
    except ValueError as error:
        parser.exit(1, f"{error}\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
