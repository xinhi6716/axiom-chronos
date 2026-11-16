import json
from pathlib import Path
import tempfile
import unittest
from types import SimpleNamespace

import events
import sessions
import timings


class InvestigationTests(unittest.TestCase):
    def test_queryable_records_and_every_failed_transition(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "receipts").mkdir()
            rows = [dict(seq=n, ts_ms=n, kind="unit_state", unit="u", module="m",
                         data=dict(state="review-failed")) for n in (1, 2)]
            (root / "events.jsonl").write_text("\n".join(map(json.dumps, rows)), encoding="utf-8")
            (root / "receipts/runs.jsonl").write_text(json.dumps(dict(unit="u", started_ms=0)), encoding="utf-8")
            result = events.query_store(root)
            self.assertEqual((result["events"], result["receipts"], len(result["failures"])),
                             (2, 1, 2), "PL-121: preserve one queryable row per record and failed transition")

    def test_release_cause_precedence_and_unknown(self):
        self.assertEqual(events.classify_release("red_tampered: shared tree compile errors in run_view"),
                         "shared_tree", "shared-tree compiler failures take precedence over downstream RED")
        self.assertEqual(events.classify_release("red_invalid continuation"), "red_gate")
        self.assertEqual(events.classify_release("unseen explanation"), "unknown")

    def test_failure_classes_do_not_learn_engine_as_capability(self):
        for text, category, cause in [
            ("AMENDMENT omitted from contract", "missing_contract", "engine"),
            ("deps::panels violates architecture", "scope_architecture", "engine"),
            ("thread panicked: wrong returned value", "real_defect", "model"),
            ("os error 32 sharing violation", "flaky_environment", "environment"),
        ]:
            result = events.classify_failure(text)
            self.assertEqual((result["class"], result["cause"]), (category, cause),
                             "P5 classes need auditable rules and independent engine/environment labels")

    def test_status_activity_does_not_hide_decisions(self):
        self.assertEqual(sessions.activity([dict(type="tool_use", name="Bash", input=dict(command="sleep 30"))]),
                         "wait", "P6: identify waits without inventing decision_pending metadata")
        self.assertEqual(sessions.activity([dict(type="tool_use", name="Bash", input=dict(command="axiom orch status"))]), "status")
        self.assertEqual(sessions.activity([dict(type="tool_use", name="Bash", input=dict(command="axiom orch unit add u"))]), "decision")
        self.assertEqual(sessions.activity([dict(type="text", text="uncertain")]), "unclassified")

    def test_codex_ratios_and_session_groups_are_observations(self):
        with tempfile.TemporaryDirectory() as directory:
            run = SimpleNamespace(reports=[("reports/u.json", dict(run_started_ms=10, session_id="s",
                usage=dict(inputTokens=100, cachedInputTokens=80, outputTokens=10)))],
                receipts=[dict(unit="u", started_ms=10, ended_ms=20)], units={})
            result = sessions.codex_analysis(run, Path(directory))
            self.assertEqual(result["input_output_ratio"], 10, "P7 total input includes cached exactly once")
            self.assertEqual(result["attempts"][0]["session_kind"], "fresh_observed")

    def test_timings_preserve_failures_and_missing_commands(self):
        result = timings.summarise([dict(command="status", elapsed_ms=3, exit_code=0),
                                   dict(command="status", elapsed_ms=9, exit_code=1)], ["status", "add"])
        self.assertEqual(result.get("status", {}).get("failed"), 1,
                         "P9: failed measurements cannot count as successful latency")
        self.assertEqual(result["add"]["status"], "NOT_RUN")


if __name__ == "__main__":
    unittest.main()
