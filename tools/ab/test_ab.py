"""Tests-first A/B contract matrix; production imports belong inside each test.

Only Python 3.12's standard library is used. Missing implementations deliberately
produce unittest FAILs, not discovery/import ERRORs. Fixture expectations are
hand-computed and must not be regenerated from the implementation under test.
"""

import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from contextlib import contextmanager
from datetime import datetime, timedelta, timezone
from uuid import uuid4


AB_DIR = Path(__file__).resolve().parent
FIXTURES = AB_DIR / "fixtures"
MODULES = (
    "wishes", "panels", "run", "modes", "shell", "mini", "overlays",
    "captures-final", "perf-final", "final",
)
BRANCHES = (
    "main", "r13/official", "r12/wishes", "r12/panels", "r12/run",
    "r12/modes", "r12/shell", "r12/mini", "r12/overlays",
)
MANIFEST_KEYS = {
    "version", "frozen_at", "repo_commit", "branches", "fin_store_sha256",
    "accept", "interpreter", "stop_rule", "tariff_sha256", "rules_sha256", "scoring_sha256",
}
IDLE_KEYS = {
    "wish_down", "hangs", "waiting_claude", "accept_queue", "builds",
    "barriers", "other",
}


@contextmanager
def temporary_directory(*, prefix):
    """Inherit the temp parent's ACL (Windows mode 0700 can block the sandbox)."""
    root = Path(tempfile.gettempdir()) / (prefix + uuid4().hex)
    root.mkdir()
    try:
        yield str(root)
    finally:
        def remove_readonly(function, path, error):
            # Git objects are read-only on Windows; cleanup must not mask FAILs.
            if not isinstance(error, PermissionError):
                raise error
            os.chmod(path, stat.S_IREAD | stat.S_IWRITE)
            function(path)

        shutil.rmtree(root, onexc=remove_readonly)


def event(seconds, kind, module="wishes", unit=None, **data):
    return {
        "ts_ms": int(seconds * 1000), "kind": kind, "module": module,
        "unit": unit, "data": data,
    }


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def write_jsonl(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        "".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8"
    )


def write_store(root, *, events=None, receipts=None, reports=None, units=None,
                interventions=None, budget=None):
    """Omitted optional files really are absent, rather than empty stand-ins."""
    root.mkdir(parents=True, exist_ok=True)
    if events is not None:
        ordered = sorted(events, key=lambda row: row["ts_ms"])
        write_jsonl(root / "events.jsonl", [
            dict(row, seq=index) for index, row in enumerate(ordered, 1)
        ])
    if receipts is not None:
        write_jsonl(root / "receipts" / "runs.jsonl", receipts)
    for name, report in (reports or {}).items():
        write_json(root / "reports" / name, report)
    if units is not None:
        (root / "units.tsv").write_text(
            "id\ttrack\tstate\n" + "".join(
                f"{unit}\tdefault\t{state}\n" for unit, state in units.items()
            ), encoding="utf-8",
        )
    if interventions is not None:
        write_jsonl(root / "interventions.jsonl", interventions)
    if budget is not None:
        write_json(root / "research" / "program" / "budget.json", budget)
    return root


def assistant_message(message_id, *, session="session-a",
                      model="claude-sonnet-5-5", **usage):
    return {
        "type": "assistant", "session_id": session,
        "message": {"id": message_id, "model": model, "usage": usage},
    }


def file_sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def runtime_pin():
    return {"version": platform.python_version(),
            "sha256": {sys.platform: file_sha256(Path(sys.executable))}}


def tree_sha256(root):
    """Independent, literal implementation of the manifest's wire format."""
    digest = hashlib.sha256()
    files = sorted(
        (p for p in root.rglob("*") if p.is_file()),
        key=lambda p: p.relative_to(root).as_posix(),
    )
    for path in files:
        relative = path.relative_to(root).as_posix()
        digest.update(f"{relative}\0{file_sha256(path)}\n".encode("utf-8"))
    return digest.hexdigest()


def snapshot(root):
    """Include directories so a failed freeze cannot leave an empty output."""
    if not root.exists():
        return None
    return {
        path.relative_to(root).as_posix(): (
            path.read_bytes() if path.is_file() else None
        )
        for path in root.rglob("*")
        if ".git" not in path.relative_to(root).parts
    }


