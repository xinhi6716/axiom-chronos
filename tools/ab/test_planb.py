"""Plan B regressions use synthetic stores and independently computed values."""

import importlib
import json
from pathlib import Path
import shutil
import unittest
from unittest import mock

import test_ab as legacy
from test_ab import (FIXTURES, event, file_sha256, runtime_pin,
                     temporary_directory, tree_sha256, write_json,
                     write_jsonl, write_store)


class PlanB(unittest.TestCase):
    def api(self, module, name):
        try:
            result = getattr(importlib.import_module(module), name, None)
        except ImportError:
            result = None
        self.assertTrue(callable(result), f"{module}.{name} must implement Plan B")
        return result

    def metrics(self, store, logs=None):
        return self.api("score", "score")(
            self.api("score", "load_run")(store, logs),
            json.loads((FIXTURES / "tariff.json").read_text()))

    def test_superseded_missing_report_is_unknown(self):
        with temporary_directory(prefix="ab-b2-") as tmp:
            store = write_store(Path(tmp), receipts=[
                {"unit": "u", "started_ms": 1000, "ended_ms": 2000},
                {"unit": "u", "started_ms": 3000, "ended_ms": 4000},
            ], reports={"later.json": {"run_started_ms": 3000,
                "model": "gpt-6.1-terra", "usage": {}}})
            result = self.metrics(store)
            self.assertEqual(len(result["unknown_usage"]), 1,
                             "B2: a superseded attempt cannot disappear")
            self.assertEqual(result["unknown_usage"][0]["source"], "receipts/runs.jsonl:1")

    def test_codex_session_recovers_exact_attempt(self):
        with temporary_directory(prefix="ab-session-") as tmp:
            root = Path(tmp)
            store = write_store(root / "store", receipts=[
                {"unit": "u", "started_ms": 1000, "ended_ms": 2000,
                 "session_id": "s1"},
                {"unit": "u", "started_ms": 3000, "ended_ms": 4000,
                 "session_id": "s2"},
            ], reports={"later.json": {"run_started_ms": 3000,
                "model": "gpt-6.1-terra", "usage": {}}})
            logs = root / "logs"
            write_jsonl(logs / "s1.jsonl", [
                {"type": "session_meta", "payload": {"id": "s1"}},
                {"type": "turn_context", "payload": {"model": "gpt-6.1-terra"}},
                {"type": "event_msg", "payload": {"type": "token_count", "info": {
                    "total_token_usage": {"input_tokens": 100, "cached_input_tokens": 20,
                                          "output_tokens": 10}}}},
            ])
            result = self.metrics(store, logs)
            self.assertEqual(result["unknown_usage"], [], "B2: recover linked session usage")
            self.assertEqual(result["codex_tokens"], {"cached": 20, "uncached": 80, "output": 10})
            self.assertAlmostEqual(result["priced_cost_usd"], 0.00025)
            write_jsonl(logs / "unrelated.jsonl", [
                {"type": "session_meta", "payload": {"id": "other"}},
                {"type": "turn_context", "payload": {"model": "gpt-6.1-terra"}},
                {"type": "event_msg", "payload": {"type": "token_count", "info": {
                    "total_token_usage": {"input_tokens": 999999}}}},
            ])
            self.assertEqual(self.metrics(store, logs)["codex_tokens"], result["codex_tokens"],
                             "B2: unrelated sessions must never match by guess")

    def test_stream_recovers_receipt_without_report_once(self):
        with temporary_directory(prefix="ab-stream-") as tmp:
            root = Path(tmp)
            store = write_store(root / "store", receipts=[
                {"unit": "u", "started_ms": 1000, "ended_ms": 2000, "session_id": "s"},
            ])
            write_jsonl(root / "logs" / "s.jsonl", [{
                "type": "result", "session_id": "s", "model": "gpt-6.1-terra",
                "usage": {"input_tokens": 100, "cached_input_tokens": 20, "output_tokens": 10},
            }] * 2)
            result = self.metrics(store, root / "logs")
            self.assertEqual(result["unknown_usage"], [], "B2: linked stream recovers missing report")
            self.assertEqual(result["codex_tokens"], {"cached": 20, "uncached": 80, "output": 10})

    def test_stream_keeps_distinct_attempts_and_known_zero(self):
        with temporary_directory(prefix="ab-stream-pair-") as tmp:
            root = Path(tmp)
            store = write_store(root / "store", receipts=[
                {"unit": "u", "started_ms": 1000, "ended_ms": 2000, "session_id": "s1"},
                {"unit": "u", "started_ms": 3000, "ended_ms": 4000, "session_id": "s2"},
            ])
            write_jsonl(root / "logs" / "stream.jsonl", [
                {"type": "result", "session_id": "s1", "model": "gpt-6.1-terra",
                 "usage": {"input_tokens": 100, "output_tokens": 10}},
                {"type": "result", "session_id": "s2", "model": "gpt-6.1-terra", "usage": {}},
            ])
            result = self.metrics(store, root / "logs")
            self.assertEqual(result["unknown_usage"], [],
                             "B2: a stream must preserve each distinct attempt, including known zero")
            self.assertEqual(result["codex_tokens"], {"cached": 0, "uncached": 100, "output": 10})

    def test_shared_session_does_not_duplicate_cumulative_usage(self):
        with temporary_directory(prefix="ab-shared-session-") as tmp:
            root = Path(tmp)
            store = write_store(root / "store", receipts=[
                {"unit": "u", "started_ms": 1000, "ended_ms": 2000, "session_id": "s"},
                {"unit": "u", "started_ms": 3000, "ended_ms": 4000, "session_id": "s"},
            ])
            write_jsonl(root / "logs" / "s.jsonl", [
                {"type": "session_meta", "payload": {"id": "s"}},
                {"type": "turn_context", "payload": {"model": "gpt-6.1-terra"}},
                {"type": "event_msg", "payload": {"type": "token_count", "info": {
                    "total_token_usage": {"input_tokens": 100}}}},
            ])
            result = self.metrics(store, root / "logs")
            self.assertEqual(len(result["unknown_usage"]), 2,
                             "B2: a shared cumulative session cannot identify each attempt")
            self.assertEqual(result["codex_tokens"]["uncached"], 0)

    def test_frozen_metric_keys_and_denominators(self):
        with temporary_directory(prefix="ab-metrics-") as tmp:
            store = write_store(Path(tmp), events=[
                event(0, "module_claimed"),
                event(1, "unit_state", unit="u", state="built"),
                event(2, "activity_start", activity="r", phase="review"),
                event(3, "activity_finish", activity="r", phase="review"),
                event(4, "module_verified"),
            ], receipts=[{"unit": "u", "started_ms": 1000, "ended_ms": 2000}],
                reports={"u.json": {"run_started_ms": 1000, "model": "gpt-6.1-terra",
                    "work_kind": "gate_only", "decision_pending": False,
                    "usage": {"inputTokens": 100, "cachedInputTokens": 20, "outputTokens": 10}}},
                units={"u": "verified"})
            result = self.metrics(store)
            expected = {"first_pass_rate": 1.0, "reviews_per_verified_unit": 1.0,
                        "gate_only_units": 1, "codex_input_per_verified_module": 100.0,
                        "codex_uncached_per_verified_module": 80.0,
                        "claude_tokens_per_verified_module": 0.0, "idle_tokens": 110}
            for key, value in expected.items():
                self.assertEqual(result.get(key), value, f"D15: frozen metric {key}")
            empty = self.metrics(write_store(Path(tmp) / "empty"))
            self.assertIsNone(empty["first_pass_rate"], "D15: missing denominator is unknown")

    def test_unsigned_stop_rule_and_policy_tampering_refused(self):
        verify = self.api("freeze", "verify")
        with temporary_directory(prefix="ab-sign-") as tmp:
            root = Path(tmp)
            fin = root / "fin"
            write_store(fin, events=[
                event(1, "module_released"), event(2, "module_verified"),
            ])
            rules = root / "rules.md"
            stop = {"signed_by_owner": False, "arms": ["A", "B"],
                    "progress_event_kinds": ["unit_state", "module_verified", "module_released"],
                    "no_progress_s": 7200, "no_module_progress_s": 21600}
            rules.write_text("```json\n" + json.dumps({"stop_rule": stop}) + "\n```\n", encoding="utf-8")
            write_json(root / "tariff.json", {})
            (root / "scoring.md").write_text("frozen")
            manifest = {"version": 1, "fin_store_sha256": tree_sha256(fin),
                        "interpreter": runtime_pin(),
                        "stop_rule": stop,
                        **{f"{n}_sha256": file_sha256(root / (n + s))
                           for n, s in (("rules", ".md"), ("scoring", ".md"), ("tariff", ".json"))}}
            write_json(root / "manifest.json", manifest)
            self.assertTrue(any("signed_by_owner" in x for x in verify(root / "manifest.json", fin)),
                            "D6: unsigned owner stop rule must block arm A")
            rules.write_text(rules.read_text().replace("false", "true"))
            manifest["rules_sha256"] = file_sha256(rules)
            stop["signed_by_owner"] = True
            write_json(root / "manifest.json", manifest)
            self.assertEqual(verify(root / "manifest.json", fin), [])
            (root / "scoring.md").write_text("altered")
            self.assertTrue(any("scoring_sha256" in x for x in verify(root / "manifest.json", fin)),
                            "T43+: policy bytes must stay frozen")

    def test_archive_recompute_and_tampering(self):
        archive = self.api("archive", "archive_run")
        verify = self.api("archive", "verify_archive")
        helper = legacy.ABContractMatrix()
        with temporary_directory(prefix="ab-archive-") as tmp:
            root = Path(tmp)
            case = helper.freeze_case(root / "case")
            frozen = helper.freeze_command(importlib.import_module("freeze"), case)
            self.assertEqual(frozen.returncode, 0, frozen.stderr)
            accepts = root / "accept"
            accepts.mkdir()
            (accepts / "accept.log").write_text("synthetic ACCEPT passed")
            out = root / "archive"
            archive(case["source"], case["logs"], out, case["tariff"],
                    case["tariff"].parent, accepts, case["repo"],
                    [helper.git(case["repo"], "rev-parse", "HEAD")])
            self.assertEqual(verify(out), [], "B6: archive must recompute identical result bytes")
            index = json.loads((out / "archive-manifest.json").read_text())
            for path in ("store/events.jsonl", "store/receipts/runs.jsonl",
                         "accept/accept.log", "candidates.bundle", "results.json",
                         "configuration/rules.md", "tariff.json", "score.py"):
                self.assertIn(path, index["sha256"])
            events = (out / "store" / "events.jsonl").read_bytes()
            with (out / "store" / "events.jsonl").open("a") as stream:
                stream.write("\n")
            self.assertTrue(verify(out), "B6: altered archive must refuse cleanup")
            (out / "store" / "events.jsonl").write_bytes(events)
            (out / "results.json").write_bytes(b"{}\n")
            index["sha256"]["results.json"] = file_sha256(out / "results.json")
            write_json(out / "archive-manifest.json", index)
            self.assertTrue(any("recomputation" in x for x in verify(out)),
                            "B6: matching hashes cannot substitute for score replay")

    def archive_case(self, root):
        helper = legacy.ABContractMatrix()
        case = helper.freeze_case(root / "case")
        frozen = helper.freeze_command(importlib.import_module("freeze"), case)
        self.assertEqual(frozen.returncode, 0, frozen.stderr)
        accepts = root / "accept"
        accepts.mkdir()
        (accepts / "accept.log").write_text("synthetic ACCEPT passed")
        head = helper.git(case["repo"], "rev-parse", "HEAD")
        return case, accepts, head

    def test_archive_refuses_tariff_that_is_not_the_frozen_one(self):
        archive = self.api("archive", "archive_run")
        with temporary_directory(prefix="ab-archive-tariff-") as tmp:
            root = Path(tmp)
            case, accepts, head = self.archive_case(root)
            changed = json.loads(case["tariff"].read_text())
            model = next(iter(changed["models"]))
            changed["models"][model] = {k: (v * 2 if isinstance(v, (int, float)) else v)
                                        for k, v in changed["models"][model].items()}
            other = root / "other-tariff.json"
            write_json(other, changed)
            with self.assertRaises(ValueError, msg="B6: a changed tariff must be refused") as ctx:
                archive(case["source"], case["logs"], root / "archive", other,
                        case["tariff"].parent, accepts, case["repo"], [head])
            self.assertIn("tariff_sha256", str(ctx.exception))
            self.assertFalse((root / "archive").exists(), "B6: refusal must not leave an archive")

    def test_archive_refuses_altered_frozen_configuration(self):
        archive = self.api("archive", "archive_run")
        with temporary_directory(prefix="ab-archive-config-") as tmp:
            root = Path(tmp)
            case, accepts, head = self.archive_case(root)
            (case["tariff"].parent / "scoring.md").write_text("altered after freeze\n")
            with self.assertRaises(ValueError, msg="B6: altered policy must be refused") as ctx:
                archive(case["source"], case["logs"], root / "archive", case["tariff"],
                        case["tariff"].parent, accepts, case["repo"], [head])
            self.assertIn("scoring_sha256", str(ctx.exception))

    def test_verify_archive_rejects_tariff_swapped_with_consistent_hashes(self):
        archive = self.api("archive", "archive_run")
        verify = self.api("archive", "verify_archive")
        with temporary_directory(prefix="ab-archive-swap-") as tmp:
            root = Path(tmp)
            case, accepts, head = self.archive_case(root)
            out = root / "archive"
            archive(case["source"], case["logs"], out, case["tariff"],
                    case["tariff"].parent, accepts, case["repo"], [head])
            index = json.loads((out / "archive-manifest.json").read_text())
            self.assertEqual(index.get("scorer_sha256"), file_sha256(out / "score.py"),
                             "B6: the scorer hash must be recorded for the core ruling")
            changed = json.loads((out / "tariff.json").read_text())
            model = next(iter(changed["models"]))
            changed["models"][model] = {k: (v * 3 if isinstance(v, (int, float)) else v)
                                        for k, v in changed["models"][model].items()}
            for name in ("tariff.json", "configuration/tariff.json"):
                write_json(out / name, changed)
                index["sha256"][name] = file_sha256(out / name)
            write_json(out / "archive-manifest.json", index)
            self.assertTrue(any("tariff_sha256" in x for x in verify(out)),
                            "B6: replay must use the frozen tariff, not a swapped copy")

    def test_archive_commands_have_no_timeout(self):
        archive_module = importlib.import_module("archive")
        archive = archive_module.archive_run
        real = archive_module.subprocess.run
        seen = []

        def recording(*args, **kwargs):
            seen.append(kwargs.get("timeout"))
            return real(*args, **kwargs)

        with temporary_directory(prefix="ab-archive-timeout-") as tmp:
            root = Path(tmp)
            case, accepts, head = self.archive_case(root)
            with mock.patch.object(archive_module.subprocess, "run", recording):
                archive(case["source"], case["logs"], root / "archive", case["tariff"],
                        case["tariff"].parent, accepts, case["repo"], [head])
        self.assertTrue(seen)
        self.assertEqual([t for t in seen if t is not None], [],
                         "no-caps rule: archiving must not impose a timeout")

    def test_mixed_model_session_goes_to_unknown_usage(self):
        with temporary_directory(prefix="ab-mixed-") as tmp:
            root = Path(tmp)
            store = write_store(root / "store", receipts=[
                {"unit": "u", "started_ms": 1000, "ended_ms": 2000, "session_id": "s1"},
            ])
            write_jsonl(root / "logs" / "s1.jsonl", [
                {"type": "session_meta", "payload": {"id": "s1"}},
                {"type": "turn_context", "payload": {"model": "gpt-6.1-terra"}},
                {"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}},
                {"type": "event_msg", "payload": {"type": "token_count", "info": {
                    "total_token_usage": {"input_tokens": 100, "output_tokens": 10}}}},
            ])
            try:
                result = self.metrics(store, root / "logs")
            except Exception as exc:
                self.fail(f"scoring.md: ambiguous model must be unknown, not fatal: {exc!r}")
            self.assertEqual([u["source"] for u in result["unknown_usage"]],
                             ["receipts/runs.jsonl:1"],
                             "scoring.md: ambiguous model must be unknown, never guessed")


if __name__ == "__main__":
    unittest.main()
