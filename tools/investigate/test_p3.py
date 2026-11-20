import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock

import p3


class P3EvidenceTests(unittest.TestCase):
    def test_watchdog_stops_an_alive_unresponsive_workload(self):
        with tempfile.TemporaryDirectory() as tmp:
            child = Mock()
            child.poll.return_value = None
            with self.assertRaisesRegex(TimeoutError, "watchdog deadline",
                                        msg="a live process cannot extend the watchdog deadline"):
                p3.wait_file(Path(tmp) / "never-ready", child, p3.time.monotonic()-1)

    def test_add_readiness_scan_waits_on_claims_and_keeps_repo_location(self):
        trace = '''Thread 1 (LWP 77 "p3-11"):
#1 futex_wait () at library/std/src/sys/sync/futex/unix.rs:63
#5 waiting () at src/orch/lifecycle.rs:471
'''
        record = p3.parse_gdb(trace)[0]
        self.assertEqual(record["wait"], "claims mutex", "readiness scan acquisition is captured too")
        self.assertEqual(record["source"], "src/orch/lifecycle.rs:471")

    def test_gdb_accepts_unqualified_debugger_symbols(self):
        trace = '''Thread 1 (LWP 77 "p3-06"):
#0 futex_wait () at futex.c:146
#5 finish_inner () at src/orch/lifecycle.rs:1092
Thread 2 (LWP 78 "p3-11"):
#4 enter () at src/orch/store.rs:504
Thread 3 (LWP 79 "p3-00"):
#6 dirty () at src/orch/lifecycle.rs:235
#10 axiom::orch::lifecycle::begin_inner () at src/orch/lifecycle.rs:598
'''
        self.assertEqual([r["wait"] for r in p3.parse_gdb(trace)],
                         ["claims mutex", "store gate", "fake git child"],
                         "unqualified frames still identify the captured acquisition")

    def test_gdb_maps_each_blocked_acquisition_to_source(self):
        trace = '''Thread 4 (Thread 0x123 (LWP 77) "p3-02-begin"):
#0 futex_wait () at futex.c:146
#1 axiom::orch::lifecycle::begin_inner () at src/orch/lifecycle.rs:597
Thread 3 (Thread 0x124 (LWP 78) "p3-01-release"):
#0 flock () at syscall.S:38
#1 axiom::orch::events::lock () at src/orch/events.rs:46
#2 axiom::orch::lifecycle::release_claim () at src/orch/lifecycle.rs:859
Thread 2 (Thread 0x125 (LWP 79) "p3-03-add"):
#0 futex_wait () at futex.c:146
#1 axiom::orch::store::enter () at src/orch/store.rs:511
'''
        frames = p3.parse_gdb(trace)
        self.assertEqual(len(frames), 3, "one record per captured thread")
        self.assertEqual([f["wait"] for f in frames],
                         ["claims mutex", "events.lock", "store gate"],
                         "acquisition comes from captured stack")
        self.assertEqual(frames[1]["source"], "src/orch/events.rs:46")

    def test_windows_does_not_infer_mutex_from_call_entry(self):
        result = p3.summarize([{"thread": "p3-02", "call": "begin", "state": "enter"}],
                              "42\ncall release_claim\nstarted now\n", [], "windows", "events")
        self.assertEqual(result["status"], "captured", "call-level capture is retained")
        self.assertEqual(result["threads"][0]["wait"], "unknown",
                         "call entry alone cannot identify an acquisition")
        self.assertEqual(result["windows_dump"], "NOT_RUN")

    def test_exit_removes_call_from_inflight(self):
        calls = [{"thread": "p3-01", "call": "begin", "state": "enter"},
                 {"thread": "p3-01", "call": "begin", "state": "exit"}]
        result = p3.summarize(calls, "", [], "windows", "none")
        self.assertEqual(result["status"], "captured", "completed calls are reduced")
        self.assertEqual(result["threads"], [])

    def test_injection_is_not_the_historical_fin_trigger(self):
        frames = [{"thread": "p3-00", "wait": "events.lock",
                   "source": "src/orch/events.rs:46", "symbols_absent": False}]
        result = p3.summarize([], "42\ncall release_claim\n", frames, "linux", "events")
        self.assertEqual(result["mechanism"], "confirmed injected events wait",
                         "fault injection can confirm only the injected mechanism")
        self.assertEqual(result["fin_trigger"], "unknown")

    def test_unmapped_stack_is_explicit(self):
        frames = p3.parse_gdb('Thread 1 (LWP 20 "p3-00"):\n#0 0x123 in ?? ()\n')
        self.assertEqual(len(frames), 1, "unmapped thread must not disappear")
        self.assertTrue(frames[0]["symbols_absent"])
        self.assertEqual(frames[0]["wait"], "unknown")

    def test_copy_rebinds_briefs_without_mutating_input(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "input"
            (source / "briefs").mkdir(parents=True)
            (source / "briefs/u.md").write_text("GOAL g\nSCOPE a\nVERIFY echo ok\n")
            original = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\tE:/old/briefs/u.md\n"
            (source / "units.tsv").write_text(original)
            copied = root / "temp/home/orchestrate/store"
            result = p3.copy_store(source, copied)
            self.assertEqual(result.get("status"), "copied", "only a disposable copy is changed")
            self.assertEqual((source / "units.tsv").read_text(), original)
            self.assertIn(str(copied / "briefs/u.md"), (copied / "units.tsv").read_text())
            self.assertEqual(result["units"], 1)

    def test_copy_refuses_input_overlap(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp)
            with self.assertRaisesRegex(ValueError, "overlap", msg="source is always read-only"):
                p3.copy_store(source, source / "child")

    def test_every_thread_row_has_the_same_typed_keys(self):
        frames = [dict(thread="p3-03", wait="claims mutex", source="src/orch/lifecycle.rs:597", symbols_absent=0)]
        calls = [dict(state="enter", thread="p3-00", call="begin")]
        result = p3.summarize(calls, "", frames, "linux", "none")
        for row in result["threads"]:
            self.assertEqual(sorted(row), ["call", "source", "symbols_absent", "thread", "wait"],
                             "every thread row carries the same keys, call included")
            self.assertIsInstance(row["symbols_absent"], bool, "symbols_absent is boolean on every row")
        late = [r for r in result["threads"] if r["thread"] == "p3-03"][0]
        self.assertIsNone(late.get("call"), "a thread with no in-flight call keeps an explicit null call")


if __name__ == "__main__":
    unittest.main()
