"""Fail-first --commit CLI contract (C01-C04), using only the stdlib.

Exercise the real CLI without implementing validation in the test harness.
If the CLI is absent, a signature-only stub fails with an assertion.
Synthetic repositories and outputs stay inside tools/arch/fixtures/.
"""

import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import unittest
from uuid import uuid4


MEASURE = Path(__file__).resolve().with_name("measure.py")
FIXTURES = MEASURE.parent / "fixtures"
INVALID_COMMITS = (r"C:\Users\x", "/home/x", "abc", "a" * 41, "g123456", "")


def unimplemented_main(argv: list[str] | None = None) -> int:
    """Test-local CLI signature only; never implement validation here."""
    raise AssertionError("measure.py main(argv) is not implemented")


def remove_readonly(function, path, error):
    if not isinstance(error, PermissionError):
        raise error
    os.chmod(path, stat.S_IREAD | stat.S_IWRITE)
    function(path)


class MeasureCommitContractMatrix(unittest.TestCase):
    def setUp(self):
        # Inherit the parent's ACL, and keep even transient files in scope.
        self.root = FIXTURES / ("commit-matrix-" + uuid4().hex)
        self.assertEqual(self.root.resolve().parent, FIXTURES.resolve())
        self.root.mkdir()
        self.addCleanup(shutil.rmtree, self.root, onexc=remove_readonly)
        self.repo = self.root / "input repo"
        (self.repo / "src").mkdir(parents=True)
        (self.repo / "src/lib.rs").write_text("", encoding="utf-8")

    def command(self, argv, *, env=None):
        environment = os.environ.copy()
        environment["PYTHONDONTWRITEBYTECODE"] = "1"
        # Do not inherit a caller's repository, config, or object-format choices.
        for key in list(environment):
            if key.startswith("GIT_"):
                environment.pop(key)
        environment["GIT_CONFIG_NOSYSTEM"] = "1"
        environment["GIT_CONFIG_GLOBAL"] = os.devnull
        # Even if the temp parent is a checkout, the non-Git fixture is not.
        environment["GIT_CEILING_DIRECTORIES"] = str(self.root)
        environment.update(env or {})
        try:
            return subprocess.run(
                [str(arg) for arg in argv], cwd=self.root, env=environment,
                capture_output=True, check=False, timeout=30,
            )
        except (OSError, subprocess.TimeoutExpired) as error:
            self.fail(f"Command could not run: {error}")

    def invoke(self, *, commit=None, out=None, json_flag=True, env=None, extra_args=()):
        args = [str(MEASURE), "--repo", str(self.repo)]
        if json_flag:
            args.append("--json")
        # None omits the option; an empty string is an explicit rejected value.
        if commit is not None:
            args.extend(("--commit", commit))
        if out is not None:
            args.extend(("--out", str(out)))
        args.extend(extra_args)
        if not MEASURE.is_file():
            unimplemented_main(args[1:])
        return self.command([sys.executable, *args], env=env)

    def emitted_commit(self, **options):
        result = self.invoke(**options)
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stderr, b"")
        try:
            data = json.loads(result.stdout.decode("utf-8"))
        except (UnicodeError, json.JSONDecodeError) as error:
            self.fail(f"stdout must contain UTF-8 JSON: {error}")
        self.assertIsInstance(data, dict)
        self.assertIn("commit", data)
        self.assertIsInstance(data["commit"], str)
        return data["commit"]

    def assert_rejected(self, result, value):
        self.assertEqual(result.returncode, 2, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stdout, b"")
        message = result.stderr.decode("utf-8", "replace")
        self.assertEqual(len(message.splitlines()), 1, message)
        self.assertTrue(message.startswith("measure: "), message)
        self.assertTrue(message.endswith("\n"), message)
        # Either literal spelling or a quoted/escaped representation is valid.
        if value:
            spellings = (value, repr(value), json.dumps(value))
            self.assertTrue(any(text in message for text in spellings), message)
        else:
            self.assertRegex(message, r"(?:''|\"\"|\bempty\b)")
        self.assertRegex(message.lower(), r"\bcommit[ -]id\b")
        self.assertRegex(message.lower(), r"\b(?:expected|expects?|required|requires?|must)\b")

    def test_commit_valid_ids_lowercased(self):
        """C01: short/full hexadecimal IDs and unknown are accepted."""
        for value, expected in (
            ("ABCDEF1", "abcdef1"),
            ("aBcDeF0123456789AbCdEf0123456789aBcDeF01",
             "abcdef0123456789abcdef0123456789abcdef01"),
            ("unknown", "unknown"),
        ):
            for json_flag in (False, True):
                with self.subTest(commit=value, json=json_flag):
                    self.assertEqual(
                        self.emitted_commit(commit=value, json_flag=json_flag), expected,
                    )

    def test_commit_rejects_paths_and_junk(self):
        """C02: invalid IDs have one diagnostic, status 2, and no stdout."""
        for value in INVALID_COMMITS:
            for json_flag in (False, True):
                with self.subTest(commit=value, json=json_flag):
                    result = self.invoke(commit=value, json_flag=json_flag)
                    self.assert_rejected(result, value)

    def test_rejected_commit_writes_no_out_file(self):
        """C03: invalid IDs must be rejected before publishing --out."""
        for index, value in enumerate(INVALID_COMMITS):
            for json_flag in (False, True):
                with self.subTest(commit=value, json=json_flag):
                    # A valid destination outside --repo avoids unrelated errors.
                    out = self.root / f"metrics-{index}-{json_flag}.json"
                    self.assertFalse(out.exists())
                    result = self.invoke(commit=value, out=out, json_flag=json_flag)
                    self.assertFalse(out.exists(), "Rejected --commit published --out")
                    self.assert_rejected(result, value)

    def test_commit_given_twice_rejected(self):
        """C04: two valid --commit options fail with one measure: diagnostic."""
        for json_flag in (False, True):
            with self.subTest(json=json_flag):
                result = self.invoke(
                    commit="aaaaaaa", json_flag=json_flag,
                    extra_args=("--commit", "bbbbbbb"),
                )
                message = result.stderr.decode("utf-8", "replace")
                self.assertEqual(result.returncode, 2, message)
                self.assertEqual(result.stdout, b"")
                self.assertEqual(len(message.splitlines()), 1, message)
                self.assertTrue(message.startswith("measure: "), message)
                self.assertTrue(message.endswith("\n"), message)
                self.assertIn("--commit", message)
                self.assertIn("more than once", message.lower())

    def test_default_commit_is_hex_or_unknown(self):
        """No override yields unknown or the repository's full Git HEAD."""
        for json_flag in (False, True):
            with self.subTest(source="not a repository", json=json_flag):
                self.assertEqual(self.emitted_commit(json_flag=json_flag), "unknown")

        git = shutil.which("git")
        self.assertIsNotNone(git, "Git is required to exercise the real repository case")
        for args in (
            ("init", "--quiet", "--object-format=sha1"),
            ("add", "src/lib.rs"),
            ("-c", "user.name=Commit Matrix", "-c", "user.email=matrix@example.invalid",
             "-c", "commit.gpgsign=false", "-c", "core.hooksPath=.git/no-hooks",
             "commit", "--quiet", "-m", "Synthetic commit fixture"),
        ):
            result = self.command([git, "-C", self.repo, *args])
            self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        head = self.command([git, "-C", self.repo, "rev-parse", "HEAD"])
        self.assertEqual(head.returncode, 0, head.stderr.decode("utf-8", "replace"))
        expected = head.stdout.decode("ascii").strip().lower()
        self.assertRegex(expected, r"\A[0-9a-f]{40}\Z")
        for json_flag in (False, True):
            with self.subTest(source="Git HEAD", json=json_flag):
                actual = self.emitted_commit(json_flag=json_flag)
                self.assertRegex(actual, r"\A[0-9a-f]{40}\Z")
                self.assertEqual(actual, expected)
            with self.subTest(source="Git unavailable", json=json_flag):
                self.assertEqual(
                    self.emitted_commit(json_flag=json_flag, env={"PATH": ""}), "unknown",
                )


if __name__ == "__main__":
    unittest.main()
