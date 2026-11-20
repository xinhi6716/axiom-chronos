import copy
import io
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

    def test_checklist_refuses_unrelated_evidence(self):
        for question in vetted()["checklist"]:
            with self.subTest(question=question):
                data = vetted()
                data["checklist"][question]["evidence"] = ["method.host"]
                result = gate.compare(vetted(), data, limits())
                self.assertEqual(result["verdict"], "inconclusive",
                                 f"{question}: host metadata cannot substantiate this checklist answer")

    def test_claim_written_after_first_sample_refused(self):
        data = vetted()
        data["claim"]["written_at"] = 200
        self.assertTrue(any("claim" in x for x in gate.validate(data)), "late claim must be refused")

    def test_busy_machine_without_interleave_inconclusive(self):
        data = vetted()
        data["runs"][0]["host"]["load_1m"] = 10
        data["method"]["interleaved"] = False
        self.assertIn("busy machine", gate.validate(data), "busy noninterleaved runs must be refused")

    @unittest.skipUnless(os.name == "nt", "Windows host counters")
    def test_windows_host_load_is_measured(self):
        host = bench.host_record()
        busy = host.get("cpu_busy_cores")
        self.assertIsNotNone(busy, "Windows host load must come from a native CPU counter")
        self.assertTrue(0 <= busy <= host["cores"], "busy cores must be within machine capacity")
        data = vetted()
        data["runs"][0]["host"] = host
        self.assertEqual(gate.validate(data), [], "the numbers gate must accept Windows load evidence")
        data["method"]["interleaved"] = False
        host["cpu_busy_cores"] = host["cores"]
        self.assertIn("busy machine", gate.validate(data), "Windows load must use the busy-machine threshold")

    def test_windows_multiple_processor_groups_report_blocker(self):
        with mock.patch.object(bench.os, "name", "nt"), mock.patch.object(bench.os, "cpu_count", return_value=96), \
                mock.patch.object(bench, "windows_cpu_times") as sample:
            host = bench.host_record()
        self.assertEqual(host.get("cpu_load_unavailable"), "multiple Windows processor groups",
                         "Windows multi-group hosts must report why load is unavailable")
        self.assertIsNone(host["cpu_busy_cores"])
        sample.assert_not_called()
        data = vetted()
        data["runs"][0]["host"] = host
        result = gate.compare(vetted(), data, limits())
        self.assertEqual(result["verdict"], "inconclusive")
        self.assertIn("change: host load unavailable: multiple Windows processor groups", result["reasons"])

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
        data["method"]["claimed_speedup"] = 10
        got = gate.compare(vetted(), data, limits())
        self.assertEqual(got["verdict"], "inconclusive", "10x exceeds measured Amdahl bound")
        self.assertTrue(any("Amdahl" in x for x in got["reasons"]))

    def test_single_process_improvement_can_exceed_worker_bound(self):
        data = vetted()
        data["metrics"]["orch_status_ms"] = metric([50] * 5)
        got = gate.compare(vetted(), data, limits(), require_faster=True)
        self.assertEqual(got["verdict"], "faster", "a 2x status improvement must pass the 1.6x worker bound")
        self.assertTrue(got["passed"])

    def test_claimed_speedup_requires_magnitude(self):
        data = vetted()
        data["method"]["speedup_kind"] = "parallel"
        got = gate.compare(vetted(), data, limits())
        self.assertEqual(got["verdict"], "inconclusive", "an explicit speedup claim needs claimed_speedup")
        self.assertTrue(any("claimed_speedup" in reason for reason in got["reasons"]))

    def test_declared_timing_cannot_back_speedup(self):
        serial = "method.serial_fraction requires measured per-run timing evidence"
        share = "method.end_to_end_share requires measured per-run timing evidence"
        for field, expected in (("serial_ms", serial), ("component_ms", share), ("end_to_end_ms", serial)):
            with self.subTest(field=field):
                data = vetted()
                data["runs"][0].pop(field, None)
                self.assertIn(expected, gate.validate(data),
                              f"declared fractions cannot replace missing {field} evidence")
        data = vetted()
        data["method"].update(serial_fraction=0.1, end_to_end_share=0.9)
        reasons = gate.validate(data)
        self.assertIn(serial, reasons, "declared serial fraction must match measured run timings")
        self.assertIn(share, reasons, "declared end-to-end share must match measured run timings")
        data = vetted()
        data["declared"].append("method.serial_fraction")
        self.assertIn(serial, gate.validate(data), "a declared fraction cannot stand in for measured evidence")
        data = vetted()
        data["metrics"]["end_to_end_ms"] = metric([900] * 5)
        self.assertIn("end_to_end_ms: samples must match per-run timing evidence", gate.validate(data),
                      "the end-to-end metric must agree with the repeat timings")
        data = vetted()
        data["metrics"]["orch_accept_ms"] = metric([900] * 5)
        self.assertIn("orch_accept_ms: samples must match per-run timing evidence", gate.validate(data),
                      "the ACCEPT metric must agree with the repeat timings")
        self.assertEqual(gate.validate(vetted()), [], "untampered evidence must validate cleanly")

    def test_component_claim_above_amdahl_bound_refused(self):
        base, change = vetted(), vetted()
        change["method"].update(speedup_kind="component", claimed_speedup=1.2)
        got = gate.compare(base, change, limits())
        self.assertEqual(got["verdict"], "inconclusive", "a component taking 10% cannot explain a 1.2x total speedup")
        self.assertTrue(any("Amdahl" in reason for reason in got["reasons"]))
        change["method"]["claimed_speedup"] = 1 / 0.9
        got = gate.compare(base, change, limits())
        self.assertIn("claimed speedup lacks measured end-to-end support", got["reasons"])
        for run in change["runs"]:
            run.update(serial_ms=450, component_ms=90, end_to_end_ms=900)
        change["metrics"].update(orch_accept_ms=metric([90] * 5), end_to_end_ms=metric([900] * 5))
        self.assertTrue(gate.compare(base, change, limits())["passed"],
                        "a measured improvement at the component bound must pass")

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
        base_tree = HERE.parent.parent
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.assertFalse(gate.performance_unit({}, root, base_tree)["passed"], "missing evidence must refuse done")
            for name in ("base.json", "after.json"):
                (root / name).write_text(json.dumps(vetted()), encoding="utf-8")
            (root / "profile.txt").write_text("profiled serial fraction 0.5", encoding="utf-8")
            unit = {"baseline": "base.json", "after": "after.json", "profile": "profile.txt"}
            self.assertTrue(gate.performance_unit(unit, root, base_tree)["passed"], "vetted baseline/after/profile must pass")
            (root / "profile.txt").unlink()
            self.assertFalse(gate.performance_unit(unit, root, base_tree)["passed"])

    def test_performance_unit_uses_only_base_limits(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            base, evidence = root / "base", root / "change"
            frozen_rules = limits()
            frozen_rules["metrics"]["orch_status_ms"]["max_ratio"] = 1.01
            frozen = write_limits(base, frozen_rules)
            relaxed = limits()
            relaxed["metrics"]["orch_status_ms"]["max_ratio"] = 99
            write_limits(evidence, relaxed)
            after = vetted()
            after["metrics"]["orch_status_ms"] = metric([103] * 5)
            bench.write_json(evidence / "base.json", vetted())
            bench.write_json(evidence / "after.json", after)
            (evidence / "profile.txt").write_text("separate profiling run", encoding="utf-8")
            unit_path = evidence / "unit.json"
            unit = {"baseline": "base.json", "after": "after.json", "profile": "profile.txt"}

            def validate_unit(tree=None, **fields):
                bench.write_json(unit_path, {**unit, **fields})
                args = ["--validate-unit", str(unit_path)]
                if tree is not None:
                    args.extend(["--base-tree", str(tree)])
                with mock.patch("sys.stdout", new_callable=io.StringIO) as output:
                    status = gate.main(args)
                return status, json.loads(output.getvalue())

            with self.subTest("running sibling limits"):
                status, result = validate_unit(base)
                self.assertEqual(result["verdict"], "slower", "base limits must override the running gate's sibling limits")
                self.assertEqual(status, 1)
                self.assertEqual(result.get("limits_sha256"), bench.sha256(frozen))
            with self.subTest("unit override"):
                status, result = validate_unit(base, limits="tools/bench/limits.json")
                self.assertEqual(result["verdict"], "inconclusive", "a performance unit cannot select its own limits")
                self.assertEqual(status, 1)
            with self.subTest("missing base"):
                status, result = validate_unit()
                self.assertEqual(result["verdict"], "inconclusive", "validation requires an explicit base tree")
                self.assertEqual(status, 1)
            with self.subTest("evidence root as base"):
                status, result = validate_unit(evidence)
                self.assertEqual(result["verdict"], "inconclusive", "base limits inside the evidence root must be refused")
                self.assertEqual(status, 1)

    def test_oc1_cases_use_default_discovery(self):
        names = unittest.TestLoader().getTestCaseNames(EvidenceTests)
        for name in ("test_limits_change_in_change_tree_ignored",
                     "test_overlap_within_noise_is_fail", "test_alternating_runs_and_base_limits"):
            with self.subTest(name=name):
                self.assertIn(name, names, "oc-1 case must be discovered without a load_tests hook")

    def test_runs_alternate_ab_and_base_limits(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "tools/bench").mkdir(parents=True)
            (root / "tools/bench/limits.json").write_text(json.dumps(limits()), encoding="utf-8")
            measure = fake_measure({"A": {}, "B": {"orch_status_ms": 120}})
            got = gate.run_gate(["A"], ["B"], root, root / "out", repeats=5, measure_fn=measure)
            self.assertEqual([call.args[0][0] for call in measure.call_args_list], ["A", "B"] * 5,
                             "base and change must alternate")
            self.assertFalse(got["passed"], "only base-tree limits may control the gate")

    def test_limits_change_in_change_tree_ignored(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            base, change = root / "base", root / "change"
            frozen = write_limits(base, limits())
            relaxed = limits()
            relaxed["metrics"]["orch_status_ms"]["max_ratio"] = 1.30
            write_limits(change, relaxed)
            base_exe, change_exe = str(base / "axiom.exe"), str(change / "axiom.exe")
            measure = fake_measure({base_exe: {"orch_status_ms": 100}, change_exe: {"orch_status_ms": 120}})
            with mock.patch.object(bench, "measure", measure), mock.patch("sys.stdout", new_callable=io.StringIO) as out:
                status = gate.main(["--base", base_exe, "--change", change_exe,
                                    "--out", str(root / "out"), "--repeats", "5"])
            result = json.loads(out.getvalue())
            self.assertEqual(result["verdict"], "slower", "change-tree limits must not excuse a regression")
            self.assertEqual(status, 1)
            self.assertEqual(result["limits_sha256"], bench.sha256(frozen))

    def test_overlap_within_noise_is_fail(self):
        base, change = vetted(), vetted()
        base["metrics"]["orch_status_ms"] = metric([91, 100, 100, 100, 100])
        change["metrics"]["orch_status_ms"] = metric([88, 88, 88, 88, 93])
        result = gate.compare(base, change, limits(), require_faster=True)
        self.assertFalse(result["passed"], "overlapping ranges must not pass an improvement claim")
        self.assertEqual(result["verdict"], "no measurable difference")
        self.assertTrue(gate.compare(base, change, limits())["passed"], "only the speedup claim must fail")
        change["metrics"]["orch_status_ms"] = metric([88, 88, 88, 88, 90])
        self.assertTrue(gate.compare(base, change, limits(), require_faster=True)["passed"],
                        "separated ranges with the same medians must pass the improvement gate")

    def test_alternating_runs_and_base_limits(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            base, change = root / "base", root / "change"
            budgets = limits()
            budgets["metrics"]["new_ms"] = {"direction": "lower", "absolute": 11}
            write_limits(base, budgets)
            budgets["metrics"]["new_ms"]["absolute"] = 9
            write_limits(change, budgets)
            base_exe, change_exe = str(base / "axiom.exe"), str(change / "axiom.exe")
            measure = fake_measure({base_exe: {}, change_exe: {"new_ms": 10}})
            result = gate.run_gate([base_exe], [change_exe], base, root / "out", repeats=5, measure_fn=measure)
            self.assertEqual([call.args[0][-1] for call in measure.call_args_list], [base_exe, change_exe] * 5,
                             "new work must still be measured in alternating base/change pairs")
            self.assertTrue(result["passed"], "new work must use the base tree's absolute budget")
            self.assertEqual(result["metrics"]["new_ms"], {"absolute": 11, "change": 10})

    def test_runs_alternate_ab(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            write_limits(root, limits())
            measure = fake_measure({"A": {}, "B": {}})
            gate.run_gate(["A"], ["B"], root, root / "out", repeats=5, measure_fn=measure)
            self.assertEqual([(call.args[0][-1], call.kwargs["repeats"]) for call in measure.call_args_list],
                             [("A", 1), ("B", 1)] * 5, "measurement calls must alternate A/B one run at a time")
            for side in ("base", "change"):
                recorded = json.loads((root / "out" / f"{side}.json").read_text(encoding="utf-8"))
                self.assertEqual(recorded["method"]["order"], ["base", "change"] * 5)
                self.assertEqual(len(recorded["runs"]), 5)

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

    def test_harness_measures_fractions_and_labels_declarations(self):
        with tempfile.TemporaryDirectory() as temp:
            settings = {"serial_fraction": 0.0, "end_to_end_share": 1.0, "limiter": "profiled",
                        "profile_artifact": "profile.txt", "tuning": "release", "claimed_speedup": 1.2,
                        "checklist": {"limiter": {"answer": "profiled", "evidence": ["method.limiter"]}}}
            result = bench.measure([sys.executable, str(HERE / "fixtures/fake_axiom.py")],
                                   Path(temp), repeats=1, method=settings,
                                   scorer_path=HERE / "fixtures/fake_score.py", workers=2)
            run = result["runs"][0]
            self.assertTrue({"serial_ms", "component_ms", "end_to_end_ms"} <= run.keys(),
                            "the harness must record both fractions' raw timing evidence")
            self.assertEqual(run["component_ms"], result["metrics"]["orch_accept_ms"]["samples"][0])
            self.assertEqual(run["end_to_end_ms"], result["metrics"]["end_to_end_ms"]["samples"][0])
            self.assertAlmostEqual(result["method"]["serial_fraction"], run["serial_ms"] / run["end_to_end_ms"])
            self.assertAlmostEqual(result["method"]["end_to_end_share"], run["component_ms"] / run["end_to_end_ms"])
            self.assertTrue({"method.limiter", "method.profile_artifact", "method.tuning", "method.claimed_speedup",
                             "checklist"} <= set(result.get("declared", [])),
                            "unmeasured method inputs and checklist must be labelled declared")
            self.assertNotIn("method.serial_fraction", result["declared"])
            self.assertNotIn("method.end_to_end_share", result["declared"])
            registration = json.loads((Path(temp) / "registration.json").read_text(encoding="utf-8"))
            self.assertNotIn("serial_fraction", registration["method"])
            self.assertNotIn("end_to_end_share", registration["method"])

    def test_command_without_deadline_is_unbounded(self):
        with tempfile.TemporaryDirectory() as temp, mock.patch.object(bench.subprocess, "Popen") as popen:
            child = popen.return_value
            child.communicate.return_value = ("", "")
            child.returncode = 0
            child.pid = 42
            bench.execute(["fake"], Path(temp), {}, Path(temp) / "calls.jsonl", [], "fake")
            self.assertIsNone(child.communicate.call_args.kwargs.get("timeout"),
                              "an unconfigured command must not have a hard-coded timeout")

    def test_configured_deadline_excludes_partial_run(self):
        clock = 0
        child = mock.Mock(returncode=0, pid=42)
        child.poll.return_value = 0
        child.wait.return_value = 0
        child.communicate.return_value = ("", "")

        def start(argv, **kwargs):
            nonlocal clock
            if argv[-1] == "status":
                clock = 11
            return child

        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.object(bench.time, "monotonic", side_effect=lambda: clock), \
                mock.patch.object(bench.subprocess, "Popen", side_effect=start), \
                mock.patch.multiple(bench.platform, node=mock.Mock(return_value="fake-host"),
                                    platform=mock.Mock(return_value="Fake-1"),
                                    processor=mock.Mock(return_value="fake-cpu")), \
                mock.patch.object(bench, "score_metrics") as score:
            root = Path(temp)
            result = bench.measure(["fake"], root, repeats=1, method={"run_timeout_s": 10},
                                   scorer_path=HERE / "fixtures/fake_score.py")
            self.assertEqual(result["runs"][0].get("status"), "timeout",
                             "the frozen repeat deadline must record an explicit timeout")
            registration = json.loads((root / "registration.json").read_text(encoding="utf-8"))
            self.assertEqual(registration["method"]["run_timeout_s"], 10)
            self.assertTrue(any(row.get("status") == "timeout" for row in result["errors"]))
            self.assertEqual(result["metrics"], {}, "a timed-out repeat cannot contribute any measurement")
            score.assert_not_called()

    def test_deadline_stops_a_running_child_and_keeps_its_output(self):
        with tempfile.TemporaryDirectory() as temp, mock.patch.object(bench, "stop_command", wraps=bench.stop_command) as stop:
            root = Path(temp)
            calls, errors = root / "calls.jsonl", []
            env = bench.isolated_env(root, root / "store")
            row = bench.execute([sys.executable, "-I", "-c", "import time; print('started', flush=True); time.sleep(10)"],
                                root, env, calls, errors, "fake", deadline=bench.time.monotonic() + 2)
            self.assertEqual(row["status"], "timeout")
            self.assertEqual(errors, [row])
            self.assertEqual(json.loads(calls.read_text(encoding="utf-8")), row)
            self.assertIn("started", row["stdout"])
            self.assertIsNotNone(stop.call_args.args[0].poll(), "the timed-out child must be reaped")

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
            make_result = fake_measure({"A": {}, "B": {}})

            def measure(command, out, **kwargs):
                data = make_result(command, out, **kwargs)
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

    def test_wrapped_cargo_probe_requires_locked_offline(self):
        for argv in (["rustup", "run", "stable", "cargo", "build"],
                     ["cmd", "/c", "cargo build"],
                     ["cmd", "/c", "cargo build && echo --locked --offline"],
                     ["rustup", "run", "stable", "cargo.exe", "build", "--", "--locked", "--offline"]):
            with self.subTest(argv=argv), tempfile.TemporaryDirectory() as temp, \
                    mock.patch.object(bench, "execute", return_value={"exit_code": 0}) as execute:
                with self.assertRaisesRegex(ValueError, "locked.*offline",
                                            msg="probe must refuse unfrozen Cargo behind a wrapper"):
                    bench.parallel_builds(argv, Path(temp), 1)
                execute.assert_not_called()
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.object(bench, "execute", return_value={"exit_code": 0}) as execute:
            argv = ["rustup", "run", "stable", "cargo", "build", "--locked", "--offline"]
            bench.parallel_builds(argv, Path(temp), 1)
            self.assertEqual(execute.call_args.args[0], argv)


def metric(samples):
    ordered = sorted(samples)
    import math
    return {"samples": samples, "p50": ordered[math.ceil(len(samples) * .5) - 1],
            "p95": ordered[math.ceil(len(samples) * .95) - 1],
            "p99": ordered[math.ceil(len(samples) * .99) - 1],
            "spread": max(samples) - min(samples), "unit": "ms"}


def limits():
    return {"version": 1, "metrics": {name: {"direction": "lower", "max_ratio": 1.05}
                                     for name in ("orch_status_ms", "orch_accept_ms", "end_to_end_ms")}}


def write_limits(tree, rules):
    path = tree / "tools/bench/limits.json"
    path.parent.mkdir(parents=True)
    path.write_text(json.dumps(rules), encoding="utf-8")
    return path.read_bytes()


def fake_measure(samples_by_exe):
    def measure(command, out, *, repeats, claim, **kwargs):
        data = vetted()
        data["claim"] = dict(claim)
        data["method"]["repeats"] = repeats
        data["runs"] = data["runs"][:1]
        data["runs"][0].update(claim_text=claim["text"], started_at=claim["written_at"] + 1)
        samples = {name: values["samples"][0] for name, values in data["metrics"].items()}
        samples.update(samples_by_exe[command[-1]])
        data["metrics"] = {name: metric([value]) for name, value in samples.items()}
        return data
    return mock.Mock(side_effect=measure)


if __name__ == "__main__":
    unittest.main()
