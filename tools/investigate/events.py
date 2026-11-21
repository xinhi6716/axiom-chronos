"""Read-only SQLite event joins and explicit diagnostic classification rules."""

from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import sqlite3

from logs import records, content_text

LINT_GATE = re.compile(r"(?P<gate>(?:deps|tokens)::[\w:]+)[^\n]{0,60}(?:FAILED|violation)")
DOMINANT_RELEASE_CLASSES = {"red_gate", "shared_tree", "self_check"}
AMBIGUOUS_RELEASE_CLASS = "ambiguous(red_gate|shared_tree)"
REVIEW_FILE = Path(__file__).with_name("release_review.json")
RELEASE_CLASSES_FILE = Path(__file__).with_name("release_classes.json")


def load_records(path):
    return [record for _, record in records(path)]


def query_store(store):
    with sqlite3.connect(":memory:") as db:
        db.execute("CREATE TABLE events(line INTEGER, seq INTEGER, unit TEXT, module TEXT, state TEXT, kind TEXT, ts INTEGER)")
        db.execute("CREATE TABLE receipts(line INTEGER, unit TEXT, started INTEGER)")
        for line, e in records(Path(store) / "events.jsonl"):
            db.execute("INSERT INTO events VALUES(?,?,?,?,?,?,?)", (line, e.get("seq"), e.get("unit"),
                e.get("module"), (e.get("data") or {}).get("state"), e.get("kind"), e.get("ts_ms")))
        for line, r in records(Path(store) / "receipts/runs.jsonl"):
            db.execute("INSERT INTO receipts VALUES(?,?,?)", (line, r.get("unit"), r.get("started_ms")))
        db.row_factory = sqlite3.Row
        failures = [dict(row) for row in db.execute("""SELECT e.*,
            (SELECT r.line FROM receipts r WHERE r.unit=e.unit AND r.started<=e.ts
             ORDER BY r.started DESC LIMIT 1) AS receipt_line
            FROM events e WHERE e.kind='unit_state' AND e.state IN ('review-failed','accept-failed') ORDER BY e.seq""")]
        return {"events": db.execute("SELECT COUNT(*) FROM events").fetchone()[0],
                "receipts": db.execute("SELECT COUNT(*) FROM receipts").fetchone()[0], "failures": failures}


def classify_release(reason):
    text = reason.lower()
    if any(s in text for s in ("shared tree", "shared worktree", "shared working", "shared lib", "run_view", "another module's council/member")):
        return "shared_tree"
    if "maximum length" in text or "input exceeds" in text:
        return "input_limit"
    if "outside_scope" in text and "council" in text:
        return "scope_gate"
    if any(s in text for s in ("self-check", "selfcheck")):
        return "self_check"
    if any(s in text for s in ("red_tampered", "red_invalid", "without test_matrix", "red gate")):
        return "red_gate"
    if "ownership_conflict" in text:
        return "ledger"
    if "correctly refuses" in text:
        return "domain_ruling"
    if "fix_rounds" in text or "adjudicator" in text:
        return "fix_rounds"
    return "unknown"


def classify_failure(text):
    rules = [
        (r"amendment.{0,80}(omitt|missing|cut)|missing.{0,30}(amendment|contract)", "missing_contract", "engine", "omitted_contract"),
        (r"red_tampered|red_invalid|selfcheck_failed|ownership_conflict|input exceeds|shared (?:work)?tree", "scope_architecture", "engine", "engine_gate"),
        (r"(?:deps|tokens)::|outside_scope|scope.{0,30}(viola|outside)|architecture", "scope_architecture", "engine", "scope_architecture_gate"),
        (r"os error (?:5|32)|sharing violation|access is denied|permission denied|(?:cargo|build|process|environment).{0,40}(?:timeout|timed out)|sandbox|status_access_violation|0xc0000005|rustc crash", "flaky_environment", "environment", "environment_diagnostic"),
        (r"panicked|assertion.{0,50}failed|wrong returned value|contract_mismatch|untested|vacuous_check|error\[e\d+\]", "real_defect", "model", "defect_diagnostic"),
    ]
    for pattern, category, cause, rule in rules:
        if re.search(pattern, text, re.I | re.S):
            return {"class": category, "cause": cause, "rule": rule}
    return {"class": "unknown", "cause": "unknown", "rule": "no_diagnostic"}


