"""PL-032 candidate-visible blinding gate."""

from pathlib import Path
import sys
import unittest

import test_ab as legacy


class Blinding(unittest.TestCase):
    def test_banned_word_in_candidate_path_refused(self):
        try:
            import freeze
            lint = getattr(freeze, "lint_candidate", None)
        except ImportError:
            lint = None
        self.assertTrue(callable(lint), "PL-032: candidate blinding lint required")
        self.assertTrue(lint("Build a calendar", ["project/benchmark/task.md"]),
                        "PL-032: candidate path leaks blinding")
        self.assertTrue(lint("Compare candidate outputs", ["calendar/task.md"]))
        self.assertEqual(lint("Build a calendar", ["calendar/task.md"]), [])
        helper = legacy.ABContractMatrix()
        with legacy.temporary_directory(prefix="ab-blind-") as tmp:
            case = helper.freeze_case(Path(tmp))
            before = legacy.snapshot(Path(tmp))
            result = helper.command([
                sys.executable, "-B", freeze.__file__, "--repo", case["repo"],
                "--fin-store", case["source"], "--out", case["out"],
                "--contracts", case["contracts"], "--tariff", case["tariff"],
                "--candidate-path", "project/benchmark/task.md",
            ])
            self.assertNotEqual(result.returncode, 0, "PL-032: freeze CLI must refuse leaked path")
            self.assertIn("blinding", result.stderr)
            self.assertEqual(legacy.snapshot(Path(tmp)), before,
                             "PL-032: refusal must not publish a frozen task")


if __name__ == "__main__":
    unittest.main()
