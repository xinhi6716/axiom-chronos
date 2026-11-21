"""Replay wait events from a captured store to compute per-site p99s."""

import argparse
from collections import defaultdict
from dataclasses import dataclass
import hashlib
import json
import math
from pathlib import Path
import re


START = "wait_started"
FINISH = "wait_finished"
EXIT = "wait_exit"
WAIT_KINDS = (START, FINISH, EXIT)
U64_MAX = (1 << 64) - 1
EVENT_DEPTH_LIMIT = 128
NUMBER = re.compile(r"-?([0-9]+)(?:\.([0-9]+))?(?:[eE]([+-]?)([0-9]+))?")


@dataclass
class Wait:
    site: str
    started_at: int
    finished_at: int | None = None
    exited: bool = False


@dataclass(frozen=True)
class JsonNumber:
    token: str

    def validate_range(self):
        """Match the locked serde_json default decoder's u64-to-f64 conversion."""
        whole, fraction, exponent_sign, exponent_digits = NUMBER.fullmatch(self.token).groups()
        digits = whole + (fraction or "")
        significant = digits.lstrip("0")
        if not significant or exponent_sign == "-":
            return

        prefix = significant[:20]
        significand = int(prefix)
        if significand > U64_MAX:
            prefix = prefix[:-1]
            significand //= 10

        shift = len(whole) - (len(digits) - len(significant)) - len(prefix)
        exponent_digits = (exponent_digits or "").lstrip("0")
        if len(exponent_digits) > 10:
            raise ValueError("JSON number out of range")
        exponent = int(exponent_digits or "0")
        shift += exponent
        if exponent > 2**31 - 1 or shift > 308:
            raise ValueError("JSON number out of range")
        if shift > 0 and not math.isfinite(float(significand) * float(f"1e{shift}")):
            raise ValueError("JSON number out of range")


def json_integer(token):
    if token == "-0" or len(token.removeprefix("-")) > 20:
        return JsonNumber(token)
    return int(token)


def record_wait(event, kind, at, waits):
    data = event.get("data")
    if not isinstance(data, dict):
        raise ValueError("wait data must be an object")
    wait_id, attempt = data.get("id"), data.get("attempt")
    if not all(isinstance(value, str) and value for value in (wait_id, attempt)):
        raise ValueError("wait id and attempt must be nonempty strings")
    if "unit" not in event:
        raise ValueError("wait event is missing unit")
    key = (event["unit"], wait_id, attempt)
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
    if at < wait.started_at:
        raise ValueError("wait timestamp precedes its start")
    if kind == FINISH:
        if wait.finished_at is not None:
            raise ValueError("duplicate wait_finished")
        wait.finished_at = at
    else:
        if wait.exited:
            raise ValueError("duplicate wait_exit")
        wait.exited = True


def unique_json_object(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError(f"duplicate JSON key {key!r}")
        obj[key] = value
    return obj


def reject_json_constant(token):
    raise ValueError(f"invalid JSON constant {token}")


def validate_json_string(value):
    try:
        value.encode("utf-8")
    except UnicodeEncodeError as error:
        raise ValueError("invalid JSON string") from error


def validate_event_data(value, depth):
    if isinstance(value, (dict, list)) and depth == EVENT_DEPTH_LIMIT:
        raise ValueError("JSON nesting exceeds the event decoder limit")
    if isinstance(value, dict):
        for key, child in value.items():
            validate_json_string(key)
            validate_event_data(child, depth + 1)
    elif isinstance(value, list):
        for child in value:
            validate_event_data(child, depth + 1)
    elif isinstance(value, str):
        validate_json_string(value)
    elif isinstance(value, JsonNumber):
        value.validate_range()


def validate_event_fields(event):
    if not isinstance(event, dict) or not isinstance(event.get("kind"), str):
        raise ValueError("expected an event object with a kind")
    for key in event:
        validate_json_string(key)
    for field in ("kind", "ts", "wish"):
        value = event.get(field)
        if not isinstance(value, str):
            raise ValueError(f"event {field} must be a string")
        validate_json_string(value)
    for field in ("module", "unit"):
        value = event.get(field)
        if value is None:
            continue
        if not isinstance(value, str):
            scope = "wait" if field == "unit" and event["kind"] in WAIT_KINDS else "event"
            raise ValueError(f"{scope} {field} must be a string or null")
        validate_json_string(value)
    validate_event_data(event.get("data"), depth=2)


def replay(journal):
    digest = hashlib.sha256()
    waits = {}
    previous_seq = 0
    previous_timestamp = 0
    with journal.open("rb") as stream:
        for line_number, raw in enumerate(stream, start=1):
            digest.update(raw)
            try:
                event = json.loads(
                    raw.decode("utf-8"),
                    object_pairs_hook=unique_json_object,
                    parse_constant=reject_json_constant,
                    parse_int=json_integer,
                    parse_float=JsonNumber,
                )
                if not raw.endswith(b"\n"):
                    raise ValueError("missing event newline")
                validate_event_fields(event)
                seq = event.get("seq")
                if type(seq) is not int or not previous_seq < seq <= U64_MAX:
                    raise ValueError("event sequence must increase within u64")
                if seq != line_number:
                    raise ValueError("event sequence must be contiguous")
                at = event.get("ts_ms")
                if type(at) is not int or not 0 <= at < 2**63:
                    raise ValueError("ts_ms must be a nonnegative i64")
                kind = event["kind"]
                if kind in WAIT_KINDS:
                    record_wait(event, kind, at, waits)
                if at < previous_timestamp:
                    raise ValueError("event timestamp moved backwards")
                previous_seq = seq
                previous_timestamp = at
            except (UnicodeError, json.JSONDecodeError) as error:
                raise ValueError(f"line {line_number}: invalid JSON") from error
            except RecursionError as error:
                raise ValueError(f"line {line_number}: JSON nesting exceeds the event decoder limit") from error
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