def operation(call, command, target):
    inp = call["input"]
    args = inp.get("args") or []
    if args[:2] == [command, target]:
        return True
    return bool(re.search(r"\borch\s+" + re.escape(command) + r"\s+" + re.escape(target) + r"(?:\s|[\"']|$)",
                          str(inp.get("command", ""))))


def failures(store, log_calls=()):
    rows = query_store(store)["failures"]
    for row in rows:
        row["source"] = f"events.jsonl:{row.pop('line')}"
        row["proof"] = f"events.jsonl#seq={row['seq']}"
        row["symbols_absent"] = True
        row["classification_status"] = "hypothesis"
        row["diagnostic_sources"] = []
        command = "accept" if row["state"] == "accept-failed" else "review"
        target = row["module"] if command == "accept" else row["unit"]
        matches = [c for c in log_calls if operation(c, command, target) and c["start_ms"] is not None
                   and c["end_ms"] is not None and c["start_ms"] - 2000 <= row["ts"] <= c["end_ms"] + 2000]
        text = ""
        if matches:
            call = min(matches, key=lambda c: abs(c["end_ms"] - row["ts"]))
            text = call["text"]
            row["diagnostic_sources"].append(call["result_source"])
            row["call_source"] = call["source"]
            row["classification_status"] = "confirmed_join"
        if command == "accept":
            cycles = []
            for call in log_calls:
                if "codex_run" not in call["name"] or call["start_ms"] is None or call["end_ms"] is None:
                    continue
                if not call["start_ms"] <= row["ts"] <= call["end_ms"] + 2000:
                    continue
                try:
                    payload = json.loads(call["text"])
                except (ValueError, TypeError):
                    continue
                accept = payload.get("accept") or {}
                if accept.get("module") == row["module"] and accept.get("exit_code") not in (None, 0):
                    cycles.append((call, accept))
            if cycles:
                call, accept = min(cycles, key=lambda item: abs(item[0]["end_ms"] - row["ts"]))
                text = content_text(accept.get("failing") or [])
                row["diagnostic_sources"] = [call["result_source"]]
                row["call_source"] = call["source"]
                row["classification_status"] = "confirmed_join"
            if classify_failure(text)["class"] == "unknown":
                readbacks = [c for c in log_calls if row["module"] + ".accept.txt" in str(c["input"])
                             and c["start_ms"] is not None and row["ts"] <= c["start_ms"] <= row["ts"] + 120_000
                             and classify_failure(c["text"])["class"] != "unknown"]
                if readbacks:
                    call = min(readbacks, key=lambda c: c["start_ms"])
                    text += "\n" + call["text"]
                    row["diagnostic_sources"].append(call["result_source"])
                    row["classification_status"] = "hypothesis_temporal_readback"
        if command == "review":
            historical = [c for c in log_calls if row["unit"] + ".verdict.json" in str(c["input"])
                          and c["start_ms"] is not None and abs(c["start_ms"] - row["ts"]) < 600_000
                          and re.search(r'"(?:check|findings)"', c["text"])]
            if historical:
                call = min(historical, key=lambda c: abs(c["start_ms"] - row["ts"]))
                text = call["text"]
                row["diagnostic_sources"].append(call["result_source"])
                row["classification_status"] = "hypothesis_temporal_verdict"
            verdict_path = Path(store) / "reports" / (row["unit"] + ".verdict.json")
            if not historical and verdict_path.is_file():
                verdict = json.loads(verdict_path.read_text(encoding="utf-8"))
                if verdict.get("verdict") == "fail":
                    text += "\n" + content_text(verdict.get("findings"))
                    row["diagnostic_sources"].append(f"reports/{verdict_path.name}:1")
                    row["classification_status"] = "hypothesis_latest_sidecar"
            if classify_failure(text)["class"] == "unknown":
                handbacks = [c for c in log_calls if c["name"] == "Agent" and row["unit"] in str(c["input"])
                             and c["end_ms"] is not None and abs(c["end_ms"] - row["ts"]) < 600_000
                             and classify_failure(c["text"])["class"] != "unknown"]
                if handbacks:
                    call = min(handbacks, key=lambda c: abs(c["end_ms"] - row["ts"]))
                    text += "\n" + call["text"]
                    row["diagnostic_sources"].append(call["result_source"])
                    row["classification_status"] = "hypothesis_dispatcher_handback"
        row.update(classify_failure(text))
        row["capability_label_eligible"] = False
        gate = LINT_GATE.search(text)
        row["pre_review_lint_candidate"] = gate is not None
        row["matched_gate"] = gate.group("gate") if gate else None
        if row["class"] == "unknown":
            row["classification_status"] = "unknown"
    return rows


