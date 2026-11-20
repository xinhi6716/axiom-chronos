"""Fail-first coverage for the frozen stall rule and measurement interpreter."""

import json
from pathlib import Path
import sys
import unittest
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from unittest import mock

import test_ab as legacy
from test_ab import (AB_DIR, FIXTURES, event, file_sha256, runtime_pin,
                     temporary_directory, tree_sha256, write_json, write_jsonl)


class FreezeAmendments(unittest.TestCase):
    def verify_command(self, root, thresholds=(10, 21), *, arms=("A", "B"),
                       pin_change=None, manifest_change=None):
        stop = dict(signed_by_owner=True, arms=list(arms),
                    progress_event_kinds=["unit_state", "module_verified", "module_released"],
                    no_progress_s=thresholds[0], no_module_progress_s=thresholds[1])
        (root / "rules.md").write_text(
            "```json\n" + json.dumps({"stop_rule": stop}) + "\n```\n", encoding="utf-8")
        (root / "scoring.md").write_text("Synthetic scoring", encoding="utf-8")
        write_json(root / "tariff.json", {})
        fin = root / "fin"
        pin = runtime_pin()
        if pin_change:
            pin_change(pin)
        manifest = root / "manifest.json"
        frozen = {"version": 1, "fin_store_sha256": tree_sha256(fin),
                  "interpreter": pin, "stop_rule": json.loads(json.dumps(stop)),
                  **{name + "_sha256": file_sha256(root / name_with_ext)
                     for name, name_with_ext in (("rules", "rules.md"),
                         ("scoring", "scoring.md"), ("tariff", "tariff.json"))}}
        if manifest_change:
            manifest_change(frozen)
        write_json(manifest, frozen)
        return legacy.ABContractMatrix().command([
            sys.executable, "-B", AB_DIR / "freeze.py", "--verify",
            "--manifest", manifest, "--fin-store", fin,
        ])

    def test_stop_rule_applies_to_both_arms(self):
        document = (AB_DIR / "rules.md").read_text(encoding="utf-8")
        start = document.index("```json\n") + len("```json\n")
        stop = json.JSONDecoder().raw_decode(document[start:])[0]["stop_rule"]
        self.assertEqual(stop.get("arms"), ["A", "B"],
                         "AM-15: the frozen policy must apply one set of thresholds to A and B")
        with temporary_directory(prefix="ab-arms-") as tmp:
            root = Path(tmp)
            write_jsonl(root / "fin/events.jsonl", [
                event(1, "unit_state"), event(2, "module_verified"),
            ])
            result = self.verify_command(root, arms=("A",))
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("stop_rule.arms", result.stderr)

    def test_live_process_is_not_progress(self):
        with temporary_directory(prefix="ab-progress-") as tmp:
            root = Path(tmp)
            write_jsonl(root / "fin/events.jsonl", [
                event(20, "module_verified"),
                event(0, "unit_state", unit="w1", previous="new", state="running"),
                event(1, "activity_start", actor="codex", phase="turn"),
                event(5, "module_released", module="panels"),
                event(9, "heartbeat"),
                event(15, "module_verified", module="panels"),
                event(18, "activity_finish", actor="codex", phase="turn"),
                event(19, "module_claimed"),
                event(25, "heartbeat"),
            ])
            result = self.verify_command(root, thresholds=(10, 20))
            self.assertIn("T1: threshold=10 s, measured fin gap=10.000 s", result.stdout,
                          "AM-44: liveness and claim events cannot shrink the global gap")
            self.assertIn("T2: threshold=20 s, measured fin gap=20.000 s", result.stdout,
                          "AM-44: observations on other modules cannot shrink the module gap")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_threshold_below_measured_gap_refused(self):
        with temporary_directory(prefix="ab-threshold-") as tmp:
            root = Path(tmp)
            write_jsonl(root / "fin/events.jsonl", [
                event(1, "module_released"), event(11, "module_verified", module="panels"),
                dict(event(21, "module_verified"), ts_ms=21001),
            ])
            for thresholds, label in (((10, 21), "T1"), ((11, 20), "T2")):
                with self.subTest(label=label):
                    result = self.verify_command(root, thresholds)
                    self.assertEqual(result.returncode, 1,
                                     f"AM-15: signed {label} below its measured gap must be refused")
                    self.assertIn(f"{label}: threshold below measured fin gap", result.stderr)
            result = self.verify_command(root, (11, 21))
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_missing_or_invalid_progress_evidence_refused(self):
        cases = {
            "missing events": None,
            "malformed JSON": "{\n",
            "missing module pair": [event(1, "module_verified"),
                                    event(2, "module_released", module="panels")],
            "boolean timestamp": [event(1, "module_verified"),
                                  dict(event(2, "module_released"), ts_ms=True)],
            "missing module": [event(1, "module_verified"),
                               event(2, "module_released", module=None)],
        }
        for label, rows in cases.items():
            with self.subTest(case=label), temporary_directory(prefix="ab-no-gap-") as tmp:
                root = Path(tmp)
                fin = root / "fin"
                fin.mkdir()
                if isinstance(rows, str):
                    (fin / "events.jsonl").write_text(rows, encoding="utf-8")
                elif rows is not None:
                    write_jsonl(fin / "events.jsonl", rows)
                result = self.verify_command(root)
                self.assertEqual(result.returncode, 1,
                                 f"AM-44: {label} must never yield a verified stop rule")
                self.assertIn("fin progress evidence", result.stderr)
                self.assertNotIn("Verified", result.stdout)

    def test_manifest_pins_interpreter(self):
        with temporary_directory(prefix="ab-python-") as tmp:
            root = Path(tmp)
            helper = legacy.ABContractMatrix()
            import freeze
            case = helper.freeze_case(root)
            result = helper.freeze_command(freeze, case)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            runtime = runtime_pin()
            expected = {"version": runtime["version"], "sha256": runtime["sha256"][sys.platform]}
            self.assertEqual(helper.read_json(case["manifest"]).get("interpreter"), {sys.platform: expected},
                             "AM-15: freeze must pin the executable that produced the manifest")
            committed = helper.read_json(AB_DIR / "manifest.json").get("interpreter")
            self.assertEqual(committed[sys.platform], expected)
            for pin in committed.values():
                self.assertRegex(pin["version"], r"^3\.12\.\d+$")
                self.assertRegex(pin["sha256"], r"^[0-9a-f]{64}$")
            self.assertEqual(set(committed), {"win32", "linux"})

    def test_verify_rejects_missing_or_different_interpreter(self):
        with temporary_directory(prefix="ab-python-verify-") as tmp:
            root = Path(tmp)
            write_jsonl(root / "fin/events.jsonl", [
                event(1, "module_released"), event(2, "module_verified"),
            ])
            for field, change in (
                ("missing", lambda pin: pin.clear()),
                ("version", lambda pin: pin.update(version="3.12.0")),
                ("sha256", lambda pin: pin["sha256"].update({sys.platform: "0" * 64})),
            ):
                with self.subTest(field=field):
                    result = self.verify_command(root, pin_change=change)
                    self.assertEqual(result.returncode, 1,
                                     f"AM-15: verification rejects interpreter {field} mismatch")
                    self.assertIn("interpreter", result.stderr)

    def test_force_preserves_other_platform_pin_and_signed_policy(self):
        import freeze
        helper = legacy.ABContractMatrix()
        other = "linux" if sys.platform == "win32" else "win32"
        other_digest = "a" * 64
        current = runtime_pin()
        expected = {sys.platform: {"version": current["version"],
                                   "sha256": current["sha256"][sys.platform]},
                    other: {"version": "3.12.0", "sha256": other_digest}}
        signed = {"signed_by_owner": True, "arms": ["A", "B"],
                  "progress_event_kinds": ["unit_state", "module_verified", "module_released"],
                  "no_progress_s": 15000, "no_module_progress_s": 66000}
        with temporary_directory(prefix="ab-refreeze-") as tmp:
            case = helper.freeze_case(Path(tmp))
            case["manifest"].with_name("rules.md").write_text(
                "```json\n" + json.dumps({"stop_rule": signed}) + "\n```\n", encoding="utf-8")
            write_json(case["manifest"], {"interpreter": {
                "version": "3.12.0", "sha256": {sys.platform: "0" * 64, other: other_digest},
            }})
            for layout in ("legacy", "per-platform"):
                with self.subTest(previous_layout=layout):
                    result = helper.freeze_command(freeze, case, force=True)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    manifest = helper.read_json(case["manifest"])
                    self.assertEqual(manifest.get("interpreter"), expected,
                                     "AM-48: --force keeps the foreign pin and refreshes the local one")
                    self.assertEqual(manifest.get("stop_rule"), signed,
                                     "AM-48: --force binds the signed thresholds in the manifest")
                    verified = helper.command([
                        sys.executable, "-B", AB_DIR / "freeze.py", "--verify",
                        "--manifest", case["manifest"], "--fin-store", case["out"] / "fin-store",
                    ])
                    self.assertEqual(verified.returncode, 0, verified.stdout + verified.stderr)

    def test_force_refuses_invalid_prior_pins_and_policy_before_publish(self):
        import freeze
        helper = legacy.ABContractMatrix()
        with temporary_directory(prefix="ab-refreeze-invalid-") as tmp:
            root = Path(tmp)
            for fault in ("malformed manifest", "invalid digest", "malformed rule"):
                with self.subTest(fault=fault):
                    case = helper.freeze_case(root / fault)
                    manifest = case["manifest"]
                    rules = manifest.with_name("rules.md")
                    stop = {"signed_by_owner": True, "arms": ["A", "B"],
                            "progress_event_kinds": ["unit_state", "module_verified", "module_released"],
                            "no_progress_s": 15000, "no_module_progress_s": 66000}
                    rules.write_text("```json\n" + json.dumps({"stop_rule": stop}) + "\n```\n",
                                     encoding="utf-8")
                    pin = runtime_pin()
                    if fault == "malformed manifest":
                        manifest.write_text("{", encoding="utf-8")
                    else:
                        if fault == "invalid digest":
                            pin["sha256"]["other"] = "invalid"
                        else:
                            stop["no_progress_s"] = True
                            rules.write_text("```json\n" + json.dumps({"stop_rule": stop}) + "\n```\n",
                                             encoding="utf-8")
                        write_json(manifest, {"interpreter": pin})
                    fin = case["out"] / "fin-store"
                    fin.mkdir(parents=True)
                    (fin / "existing.txt").write_text("Existing freeze", encoding="utf-8")
                    before = legacy.snapshot(root / fault)
                    result = helper.freeze_command(freeze, case, force=True)
                    self.assertEqual(result.returncode, 1, f"AM-48: --force refuses {fault}")
                    self.assertEqual(legacy.snapshot(root / fault), before,
                                     "AM-48: invalid inputs leave the previous freeze intact")

    def test_verify_rejects_missing_or_changed_manifest_stop_rule(self):
        with temporary_directory(prefix="ab-stop-binding-") as tmp:
            root = Path(tmp)
            write_jsonl(root / "fin/events.jsonl", [
                event(1, "module_released"), event(2, "module_verified"),
            ])
            for fault, change in (
                ("missing", lambda manifest: manifest.pop("stop_rule")),
                ("changed T1", lambda manifest: manifest["stop_rule"].update(no_progress_s=11)),
                ("changed T2", lambda manifest: manifest["stop_rule"].update(no_module_progress_s=22)),
                ("changed signature", lambda manifest: manifest["stop_rule"].update(signed_by_owner=1)),
            ):
                with self.subTest(fault=fault):
                    result = self.verify_command(root, manifest_change=change)
                    self.assertEqual(result.returncode, 1,
                                     f"AM-48: --verify refuses a {fault} in the manifest stop rule")
                    self.assertIn("manifest.stop_rule", result.stderr)

    def test_committed_stop_rule_has_core_signed_thresholds(self):
        manifest = legacy.ABContractMatrix().read_json(AB_DIR / "manifest.json")
        signed = manifest.get("stop_rule", {})
        self.assertEqual((signed.get("signed_by_owner"), signed.get("no_progress_s"),
                          signed.get("no_module_progress_s")), (True, 15000, 66000),
                         "AM-48: the manifest records the core-signed 15000/66000 second pair")

    def test_scorer_refuses_other_minor_versions(self):
        import score
        errors = StringIO()
        with (mock.patch.object(sys, "version_info", (3, 13, 0)),
              redirect_stderr(errors), redirect_stdout(StringIO())):
            result = score.main([str(FIXTURES / "store"), "--logs", str(FIXTURES / "logs"),
                                 "--tariff", str(FIXTURES / "tariff.json"), "--json"])
        self.assertNotEqual(result, 0, "Q4: score CLI must reject Python 3.13")
        self.assertIn("Python 3.12", errors.getvalue())
        with mock.patch.object(sys, "version_info", (3, 11, 0)):
            with self.assertRaisesRegex(ValueError, "Python 3.12"):
                score.score(None, {})
