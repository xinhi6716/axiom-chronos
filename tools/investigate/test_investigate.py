import hashlib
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

    def release_store(self, root, reasons):
        rows = [dict(seq=seq, ts_ms=seq, kind="module_released", module="m", data=dict(reason=reason))
                for seq, reason in reasons]
        (root / "events.jsonl").write_text("\n".join(map(json.dumps, rows)), encoding="utf-8")

    def review_for(self, rows):
        return dict(reader=dict(name="fixture reader", family="fixture family", status="RUN"),
                    rows={str(seq): dict(reason_sha256=hashlib.sha256(reason.encode()).hexdigest(),
                                         immediate_refusal="fix_rounds", contributing_cause="red_tampered",
                                         reviewer_class=cls, reviewer_disposition=disposition,
                                         reviewer_note="note")
                          for seq, reason, cls, disposition in rows})

    def test_release_table_keeps_script_and_reader_columns_per_sequence(self):
        reason = "fix_rounds refusal after red_tampered in a prior attempt"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.release_store(root, [(941, reason)])
            review = self.review_for([(941, reason, "fix_rounds", "disagree")])
            classes = {"941": dict(historical_class="shared_tree", adjudicated_class="fix_rounds")}
            row = events.release_table(root, review, classes)["rows"][0]
            self.assertEqual(row.get("historical_class"), "shared_tree", "history comes from the frozen row")
            self.assertEqual(row.get("adjudicated_class"), "fix_rounds", "adjudication comes from the frozen row")
            self.assertEqual(row.get("scripted_class"), "red_gate", "the script's own class stays visible")
            self.assertEqual(row.get("reviewer_class"), "fix_rounds", "reader class is a separate column")
            self.assertEqual(row.get("reviewer_disposition"), "disagree", "disagreement is not tuned away")
            for column in ("immediate_refusal", "contributing_cause"):
                self.assertIn(column, row, "per-release table carries " + column)

    def test_release_review_must_cover_and_match_each_reason(self):
        reason = "red_tampered after valid RED"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.release_store(root, [(1, reason)])
            with self.assertRaisesRegex(ValueError, "no reader row", msg="a release without a reader row is refused"):
                events.release_table(root, dict(reader={}, rows={}))
            review = self.review_for([(1, "different reason", "red_gate", "agree")])
            with self.assertRaisesRegex(ValueError, "reason hash", msg="a reader row bound to another reason is refused"):
                events.release_table(root, review)

    def test_release_classes_must_cover_each_reason(self):
        reason = "red_tampered after valid RED"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.release_store(root, [(1, reason)])
            review = self.review_for([(1, reason, "red_gate", "agree")])
            with self.assertRaisesRegex(ValueError, "no frozen class row for release seq 1",
                                        msg="a release without frozen classes is refused"):
                events.release_table(root, review, {})

    def test_release_table_refuses_duplicate_sequences(self):
        reason = "red_tampered after valid RED"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.release_store(root, [(1, reason), (1, reason)])
            review = self.review_for([(1, reason, "red_gate", "agree")])
            classes = {"1": dict(historical_class="red_gate", adjudicated_class="red_gate")}
            with self.assertRaisesRegex(ValueError, "duplicate release seq 1",
                                        msg="a release sequence cannot contribute twice"):
                events.release_table(root, review, classes)

    def test_release_table_refuses_missing_event_stream(self):
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaises(FileNotFoundError, msg="a missing event stream cannot become an empty table"):
                events.release_table(Path(directory), dict(reader={}, rows={}), {})

    def test_release_table_refuses_absent_frozen_release(self):
        reason = "red_tampered after valid RED"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.release_store(root, [(1, reason)])
            review = self.review_for([(1, reason, "red_gate", "agree")])
            classes = {str(seq): dict(historical_class="red_gate", adjudicated_class="red_gate")
                       for seq in (1, 2)}
            with self.assertRaisesRegex(ValueError, "frozen class rows without releases: 2",
                                        msg="a truncated export cannot drop a frozen release"):
                events.release_table(root, review, classes)

    def test_release_summary_restates_dominant_share_from_reader_rows(self):
        reasons = [(1, "red_tampered a"), (2, "selfcheck_failed b"), (3, "fix_rounds c")]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.release_store(root, reasons)
            review = self.review_for([(1, reasons[0][1], "red_gate", "agree"),
                                      (2, reasons[1][1], "self_check", "agree"),
                                      (3, reasons[2][1], "scope_gate", "ambiguous")])
            adjudicated = ["red_gate", "ambiguous(red_gate|shared_tree)", "scope_gate"]
            classes = {str(seq): dict(historical_class=cls, adjudicated_class=cls)
                       for (seq, _), cls in zip(reasons, adjudicated)}
            table = events.release_table(root, review, classes)
            summary = table.get("review_summary", {})
            self.assertEqual(summary.get("scripted_dominant"), 2, "scripted dominant classes counted")
            self.assertEqual(summary.get("reader_dominant"), 2, "reader dominant classes counted")
            self.assertEqual(summary.get("both_agree_dominant"), 2, "rows both dominant and equal counted")
            self.assertEqual(summary.get("adjudicated_counts"), dict.fromkeys(adjudicated, 1),
                             "adjudicated counts retain the ambiguous class")
            self.assertEqual(summary.get("adjudicated_dominant"), 2, "dominant tally includes ambiguous rows")
            self.assertEqual(summary.get("single_class_dominant"), 1, "single-class tally excludes ambiguous rows")
            self.assertEqual(summary.get("disposition"), dict(agree=2, ambiguous=1), "dispositions counted")
            self.assertEqual(table["second_family_review"], "RUN", "the recorded reader replaces NOT_RUN")

    def test_failure_rows_name_the_matched_gate(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            rows = [dict(seq=1, ts_ms=15, kind="unit_state", unit="u1", module="m", data=dict(state="accept-failed")),
                    dict(seq=2, ts_ms=15, kind="unit_state", unit="u2", module="n", data=dict(state="accept-failed"))]
            (root / "events.jsonl").write_text("\n".join(map(json.dumps, rows)), encoding="utf-8")

            def call(module, failing):
                return dict(name="codex_run", input=dict(unit="u"), start_ms=10, end_ms=20, source="logs/a:1",
                            result_source="logs/a:2", text=json.dumps(dict(accept=dict(module=module,
                            exit_code=101, states={}, failing=failing))))
            result = events.failures(root, [call("m", ["test deps::m::violations ... FAILED"]),
                                            call("n", ["thread panicked: wrong returned value"])])
            self.assertEqual(result[0].get("matched_gate"), "deps::m::violations", "lint rows record the matched gate")
            self.assertIn("matched_gate", result[1], "non-gate rows keep the column")
            self.assertIsNone(result[1].get("matched_gate"), "non-gate rows keep an explicit null")

    def test_session_attribution_is_explicit_per_session(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)

            def line(session, text):
                return json.dumps(dict(type="user", session_id=session, message=dict(content=text)))
            rows = [line("fin", "wish w-1")] * 30 + [line("fin", "other")] * 70
            rows += [line("mention", "w-1")] + [line("mention", "x")] * 999
            rows += [line("other", "unrelated")] * 5
            (root / "a.jsonl").write_text("\n".join(rows), encoding="utf-8")
            result = sessions.attribute_sessions(root, "w-1")
            self.assertEqual({s: r["attribution"] for s, r in result.items()},
                             dict(fin="attributed", mention="mention_only", other="unrelated"),
                             "every session carries an explicit attribution class")
            self.assertEqual(result["fin"]["records_with_wish"], 30, "wish-bearing records are counted")
            self.assertEqual(result["mention"]["records"], 1000, "all session records are counted")

    def test_attributed_cost_is_reported_apart_from_all_supplied_logs(self):
        costs = sessions.cost_by_attribution(
            {("a", "1"): 2.0, ("a", "2"): 3.0, ("b", "1"): 5.0, ("c", "1"): 7.0},
            dict(a=dict(attribution="attributed"), b=dict(attribution="mention_only"), c=dict(attribution="unrelated")))
        self.assertEqual(costs, dict(attributed_usd=5.0, mention_only_usd=5.0, unrelated_usd=7.0, total_usd=17.0),
                         "fin-attributable known spend is separate from the multi-wish total")


if __name__ == "__main__":
    unittest.main()
