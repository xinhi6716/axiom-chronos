import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("wait_p99.py")


def event(kind, at, wait="w", attempt="a", unit="u", **data):
    return {"kind": kind, "ts_ms": at, "wish": "fixture", "unit": unit,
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

    def write(self, rows):
        raw = "".join(
            json.dumps({"seq": seq, **row}, ensure_ascii=False) + "\r\n"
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

    def test_complete_json_without_commit_newline_is_refused(self):
        raw = self.write([
            event("wait_started", 100, site="core"),
            event("wait_finished", 130),
        ])
        self.journal.write_bytes(raw.rstrip(b"\r\n"))
        self.rejected("line 2: missing event newline")

    def test_missing_event_sequence_is_refused(self):
        self.write([
            event("wait_started", 100, site="core"),
            {**event("wait_finished", 130), "seq": 3},
        ])
        self.rejected("line 2: event sequence must be contiguous")

    def test_invalid_wait_order_or_identity_is_refused(self):
        start = event("wait_started", 100, site="core")
        for rows, reason in [
            ([event("wait_finished", 120)], "wait_finished without matching wait_started"),
            ([start, event("wait_finished", 120, unit="other")], "wait_finished without matching wait_started"),
            ([start, event("wait_finished", 99)], "wait timestamp precedes its start"),
            ([start, event("wait_finished", True)], "ts_ms must be a nonnegative i64"),
            ([start, {**event("wait_finished", 120), "seq": 1}], "event sequence must increase"),
            ([start, start], "duplicate wait_started"),
            ([start, event("wait_finished", 120), event("wait_finished", 121)], "duplicate wait_finished"),
        ]:
            with self.subTest(reason=reason):
                self.write(rows)
                self.rejected(reason)


if __name__ == "__main__":
    unittest.main()
