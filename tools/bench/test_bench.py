import copy
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

import bench
import gate


HERE = Path(__file__).resolve().parent


def vetted(value=100):
    return json.loads((HERE / "fixtures/vetted.json").read_text(encoding="utf-8"))


class EvidenceTests(unittest.TestCase):
    def test_quantiles_keep_every_sample(self):
        got = bench.summarize(list(range(1, 101)), "ms")
        self.assertEqual(got.get("p50"), 50, "nearest-rank p50 must be 50")
        self.assertEqual(got["p95"], 95)
        self.assertEqual(got["p99"], 99)
        self.assertEqual(got["samples"], list(range(1, 101)))
        self.assertEqual(got["spread"], 99)

    def test_vetted_result_passes(self):
        self.assertEqual(gate.validate(vetted()), [], "complete evidence must pass")

    def test_missing_limiter_gives_inconclusive(self):
        data = vetted()
        data["method"]["limiter"] = ""
        self.assertEqual(gate.compare(data, vetted(), limits())["verdict"], "inconclusive",
                         "missing limiter must be inconclusive")

    def test_gap_within_range_is_no_difference(self):
        data = vetted()
        data["metrics"]["orch_status_ms"] = metric([97, 98, 99, 100, 101])
        got = gate.compare(vetted(), data, limits())
        self.assertEqual(got["verdict"], "no measurable difference", "noise cannot prove speedup")
        self.assertTrue(got["passed"])
        self.assertFalse(gate.compare(vetted(), data, limits(), require_faster=True)["passed"])

    def test_error_count_required(self):
        data = vetted()
        del data["method"]["error_count"]
        self.assertEqual(gate.compare(data, vetted(), limits())["verdict"], "inconclusive",
                         "unknown errors must be inconclusive")

    def test_result_without_limiter_or_spread_rejected(self):
        data = vetted()
        data["method"]["limiter"] = ""
        del data["metrics"]["orch_status_ms"]["spread"]
        reasons = gate.validate(data)
        self.assertTrue(any("limiter" in x for x in reasons), "limiter is required")
        self.assertTrue(any("spread" in x for x in reasons), "spread is required")

    def test_verdict_forced_inconclusive_without_limiter_or_tuning(self):
        for field in ("limiter", "tuning", "limits", "errors", "repeats", "end_to_end", "work"):
            with self.subTest(field=field):
                data = vetted()
                data["checklist"][field]["evidence"] = []
                self.assertEqual(gate.compare(data, vetted(), limits())["verdict"], "inconclusive",
                                 "every checklist answer needs evidence")

    def test_claim_written_after_first_sample_refused(self):
        data = vetted()
        data["claim"]["written_at"] = 200
        self.assertTrue(any("claim" in x for x in gate.validate(data)), "late claim must be refused")

    def test_busy_machine_without_interleave_inconclusive(self):
        data = vetted()
        data["runs"][0]["host"]["load_1m"] = 10
        data["method"]["interleaved"] = False
        self.assertIn("busy machine", gate.validate(data), "busy noninterleaved runs must be refused")

    def test_script_hash_change_refused(self):
        data = vetted()
        data["runs"][1]["script_sha256"] = "b" * 64
        self.assertTrue(any("script" in x for x in gate.validate(data)), "changed harness must be refused")

    def test_claim_change_refused(self):
        data = vetted()
        data["runs"][1]["claim_text"] = "new claim"
        self.assertTrue(any("claim" in x for x in gate.validate(data)), "changed claim must be refused")

    def test_amdahl_bound_refuses_impossible_speedup(self):
        data = vetted()
        data["metrics"]["orch_status_ms"] = metric([10] * 5)
        got = gate.compare(vetted(), data, limits())
        self.assertEqual(got["verdict"], "inconclusive", "10x exceeds measured Amdahl bound")
        self.assertTrue(any("Amdahl" in x for x in got["reasons"]))

    def test_slower_change_fails_equal_passes(self):
        data = vetted()
        data["metrics"]["orch_status_ms"] = metric([120] * 5)
        self.assertFalse(gate.compare(vetted(), data, limits())["passed"], "20 percent slower must fail")
        self.assertTrue(gate.compare(vetted(), vetted(), limits())["passed"], "equal must pass regression gate")

    def test_inconsistent_summary_and_missing_work_refused(self):
        for mutate in (lambda d: d["metrics"]["orch_status_ms"].update(p50=1),
                       lambda d: d["method"].pop("work_count"),
                       lambda d: d["runs"].pop(),
                       lambda d: d["method"].update(error_count=1),
                       lambda d: d.update(unknown_usage=[{"reason": "missing report"}])):
            data = vetted()
            mutate(data)
            self.assertEqual(gate.compare(vetted(), data, limits())["verdict"], "inconclusive",
                             "invalid evidence cannot support a claim")

    def test_new_work_requires_absolute_budget(self):
        data = vetted()
        data["metrics"]["new_ms"] = metric([10] * 5)
        self.assertFalse(gate.compare(vetted(), data, limits())["passed"], "new work needs an absolute budget")
        budget = limits()
        budget["metrics"]["new_ms"] = {"direction": "lower", "absolute": 11}
        self.assertTrue(gate.compare(vetted(), data, budget)["passed"])

    def test_removed_metric_and_unlike_work_refused(self):
        for mutate in (lambda d: d["metrics"].clear(),
                       lambda d: d["method"].update(scenario="different")):
            data = vetted()
            mutate(data)
            self.assertEqual(gate.compare(vetted(), data, limits())["verdict"], "inconclusive", "unlike work cannot pass")

    def test_performance_unit_needs_vetted_files(self):
        self.assertFalse(gate.performance_unit({}, Path("."))["passed"], "missing evidence must refuse done")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for name in ("base.json", "after.json"):
                (root / name).write_text(json.dumps(vetted()), encoding="utf-8")
            (root / "profile.txt").write_text("profiled serial fraction 0.5", encoding="utf-8")
            unit = {"baseline": "base.json", "after": "after.json", "profile": "profile.txt"}
            self.assertTrue(gate.performance_unit(unit, root)["passed"], "vetted baseline/after/profile must pass")
            (root / "profile.txt").unlink()
            self.assertFalse(gate.performance_unit(unit, root)["passed"])

    def test_runs_alternate_ab_and_base_limits(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "tools/bench").mkdir(parents=True)
            (root / "tools/bench/limits.json").write_text(json.dumps(limits()), encoding="utf-8")
            calls = []

            def measure(command, out, **kwargs):
                calls.append(command[0])
                data = vetted()
                data["runs"] = data["runs"][:1]
                data["method"]["repeats"] = 1
                data["metrics"]["orch_status_ms"] = metric([120 if command[0] == "B" else 100])
                return data

            got = gate.run_gate(["A"], ["B"], root, root / "out", repeats=5, measure_fn=measure)
            self.assertEqual(calls, ["A", "B"] * 5, "base and change must alternate")
            self.assertFalse(got["passed"], "only base-tree limits may control the gate")

    def test_fake_axiom_keeps_errors_and_imports_scorer(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            result = bench.measure([sys.executable, str(HERE / "fixtures/fake_axiom.py")],
                                   root / "out", repeats=1, method=vetted()["method"],
                                   scorer_path=HERE / "fixtures/fake_score.py", workers=2)
            self.assertEqual(result.get("version"), 1, "fake axiom must produce versioned results")
            self.assertEqual(result["method"]["unit_count"], 150)
            self.assertTrue(result["metrics"]["orch_status_ms"]["samples"])
            self.assertEqual(result["metrics"]["codex_busy_share"]["samples"], [0.5])
            self.assertEqual(result["metrics"]["codex_mean_concurrency"]["samples"], [2])
            self.assertEqual(result["metrics"]["codex_tokens_per_verified_unit"]["samples"], [20])
            self.assertEqual(result["metrics"]["claude_tokens_per_verified_unit"]["samples"], [10])
            self.assertEqual(result["method"]["error_count"], 1)
            self.assertIn("deliberate", json.dumps(result["errors"]))
            self.assertTrue((root / "out/results.json").is_file())
            self.assertTrue(list((root / "out").rglob("calls.jsonl")))

    def test_missing_scorer_is_explicit(self):
        with tempfile.TemporaryDirectory() as temp:
            result = bench.measure([sys.executable, str(HERE / "fixtures/fake_axiom.py")],
                                   Path(temp), repeats=1, scorer_path=Path(temp) / "missing.py")
            self.assertTrue(any("score" in str(x) for x in result.get("errors", [])),
                            "missing scorer must be recorded")
            self.assertNotIn("codex_busy_share", result["metrics"], "missing usage cannot become zero")

    def test_parallel_coupled_builds_observe_distinct_compilers(self):
        with tempfile.TemporaryDirectory() as temp:
            got = bench.parallel_builds([sys.executable, str(HERE / "fixtures/fake_build.py")], Path(temp), 3)
            self.assertEqual(got.get("max_rustc"), 3, "three coupled units must have three simultaneous compiler PIDs")
            self.assertEqual(len(set(got["targets"])), 3)
            self.assertTrue(got["passed"])

    def test_combined_runs_keep_resolvable_artifact_paths(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "tools/bench").mkdir(parents=True)
            (root / "tools/bench/limits.json").write_text(json.dumps(limits()), encoding="utf-8")
            def measure(command, out, **kwargs):
                data = vetted()
                data["runs"] = data["runs"][:1]
                data["runs"][0]["artifacts"] = "run-000"
                return data
            gate.run_gate(["A"], ["B"], root, root / "out", repeats=5, measure_fn=measure)
            data = json.loads((root / "out/base.json").read_text(encoding="utf-8"))
            self.assertEqual(data["runs"][0]["artifacts"], "000-base/run-000",
                             "combined result must preserve each run's evidence location")

    def test_cargo_probe_requires_locked_offline(self):
        with tempfile.TemporaryDirectory() as temp, mock.patch.object(bench, "execute", return_value={"exit_code": 0}):
            with self.assertRaisesRegex(ValueError, "locked.*offline", msg="probe must refuse an unfrozen online Cargo command"):
                bench.parallel_builds(["cargo", "build"], Path(temp), 1)


def metric(samples):
    ordered = sorted(samples)
    import math
    return {"samples": samples, "p50": ordered[math.ceil(len(samples) * .5) - 1],
            "p95": ordered[math.ceil(len(samples) * .95) - 1],
            "p99": ordered[math.ceil(len(samples) * .99) - 1],
            "spread": max(samples) - min(samples), "unit": "ms"}


def limits():
    return {"version": 1, "metrics": {"orch_status_ms": {"direction": "lower", "max_ratio": 1.05}}}


if __name__ == "__main__":
    unittest.main()