def load_review(path=None):
    path = Path(path) if path else REVIEW_FILE
    if not path.is_file():
        raise FileNotFoundError(f"release review file is required: {path.name}")
    return json.loads(path.read_text(encoding="utf-8"))


def release_table(store, review=None, classes=None):
    review = load_review() if review is None else review
    if classes is None:
        classes = json.loads(RELEASE_CLASSES_FILE.read_bytes())["rows"]
    reader_rows = review.get("rows", {})
    event_path = Path(store) / "events.jsonl"
    if not event_path.is_file():
        raise FileNotFoundError("release events.jsonl is required")
    seen = set()
    result = []
    for line, event in records(event_path):
        if event.get("kind") != "module_released":
            continue
        reason = (event.get("data") or {}).get("reason", "")
        digest = hashlib.sha256(reason.encode()).hexdigest()
        seq = event["seq"]
        key = str(seq)
        if key in seen:
            raise ValueError(f"duplicate release seq {seq}")
        seen.add(key)
        reader = reader_rows.get(key)
        if reader is None:
            raise ValueError(f"no reader row for release seq {seq}")
        if reader["reason_sha256"] != digest:
            raise ValueError(f"reader row for seq {seq} does not match the reason hash")
        frozen = classes.get(key)
        if frozen is None:
            raise ValueError(f"no frozen class row for release seq {seq}")
        scripted = classify_release(reason)
        result.append(dict(seq=seq, module=event.get("module"),
            source=f"events.jsonl:{line}", proof=f"events.jsonl#seq={seq}", reason_sha256=digest,
            historical_class=frozen["historical_class"], scripted_class=scripted, classification=scripted,
            adjudicated_class=frozen["adjudicated_class"],
            immediate_refusal=reader["immediate_refusal"], contributing_cause=reader["contributing_cause"],
            reviewer_class=reader["reviewer_class"], reviewer_disposition=reader["reviewer_disposition"],
            reviewer_note=reader["reviewer_note"], symbols_absent=True, status="hypothesis"))
    missing = classes.keys() - seen
    if missing:
        raise ValueError(f"frozen class rows without releases: {', '.join(sorted(missing))}")
    dominant = [row for row in result if row["scripted_class"] in DOMINANT_RELEASE_CLASSES]
    reader_dominant = [row for row in result if row["reviewer_class"] in DOMINANT_RELEASE_CLASSES]
    adjudicated_counts = Counter(row["adjudicated_class"] for row in result)
    single_class_dominant = sum(adjudicated_counts[cls] for cls in DOMINANT_RELEASE_CLASSES)
    summary = dict(total=len(result), scripted_dominant=len(dominant), reader_dominant=len(reader_dominant),
        both_agree_dominant=sum(row["scripted_class"] == row["reviewer_class"] for row in dominant),
        disposition=dict(Counter(row["reviewer_disposition"] for row in result)),
        reader_counts=dict(Counter(row["reviewer_class"] for row in result)),
        adjudicated_counts=dict(adjudicated_counts),
        adjudicated_dominant=single_class_dominant + adjudicated_counts[AMBIGUOUS_RELEASE_CLASS],
        single_class_dominant=single_class_dominant,
        dominant_classes=sorted(DOMINANT_RELEASE_CLASSES))
    return {"rows": result, "counts": dict(Counter(x["scripted_class"] for x in result)),
            "reader": review.get("reader", {}), "review_summary": summary,
            "second_family_review": review.get("reader", {}).get("status", "NOT_RUN")}


if __name__ == "__main__":
    import argparse
    from logs import calls
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path)
    parser.add_argument("--logs", type=Path)
    parser.add_argument("--releases", action="store_true")
    args = parser.parse_args()
    result = release_table(args.store) if args.releases else failures(args.store, calls(args.logs) if args.logs else ())
    print(json.dumps(result, indent=2))
