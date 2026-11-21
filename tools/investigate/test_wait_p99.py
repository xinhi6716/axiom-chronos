import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("wait_p99.py")


def event(kind, at, wait="w", attempt="a", unit="u", **data):
    return {"kind": kind, "ts": "1970-01-01T00:00:00Z", "ts_ms": at, "wish": "fixture", "unit": unit,
            "data": {"id": wait, "attempt": attempt, **data}}


class WaitP99Tests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="wait p99 測試 ")
        self.addCleanup(self.temp.cleanup)
        self.store = Path(self.temp.name)
        self.journal = self.store / "events.jsonl"

    def invoke(self):
        return subprocess.run(
            [sys.executable, str(SCRIPT), str(self.store)],
            check=False, capture_output=True, text=True, encoding="utf-8",
        )

    def write(self, rows, *, newline="\n"):
        raw = "".join(
            json.dumps({"seq": seq, **row}, ensure_ascii=False, separators=(",", ":")) + newline
            for seq, row in enumerate(rows, start=1)
        ).encode("utf-8")
        self.journal.write_bytes(raw)
        return raw

    def summary(self):
        result = self.invoke()
        self.assertEqual(result.returncode, 0, f"replay must accept the captured journal: {result.stderr}")
        return json.loads(result.stdout)

    def rejected(self, reason):
        result = self.invoke()
        self.assertIn(reason, result.stderr, "replay must explain why the input cannot support a p99")
        self.assertNotEqual(result.returncode, 0, "unusable evidence must fail the CLI")
        self.assertEqual(result.stdout, "", "unusable evidence must not publish a partial summary")

    def write_sample(self, token):
        raw = self.write([
            event("wait_started", 100, site="core"),
            event("wait_finished", 130),
            event("heartbeat", 131, sample="placeholder"),
            event("heartbeat", 132),
        ])
        self.journal.write_bytes(raw.replace(b'"placeholder"', token))

    def test_replays_producer_event_envelope(self):
        rows = [
            {**event("wait_started", 100, site="codex"), "ts": "1970-01-01T00:00:00.100Z", "module": "codex"},
            {**event("wait_finished", 130), "ts": "1970-01-01T00:00:00.130Z", "module": None},
        ]
        for newline in ("\n", "\r\n"):
            with self.subTest(newline=newline):
                self.write(rows, newline=newline)
                self.assertEqual(
                    self.summary()["sites"],
                    {"codex": {"completed": 1, "exited": 0, "open": 0, "p99_ms": 30}},
                    "replay must aggregate the producer's completed wait",
                )

    def test_nearest_rank_uses_observed_durations(self):
        rows = []
        for duration in range(1, 101):
            wait = str(duration)
            start = 200 * duration
            rows.extend([
                event("wait_started", start, wait=wait, site="core"),
                event("wait_finished", start + duration, wait=wait),
            ])
        rows.extend([
            event("wait_started", 21_000, wait="other", site="build_test"),
            event("wait_finished", 21_007, wait="other"),
        ])
        self.write(rows)
        sites = self.summary()["sites"]
        self.assertEqual(sites["core"], {"completed": 100, "exited": 0, "open": 0, "p99_ms": 99})
        self.assertEqual(sites["build_test"]["p99_ms"], 7)

    def test_nearest_rank_boundaries_and_unsorted_samples(self):
        cases = [
            ("orch", list(range(26, 51)) + list(range(1, 26)), "u", 50),
            ("mcp", list(range(27, 52)) + list(range(1, 27)), "u", 51),
            ("codex", list(range(51, 102)) + list(range(1, 51)), "u", 100),
            ("bridge", [40, 10], None, 40),
        ]
        rows = []
        cursor = 1_000
        for site, durations, unit, _expected in cases:
            for index, duration in enumerate(durations):
                wait = f"{site}-{index}"
                rows.extend([
                    event("wait_started", cursor, wait=wait, unit=unit, site=site),
                    event("wait_finished", cursor + duration, wait=wait, unit=unit),
                ])
                cursor += 200
        self.write(rows)
        sites = self.summary()["sites"]
        for site, durations, _unit, expected_p99 in cases:
            with self.subTest(site=site, n=len(durations)):
                self.assertEqual(
                    sites[site],
                    {"completed": len(durations), "exited": 0, "open": 0, "p99_ms": expected_p99},
                )

    def test_pairs_concurrent_attempts_and_keeps_unfinished_waits_visible(self):
        raw = self.write([
            event("heartbeat", 90),
            event("wait_started", 100, attempt="one", unit="單元", site="codex"),
            event("wait_started", 105, attempt="two", site="codex"),
            event("wait_started", 106, attempt="three", site="codex"),
            event("wait_started", 107, attempt="four", site="mcp"),
            event("wait_exit", 108, attempt="two"),
            event("wait_exit", 120, attempt="one", unit="單元"),
            event("wait_finished", 130, attempt="one", unit="單元"),
        ])
        result = self.summary()
        self.assertEqual(result["sites"], {
            "codex": {"completed": 1, "exited": 1, "open": 1, "p99_ms": 30},
            "mcp": {"completed": 0, "exited": 0, "open": 1, "p99_ms": None},
        })
        self.assertEqual(result["events_sha256"], hashlib.sha256(raw).hexdigest())
        self.assertEqual(self.journal.read_bytes(), raw)
        self.assertEqual(list(self.store.iterdir()), [self.journal])
        self.assertEqual(self.summary(), result)

    def test_missing_capture_is_refused(self):
        self.rejected("cannot read events.jsonl")

    def test_uninstrumented_capture_is_refused(self):
        self.write([event("heartbeat", 90)])
        self.rejected("no wait_started records")

    def test_malformed_tail_is_refused(self):
        raw = self.write([
            event("wait_started", 100, site="core"),
            event("wait_finished", 130),
        ])
        self.journal.write_bytes(raw + b'{"seq": 3')
        self.rejected("line 3: invalid JSON")

    def test_duplicate_json_keys_are_refused(self):
        rows = [event("wait_started", 100, site="core"), event("wait_finished", 130)]
        for original, duplicate, key in [
            (b'"ts_ms":130', b'"ts_ms":130,"ts_ms":101', "ts_ms"),
            (b'"id":"w"', b'"id":"other","id":"w"', "id"),
        ]:
            with self.subTest(key=key):
                raw = self.write(rows)
                prefix, finish = raw.split(b"\n", 1)
                self.journal.write_bytes(prefix + b"\n" + finish.replace(original, duplicate))
                self.rejected(f"line 2: duplicate JSON key '{key}'")

    def test_non_json_constants_are_refused(self):
        rows = [event("wait_started", 100, site="core"), event("wait_finished", 130)]
        for token in (b"NaN", b"Infinity", b"-Infinity"):
            with self.subTest(token=token):
                raw = self.write([*rows, event("heartbeat", 131, sample="bad")])
                self.journal.write_bytes(raw.replace(b'"sample":"bad"', b'"sample":' + token))
                self.rejected(f"line 3: invalid JSON constant {token.decode('ascii')}")

    def test_rust_event_envelope_is_checked_on_every_row(self):
        controls = [event("wait_started", 100, site="core"), event("wait_finished", 130),
                    event("heartbeat", 131), event("heartbeat", 132)]
        for row, field, value in [
            (1, "wish", None), (2, "wish", 7),
            (2, "ts", None), (1, "ts", 130),
            (2, "module", []), (2, "unit", False),
        ]:
            with self.subTest(kind=controls[row]["kind"], field=field, value=value):
                changed = controls[row].copy()
                if value is None:
                    del changed[field]
                else:
                    changed[field] = value
                self.write([*controls[:row], changed, *controls[row + 1:]])
                expected_type = "a string or null" if field in ("module", "unit") else "a string"
                self.rejected(f"line {row + 1}: event {field} must be {expected_type}")

    def test_rust_event_integer_rejects_negative_zero(self):
        raw = self.write([event("wait_started", 0, site="core"), event("wait_finished", 1)])
        self.journal.write_bytes(raw.replace(b'"ts_ms":0', b'"ts_ms":-0'))
        self.rejected("line 1: ts_ms must be a nonnegative i64")

    def test_unpaired_surrogates_are_refused(self):
        for token in (br'"\uD800"', br'{"\uDC00":null}'):
            with self.subTest(token=token):
                self.write_sample(token)
                self.rejected("line 3: invalid JSON string")

        raw = self.write([event("wait_started", 100, site="core"), event("wait_finished", 130)])
        for before, after in [
            (b'"wish":"fixture"', br'"wish":"\uD800"'),
            (b'"unit":"u"', br'"unit":"\uDC00"'),
            (b'"data":', br'"\uD800":null,"data":'),
        ]:
            with self.subTest(field=before):
                self.journal.write_bytes(raw.replace(before, after, 1))
                self.rejected("line 1: invalid JSON string")

        self.write_sample(br'"\uD83D\uDE00"')
        self.assertEqual(self.summary()["sites"]["core"]["p99_ms"], 30)

    def test_rust_json_number_range_is_checked(self):
        for token in (b"1e400", b"-1e400", b"9" * 310, b"1.7976931348623158e308", b"9" * 310 + b"e-1"):
            with self.subTest(token=token[:16]):
                self.write_sample(token)
                self.rejected("line 3: JSON number out of range")

        self.write_sample(b"[1.7976931348623157e308,1e-400,18446744073709551616,0e400,1e-2147483649]")
        self.assertEqual(self.summary()["sites"]["core"]["p99_ms"], 30)

    def test_rust_json_container_depth_is_checked(self):
        for prefix, suffix in [(b"[", b"]"), (b'{"nested":', b"}")]:
            with self.subTest(container=prefix):
                self.write_sample(prefix * 125 + b"null" + suffix * 125)
                self.assertEqual(self.summary()["sites"]["core"]["p99_ms"], 30)
                self.write_sample(prefix * 126 + b"null" + suffix * 126)
                self.rejected("line 3: JSON nesting exceeds the event decoder limit")

        self.write_sample(b"[" * 1200 + b"null" + b"]" * 1200)
        self.rejected("line 3: JSON nesting exceeds the event decoder limit")

    def test_optional_event_fields_and_ignored_values_remain_accepted(self):
        raw = self.write([
            event("wait_started", 100, site="core"),
            event("wait_finished", 130),
            {"ts": "", "ts_ms": 131, "kind": "heartbeat", "wish": ""},
            {"ts": "", "ts_ms": 132, "kind": "heartbeat", "wish": "",
             "unit": None, "module": None, "data": [False, {}, None], "extra": "placeholder"},
        ])
        prefix, suffix = b'{"x": [' * 5_000, b"]}" * 5_000
        for token, diagnostic in [
            (br'["\uDC00",1e400]', None),
            (b'{"x":null,"x":true}', "duplicate JSON key 'x'"),
            (b'["item",]', "invalid JSON"),
        ]:
            with self.subTest(token=token):
                ignored = prefix + token + suffix
                self.journal.write_bytes(raw.replace(b'"placeholder"', ignored))
                if diagnostic is None:
                    self.assertEqual(self.summary()["sites"]["core"]["p99_ms"], 30)
                else:
                    self.rejected(f"line 4: {diagnostic}")

    def test_wait_requires_an_explicit_unit(self):
        start = event("wait_started", 100, unit=None, site="core")
        finish = event("wait_finished", 130, unit=None)
        exit_event = event("wait_exit", 130, unit=None)
        for rows, missing in [([start, finish], 0), ([start, finish], 1), ([start, exit_event], 1)]:
            with self.subTest(kind=rows[missing]["kind"]):
                rows[missing] = rows[missing].copy()
                del rows[missing]["unit"]
                self.write(rows)
                self.rejected(f"line {missing + 1}: wait event is missing unit")

    def test_event_clock_is_nondecreasing_across_all_rows(self):
        start = event("wait_started", 100, site="core")
        finish = event("wait_finished", 130)
        for rows in [
            [start, event("heartbeat", 9000), finish],
            [start, finish, event("heartbeat", 120)],
            [start, event("heartbeat", 9000), event("heartbeat", 130), event("wait_finished", 9001)],
        ]:
            with self.subTest(previous=rows[1]["kind"], current=rows[2]["kind"]):
                self.write(rows)
                self.rejected("line 3: event timestamp moved backwards")

        self.write([
            event("heartbeat", 0),
            event("wait_started", 0, unit=None, site="core"),
            event("wait_finished", 0, unit=None),
        ])
        self.assertEqual(
            self.summary()["sites"],
            {"core": {"completed": 1, "exited": 0, "open": 0, "p99_ms": 0}},
            "equal clock values must preserve a measured zero-millisecond wait",
        )

    def test_non_wait_event_requires_a_valid_timestamp(self):
        heartbeat = event("heartbeat", 131)
        del heartbeat["ts_ms"]
        self.write([event("wait_started", 100, site="core"), event("wait_finished", 130), heartbeat])
        self.rejected("line 3: ts_ms must be a nonnegative i64")

    def test_complete_json_without_commit_newline_is_refused(self):
        raw = self.write([
            event("wait_started", 100, site="core"),
            event("wait_finished", 130),
        ])
        self.journal.write_bytes(raw[:-1])
        self.rejected("line 2: missing event newline")

    def test_missing_event_sequence_is_refused(self):
        self.write([
            event("wait_started", 100, site="core"),
            {**event("wait_finished", 130), "seq": 3},
        ])
        self.rejected("line 2: event sequence must be contiguous")

    def test_invalid_wait_order_or_identity_is_refused(self):
        start = event("wait_started", 100, site="core")
        for case, rows, reason in [
            ("orphan_finish", [event("wait_finished", 120)], "wait_finished without matching wait_started"),
            ("mismatched_unit", [start, event("wait_finished", 120, unit="other")], "wait_finished without matching wait_started"),
            ("orphan_exit", [event("wait_exit", 120)], "wait_exit without matching wait_started"),
            ("reverse_ts", [start, event("wait_finished", 99)], "wait timestamp precedes its start"),
            ("reverse_exit_ts", [start, event("wait_exit", 99)], "wait timestamp precedes its start"),
            ("bool_ts", [start, event("wait_finished", True)], "ts_ms must be a nonnegative i64"),
            ("negative_ts", [event("wait_started", -1, site="core")], "ts_ms must be a nonnegative i64"),
            ("overflow_ts", [event("wait_started", 2**63, site="core")], "ts_ms must be a nonnegative i64"),
            ("non_object_data", [{**start, "data": []}], "wait data must be an object"),
            ("empty_id", [event("wait_started", 100, wait="", site="core")], "wait id and attempt must be nonempty strings"),
            ("empty_attempt", [event("wait_started", 100, attempt="", site="core")], "wait id and attempt must be nonempty strings"),
            ("non_string_id", [event("wait_started", 100, wait=7, site="core")], "wait id and attempt must be nonempty strings"),
            ("bad_unit_type", [event("wait_started", 100, unit=123, site="core")], "wait unit must be a string or null"),
            ("bad_site_id", [event("wait_started", 100, site="Bad-Site")], "wait site must be a site identifier"),
            ("non_string_site", [event("wait_started", 100, site=123)], "wait site must be a site identifier"),
            ("non_string_kind", [{**start, "kind": 7}], "expected an event object with a kind"),
            ("bool_seq", [{**start, "seq": True}], "event sequence must increase within u64"),
            ("overflow_seq", [{**start, "seq": 2**64}], "event sequence must increase within u64"),
            ("repeated_seq", [start, {**event("wait_finished", 120), "seq": 1}], "event sequence must increase"),
            ("duplicate_start", [start, start], "duplicate wait_started"),
            ("duplicate_finish", [start, event("wait_finished", 120), event("wait_finished", 121)], "duplicate wait_finished"),
            ("duplicate_exit", [start, event("wait_exit", 120), event("wait_exit", 121)], "duplicate wait_exit"),
        ]:
            with self.subTest(case=case, reason=reason):
                self.write(rows)
                self.rejected(reason)
        with self.subTest(case="non_object_event", reason="expected an event object with a kind"):
            self.journal.write_bytes(b"[]\n")
            self.rejected("line 1: expected an event object with a kind")


if __name__ == "__main__":
    unittest.main()
