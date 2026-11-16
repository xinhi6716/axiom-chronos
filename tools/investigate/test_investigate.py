import json
from pathlib import Path
import tempfile
import unittest
from types import SimpleNamespace

import events
import sessions
import timings
import run as investigation_run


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

    def test_accept_fanout_retains_each_event_and_diagnostic(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            rows = [dict(seq=n, ts_ms=15, kind="unit_state", unit=unit, module="m", data=dict(state="accept-failed"))
                    for n, unit in enumerate(("u1", "u2"), 1)]
            (root / "events.jsonl").write_text("\n".join(map(json.dumps, rows)), encoding="utf-8")
            call = dict(name="codex_run", input=dict(unit="u1"), start_ms=10, end_ms=20, source="logs/a:1",
                        result_source="logs/a:2", text=json.dumps(dict(accept=dict(module="m", exit_code=101,
                        states=dict(u1="built"), failing=["test deps::m::violations ... FAILED"]))))
            result = events.failures(root, [call])
            self.assertEqual([r["class"] for r in result], ["scope_architecture"] * 2,
                             "one ACCEPT diagnostic must cover all same-module failed transitions")
            self.assertTrue(all(r["pre_review_lint_candidate"] for r in result))
            self.assertTrue(all(not r["capability_label_eligible"] for r in result))

    def test_message_fragments_merge_before_activity_classification(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            base = dict(type="assistant", session_id="s", timestamp="2026-01-01T00:00:00Z")
            rows = [{**base, "message": dict(id="m", content=[dict(type="tool_use", name="Bash", input=dict(command=command))])}
                    for command in ("sleep 30", "axiom orch unit add u")]
            (root / "a.jsonl").write_text("\n".join(map(json.dumps, rows)), encoding="utf-8")
            run = SimpleNamespace(messages={("s", "m"): dict(model="fixture", source="logs/a.jsonl:1",
                usage=dict(input_tokens=7, output_tokens=3), usage_known=True)})
            result = sessions.analyse(run, root)
            self.assertEqual(result["summary"]["messages"], 1, "stream fragments must not multiply usage")
            self.assertEqual(result["messages"][0]["activity"], "decision")
            self.assertEqual(result["messages"][0]["tokens"]["input"], 7)
            self.assertIsNone(result["summary"]["true_tokens_per_decision"])

    def test_timing_commands_follow_dispatch_inventory(self):
        calls = [dict(name="orch", input=dict(args=args), start_ms=10, end_ms=20,
                      text=json.dumps(dict(store="wish", exit_code=0)), source="logs/a:1", result_source="logs/a:2")
                 for args in (["accept", "module-id"], ["inbox", "drain"])]
        result = investigation_run.observed_timings(calls, "wish", ["accept", "inbox drain"])
        self.assertEqual([r["command"] for r in result], ["accept", "inbox drain"],
                         "target ids must not become command names; subcommands must keep their samples")


if __name__ == "__main__":
    unittest.main()