class ABContractMatrix(unittest.TestCase):
    def read_json(self, path):
        self.assertTrue(path.is_file(), f"Required contract file is missing: {path.name}")
        return json.loads(path.read_text(encoding="utf-8"))

    def assert_metrics_equal(self, actual, expected, location="score"):
        if isinstance(expected, dict):
            self.assertIsInstance(actual, dict, location)
            self.assertEqual(set(actual), set(expected), location)
            for key, value in expected.items():
                self.assert_metrics_equal(actual[key], value, f"{location}.{key}")
        elif isinstance(expected, list):
            self.assertIsInstance(actual, list, location)
            self.assertEqual(len(actual), len(expected), location)
            for index, value in enumerate(expected):
                self.assert_metrics_equal(actual[index], value, f"{location}[{index}]")
        elif isinstance(expected, float):
            self.assertIsInstance(actual, (int, float), location)
            self.assertNotIsInstance(actual, bool, location)
            self.assertTrue(math.isfinite(actual), location)
            self.assertAlmostEqual(actual, expected, places=9, msg=location)
        else:
            self.assertEqual(type(actual), type(expected), location)
            self.assertEqual(actual, expected, location)

    def command(self, argv):
        env = os.environ.copy()
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        return subprocess.run(
            [str(arg) for arg in argv], cwd=AB_DIR.parent.parent,
            env=env, capture_output=True, text=True, encoding="utf-8",
            errors="replace", timeout=60, check=False,
        )

    def git(self, repo, *args):
        result = self.command(["git", "-C", repo, *args])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout.strip()

    def freeze_case(self, root):
        repo = root / "repo"
        repo.mkdir(parents=True)
        package = repo / "tools" / "ab"
        package.mkdir(parents=True)
        shutil.copyfile(FIXTURES / "tariff.json", package / "tariff.json")
        (package / "rules.md").write_text(
            '```json\n{"stop_rule":{"signed_by_owner":true,"arms":["A","B"],'
            '"progress_event_kinds":["unit_state","module_verified","module_released"],'
            '"no_progress_s":7200,"no_module_progress_s":21600}}\n```\n', encoding="utf-8")
        (package / "scoring.md").write_text("Synthetic scoring for hashing.\n", encoding="utf-8")
        self.git(repo, "init", "--quiet", "--initial-branch=main")
        self.git(repo, "add", "tools/ab")
        self.git(
            repo, "-c", "user.name=AB Matrix", "-c", "user.email=ab@example.invalid",
            "-c", "commit.gpgsign=false", "-c", "core.hooksPath=.git/no-hooks",
            "commit", "--quiet", "-m", "Synthetic freeze input",
        )
        for branch in BRANCHES[1:]:
            self.git(repo, "branch", branch)
        accept = {
            module: f"python -m acceptance --module {module} --format json"
            for module in MODULES
        }
        contracts = root / "contracts.md"
        contracts.write_text("\n".join(
            f"## {module}\nACCEPT     checks/{module}.md `{command}` trailing `not-the-command`\n"
            for module, command in accept.items()
        ), encoding="utf-8")
        source = root / "fin-input"
        logs = root / "logs-input"
        shutil.copytree(FIXTURES / "store", source)
        shutil.copytree(FIXTURES / "logs", logs)
        return {
            "repo": repo, "source": source, "logs": logs,
            "out": root / "freeze-output", "contracts": contracts,
            "tariff": package / "tariff.json", "accept": accept,
            "manifest": package / "manifest.json",
        }

    def freeze_command(self, implementation, case, *, force=False, default_tariff=False):
        argv = [
            sys.executable, "-B", Path(implementation.__file__),
            "--repo", case["repo"], "--fin-store", case["source"],
            "--out", case["out"], "--contracts", case["contracts"],
            "--fin-logs", case["logs"],
        ]
        if not default_tariff:
            argv.extend(["--tariff", case["tariff"]])
        if force:
            argv.append("--force")
        return self.command(argv)

    def assert_portable_manifest(self, manifest, text, case=None):
        self.assertEqual(set(manifest), MANIFEST_KEYS)
        self.assertEqual(manifest["version"], 1)
        self.assertEqual(set(manifest["branches"]), set(BRANCHES))
        self.assertEqual(set(manifest["accept"]), set(MODULES))
        self.assertNotRegex(text, r"(?i)\b[a-z]:")
        self.assertNotIn("\\", text)
        for name in ("fin_store", "tariff", "rules", "scoring"):
            self.assertRegex(manifest[f"{name}_sha256"], r"\A[0-9a-f]{64}\Z")
        for value in [manifest["repo_commit"], *manifest["branches"].values()]:
            self.assertRegex(value, r"\A(?:[0-9a-f]{40}|[0-9a-f]{64})\Z")
        for command in manifest["accept"].values():
            self.assertIsInstance(command, str)
            self.assertTrue(command.strip())
        frozen = datetime.fromisoformat(manifest["frozen_at"].replace("Z", "+00:00"))
        self.assertIsNotNone(frozen.tzinfo)
        self.assertEqual(frozen.utcoffset(), timedelta(0))
        if case:
            for name in ("repo", "source", "logs", "out", "contracts", "tariff"):
                self.assertNotIn(str(case[name]), text)
                self.assertNotIn(case[name].as_posix(), text)
            self.assertNotIn(case["out"].name, text)

    def test_score_matches_hand_computed_fixture(self):
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T1: score.load_run(store_dir, logs_dir=None) and score(run, tariff) are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        expected = self.read_json(FIXTURES / "expected.json")
        actual = score(load_run(FIXTURES / "store", FIXTURES / "logs"), tariff)
        self.assert_metrics_equal(actual, expected)
        cli = self.command([
            sys.executable, "-B", AB_DIR / "score.py", FIXTURES / "store",
            "--logs", FIXTURES / "logs", "--tariff", FIXTURES / "tariff.json", "--json",
        ])
        self.assertEqual(cli.returncode, 0, cli.stderr)
        self.assert_metrics_equal(json.loads(cli.stdout), expected)

        # Finishing requires every claimed module AND every TSV unit to finish.
        with temporary_directory(prefix="ab-t1-") as tmp:
            source = Path(tmp) / "store"
            shutil.copytree(FIXTURES / "store", source)
            units = source / "units.tsv"
            units.write_text(units.read_text(encoding="utf-8").replace(
                "p1\tdefault\tverified", "p1\tdefault\tbuilt"
            ), encoding="utf-8")
            self.assertFalse(score(load_run(source), tariff)["finished"])

            # Verified units alone cannot finish an unverified claimed module.
            shutil.copyfile(FIXTURES / "store" / "units.tsv", units)
            events_path = source / "events.jsonl"
            events = [json.loads(line) for line in events_path.read_text(encoding="utf-8").splitlines()]
            write_jsonl(events_path, [row for row in events if not (
                row["kind"] == "module_verified" and row["module"] == "panels"
            )])
            self.assertFalse(score(load_run(source), tariff)["finished"])

    def test_unknown_model_fails_loudly(self):
        try:
            from score import UnknownModel, load_run, score
        except ImportError as exc:
            self.fail(f"T2: score.UnknownModel, load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        for source, model in (
            ("log", "claude-absent-from-tariff"),
            ("log", "other-provider-absent-from-tariff"),
            ("report", "gpt-absent-from-tariff"),
        ):
            with self.subTest(source=source, model=model), temporary_directory(prefix="ab-t2-") as tmp:
                root = Path(tmp)
                store = write_store(root / "store", events=[
                    event(0, "module_claimed"), event(1, "module_verified"),
                ])
                logs = root / "logs"
                logs.mkdir()
                if source == "log":
                    write_jsonl(logs / "stream.jsonl", [assistant_message(
                        "unknown", model=model, input_tokens=100, output_tokens=10,
                    )])
                else:
                    write_store(store, receipts=[{
                        "unit": "u", "attempt": 1, "started_ms": 0,
                        "ended_ms": 1000, "status": "completed",
                    }], reports={"unknown.json": {
                        "model": model, "run_started_ms": 0,
                        "usage": {"inputTokens": 100, "cachedInputTokens": 0, "outputTokens": 10},
                    }})
                with self.assertRaises(UnknownModel):
                    score(load_run(store, logs), tariff)
                cli = self.command([
                    sys.executable, "-B", AB_DIR / "score.py", store,
                    "--logs", logs, "--tariff", FIXTURES / "tariff.json", "--json",
                ])
                self.assertEqual(cli.returncode, 2, cli.stdout + cli.stderr)
                self.assertIn(model, cli.stderr)

    def test_duplicate_message_ids_counted_once(self):
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T3: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t3-") as tmp:
            root = Path(tmp)
            store = write_store(root / "store", events=[
                event(0, "module_claimed"), event(1, "module_verified"),
            ])
            logs = root / "logs"
            versions = []
            for uncached, read, five, hour, output in (
                (1_000_000, 200_000, 30_000, 20_000, 1000),
                (800_000, 150_000, 25_000, 15_000, 2000),
                (900_000, 180_000, 20_000, 18_000, 3000),
            ):
                versions.append(assistant_message(
                    "same-id", input_tokens=uncached, cache_read_input_tokens=read,
                    cache_creation_input_tokens=five + hour, output_tokens=output,
                    cache_creation={
                        "ephemeral_5m_input_tokens": five,
                        "ephemeral_1h_input_tokens": hour,
                    },
                ))
            write_jsonl(logs / "a.jsonl", versions[:2])
            write_jsonl(logs / "b.jsonl", versions[2:])
            result = score(load_run(store, logs), tariff)
            self.assert_metrics_equal(result["claude_usd_by_model"], {"claude-sonnet-5-5": 3.3375})
            self.assertAlmostEqual(result["priced_cost_usd"], 3.3375, places=9)
            write_jsonl(logs / "c.jsonl", [
                assistant_message("same-id", session="session-b", input_tokens=1000, output_tokens=100),
                assistant_message(
                    "fallback", input_tokens=20_000, cache_read_input_tokens=10_000,
                    cache_creation_input_tokens=10_000, output_tokens=1000,
                ),
                assistant_message("synthetic", model="<synthetic>", input_tokens=999_999),
                assistant_message("pool", model="gemini-4-hydrogen", input_tokens=999_999, output_tokens=999),
            ])
            result = score(load_run(store, logs), tariff)
            self.assert_metrics_equal(result["claude_usd_by_model"], {"claude-sonnet-5-5": 3.4575})
            self.assertAlmostEqual(result["priced_cost_usd"], 3.4575, places=9)
            self.assertEqual(result["codex_tokens"], {"cached": 0, "uncached": 0, "output": 0})
            self.assertEqual(result["unknown_usage"], [])

    def test_missing_usage_listed_not_zeroed(self):
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T4: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        variants = (
            ("null-report", True, False, False, 1),
            ("missing-report", False, True, False, 1),
            ("unpriced-budget", False, False, True, 1),
            ("combined", True, True, True, 3),
        )
        for name, null_report, missing_report, unpriced_budget, count in variants:
            with self.subTest(case=name), temporary_directory(prefix="ab-t4-") as tmp:
                receipts = [{"unit": "known", "attempt": 1, "started_ms": 2000, "ended_ms": 3000, "status": "completed"}]
                reports = {
                    "known.json": {
                        "model": "gpt-6.1-terra", "run_started_ms": 2000,
                        "usage": {"inputTokens": 1_000_000, "cachedInputTokens": 200_000, "outputTokens": 100_000},
                    },
                    "ignored.changed.json": {
                        "model": "not-in-tariff", "run_started_ms": 2000,
                        "usage": {"inputTokens": 9_000_000, "cachedInputTokens": 0, "outputTokens": 1},
                    },
                }
                if null_report:
                    receipts.append({"unit": "null", "attempt": 1, "started_ms": 0, "ended_ms": 1000, "status": "completed"})
                    reports["null.json"] = {"model": "gpt-6.1-terra", "run_started_ms": 0, "usage": None}
                if missing_report:
                    receipts.append({"unit": "missing", "attempt": 1, "started_ms": 1000, "ended_ms": 2000, "status": "completed"})
                budget = {"spent": {"paid": {"usd": 0.25}}}
                if unpriced_budget:
                    budget["spent"]["unpriced"] = {"unpriced_tokens": 123}
                store = write_store(Path(tmp) / "store", receipts=receipts, reports=reports, budget=budget)
                result = score(load_run(store), tariff)
                self.assertEqual(len(result["unknown_usage"]), count)
                for entry in result["unknown_usage"]:
                    self.assertTrue({"source", "reason"} <= set(entry))
                    self.assertTrue(set(entry) <= {"source", "model", "reason"})
                    for key in ("source", "reason"):
                        self.assertIsInstance(entry[key], str)
                        self.assertTrue(entry[key].strip())
                    self.assertNotRegex(entry["source"], r"(?i)\A(?:[a-z]:|[/\\])")
                self.assertEqual(result["codex_tokens"], {"cached": 200_000, "uncached": 800_000, "output": 100_000})
                self.assertEqual(result["claude_usd_by_model"], {})
                self.assertAlmostEqual(result["priced_cost_usd"], 2.75, places=9)
                self.assertEqual(result["wall_clock_s"], 3.0 if null_report else (2.0 if missing_report else 1.0))
                self.assertFalse(result["finished"])
                self.assertEqual(result["ready_to_start_p95_s"], 0.0)

    def test_manual_resume_rules(self):
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T5: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        for by, already_verified, expected in (
            (None, False, 1), ("operator", False, 1),
            ("supervisor", False, 0), (None, True, 0),
        ):
            with self.subTest(by=by, verified=already_verified), temporary_directory(prefix="ab-t5-") as tmp:
                events = [event(0, "module_claimed", depends=[], by="supervisor")]
                if already_verified:
                    events.append(event(5, "module_verified"))
                events.append(event(10, "module_claimed", **({} if by is None else {"by": by})))
                events.append(event(20, "heartbeat"))
                store = write_store(Path(tmp) / "store", events=events)
                result = score(load_run(store), tariff)
                self.assertEqual(result["manual_resumes"], expected)
                self.assertEqual(result["intervention_minutes"], 2.0 * expected)
        with temporary_directory(prefix="ab-t5-journal-") as tmp:
            store = write_store(Path(tmp) / "store", events=[
                event(0, "module_claimed"), event(10, "module_claimed"),
                event(20, "module_claimed", by="supervisor"),
                event(30, "module_claimed", module="panels"),
            ], interventions=[
                {"ts_ms": 1000, "kind": "resume"},
                {"ts_ms": 2000, "kind": "human-message", "minutes": 3.5},
                {"ts_ms": 3000, "kind": "host-restart"},
                {"ts_ms": 4000, "kind": "manual-restart", "minutes": 0.25},
                {"ts_ms": 5000, "kind": "resume", "minutes": 0},
            ])
            result = score(load_run(store), tariff)
            self.assertEqual(result["manual_resumes"], 3)
            self.assertEqual(result["intervention_minutes"], 9.75)

    def test_idle_split_priority_and_sum(self):
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T6: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t6-") as tmp:
            events = [
                event(-300, "heartbeat"), event(0, "module_claimed"),
                event(0, "unit_state", unit="u", previous="running", state="built"),
                event(0, "activity_start", activity="long", actor="claude", phase="review"),
                event(0, "build_start"),
                event(2000, "activity_finish", activity="long", outcome="ok"),
                event(2000, "activity_start", activity="short", actor="claude", phase="review"),
                event(2000, "module_released"),
                event(2020, "activity_finish", activity="short", outcome="ok"),
                event(2040, "unit_state", unit="u", previous="built", state="accept-failed"),
                event(2060, "build_finish"),
                event(2080, "module_claimed", by="supervisor"),
                event(2100, "unit_state", unit="u", previous="accept-failed", state="built"),
                event(2100, "module_verified"), event(2400, "heartbeat"),
            ]
            events += [event(second, "heartbeat") for second in range(60, 1801, 60)]
            events += [event(second, "heartbeat") for second in (1980, 2040, 2100)]
            store = write_store(Path(tmp) / "priority", events=events, units={"u": "verified"}, receipts=[{
                "unit": "u", "attempt": 1, "started_ms": 0,
                "ended_ms": 1_800_000, "status": "completed",
            }])
            result = score(load_run(store), tariff)
            expected = {
                "wish_down": 180.0, "hangs": 20.0, "waiting_claude": 20.0,
                "accept_queue": 20.0, "builds": 20.0, "barriers": 20.0, "other": 20.0,
            }
            self.assert_metrics_equal(result["idle_split"], expected)
            self.assertEqual(set(result["idle_split"]), IDLE_KEYS)
            self.assertAlmostEqual(sum(result["idle_split"].values()), 300.0)
            self.assertEqual(result["wall_clock_s"], 2100.0)
            self.assertTrue(result["finished"])
            self.assertAlmostEqual(result["codex_busy_share"], 6 / 7)
            self.assertAlmostEqual(result["slot_idle_while_eligible_share"], 1 / 7)
            self.assertAlmostEqual(result["codex_mean_concurrency"], 6 / 7)
            self.assertEqual(result["accept_runs"], 2)
            self.assertEqual(result["accept_queue_wait_p95_s"], 2040.0)

            # Open activities hang only AFTER 1800 s; heartbeats prevent wish_down.
            open_events = [
                event(0, "module_claimed"),
                event(0, "activity_start", activity="open", actor="claude", phase="brief"),
                event(1860, "unit_state", unit="u", previous="new", state="running"),
            ] + [event(second, "heartbeat") for second in range(60, 1861, 60)]
            source = write_store(Path(tmp) / "open-activity", events=open_events, units={"u": "running"})
            result = score(load_run(source), tariff)
            self.assertFalse(result["finished"])
            self.assertEqual(result["idle_split"]["waiting_claude"], 1800.0)
            self.assertEqual(result["idle_split"]["hangs"], 60.0)
            self.assertEqual(sum(result["idle_split"].values()), 1860.0)

            # Missing ended_ms uses end; clip busy to [claim, end], not full wall.
            source = write_store(Path(tmp) / "open-receipt", events=[
                event(10, "module_claimed"),
                event(30, "unit_state", unit="u", previous="new", state="running"),
                event(1000, "heartbeat"),
            ], receipts=[{"unit": "u", "attempt": 1, "started_ms": 0, "status": "running"}])
            result = score(load_run(source), tariff)
            self.assertEqual(result["wall_clock_s"], 30.0)
            self.assertEqual(result["codex_busy_share"], 1.0)
            self.assertEqual(result["codex_mean_concurrency"], 1.0)
            self.assertEqual(sum(result["idle_split"].values()), 0.0)
            self.assertEqual(result["ready_to_start_p95_s"], 0.0)

            # Exactly 120 s is not a >120 s outage, and empty windows give 0/0 shares.
            for finish in (0, 120):
                source = write_store(Path(tmp) / f"window-{finish}", events=[
                    event(0, "module_claimed"), event(finish, "module_verified"),
                ], units={"u": "verified"})
                result = score(load_run(source), tariff)
                self.assertEqual(result["codex_busy_share"], 0.0)
                self.assertEqual(result["slot_idle_while_eligible_share"], 0.0 if finish == 0 else 1.0)
                self.assertEqual(result["idle_split"]["wish_down"], 0.0)
                self.assertEqual(sum(result["idle_split"].values()), float(finish))
                self.assertEqual(result["accept_queue_wait_p95_s"], 0.0)

            # With 21 samples, nearest-rank p95 is rank 20, not the maximum
            # or an interpolated percentile. Both metrics have [1..20, 100].
            waits = [*range(1, 21), 100]
            percentile_events = [
                event(0, "module_claimed"),
                event(0, "unit_state", unit="u", previous="new", state="running"),
                event(0, "activity_start", activity="brief", actor="claude", phase="brief"),
                event(0, "activity_finish", activity="brief", outcome="ok"),
            ]
            cursor = 200
            for wait in waits:
                percentile_events.extend([
                    event(cursor, "unit_state", unit="u", previous="running", state="built"),
                    event(cursor + wait, "unit_state", unit="u", previous="built", state="accept-failed"),
                ])
                cursor += wait + 1
            source = write_store(Path(tmp) / "nearest-rank", events=percentile_events, receipts=[
                {"unit": "u", "attempt": index, "started_ms": wait * 1000,
                 "ended_ms": wait * 1000 + 100, "status": "completed"}
                for index, wait in enumerate(waits, 1)
            ])
            result = score(load_run(source), tariff)
            self.assertEqual(result["accept_runs"], 21)
            self.assertEqual(result["accept_queue_wait_p95_s"], 20.0)
            self.assertEqual(result["ready_to_start_p95_s"], 20.0)

    def test_freeze_writes_manifest_without_local_paths(self):
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T7: freeze.py with the contract CLI signature is required: {exc}")

        with temporary_directory(prefix="ab-t7-") as tmp:
            case = self.freeze_case(Path(tmp))
            stale = case["out"] / "fin-store" / "stale.txt"
            stale.parent.mkdir(parents=True)
            stale.write_text("Must be replaced", encoding="utf-8")
            before = datetime.now(timezone.utc) - timedelta(seconds=1)
            result = self.freeze_command(freeze, case)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            manifest = self.read_json(case["manifest"])
            text = case["manifest"].read_text(encoding="utf-8")
            self.assert_portable_manifest(manifest, text, case)
            frozen = datetime.fromisoformat(manifest["frozen_at"].replace("Z", "+00:00"))
            self.assertGreaterEqual(frozen, before)
            self.assertLessEqual(frozen, datetime.now(timezone.utc) + timedelta(seconds=1))
            self.assertEqual(manifest["repo_commit"], self.git(case["repo"], "rev-parse", "HEAD"))
            self.assertEqual(manifest["branches"], {
                branch: self.git(case["repo"], "rev-parse", branch) for branch in BRANCHES
            })
            self.assertEqual(manifest["accept"], case["accept"])
            copied = case["out"] / "fin-store"
            self.assertFalse(stale.exists())
            self.assertEqual(snapshot(copied), snapshot(case["source"]))
            self.assertEqual(manifest["fin_store_sha256"], tree_sha256(copied))
            for name, suffix in (("tariff", ".json"), ("rules", ".md"), ("scoring", ".md")):
                self.assertEqual(manifest[f"{name}_sha256"], file_sha256(case["manifest"].parent / (name + suffix)))

    def test_freeze_refuses_rewrite_and_missing_inputs(self):
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T8: freeze.py with the contract CLI signature is required: {exc}")

        with temporary_directory(prefix="ab-t8-") as tmp:
            root = Path(tmp)
            case = self.freeze_case(root / "rewrite")
            result = self.freeze_command(freeze, case)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            original_manifest = case["manifest"].read_bytes()
            (case["source"] / ".provenance").write_text("Changed after freeze\n", encoding="utf-8")
            before = snapshot(root / "rewrite")
            result = self.freeze_command(freeze, case)
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(case["manifest"].read_bytes(), original_manifest)
            self.assertEqual(snapshot(root / "rewrite"), before)
            result = self.freeze_command(freeze, case, force=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(self.read_json(case["manifest"])["fin_store_sha256"], tree_sha256(case["source"]))
            self.assertEqual(snapshot(case["out"] / "fin-store"), snapshot(case["source"]))

            for fault in ("branch", "accept", "unknown-report", "unknown-log", "null-usage", "missing-report", "unpriced-budget"):
                with self.subTest(fault=fault):
                    case_root = root / fault
                    case = self.freeze_case(case_root)
                    if fault == "branch":
                        self.git(case["repo"], "branch", "-D", "r12/mini")
                    elif fault == "accept":
                        lines = case["contracts"].read_text(encoding="utf-8").splitlines()
                        case["contracts"].write_text("\n".join(
                            line for line in lines if not line.startswith("ACCEPT     checks/final.md ")
                        ) + "\n", encoding="utf-8")
                    elif fault in ("unknown-report", "null-usage"):
                        report_path = case["source"] / "reports" / "w1.json"
                        report = self.read_json(report_path)
                        if fault == "unknown-report":
                            report["model"] = "not-covered-by-tariff"
                        else:
                            report["usage"] = None
                        write_json(report_path, report)
                    elif fault == "unknown-log":
                        write_jsonl(case["logs"] / "unknown.jsonl", [assistant_message(
                            "unknown", model="claude-not-covered-by-tariff", input_tokens=1,
                        )])
                    elif fault == "missing-report":
                        (case["source"] / "reports" / "w1.json").unlink()
                    else:
                        write_json(case["source"] / "research" / "program" / "budget.json", {
                            "spent": {"pending": {"unpriced_tokens": 1}},
                        })
                    # A failed attempt must neither create output nor alter inputs.
                    before = snapshot(case_root)
                    result = self.freeze_command(freeze, case)
                    self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertFalse(case["manifest"].exists())
                    self.assertFalse(case["out"].exists())
                    self.assertEqual(snapshot(case_root), before)

    def test_committed_manifest_binds_committed_files(self):
        """T9 binds the repository manifest to file bytes, not computed stand-ins."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T9: freeze.py must exist before the real-data manifest can be verified: {exc}")

        self.assertEqual(Path(freeze.__file__).resolve(), AB_DIR / "freeze.py")
        manifest_path = AB_DIR / "manifest.json"
        manifest = self.read_json(manifest_path)
        self.assertIsInstance(manifest, dict, "T9: manifest must be a JSON object")
        self.assertEqual(set(manifest), MANIFEST_KEYS)
        for field in ("accept", "branches"):
            self.assertIsInstance(manifest[field], dict, f"T9: {field} must be a JSON object")
        for field in ("fin_store_sha256", "tariff_sha256", "rules_sha256", "scoring_sha256"):
            self.assertIsInstance(manifest[field], str, f"T9: {field} must be a hex string")
        self.assert_portable_manifest(manifest, manifest_path.read_text(encoding="utf-8"))
        for name, suffix in (("tariff", ".json"), ("rules", ".md"), ("scoring", ".md")):
            path = AB_DIR / (name + suffix)
            with self.subTest(bound_file=path.name):
                self.assertTrue(path.is_file(), f"T9: missing bound file: {path.name}")
                self.assertEqual(
                    manifest[f"{name}_sha256"], file_sha256(path),
                    f"T9: manifest must bind the exact bytes of tools/ab/{path.name}",
                )

    def test_tariff_covers_required_models(self):
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T10: score.load_run and score must exist alongside the production tariff: {exc}")

        self.assertTrue(callable(load_run) and callable(score))
        tariff = self.read_json(AB_DIR / "tariff.json")
        self.assertEqual(tariff["version"], 1)
        self.assertEqual(tariff["currency"], "USD")
        # T10 names these models. CONTEXT's PRICES block was not supplied;
        # do not invent production rates from the synthetic fixture tariff.
        claude = (
            "claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5",
            "claude-fable-5-2",
        )
        codex = (
            "gpt-6.1-terra", "gpt-6.1-sol", "gpt-6-astra", "gpt-6-sol",
            "gpt-6-luna",
        )
        gemini = ("gemini-4-hydrogen", "gemini-4-hydrogen-xhigh", "gemini-4-argon", "gemini-4-argon-high", "gemini-3.8-flash")
        for model in (*claude, *codex, *gemini):
            with self.subTest(model=model):
                self.assertIn(model, tariff["models"])
                entry = tariff["models"][model]
                fields = ["input_uncached", "input_cached", "output"]
                if model in claude:
                    fields += ["cache_write_5m", "cache_write_1h"]
                for field in fields:
                    self.assertIn(field, entry)
                    self.assertIsInstance(entry[field], (int, float))
                    self.assertNotIsInstance(entry[field], bool)
                    self.assertTrue(math.isfinite(entry[field]))
                    self.assertGreaterEqual(entry[field], 0.0)
                if model in gemini:
                    self.assertIs(entry.get("pooled"), True)
                    for field in fields:
                        self.assertEqual(entry[field], 0.0)

    def test_freeze_branch_shas_distinct_per_branch(self):
        """T11: different refs must not all be recorded as HEAD."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T11: freeze.py with the contract CLI is required: {exc}")

        with temporary_directory(prefix="ab-t11-") as tmp:
            case = self.freeze_case(Path(tmp))
            repo = case["repo"]
            parent = self.git(repo, "rev-parse", "HEAD")
            tree = self.git(repo, "rev-parse", "HEAD^{tree}")
            expected = {}
            for branch in BRANCHES:
                # Different messages create nine real commits, without relying
                # on timestamps, checkout order, or the production ref resolver.
                sha = self.git(
                    repo, "-c", "user.name=AB Matrix",
                    "-c", "user.email=ab@example.invalid",
                    "-c", "commit.gpgsign=false", "commit-tree", tree,
                    "-p", parent, "-m", f"Distinct fixture commit for {branch}",
                )
                self.git(repo, "update-ref", f"refs/heads/{branch}", sha)
                expected[branch] = self.git(
                    repo, "rev-parse", f"refs/heads/{branch}"
                )
            self.assertEqual(len(set(expected.values())), 9)
            result = self.freeze_command(freeze, case)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            manifest = self.read_json(case["manifest"])
            self.assertEqual(set(manifest["branches"]), set(BRANCHES))
            for branch, sha in expected.items():
                with self.subTest(branch=branch):
                    self.assertEqual(manifest["branches"][branch], sha)
            self.assertEqual(manifest["repo_commit"], expected["main"])
            self.assert_portable_manifest(
                manifest, case["manifest"].read_text(encoding="utf-8"), case
            )

    def test_tariff_full_price_table_exact(self):
        """T12: a fixed oracle, never derived from the tariff under test."""
        # The repository's src/usage/price.rs supplies the available PRICES
        # table. Pin its base rates here; do not import its pricing machinery
        # or copy expectations from tools/ab/tariff.json at test runtime.
        # Claude columns: input, cached read, output, 5m write, 1h write.
        claude = {
            "claude-fable-5-2": (8.0, 0.20, 40.0, 10.0, 16.0),
            "claude-fable-5-1": (10.0, 0.25, 50.0, 12.5, 20.0),
            "claude-mythos-5-1": (10.0, 0.25, 50.0, 12.5, 20.0),
            "claude-fable-5": (10.0, 1.0, 50.0, 12.5, 20.0),
            "claude-mythos-5": (10.0, 1.0, 50.0, 12.5, 20.0),
            "claude-opus-5-5": (4.0, 0.20, 20.0, 5.0, 8.0),
            "claude-opus-5": (5.0, 0.50, 25.0, 6.25, 10.0),
            "claude-opus-4-8": (5.0, 0.50, 25.0, 6.25, 10.0),
            "claude-opus-4-7": (5.0, 0.50, 25.0, 6.25, 10.0),
            "claude-opus-4-6": (5.0, 0.50, 25.0, 6.25, 10.0),
            "claude-opus-4-5": (5.0, 0.50, 25.0, 6.25, 10.0),
            "claude-opus-4-1": (15.0, 1.50, 75.0, 18.75, 30.0),
            "claude-opus-4": (15.0, 1.50, 75.0, 18.75, 30.0),
            "claude-sonnet-5-5": (2.0, 0.10, 10.0, 2.50, 4.0),
            "claude-sonnet-5": (2.0, 0.20, 10.0, 2.50, 4.0),
            "claude-sonnet-4-6": (3.0, 0.30, 15.0, 3.75, 6.0),
            "claude-sonnet-4-5": (3.0, 0.30, 15.0, 3.75, 6.0),
            "claude-sonnet-4": (3.0, 0.30, 15.0, 3.75, 6.0),
            "claude-haiku-5-5": (0.10, 0.01, 0.50, 0.125, 0.20),
            "claude-haiku-4-5": (1.0, 0.10, 5.0, 1.25, 2.0),
        }
        # Codex columns: input (uncached), cached input, output.
        codex = {
            "gpt-6-astra": (10.0, 1.0, 50.0),
            "gpt-6.2-sol": (2.0, 0.1, 10.0),
            "gpt-6.2-astra": (8.0, 0.4, 40.0),
            "gpt-6.1-sol": (2.0, 0.1, 10.0),
            "gpt-6.1-terra": (1.0, 0.05, 5.0),
            "gpt-6-luna": (0.1, 0.01, 0.5),
            "gpt-6-sol": (2.0, 0.2, 10.0),
            "gpt-5.6-sol": (4.0, 0.4, 20.0),
            "gpt-5.6-terra": (2.0, 0.2, 12.0),
            "gpt-5.6-luna": (0.2, 0.02, 1.2),
            "gpt-5.4-mini": (0.75, 0.075, 4.5),
            "gpt-5.4-nano": (0.2, 0.02, 1.25),
            "gpt-5.2": (1.75, 0.175, 14.0),
            "gpt-5.1": (1.25, 0.125, 10.0),
            "gpt-5": (1.25, 0.125, 10.0),
            "gpt-5-mini": (0.25, 0.025, 2.0),
            "gpt-5-nano": (0.05, 0.005, 0.4),
            "gpt-4.1": (2.0, 0.5, 8.0),
            "gpt-4.1-mini": (0.4, 0.1, 1.6),
            "gpt-4o": (2.5, 1.25, 10.0),
            "gpt-4o-mini": (0.15, 0.075, 0.6),
            "o3": (2.0, 0.5, 8.0),
        }
        fields = ("input_uncached", "input_cached", "output")
        expected = {
            model: dict(zip(
                (*fields, "cache_write_5m", "cache_write_1h"), rates,
                strict=True,
            )) for model, rates in claude.items()
        }
        expected.update({
            model: dict(zip(fields, rates, strict=True))
            for model, rates in codex.items()
        })
        for model in ("gpt-6.2-sol", "gpt-6.2-astra"):
            expected[model].update(
                sources=["docs.litellm.ai/blog/gpt-6-2-astra-sol", "aipricing.guru", "aicatchup.com"],
                source_date="2026-11-20",
            )
        for model in (
            "gemini-4-hydrogen", "gemini-4-hydrogen-xhigh", "gemini-4-argon",
            "gemini-4-argon-high", "gemini-3.8-flash",
        ):
            expected[model] = dict.fromkeys(fields, 0.0) | {"pooled": True}
        for model in ("gemini-4-neon-high", "gemini-4-neon-xhigh"):
            expected[model] = dict(zip(fields, (3.0, 0.15, 15.0), strict=True)) | {
                "provisional": True,
                "sources": ["aiweekly.co", "aimlapi.com", "ai-tldr.dev"],
                "source_date": "2026-11-21",
            }

        tariff = self.read_json(AB_DIR / "tariff.json")
        self.assertEqual(tariff["version"], 1)
        self.assertEqual(tariff["currency"], "USD")
        self.assertEqual(set(tariff["models"]), set(expected),
                         "AM-40: the frozen tariff must cover all ruled model IDs")
        for model, rates in expected.items():
            with self.subTest(model=model):
                actual = tariff["models"][model]
                self.assertEqual(actual, rates)
                for field in rates:
                    if field in ("pooled", "provisional"):
                        self.assertIs(actual[field], True)
                    elif field in (*fields, "cache_write_5m", "cache_write_1h"):
                        self.assertIsInstance(actual[field], (int, float))
                        self.assertNotIsInstance(actual[field], bool)

    def test_freeze_default_tariff_and_no_fin_logs(self):
        """T13: invoke a relocated CLI with neither optional argument."""
        try:
            import freeze
            import score
        except ImportError as exc:
            self.fail(f"T13: freeze.py and score.py signatures are required: {exc}")

        with temporary_directory(prefix="ab-t13-") as tmp:
            case = self.freeze_case(Path(tmp))
            package = case["manifest"].parent
            # Exercise __file__-relative defaults in an isolated repo. The
            # command's cwd remains the real repo, whose tariff lacks this id.
            for implementation in (freeze, score):
                source = Path(implementation.__file__)
                self.assertTrue(source.is_file())
                shutil.copyfile(source, package / source.name)
            tariff = self.read_json(case["tariff"])
            model = "gpt-ab-default-tariff-only"
            tariff["models"][model] = {
                "input_uncached": 7.0, "input_cached": 0.7, "output": 21.0,
            }
            write_json(case["tariff"], tariff)
            report_path = case["source"] / "reports" / "w1.json"
            report = self.read_json(report_path)
            report["model"] = model
            write_json(report_path, report)
            result = self.command([
                sys.executable, "-B", package / "freeze.py",
                "--repo", case["repo"], "--fin-store", case["source"],
                "--out", case["out"], "--contracts", case["contracts"],
            ])
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            manifest = self.read_json(case["manifest"])
            self.assertEqual(
                manifest["tariff_sha256"], file_sha256(package / "tariff.json")
            )
            self.assertEqual(
                snapshot(case["out"] / "fin-store"), snapshot(case["source"])
            )
            self.assert_portable_manifest(
                manifest, case["manifest"].read_text(encoding="utf-8"), case
            )

    def test_missing_report_superseded_only_when_later_attempt(self):
        """T14 amended by Astra B2: retries never waive missing usage or time."""
        try:
            import freeze
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T14: freeze.py, score.load_run and score.score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        for variant in (
            "later-same-unit", "reversed-receipt-order", "no-later-attempt",
            "later-other-unit", "superseded-state-only",
        ):
            with self.subTest(variant=variant), temporary_directory(prefix="ab-t14-") as tmp:
                root = Path(tmp)
                case = self.freeze_case(root)
                retry = variant in ("later-same-unit", "reversed-receipt-order")
                has_later = retry or variant == "later-other-unit"
                old_unit = "fw-wishes-2"
                later_unit = old_unit if retry else "fw-wishes-3"
                receipts = [{
                    "unit": old_unit, "attempt": 1, "started_ms": 10_000,
                    "ended_ms": 30_000, "status": "failed",
                }]
                reports = {}
                units = {old_unit: "verified"}
                if has_later:
                    receipts.append({
                        "unit": later_unit, "attempt": 2,
                        "started_ms": 20_000, "ended_ms": 50_000,
                        "status": "completed",
                    })
                    reports["later.json"] = {
                        "model": "gpt-6.1-terra", "run_started_ms": 20_000,
                        "usage": {
                            "inputTokens": 1000, "cachedInputTokens": 200,
                            "outputTokens": 100,
                        },
                    }
                    units[later_unit] = "verified"
                if variant == "reversed-receipt-order":
                    receipts.reverse()
                if variant == "superseded-state-only":
                    units[old_unit] = "superseded:fw-wishes-3"
                    units["fw-wishes-3"] = "verified"
                case["source"] = write_store(
                    root / "attempt-store", events=[
                        event(0, "module_claimed"),
                        event(1, "unit_state", unit=old_unit,
                              previous="new", state="running"),
                        event(55, "unit_state", unit=old_unit,
                              previous="running", state="verified"),
                        event(60, "module_verified"),
                    ], receipts=receipts, reports=reports, units=units,
                )
                result = score(load_run(case["source"]), tariff)
                self.assertTrue(result["finished"])
                self.assertEqual(result["wall_clock_s"], 60.0)
                # Sum = 20+30 s, union = 40 s; waiving an unknown report must
                # not erase the failed attempt from either time calculation.
                self.assertAlmostEqual(
                    result["codex_mean_concurrency"], (50 if has_later else 20) / 60
                )
                self.assertAlmostEqual(
                    result["codex_busy_share"], (40 if has_later else 20) / 60
                )
                self.assertEqual(result["codex_tokens"], {
                    "cached": 200 if has_later else 0,
                    "uncached": 800 if has_later else 0,
                    "output": 100 if has_later else 0,
                })
                # Fixture rates: (800*2 + 200*0.5 + 100*8)/1e6.
                self.assertAlmostEqual(
                    result["priced_cost_usd"], 0.0025 if has_later else 0.0
                )
                self.assertEqual(len(result["unknown_usage"]), 1)
                unknown = result["unknown_usage"][0]
                self.assertIn("receipts/runs.jsonl", unknown["source"])
                self.assertNotIn(str(case["source"]), unknown["source"])
                self.assertTrue(unknown["reason"].strip())
                before = snapshot(root)
                frozen = self.freeze_command(freeze, case)
                self.assertNotEqual(frozen.returncode, 0, frozen.stdout + frozen.stderr)
                self.assertFalse(case["manifest"].exists())
                self.assertFalse(case["out"].exists())
                self.assertEqual(snapshot(root), before)

    def test_docs_content(self):
        """T15: check policy meaning without requiring one prose language."""
        docs = {}
        for name in ("rules.md", "scoring.md"):
            path = AB_DIR / name
            self.assertTrue(path.is_file(), f"T15: required policy file missing: {name}")
            docs[name] = path.read_text(encoding="utf-8")

        def normalized(text):
            return re.sub(r"\s+", " ", text.replace("`", "").replace("**", "")).lower()

        rules = normalized(docs["rules.md"])
        scoring = normalized(docs["scoring.md"])
        numbers = [int(n) for n in re.findall(
            r"(?m)^\s*(\d+)[.)]\s+", docs["rules.md"]
        )]
        self.assertGreaterEqual(len(numbers), 5, "T15: operator policy must use numbered rules")
        self.assertEqual(numbers, list(range(1, len(numbers) + 1)))
        rule_blocks = [normalized(block) for block in re.split(
            r"(?m)^\s*\d+[.)]\s+", docs["rules.md"]
        )[1:]]
        resume_rules = [block for block in rule_blocks if "manual_resumes" in block]
        self.assertTrue(resume_rules, "T15: manual_resumes needs a numbered definition")
        resume_rule = " ".join(resume_rules)
        for term in (
            "module_claimed", "module_verified", "supervisor",
            "interventions.jsonl", "resume",
        ):
            self.assertIn(term, resume_rule)
        self.assertRegex(resume_rule, r"earlier|previous|較早|先前")
        self.assertRegex(resume_rule, r"no .*module_verified|not .*verified|沒有.*module_verified")
        self.assertRegex(resume_rule, r"!=\s*[\"']?supervisor|not.*supervisor|非\s*supervisor")
        minute_rules = [block for block in rule_blocks if "intervention_minutes" in block]
        self.assertTrue(minute_rules, "T15: intervention_minutes needs a numbered definition")
        minute_rule = " ".join(minute_rules)
        for term in ("interventions.jsonl", "minutes", "2.0"):
            self.assertIn(term, minute_rule)
        self.assertRegex(minute_rule, r"event|事件")
        self.assertRegex(minute_rule, r"every (?:line|row)|each (?:line|row)|每一?行")
        self.assertRegex(minute_rule, r"default|missing|沒有|省略|預設")
        for pattern in (
            r"human.{0,30}message|人工.{0,30}訊息",
            r"running wish|執行中\s*wish",
            r"manual[ -]restart|手動重啟",
            r"host[ -]restart|主機重啟",
            r"same host|同一主機",
            r"one after the other|sequential|依序執行",
            r"pilot.{0,40}(?:diagnostic|診斷)",
            r"never scored|never score|永不計分|不計分",
        ):
            with self.subTest(rule=pattern):
                self.assertRegex(rules, pattern)

        # Scope the main bar to a paragraph containing BOTH primary metrics;
        # a percentage mentioned only in the rerun examples is not a pass bar.
        pass_blocks = [normalized(block) for block in re.split(
            r"\n\s*\n", docs["scoring.md"]
        ) if "wall_clock_s" in block and "priced_cost_usd" in block]
        self.assertTrue(pass_blocks, "T15: time and cost must both have a pass bar")
        pass_bar = " ".join(pass_blocks)
        for term in ("60%", "50%", "arm a", "arm b", "stretch"):
            self.assertIn(term, pass_bar)
        self.assertRegex(pass_bar, r"<=|≤|不超過|at most|no more than")
        self.assertRegex(scoring, r"manual_resumes\s*==\s*0\b")
        self.assertRegex(scoring, r"unfinished.{0,60}fail|未完成.{0,30}fail")
        self.assertRegex(scoring, r"10\s*(?:個\s*百分點|[ -]?(?:percentage[ -]?points?|point))")
        self.assertRegex(scoring, r"rerun|re-run|重跑")
        self.assertRegex(scoring, r"one (?:more|additional) pair|一組\s*a/b\s*配對")
        self.assertRegex(scoring, r"wishes\s*(?:->|→)\s*panels\s*(?:->|→)\s*run\s*(?:->|→)\s*shell\s*(?:->|→)\s*mini")
        self.assertRegex(scoring, r"codex_busy_share\s*(?:>=|≥)\s*0\.70\b")
        self.assertRegex(scoring, r"codex_mean_concurrency\s*>=\s*max\(3\s*\*\s*0\.559,\s*3\s*\*\s*arm a")
        self.assertRegex(scoring, r"ready_to_start_p95_s\s*(?:<=|≤)\s*60\s*(?:s\b|seconds?\b|秒)")

        for metric in (
            "wall_clock_s", "finished", "codex_busy_share",
            "slot_idle_while_eligible_share", "codex_mean_concurrency",
            "idle_split", *sorted(IDLE_KEYS), "accept_runs",
            "accept_queue_wait_p95_s", "ready_to_start_p95_s", "reviews",
            "fix_units", "max_fix_chain", "claude_usd_by_model", "codex_tokens",
            "priced_cost_usd", "unknown_usage", "manual_resumes",
            "intervention_minutes",
        ):
            with self.subTest(metric=metric):
                self.assertIn(metric, scoring)
        for term in (
            "nearest-rank", "turnaround", "120", "1800", "heartbeat",
            "activity_finish", "brief", "built", "verified", "accept-failed",
            "superseded:", "session_id", "message.id", "cache_creation",
            "cache_write_5m", "cache_write_1h", "input_uncached", "input_cached",
            "cachedinputtokens", "inputtokens", "outputtokens", "spent.*.usd",
            "unpriced_tokens", "flat-rate", "no long-prompt tier", "no fast mode",
        ):
            with self.subTest(definition=term):
                self.assertIn(term, scoring)
        for name, text in docs.items():
            for term in (
                "pstack", "skills/benchmark-checklist", "limiter", "tuning",
                "errors", "repeat runs", "end-to-end relevance",
            ):
                with self.subTest(document=name, citation=term):
                    self.assertIn(term, normalized(text))

        ruling_blocks = [normalized(block) for block in re.split(
            r"\n\s*\n", docs["scoring.md"]
        ) if "decisions.md" in block and "core ruling" in block.lower()]
        self.assertTrue(ruling_blocks, "T15: post-verification changes need a recorded core ruling")
        ruling = " ".join(ruling_blocks)
        for name in ("manifest.json", "tariff.json", "rules.md", "scoring.md"):
            self.assertIn(name, ruling)
        self.assertRegex(ruling, r"after verification|once verified|驗證後")
        self.assertRegex(ruling, r"only|只能")


    def test_fin_store_digest_is_real_and_sensitive(self):
        """T16: bind every copied byte and relative path, not a placeholder."""
        committed = self.read_json(AB_DIR / "manifest.json")["fin_store_sha256"]
        self.assertRegex(committed, r"\A[0-9a-fA-F]{64}\Z")
        self.assertNotEqual(committed, "0" * 64)
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T16: freeze.py with the contract CLI signature is required: {exc}")

        with temporary_directory(prefix="ab-t16-") as tmp:
            root = Path(tmp)
            original = self.freeze_case(root / "original")
            probe = Path("nested") / ".digest-probe"
            (original["source"] / probe).parent.mkdir()
            (original["source"] / probe).write_bytes(b"\x00\xffraw\n")
            # Copy the repo before freezing so the second run has no manifest.
            changed = dict(original, repo=root / "changed-repo",
                           source=root / "changed-store", out=root / "changed-output")
            changed["manifest"] = changed["repo"] / "tools" / "ab" / "manifest.json"
            changed["tariff"] = changed["manifest"].parent / "tariff.json"
            shutil.copytree(original["repo"], changed["repo"])
            shutil.copytree(original["source"], changed["source"])

            expected = tree_sha256(original["source"])
            result = self.freeze_command(freeze, original)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            digest = self.read_json(original["manifest"])["fin_store_sha256"]
            self.assertEqual(digest, expected)
            self.assertEqual(digest, tree_sha256(original["out"] / "fin-store"))
            self.assertNotEqual(digest, "0" * 64)
            self.assertEqual(
                snapshot(original["out"] / "fin-store"), snapshot(original["source"])
            )

            # Change exactly one byte in a file that is not a scoring input.
            target = changed["source"] / probe
            before = target.read_bytes()
            target.write_bytes(bytes([before[0] ^ 1]) + before[1:])
            expected_changed = tree_sha256(changed["source"])
            self.assertNotEqual(expected_changed, expected)
            result = self.freeze_command(freeze, changed)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            changed_digest = self.read_json(changed["manifest"])["fin_store_sha256"]
            self.assertEqual(changed_digest, expected_changed)
            self.assertEqual(changed_digest, tree_sha256(changed["out"] / "fin-store"))
            self.assertNotEqual(changed_digest, digest)
            self.assertEqual(
                snapshot(changed["out"] / "fin-store"), snapshot(changed["source"])
            )

    def test_ready_to_start_falls_back_to_module_claimed(self):
        """T17: no brief means claim time; no claim means skip the attempt."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T17: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        for claimed, expected in ((True, 35.0), (False, 0.0)):
            with self.subTest(claimed=claimed), temporary_directory(prefix="ab-t17-") as tmp:
                events = [
                    # Another module's claim must not supply this unit's ready time.
                    event(5, "module_claimed", module="panels"),
                    event(15, "unit_state", unit="u", previous="new", state="running"),
                    event(60, "unit_state", unit="u", previous="running", state="verified"),
                ]
                if claimed:
                    events.append(event(10, "module_claimed"))
                store = write_store(Path(tmp) / "store", events=events, units={"u": "verified"},
                                    receipts=[{
                                        "unit": "u", "attempt": 1, "started_ms": 45_000,
                                        "ended_ms": 50_000, "status": "completed",
                                    }], reports={"u.json": {
                                        "model": "gpt-6.1-terra", "run_started_ms": 45_000,
                                        "usage": {"inputTokens": 1000, "cachedInputTokens": 200,
                                                  "outputTokens": 100},
                                    }})
                result = score(load_run(store), tariff)
                # The only attempt starts at 45 s; its module is claimed at 10 s.
                self.assertEqual(result["ready_to_start_p95_s"], expected)

    def test_max_fix_chain_follows_longest_chain(self):
        """T18: chain depth is a link count, independent of TSV row order."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T18: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        cases = (
            ("longest", {
                "e": "superseded:f", "f": "verified", "c": "superseded:d",
                "a": "superseded:b", "d": "verified", "b": "superseded:c",
            }, 3, 4),
            ("single", {"e": "superseded:f", "f": "verified"}, 1, 1),
            ("none", {"a": "verified", "b": "verified"}, 0, 0),
        )
        with temporary_directory(prefix="ab-t18-") as tmp:
            for name, units, depth, fixes in cases:
                with self.subTest(case=name):
                    store = write_store(Path(tmp) / name, units=units, events=[
                        event(0, "module_claimed"), event(1, "module_verified"),
                    ])
                    result = score(load_run(store), tariff)
                    self.assertEqual(result["max_fix_chain"], depth)
                    self.assertEqual(result["fix_units"], fixes)


    def test_events_are_ordered_by_timestamp(self):
        """T19: file order must not replace timestamp order."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T19: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        rows = [
            event(0, "module_claimed"),
            event(2, "unit_state", unit="u", state="built"),
            event(5, "unit_state", unit="u", state="accept-failed"),
            event(8, "unit_state", unit="u", state="built"),
            event(10, "module_verified"),
        ]
        expected_idle = dict.fromkeys(IDLE_KEYS, 0.0)
        # Busy [1,2] + [6,8]; accept [2,5] + [8,10]; other [0,1] + [5,6].
        expected_idle.update(accept_queue=5.0, other=2.0)
        with temporary_directory(prefix="ab-t19-") as tmp:
            for name, order in (("sorted", rows), ("reversed", list(reversed(rows)))):
                with self.subTest(order=name):
                    store = write_store(Path(tmp) / name, units={"u": "verified"}, receipts=[
                        {"unit": "u", "attempt": 1, "started_ms": 1000,
                         "ended_ms": 2000, "status": "completed"},
                        {"unit": "u", "attempt": 2, "started_ms": 6000,
                         "ended_ms": 8000, "status": "completed"},
                    ])
                    # write_store sorts events; write the deliberately shuffled file directly.
                    write_jsonl(store / "events.jsonl", [
                        dict(row, seq=index) for index, row in enumerate(order, 1)
                    ])
                    result = score(load_run(store), tariff)
                    self.assertEqual(result["wall_clock_s"], 10.0)
                    self.assertIs(result["finished"], True)
                    self.assertEqual(result["accept_runs"], 2)
                    self.assert_metrics_equal(result["idle_split"], expected_idle)
                    self.assertAlmostEqual(result["codex_busy_share"], 0.3)

    def test_non_run_report_sidecars_are_ignored(self):
        """T20: verdict dictionaries and JSON lists are not run reports."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T20: score.load_run and score are required: {exc}")

        with temporary_directory(prefix="ab-t20-") as tmp:
            store = write_store(Path(tmp) / "store", receipts=[{
                "unit": "u", "attempt": 1, "started_ms": 0,
                "ended_ms": 1000, "status": "completed",
            }], reports={
                "u.json": {"model": "gpt-6.1-terra", "run_started_ms": 0,
                           "usage": {"inputTokens": 1000, "cachedInputTokens": 200,
                                     "outputTokens": 100}},
                "w1.verdict.json": {"verdict": "pass"},
                "list.json": [{"model": "not-a-run-model", "usage": None}],
            })
            result = score(load_run(store), self.read_json(FIXTURES / "tariff.json"))
            self.assertEqual(result["unknown_usage"], [])
            self.assertEqual(result["codex_tokens"], {"cached": 200, "uncached": 800, "output": 100})
            self.assertEqual(result["claude_usd_by_model"], {})
            # (800*2 + 200*0.5 + 100*8) / 1e6.
            self.assertAlmostEqual(result["priced_cost_usd"], 0.0025, places=9)

    def test_escaped_units_tsv_is_parsed(self):
        """T21: fin exports literal backslash separators, including the trailing one."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T21: score.load_run and score are required: {exc}")

        with temporary_directory(prefix="ab-t21-") as tmp:
            for state, finished in (("verified", True), ("built", False)):
                with self.subTest(last_state=state):
                    store = write_store(Path(tmp) / state, events=[
                        event(0, "module_claimed"), event(10, "module_verified"),
                    ])
                    text = r"\n".join([
                        r"id\ttrack\tstate", r"a\tdefault\tsuperseded:b",
                        r"b\tdefault\tverified", r"c\tdefault\t" + state, "",
                    ])
                    self.assertNotIn("\n", text)
                    self.assertNotIn("\t", text)
                    (store / "units.tsv").write_bytes(text.encode("utf-8"))
                    result = score(load_run(store), self.read_json(FIXTURES / "tariff.json"))
                    self.assertIs(result["finished"], finished)
                    self.assertEqual(result["fix_units"], 1)
                    self.assertEqual(result["max_fix_chain"], 1)

    def test_stream_log_edge_records(self):
        """T22: model consistency, numeric-not-bool usage, and record filtering."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T22: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t22-") as tmp:
            root = Path(tmp)
            store = write_store(root / "store")
            logs = root / "logs"
            stream = logs / "stream.jsonl"
            write_jsonl(stream, [
                assistant_message("same", input_tokens=10),
                assistant_message("same", model="gpt-6.1-terra", input_tokens=10),
            ])
            with self.assertRaises(ValueError):
                load_run(store, logs)

            # Every token field rejects bool, while an ordinary numeric sibling survives.
            for field in ("input_tokens", "cache_read_input_tokens",
                          "cache_creation_input_tokens", "output_tokens",
                          "ephemeral_5m_input_tokens", "ephemeral_1h_input_tokens"):
                with self.subTest(boolean_field=field):
                    usage = {"output_tokens": 100}
                    expected = 0.0015  # 100 output tokens * $15 / 1e6.
                    if field == "output_tokens":
                        usage = {"input_tokens": 1000, "output_tokens": True}
                        expected = 0.003  # 1000 input tokens * $3 / 1e6.
                    elif field.startswith("ephemeral_"):
                        usage["cache_creation"] = {field: True}
                    else:
                        usage[field] = True
                    write_jsonl(stream, [assistant_message("bool", **usage)])
                    result = score(load_run(store, logs), tariff)
                    self.assertAlmostEqual(result["priced_cost_usd"], expected, places=12)
                    self.assert_metrics_equal(result["claude_usd_by_model"], {
                        "claude-sonnet-5-5": expected,
                    })
                    self.assertEqual(result["unknown_usage"], [])

            for kind in ("user", "system"):
                with self.subTest(non_assistant=kind):
                    write_jsonl(stream, [{
                        "type": kind, "session_id": "s", "message": {
                            "model": "claude-sonnet-5-5", "usage": {"input_tokens": 1_000_000},
                        },
                    }])
                    result = score(load_run(store, logs), tariff)
                    self.assertEqual(result["priced_cost_usd"], 0.0)
                    self.assertEqual(result["claude_usd_by_model"], {})
                    self.assertEqual(result["unknown_usage"], [])

            for absent in (False, True):
                with self.subTest(usage_absent=absent):
                    row = assistant_message("no-usage")
                    if absent:
                        del row["message"]["usage"]
                    else:
                        row["message"]["usage"] = None
                    write_jsonl(stream, [row])
                    result = score(load_run(store, logs), tariff)
                    self.assertEqual(result["priced_cost_usd"], 0.0)
                    self.assertEqual(result["unknown_usage"], [{
                        "source": "logs/stream.jsonl:1", "model": "claude-sonnet-5-5",
                        "reason": "usage is null",
                    }], "T22/B2: absent assistant usage must remain unknown")
                    self.assertEqual(result["codex_tokens"], {"cached": 0, "uncached": 0, "output": 0})

    def test_p95_nearest_rank_at_exact_boundary(self):
        """T23: 20 samples select rank 19; 21 samples select rank 20."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T23: score.load_run and score are required: {exc}")

        with temporary_directory(prefix="ab-t23-") as tmp:
            for count, expected in ((20, 19.0), (21, 20.0)):
                with self.subTest(samples=count):
                    events = [event(0, "module_claimed"),
                              event(0, "unit_state", unit="u", state="running")]
                    cursor = 30
                    for length in range(1, count + 1):
                        events.extend([
                            event(cursor, "unit_state", unit="u", state="built"),
                            event(cursor + length, "unit_state", unit="u", state="accept-failed"),
                        ])
                        cursor += length + 1
                    store = write_store(Path(tmp) / str(count), events=events, receipts=[
                        {"unit": "u", "attempt": wait, "started_ms": wait * 1000,
                         "ended_ms": wait * 1000 + 100, "status": "completed"}
                        for wait in range(1, count + 1)
                    ])
                    result = score(load_run(store), self.read_json(FIXTURES / "tariff.json"))
                    self.assertEqual(result["ready_to_start_p95_s"], expected)
                    self.assertEqual(result["accept_queue_wait_p95_s"], expected)
                    self.assertEqual(result["accept_runs"], count)

    def test_inverted_receipt_never_gives_negative_wall_clock(self):
        """T24: malformed receipt timing cannot create a negative or nonfinite metric."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T24: score.load_run and score are required: {exc}")

        with temporary_directory(prefix="ab-t24-") as tmp:
            store = write_store(Path(tmp) / "store", receipts=[{
                "unit": "u", "attempt": 1, "started_ms": 10_000,
                "ended_ms": 5000, "status": "completed",
            }])
            result = score(load_run(store), self.read_json(FIXTURES / "tariff.json"))
            self.assertEqual(result["wall_clock_s"], 0.0)
            self.assertEqual(result["codex_mean_concurrency"], 0.0)
            self.assertEqual(result["codex_busy_share"], 0.0)
            self.assertEqual(result["slot_idle_while_eligible_share"], 0.0)
            self.assert_metrics_equal(result["idle_split"], dict.fromkeys(IDLE_KEYS, 0.0))

            def assert_finite(value):
                if isinstance(value, dict):
                    for child in value.values():
                        assert_finite(child)
                elif isinstance(value, list):
                    for child in value:
                        assert_finite(child)
                elif isinstance(value, (int, float)) and not isinstance(value, bool):
                    self.assertTrue(math.isfinite(value), repr(value))

            assert_finite(result)

    def test_barrier_ignores_unclaimed_module_and_counts_trailing(self):
        """T25: only claimed modules affect barriers; trailing barriers reach end."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T25: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t25-") as tmp:
            root = Path(tmp)
            for kind in ("module_verified", "module_released"):
                with self.subTest(never_claimed_event=kind):
                    store = write_store(root / kind, events=[
                        event(0, "module_claimed"), event(10, "module_released"),
                        event(20, kind, module="panels"),
                        event(30, "module_claimed", by="supervisor"),
                        event(40, "module_verified"),
                    ], units={"u": "verified"})
                    result = score(load_run(store), tariff)
                    expected = dict.fromkeys(IDLE_KEYS, 0.0)
                    expected.update(barriers=20.0, other=20.0)
                    self.assertIs(result["finished"], True)
                    self.assertEqual(result["wall_clock_s"], 40.0)
                    self.assert_metrics_equal(result["idle_split"], expected)

            for tail, barriers, busy in (("event", 20.0, 0.0), ("receipt", 10.0, 1 / 3)):
                with self.subTest(trailing_end_from=tail):
                    events = [event(0, "module_claimed"), event(10, "module_released")]
                    receipts = None
                    if tail == "event":
                        events.append(event(30, "unit_state", unit="u", state="running"))
                    else:
                        receipts = [{"unit": "u", "attempt": 1, "started_ms": 20_000,
                                     "ended_ms": 30_000, "status": "completed"}]
                    store = write_store(root / tail, events=events, receipts=receipts,
                                        units={"u": "running"})
                    result = score(load_run(store), tariff)
                    expected = dict.fromkeys(IDLE_KEYS, 0.0)
                    expected.update(barriers=barriers, other=10.0)
                    self.assertIs(result["finished"], False)
                    self.assertEqual(result["wall_clock_s"], 30.0)
                    self.assertAlmostEqual(result["codex_busy_share"], busy)
                    self.assert_metrics_equal(result["idle_split"], expected)

    def test_accept_interval_from_verified_and_single_use(self):
        """T26: verified can open an interval, and each start is consumed once."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T26: score.load_run and score are required: {exc}")

        cases = (
            ("verified-only", [(3, "verified")], 7.0, 7.0, 1),
            ("consumed", [(2, "built"), (5, "accept-failed")], 3.0, 3.0, 2),
            ("rebuilt", [(2, "built"), (5, "accept-failed"), (8, "built")], 3.0, 5.0, 2),
            ("reverified", [(2, "built"), (5, "accept-failed"), (8, "verified")], 3.0, 5.0, 2),
        )
        with temporary_directory(prefix="ab-t26-") as tmp:
            for name, states, p95, accept_idle, runs in cases:
                with self.subTest(case=name):
                    store = write_store(Path(tmp) / name, units={"u": "verified"}, events=[
                        event(0, "module_claimed"),
                        *[event(ts, "unit_state", unit="u", state=state) for ts, state in states],
                        event(10, "module_verified"),
                    ])
                    result = score(load_run(store), self.read_json(FIXTURES / "tariff.json"))
                    expected = dict.fromkeys(IDLE_KEYS, 0.0)
                    expected.update(accept_queue=accept_idle, other=10.0 - accept_idle)
                    self.assertEqual(result["accept_runs"], runs)
                    self.assertEqual(result["accept_queue_wait_p95_s"], p95)
                    self.assert_metrics_equal(result["idle_split"], expected)

    def test_fix_links_from_events_cycles_and_distinct_targets(self):
        """T27: event-only links, distinct targets, and bounded cycle rejection."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T27: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t27-") as tmp:
            root = Path(tmp)
            for name, links, depth in (
                ("chain", (("a", "b"), ("b", "c")), 2),
                ("shared-target", (("a", "c"), ("b", "c"), ("d", "e")), 1),
            ):
                with self.subTest(case=name):
                    store = write_store(root / name, events=[
                        event(i, "unit_state", unit=old, state=f"superseded:{new}")
                        for i, (old, new) in enumerate(links)
                    ])
                    self.assertFalse((store / "units.tsv").exists())
                    result = score(load_run(store), tariff)
                    self.assertEqual(result["max_fix_chain"], depth)
                    self.assertEqual(result["fix_units"], 2)

            store = write_store(root / "cycle", events=[
                event(0, "unit_state", unit="a", state="superseded:b"),
                event(1, "unit_state", unit="b", state="superseded:a"),
            ])
            # Isolate the score() call as well as the CLI: a cycle mutant must not hang discovery.
            probe = (
                "import json, sys\n"
                "sys.path.insert(0, sys.argv[1])\n"
                "from score import load_run, score\n"
                "with open(sys.argv[3], encoding='utf-8') as stream: tariff = json.load(stream)\n"
                "run = load_run(sys.argv[2])\n"
                "try:\n"
                "    score(run, tariff)\n"
                "except ValueError:\n"
                "    print('cycle rejected')\n"
                "else:\n"
                "    raise AssertionError('score() did not reject the cycle')\n"
            )
            commands = (
                ("score()", [sys.executable, "-B", "-c", probe, AB_DIR, store, FIXTURES / "tariff.json"]),
                ("CLI", [sys.executable, "-B", AB_DIR / "score.py", store,
                         "--tariff", FIXTURES / "tariff.json", "--json"]),
            )
            for name, argv in commands:
                with self.subTest(cycle_entrypoint=name):
                    try:
                        result = subprocess.run(
                            [str(arg) for arg in argv], cwd=AB_DIR.parent.parent,
                            capture_output=True, text=True, encoding="utf-8",
                            errors="replace", timeout=5, check=False,
                        )
                    except subprocess.TimeoutExpired:
                        self.fail(f"T27: {name} did not reject the cycle within 5 seconds")
                    if name == "score()":
                        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                        self.assertEqual(result.stdout.strip(), "cycle rejected")
                    else:
                        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)


    def test_activity_actor_and_phase_edges(self):
        """T28: every actor waits/hangs; only brief completions establish readiness."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T28: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t28-") as tmp:
            root = Path(tmp)
            for actor in ("dispatcher", "reviewer", None):
                with self.subTest(actor=actor):
                    actor_data = {} if actor is None else {"actor": actor}
                    store = write_store(root / (actor or "absent"), events=[
                        event(0, "module_claimed"),
                        event(5, "activity_start", activity="short", phase="review", **actor_data),
                        event(15, "activity_finish", activity="short", outcome="ok"),
                        event(20, "activity_start", activity="open", phase="brief", **actor_data),
                        event(1860, "unit_state", unit="u", state="running"),
                        *[event(ts, "heartbeat") for ts in range(60, 1861, 60)],
                    ], units={"u": "running"})
                    result = score(load_run(store), tariff)
                    # Short [5,15] + open [20,1820] wait; [1820,1860] hangs.
                    expected = dict.fromkeys(IDLE_KEYS, 0.0)
                    expected.update(waiting_claude=1810.0, hangs=40.0, other=10.0)
                    self.assertIs(result["finished"], False)
                    self.assertEqual(result["wall_clock_s"], 1860.0)
                    self.assert_metrics_equal(result["idle_split"], expected)

            for phase in ("fix", None):
                with self.subTest(non_brief_phase=phase):
                    phase_data = {} if phase is None else {"phase": phase}
                    store = write_store(root / (phase or "no-phase"), events=[
                        event(0, "module_claimed"),
                        event(0, "unit_state", unit="u", state="running"),
                        event(2, "activity_start", activity="work", actor="dispatcher", **phase_data),
                        event(10, "activity_finish", activity="work", outcome="ok", **phase_data),
                        event(30, "module_verified"),
                    ], receipts=[{"unit": "u", "attempt": 1, "started_ms": 20_000,
                                  "ended_ms": 21_000, "status": "completed"}])
                    result = score(load_run(store), tariff)
                    self.assertEqual(result["ready_to_start_p95_s"], 20.0)

    def test_stray_build_finish_is_ignored(self):
        """T29: only the matched [10,20] build contributes idle seconds."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T29: score.load_run and score are required: {exc}")

        with temporary_directory(prefix="ab-t29-") as tmp:
            store = write_store(Path(tmp) / "store", events=[
                event(0, "module_claimed"), event(0, "module_claimed", module="panels"),
                event(5, "build_finish"),
                event(10, "build_start", module="panels"),
                event(20, "build_finish", module="panels"),
                event(25, "build_finish", module="panels"),
                event(30, "module_verified"), event(30, "module_verified", module="panels"),
            ])
            result = score(load_run(store), self.read_json(FIXTURES / "tariff.json"))
            expected = dict.fromkeys(IDLE_KEYS, 0.0)
            expected.update(builds=10.0, other=20.0)
            self.assertEqual(result["wall_clock_s"], 30.0)
            self.assert_metrics_equal(result["idle_split"], expected)

    def test_window_without_claim_and_ends_at_last_verified(self):
        """T30: an absent claim means no window; post-verification work is outside it."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T30: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t30-") as tmp:
            root = Path(tmp)
            store = write_store(root / "no-claim", events=[
                event(0, "unit_state", unit="u", state="running"),
                event(20, "module_verified"),
            ], receipts=[{"unit": "u", "attempt": 1, "started_ms": 5000,
                          "ended_ms": 10_000, "status": "completed"}])
            result = score(load_run(store), tariff)
            self.assertIs(result["finished"], False)
            self.assertEqual(result["wall_clock_s"], 20.0)
            self.assertEqual(result["codex_busy_share"], 0.0)
            self.assertEqual(result["slot_idle_while_eligible_share"], 0.0)
            self.assert_metrics_equal(result["idle_split"], dict.fromkeys(IDLE_KEYS, 0.0))

            store = write_store(root / "post-verification", events=[
                event(10, "module_claimed"), event(30, "module_verified"),
                event(60, "unit_state", unit="u", state="verified"),
            ], units={"u": "verified"}, receipts=[
                {"unit": "u", "attempt": 1, "started_ms": 0,
                 "ended_ms": 15_000, "status": "completed"},
                {"unit": "u", "attempt": 2, "started_ms": 40_000,
                 "ended_ms": 50_000, "status": "completed"},
            ])
            result = score(load_run(store), tariff)
            # Wall [0,60]; eligible [10,30]; busy inside it [10,15], idle [15,30].
            expected = dict.fromkeys(IDLE_KEYS, 0.0)
            expected.update(other=15.0)
            self.assertIs(result["finished"], True)
            self.assertEqual(result["wall_clock_s"], 60.0)
            self.assertEqual(result["codex_busy_share"], 0.25)
            self.assertEqual(result["slot_idle_while_eligible_share"], 0.75)
            self.assertAlmostEqual(result["codex_mean_concurrency"], 25 / 60)
            self.assert_metrics_equal(result["idle_split"], expected)

    def test_ready_to_start_brief_claim_and_skip_edges(self):
        """T31: latest eligible brief, first claim, and genuinely skipped samples."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T31: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t31-") as tmp:
            root = Path(tmp)
            for exact, expected in ((False, 12.0), (True, 0.0)):
                with self.subTest(brief_at_attempt_start=exact):
                    events = [event(0, "module_claimed"),
                              event(0, "unit_state", unit="u", state="running")]
                    for index, finish in enumerate((2, 8, 21) + ((20,) if exact else ())):
                        events.extend([
                            event(finish - 1, "activity_start", activity=f"b{index}",
                                  actor="claude", phase="brief"),
                            event(finish, "activity_finish", activity=f"b{index}",
                                  phase="brief", outcome="ok"),
                        ])
                    store = write_store(root / f"brief-{exact}", events=events, receipts=[{
                        "unit": "u", "attempt": 1, "started_ms": 20_000,
                        "ended_ms": 22_000, "status": "completed",
                    }])
                    result = score(load_run(store), tariff)
                    self.assertEqual(result["ready_to_start_p95_s"], expected)

            store = write_store(root / "first-claim", events=[
                event(0, "module_claimed", module="panels"),
                event(3, "module_claimed"),
                event(4, "unit_state", unit="u", state="running"),
                event(9, "module_claimed", by="operator"),
            ], receipts=[{"unit": "u", "attempt": 1, "started_ms": 20_000,
                          "ended_ms": 21_000, "status": "completed"}])
            result = score(load_run(store), tariff)
            self.assertEqual(result["ready_to_start_p95_s"], 17.0)

            store = write_store(root / "skip-unready", events=[
                event(0, "module_claimed"),
                event(0, "unit_state", unit="known", state="running"),
                event(0, "unit_state", module="panels", unit="unclaimed", state="running"),
            ], receipts=[
                {"unit": unit, "attempt": wait, "started_ms": (offset + wait) * 1000,
                 "ended_ms": (offset + wait) * 1000 + 100, "status": "completed"}
                for unit, offset in (("known", 0), ("unclaimed", 100))
                for wait in range(1, 21)
            ])
            result = score(load_run(store), tariff)
            # The 20 unclaimed attempts add no values (not even zeros) to [1..20].
            self.assertEqual(result["ready_to_start_p95_s"], 19.0)

    def test_empty_usage_object_is_priced_not_unknown(self):
        """T32: {} is known zero usage, unlike JSON null."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T32: score.load_run and score are required: {exc}")

        with temporary_directory(prefix="ab-t32-") as tmp:
            for name, usage, count in (("empty", {}, 0), ("null", None, 1)):
                with self.subTest(usage=name):
                    store = write_store(Path(tmp) / name, receipts=[{
                        "unit": "u", "attempt": 1, "started_ms": 0,
                        "ended_ms": 1000, "status": "completed",
                    }], reports={"u.json": {
                        "model": "gpt-6.1-terra", "run_started_ms": 0, "usage": usage,
                    }})
                    result = score(load_run(store), self.read_json(FIXTURES / "tariff.json"))
                    self.assertEqual(len(result["unknown_usage"]), count)
                    if name == "empty":
                        self.assertEqual(result["unknown_usage"], [])
                    else:
                        self.assertIn("reports/u.json", result["unknown_usage"][0]["source"])
                        self.assertTrue(result["unknown_usage"][0]["reason"].strip())
                    self.assertEqual(result["codex_tokens"], {"cached": 0, "uncached": 0, "output": 0})
                    self.assertEqual(result["priced_cost_usd"], 0.0)

    def test_digest_skips_nothing(self):
        """T33: temp, empty, hidden, and extensionless files all bind the digest."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T33: freeze.py with the contract CLI is required: {exc}")

        with temporary_directory(prefix="ab-t33-") as tmp:
            case = self.freeze_case(Path(tmp))
            for relative, content in (
                ("x.tmp", b"temporary-looking but required\n"),
                ("empty", b""), (".hidden", b"hidden\x00\xff"),
                ("nested/no-extension", b"nested contents\n"),
            ):
                path = case["source"] / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(content)
            expected = tree_sha256(case["source"])
            result = self.freeze_command(freeze, case)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(self.read_json(case["manifest"])["fin_store_sha256"], expected)
            self.assertEqual(snapshot(case["out"] / "fin-store"), snapshot(case["source"]))

            (case["source"] / "x.tmp").unlink()
            without_tmp = tree_sha256(case["source"])
            self.assertNotEqual(without_tmp, expected)
            result = self.freeze_command(freeze, case, force=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(self.read_json(case["manifest"])["fin_store_sha256"], without_tmp)
            self.assertEqual(snapshot(case["out"] / "fin-store"), snapshot(case["source"]))

    def test_contracts_parsing_rules(self):
        """T34: exact module headings and section-level, anchored, unique ACCEPTs."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T34: freeze.py with the contract CLI is required: {exc}")

        with temporary_directory(prefix="ab-t34-") as tmp:
            root = Path(tmp)
            case = self.freeze_case(root / "valid")
            sections = [
                "# wishes\nACCEPT     fake.md `wrong-single-hash`\n",
                "## unlisted-before\nACCEPT f `ignored-one`\nACCEPT f `ignored-two`\n",
            ]
            for module, command in case["accept"].items():
                sections.append(
                    f"## {module}\n"
                    "see ACCEPT f `wrong-not-at-line-start`\n"
                    f"ACCEPT     checks/{module}.md `{command}` trailing `not-the-command`\n"
                    "### notes\nACCEPT     notes.md `wrong-subheading`\n"
                )
            sections.append("## unlisted-after\nACCEPT f `ignored-three`\nACCEPT f `ignored-four`\n")
            case["contracts"].write_text("\n".join(sections), encoding="utf-8")
            result = self.freeze_command(freeze, case)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(self.read_json(case["manifest"])["accept"], case["accept"])

            duplicate = self.freeze_case(root / "duplicate")
            text = duplicate["contracts"].read_text(encoding="utf-8")
            text = text.replace("## panels\n", "ACCEPT second.md `second-command`\n\n## panels\n", 1)
            duplicate["contracts"].write_text(text, encoding="utf-8")
            before = snapshot(root / "duplicate")
            result = self.freeze_command(freeze, duplicate)
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertFalse(duplicate["manifest"].exists())
            self.assertFalse(duplicate["out"].exists())
            self.assertEqual(snapshot(root / "duplicate"), before)


    def test_freeze_path_overlap_guards(self):
        """T35: resolve relative paths and reject overlap/link targets before writes."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T35: freeze.py with the contract CLI is required: {exc}")

        with temporary_directory(prefix="ab-t35-") as tmp:
            root = Path(tmp)
            for mode in ("out-in-source", "source-in-target", "repo-in-target", "linked-target"):
                with self.subTest(overlap=mode):
                    case_root = root / mode
                    case = self.freeze_case(case_root)
                    link = None
                    if mode == "out-in-source":
                        case["out"] = case["source"] / "nested-output"
                        case["out"].mkdir()
                        (case["out"] / "keep.txt").write_bytes(b"existing output\n")
                        working = case["source"]
                    elif mode == "source-in-target":
                        case["out"] = case_root / "container"
                        nested = case["out"] / "fin-store" / "nested-input"
                        shutil.copytree(case["source"], nested)
                        case["source"] = nested
                        (nested.parent / "keep.txt").write_bytes(b"existing target\n")
                        working = nested
                    elif mode == "repo-in-target":
                        case["out"] = case_root / "container"
                        nested = case["out"] / "fin-store" / "repository"
                        shutil.copytree(case["repo"], nested)
                        case["repo"] = nested
                        case["manifest"] = nested / "tools" / "ab" / "manifest.json"
                        case["tariff"] = case["manifest"].parent / "tariff.json"
                        working = nested
                    else:
                        case["out"].mkdir()
                        external = case_root / "external"
                        external.mkdir()
                        (external / "keep.txt").write_bytes(b"outside output; preserve me\n")
                        link = case["out"] / "fin-store"
                        try:
                            link.symlink_to(external, target_is_directory=True)
                        except (OSError, NotImplementedError):
                            if os.name != "nt":
                                self.skipTest("T35: directory symlinks unavailable; junctions require Windows")
                            junction = subprocess.run(
                                ["cmd", "/c", "mklink", "/J", str(link), str(external)],
                                capture_output=True, text=True, errors="replace",
                                timeout=10, check=False,
                            )
                            if junction.returncode != 0:
                                self.skipTest("T35: neither directory symlinks nor Windows junctions available")
                        self.assertTrue(link.is_symlink() or link.is_junction())
                        working = case["out"]

                    try:
                        # All path arguments are relative, and cwd is inside the relevant tree.
                        argv = [sys.executable, "-B", str(Path(freeze.__file__).resolve())]
                        for flag, key in (
                            ("--repo", "repo"), ("--fin-store", "source"), ("--out", "out"),
                            ("--contracts", "contracts"), ("--fin-logs", "logs"), ("--tariff", "tariff"),
                        ):
                            argument = os.path.relpath(case[key], working)
                            self.assertFalse(Path(argument).is_absolute())
                            argv.extend([flag, argument])
                        before = snapshot(case_root)
                        git_dir = case["repo"] / ".git"
                        git_before = {
                            path.relative_to(git_dir).as_posix(): path.read_bytes()
                            for path in git_dir.rglob("*") if path.is_file()
                        }
                        env = os.environ.copy()
                        env["PYTHONDONTWRITEBYTECODE"] = "1"
                        try:
                            result = subprocess.run(
                                argv, cwd=working, env=env, capture_output=True, text=True,
                                encoding="utf-8", errors="replace", timeout=15, check=False,
                            )
                        except subprocess.TimeoutExpired:
                            self.fail(f"T35: {mode} did not refuse within 15 seconds")
                        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                        self.assertFalse(case["manifest"].exists())
                        self.assertEqual(snapshot(case_root), before)
                        self.assertEqual({
                            path.relative_to(git_dir).as_posix(): path.read_bytes()
                            for path in git_dir.rglob("*") if path.is_file()
                        }, git_before)
                        if link is not None:
                            self.assertTrue(link.is_symlink() or link.is_junction())
                            self.assertEqual((external / "keep.txt").read_bytes(),
                                             b"outside output; preserve me\n")
                    finally:
                        # Remove the link itself, never recursively remove its destination.
                        if link is not None:
                            if link.is_symlink():
                                link.unlink()
                            elif link.is_junction():
                                os.rmdir(link)

    def test_freeze_git_ref_resolution(self):
        """T36: branch refs are unambiguous; repo_commit always describes HEAD."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T36: freeze.py with the contract CLI is required: {exc}")

        with temporary_directory(prefix="ab-t36-") as tmp:
            root = Path(tmp)
            case = self.freeze_case(root / "tag-collision")
            repo = case["repo"]
            older = self.git(repo, "rev-parse", "HEAD")
            tree = self.git(repo, "rev-parse", "HEAD^{tree}")
            newer = self.git(
                repo, "-c", "user.name=AB Matrix", "-c", "user.email=ab@example.invalid",
                "-c", "commit.gpgsign=false", "commit-tree", tree, "-p", older,
                "-m", "Newer mini branch commit",
            )
            self.git(repo, "update-ref", "refs/heads/r12/mini", newer)
            self.git(repo, "tag", "r12/mini", older)
            result = self.freeze_command(freeze, case)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            manifest = self.read_json(case["manifest"])
            self.assertNotEqual(newer, older)
            self.assertEqual(manifest["branches"]["r12/mini"], newer)
            self.assertEqual(self.git(repo, "rev-parse", "refs/tags/r12/mini"), older)

            self.git(repo, "branch", "-D", "r12/mini")
            before = snapshot(root / "tag-collision")
            # --force ensures the existing manifest is not the reason for refusal.
            result = self.freeze_command(freeze, case, force=True)
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(snapshot(root / "tag-collision"), before)

            case = self.freeze_case(root / "head-ahead")
            repo = case["repo"]
            main = self.git(repo, "rev-parse", "refs/heads/main")
            tree = self.git(repo, "rev-parse", "HEAD^{tree}")
            head = self.git(
                repo, "-c", "user.name=AB Matrix", "-c", "user.email=ab@example.invalid",
                "-c", "commit.gpgsign=false", "commit-tree", tree, "-p", main,
                "-m", "Official HEAD ahead of main",
            )
            self.git(repo, "update-ref", "refs/heads/r13/official", head)
            self.git(repo, "symbolic-ref", "HEAD", "refs/heads/r13/official")
            self.assertEqual(self.git(repo, "rev-parse", "HEAD"), head)
            result = self.freeze_command(freeze, case)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            manifest = self.read_json(case["manifest"])
            self.assertEqual(manifest["repo_commit"], head)
            self.assertEqual(manifest["branches"]["main"], main)
            self.assertNotEqual(manifest["repo_commit"], manifest["branches"]["main"])

    def test_manifest_bytes_are_lf_with_final_newline(self):
        """T37: JSON wire bytes are platform-independent and end in exactly one LF."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T37: freeze.py with the contract CLI is required: {exc}")

        with temporary_directory(prefix="ab-t37-") as tmp:
            case = self.freeze_case(Path(tmp))
            result = self.freeze_command(freeze, case)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            raw = case["manifest"].read_bytes()
            self.assertNotIn(b"\r", raw)
            self.assertTrue(raw.endswith(b"\n"), "T37: missing final LF")
            self.assertFalse(raw.endswith(b"\n\n"), "T37: multiple final LFs")
            self.assertIsInstance(json.loads(raw.decode("utf-8")), dict)

    def test_freeze_staging_is_cleaned(self):
        """T38: successful and refused freezes both remove temporary staging."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T38: freeze.py with the contract CLI is required: {exc}")

        with temporary_directory(prefix="ab-t38-") as tmp:
            root = Path(tmp)
            for refused in (False, True):
                with self.subTest(unknown_model=refused):
                    case_root = root / ("refused" if refused else "success")
                    case = self.freeze_case(case_root)
                    staging = case_root / "subprocess-temp"
                    staging.mkdir()
                    self.assertEqual(list(staging.iterdir()), [])
                    if refused:
                        write_jsonl(case["logs"] / "unknown.jsonl", [assistant_message(
                            "unknown", model="claude-not-in-tariff", input_tokens=1,
                        )])
                    before = snapshot(case_root)
                    env = os.environ.copy()
                    env.update(TEMP=str(staging), TMP=str(staging), TMPDIR=str(staging),
                               PYTHONDONTWRITEBYTECODE="1")
                    argv = [
                        sys.executable, "-B", str(Path(freeze.__file__).resolve()),
                        "--repo", str(case["repo"]), "--fin-store", str(case["source"]),
                        "--out", str(case["out"]), "--contracts", str(case["contracts"]),
                        "--fin-logs", str(case["logs"]), "--tariff", str(case["tariff"]),
                    ]
                    result = subprocess.run(
                        argv, cwd=AB_DIR.parent.parent, env=env, capture_output=True,
                        text=True, encoding="utf-8", errors="replace", timeout=60, check=False,
                    )
                    self.assertEqual(list(staging.iterdir()), [], "T38: leaked staging files/directories")
                    if refused:
                        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                        self.assertFalse(case["manifest"].exists())
                        self.assertFalse(case["out"].exists())
                        self.assertEqual(snapshot(case_root), before)
                    else:
                        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                        self.assertTrue(case["manifest"].is_file())
                        self.assertEqual(snapshot(case["out"] / "fin-store"), snapshot(case["source"]))

    def test_freeze_reports_os_and_key_errors(self):
        """T39: input OSError/KeyError become clean refusals, not tracebacks."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T39: freeze.py with the contract CLI is required: {exc}")

        with temporary_directory(prefix="ab-t39-") as tmp:
            root = Path(tmp)
            for fault in ("missing-contracts", "missing-message-id"):
                with self.subTest(fault=fault):
                    case_root = root / fault
                    case = self.freeze_case(case_root)
                    if fault == "missing-contracts":
                        case["contracts"] = case_root / "does-not-exist.md"
                    else:
                        row = assistant_message("remove-me", input_tokens=10)
                        del row["message"]["id"]
                        write_jsonl(case["logs"] / "missing-id.jsonl", [row])
                    before = snapshot(case_root)
                    result = self.freeze_command(freeze, case)
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertTrue(any(line.startswith("Freeze refused:")
                                        for line in result.stderr.splitlines()), result.stderr)
                    self.assertNotIn("Traceback", result.stderr)
                    self.assertFalse(case["manifest"].exists())
                    self.assertFalse(case["out"].exists())
                    self.assertEqual(snapshot(case_root), before)

    def test_freeze_tariff_argument_is_used(self):
        """T40: --tariff governs coverage, but the manifest hashes the repo tariff."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T40: freeze.py with the contract CLI is required: {exc}")

        with temporary_directory(prefix="ab-t40-") as tmp:
            root = Path(tmp)
            for covers in (False, True):
                with self.subTest(argument_covers_store=covers):
                    case_root = root / ("covered" if covers else "uncovered")
                    case = self.freeze_case(case_root)
                    repo_tariff = case["tariff"]
                    external_tariff = case_root / "argument-tariff.json"
                    if covers:
                        # Semantically identical, byte-different: the two hashes cannot coincide.
                        external_tariff.write_bytes(repo_tariff.read_bytes() + b"\n")
                    else:
                        tariff = self.read_json(repo_tariff)
                        self.assertIn("gpt-6.1-terra", tariff["models"])
                        del tariff["models"]["gpt-6.1-terra"]
                        write_json(external_tariff, tariff)
                    repo_digest = file_sha256(repo_tariff)
                    argument_digest = file_sha256(external_tariff)
                    self.assertNotEqual(repo_digest, argument_digest)
                    case["tariff"] = external_tariff
                    before = snapshot(case_root)
                    result = self.freeze_command(freeze, case)
                    if covers:
                        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                        manifest = self.read_json(case["manifest"])
                        self.assertEqual(manifest["tariff_sha256"], repo_digest)
                        self.assertNotEqual(manifest["tariff_sha256"], argument_digest)
                        self.assertEqual(snapshot(case["out"] / "fin-store"), snapshot(case["source"]))
                    else:
                        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                        self.assertFalse(case["manifest"].exists())
                        self.assertFalse(case["out"].exists())
                        self.assertEqual(snapshot(case_root), before)
                    self.assertEqual(file_sha256(repo_tariff), repo_digest)

    def test_budget_member_with_null_usd_is_unknown_not_zero(self):
        """T41: null budget USD stays unknown without changing priced totals."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T41: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t41-") as tmp:
            store = write_store(
                Path(tmp) / "store",
                receipts=[{
                    "unit": "known", "attempt": 1, "started_ms": 2000,
                    "ended_ms": 3000, "status": "completed",
                }],
                reports={"known.json": {
                    "model": "gpt-6.1-terra", "run_started_ms": 2000,
                    "usage": {
                        "inputTokens": 1_000_000,
                        "cachedInputTokens": 200_000,
                        "outputTokens": 100_000,
                    },
                }},
                budget={"spent": {
                    "paid": {"usd": 0.25},
                    "claude-opus-5-5": {"usd": None, "unpriced_tokens": 123},
                }},
            )
            try:
                result = score(load_run(store), tariff)
            except Exception as exc:
                self.fail(f"T41: scoring a budget member with null USD must not raise: {exc}")

            self.assertEqual(result["unknown_usage"], [{
                "source": "research/program/budget.json:spent.claude-opus-5-5",
                "model": "claude-opus-5-5",
                "reason": "unpriced_tokens=123",
            }])
            self.assertEqual(result["claude_usd_by_model"], {})
            self.assertEqual(result["codex_tokens"], {
                "cached": 200_000, "uncached": 800_000, "output": 100_000,
            })
            self.assertAlmostEqual(result["priced_cost_usd"], 2.75, places=9)


    def test_budget_absent_usd_and_numeric_usd_with_unpriced_tokens(self):
        """T42: unpriced tokens stay unknown with absent or numeric budget USD."""
        try:
            from score import load_run, score
        except ImportError as exc:
            self.fail(f"T42: score.load_run and score are required: {exc}")

        tariff = self.read_json(FIXTURES / "tariff.json")
        with temporary_directory(prefix="ab-t42-") as tmp:
            store = write_store(
                Path(tmp) / "store",
                receipts=[{
                    "unit": "known", "attempt": 1, "started_ms": 2000,
                    "ended_ms": 3000, "status": "completed",
                }],
                reports={"known.json": {
                    "model": "gpt-6.1-terra", "run_started_ms": 2000,
                    "usage": {
                        "inputTokens": 1_000_000,
                        "cachedInputTokens": 200_000,
                        "outputTokens": 100_000,
                    },
                }},
                budget={"spent": {
                    "absent": {"unpriced_tokens": 7},
                    "both": {"usd": 0.5, "unpriced_tokens": 11},
                }},
            )
            try:
                result = score(load_run(store), tariff)
            except Exception as exc:
                self.fail(f"T42: scoring absent/numeric USD with unpriced tokens must not raise: {exc}")

            self.assertEqual(result["unknown_usage"], [{
                "source": "research/program/budget.json:spent.absent",
                "model": "absent",
                "reason": "unpriced_tokens=7",
            }, {
                "source": "research/program/budget.json:spent.both",
                "model": "both",
                "reason": "unpriced_tokens=11",
            }])
            self.assertEqual(result["claude_usd_by_model"], {})
            self.assertEqual(result["codex_tokens"], {
                "cached": 200_000, "uncached": 800_000, "output": 100_000,
            })
            self.assertAlmostEqual(result["priced_cost_usd"], 3.0, places=9)

    def test_freeze_verify_enforces_fin_store_hash(self):
        """T43: verify binds a temporary manifest to the current fin-store bytes."""
        try:
            import freeze
        except ImportError as exc:
            self.fail(f"T43: freeze.verify(manifest_path, fin_store_dir) is required: {exc}")
        self.assertTrue(
            callable(getattr(freeze, "verify", None)),
            "T43: freeze.verify(manifest_path, fin_store_dir) is required",
        )

        with temporary_directory(prefix="ab-t43-") as tmp:
            root = Path(tmp)
            fin = root / "fin"
            shutil.copytree(FIXTURES / "store", fin)
            # This is the independent test helper, not freeze.tree_sha256.
            manifest_digest = tree_sha256(fin)
            manifest = root / "manifest.json"
            stop = {
                "signed_by_owner": True, "arms": ["A", "B"],
                "progress_event_kinds": ["unit_state", "module_verified", "module_released"],
                "no_progress_s": 7200, "no_module_progress_s": 21600,
            }
            (root / "rules.md").write_text(
                "```json\n" + json.dumps({"stop_rule": stop}) + "\n```\n", encoding="utf-8")
            write_json(root / "tariff.json", {})
            (root / "scoring.md").write_text("Synthetic frozen scoring")
            policy = {f"{name}_sha256": file_sha256(root / (name + suffix))
                      for name, suffix in (("rules", ".md"), ("scoring", ".md"), ("tariff", ".json"))}
            policy["interpreter"] = runtime_pin()
            policy["stop_rule"] = stop
            write_json(manifest, {"version": 1, "fin_store_sha256": manifest_digest, **policy})
            argv = [
                sys.executable, "-B", AB_DIR / "freeze.py", "--verify",
                "--manifest", manifest, "--fin-store", fin,
            ]

            self.assertEqual(freeze.verify(manifest, fin), [])
            result = self.command(argv)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            output = ("T1: threshold=7200 s, measured fin gap=40.000 s\n"
                      "T2: threshold=21600 s, measured fin gap=110.000 s\nVerified")
            self.assertEqual(result.stdout.strip(), output)
            # Verify mode ignores freeze-only paths, even when they do not exist.
            result = self.command(argv + [
                "--repo", root / "no-repo", "--out", root / "no-out",
                "--contracts", root / "no-contracts.md",
            ])
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout.strip(), output)

            target = next(path for path in sorted(
                fin.rglob("*"), key=lambda path: path.relative_to(fin).as_posix(),
            ) if path.is_file() and path.stat().st_size > 0)
            content = target.read_bytes()
            target.write_bytes(bytes([content[0] ^ 0x01]) + content[1:])
            recomputed_digest = tree_sha256(fin)
            self.assertNotEqual(manifest_digest, recomputed_digest)
            mismatches = freeze.verify(manifest, fin)
            self.assertIsInstance(mismatches, list)
            self.assertEqual(len(mismatches), 1)
            self.assertIsInstance(mismatches[0], str)
            self.assertTrue(mismatches[0].startswith("fin_store_sha256"), mismatches)
            self.assertIn(manifest_digest, mismatches[0])
            self.assertIn(recomputed_digest, mismatches[0])
            result = self.command(argv)
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn(mismatches[0], result.stderr)

            write_json(manifest, {"version": 1, **policy})
            mismatches = freeze.verify(manifest, fin)
            self.assertIsInstance(mismatches, list)
            self.assertTrue(mismatches)
            self.assertIsInstance(mismatches[0], str)
            self.assertTrue(mismatches[0].startswith("fin_store_sha256"), mismatches)
            result = self.command(argv)
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn(mismatches[0], result.stderr)

            write_json(manifest, {"version": 1, "fin_store_sha256": recomputed_digest})
            for missing_manifest in (True, False):
                with self.subTest(missing="manifest" if missing_manifest else "fin-store"):
                    result = self.command([
                        sys.executable, "-B", AB_DIR / "freeze.py", "--verify",
                        "--manifest", root / "absent.json" if missing_manifest else manifest,
                        "--fin-store", fin if missing_manifest else root / "absent-fin",
                    ])
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertTrue(result.stderr.strip(), "T43: missing input needs a message")
            for omitted in ("--manifest", "--fin-store"):
                with self.subTest(verify_missing_argument=omitted):
                    options = [("--manifest", manifest), ("--fin-store", fin)]
                    result = self.command([
                        sys.executable, "-B", AB_DIR / "freeze.py", "--verify",
                        *[arg for flag, value in options if flag != omitted
                          for arg in (flag, value)],
                    ])
                    self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                    self.assertIn("the following arguments are required: " + omitted,
                                  result.stderr)

            # Without --verify, each original argument remains required. Check
            # argparse's error, not a downstream failure on the unused paths.
            options = [
                ("--repo", root / "unused-repo"), ("--fin-store", fin),
                ("--out", root / "unused-out"),
                ("--contracts", root / "unused-contracts.md"),
            ]
            for omitted, _ in options:
                with self.subTest(freeze_missing_argument=omitted):
                    result = self.command([
                        sys.executable, "-B", AB_DIR / "freeze.py",
                        "--manifest", manifest,
                        *[arg for flag, value in options if flag != omitted
                          for arg in (flag, value)],
                    ])
                    self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                    self.assertIn("the following arguments are required: " + omitted,
                                  result.stderr)


if __name__ == "__main__":
    unittest.main()
