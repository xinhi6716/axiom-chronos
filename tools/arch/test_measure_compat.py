"""Tests-first legacy-suite compatibility matrix (L01-L02), stdlib only.

Run the unchanged suites in subprocesses; never import production internals.
A missing CLI uses an assertion-only signature stub.
"""

import os
from pathlib import Path
import subprocess
import sys
import unittest


ARCH_DIR = Path(__file__).resolve().parent
REPO_ROOT = ARCH_DIR.parent.parent


def unimplemented_main(argv: list[str] | None = None) -> int:
    """Test-local CLI signature only; no production behavior belongs here."""
    raise AssertionError("measure.py main(argv) is not implemented")


class MeasureCompatibilityMatrix(unittest.TestCase):
    def assert_suite_passes(self, pattern: str) -> None:
        self.assertTrue((ARCH_DIR / pattern).is_file(), f"Missing suite: {pattern}")
        if not (ARCH_DIR / "measure.py").is_file():
            unimplemented_main()
        environment = os.environ.copy()
        environment["PYTHONDONTWRITEBYTECODE"] = "1"
        environment["PYTHONIOENCODING"] = "utf-8"
        # Keep transient inputs in scope but outside the fixed fixture trees.
        for key in ("TMPDIR", "TEMP", "TMP"):
            environment[key] = str(ARCH_DIR)
        # Nested synthetic inputs must not discover the enclosing checkout.
        environment["GIT_CEILING_DIRECTORIES"] = str(ARCH_DIR)
        try:
            result = subprocess.run(
                [sys.executable, "-m", "unittest", "discover",
                 "-s", "tools/arch", "-p", pattern],
                cwd=REPO_ROOT, env=environment,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                text=True, encoding="utf-8", errors="replace",
                check=False, timeout=120,
            )
        except (OSError, subprocess.TimeoutExpired) as error:
            self.fail(f"{pattern} could not run: {error}")
        self.assertEqual(
            result.returncode, 0,
            f"{pattern} exited {result.returncode}; expected 0:\n{result.stdout}",
        )
        self.assertRegex(
            result.stdout, r"(?m)^OK(?: \([^\r\n]*\))?\r?$",
            f"{pattern} did not report unittest OK:\n{result.stdout}",
        )

    def test_measure_suite_passes_under_commit_rule(self):
        """L01: the measure suite passes with commit validation enabled."""
        self.assert_suite_passes("test_measure.py")

    def test_out_suite_passes_under_commit_rule(self):
        """L02: the --out suite passes with commit validation enabled."""
        self.assert_suite_passes("test_measure_out.py")


if __name__ == "__main__":
    unittest.main()
