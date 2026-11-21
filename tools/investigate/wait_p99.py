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
JSON_SPACE = re.compile(r"[ \t\r\n]*")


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
        if not significant:
            return

        prefix = significant[:20]
        significand = int(prefix)
        if significand > U64_MAX:
            prefix = prefix[:-1]
            significand //= 10

        shift = len(whole) - (len(digits) - len(significant)) - len(prefix)
        exponent_digits = (exponent_digits or "").lstrip("0")
        exponent = int(exponent_digits or "0") if len(exponent_digits) <= 10 else 2**31
        if exponent > 2**31 - 1:
            if exponent_sign == "-":
                return
            raise ValueError("JSON number out of range")
        shift += -exponent if exponent_sign == "-" else exponent
        if shift > 308:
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
        add_json_field(obj, key, value)
    return obj


def add_json_field(obj, key, value):
    if key in obj:
        raise ValueError(f"duplicate JSON key {key!r}")
    obj[key] = value


def reject_json_constant(token):
    raise ValueError(f"invalid JSON constant {token}")


EVENT_JSON = json.JSONDecoder(
    object_pairs_hook=unique_json_object,
    parse_constant=reject_json_constant,
    parse_int=json_integer,
    parse_float=JsonNumber,
)


def decode_nested_json(text):
    """Use a stack when ignored fields can outnest the stdlib decoder."""
    def skip_space(index):
        return JSON_SPACE.match(text, index).end()

    def consume(index, expected):
        index = skip_space(index)
        if text[index:index + 1] != expected:
            raise ValueError("invalid JSON")
        return index + 1

    def read_value(index):
        index = skip_space(index)
        token = text[index:index + 1]
        if token == "{":
            return {}, index + 1
        if token == "[":
            return [], index + 1
        return EVENT_JSON.raw_decode(text, index)

    root, index = read_value(0)
    stack = [root] if isinstance(root, (dict, list)) else []
    while stack:
        parent = stack[-1]
        is_object = isinstance(parent, dict)
        index = skip_space(index)
        if text[index:index + 1] == ("}" if is_object else "]"):
            stack.pop()
            index += 1
            continue
        if parent:
            index = skip_space(consume(index, ","))
        if is_object:
            if text[index:index + 1] != '"':
                raise ValueError("invalid JSON")
            key, index = EVENT_JSON.raw_decode(text, index)
            index = consume(index, ":")
        value, index = read_value(index)
        if is_object:
            add_json_field(parent, key, value)
        else:
            parent.append(value)
        if isinstance(value, (dict, list)):
            stack.append(value)
    if skip_space(index) != len(text):
        raise ValueError("invalid JSON")
    return root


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
                source = raw.decode("utf-8")
                try:
                    event = EVENT_JSON.decode(source)
                except RecursionError:
                    event = decode_nested_json(source)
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
