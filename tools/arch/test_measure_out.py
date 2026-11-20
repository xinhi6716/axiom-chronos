"""Tests-first --out CLI contract matrix (R01-R04), stdlib only.

Rust snippets are fixture data, never compiled. A missing CLI uses an
assertion-only signature stub; no output implementation belongs in this file.
"""

import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from uuid import uuid4


MEASURE = Path(__file__).resolve().with_name("measure.py")
COMMIT = "fedcba9"

# Run the real CLI, but fail its atomic publication through Python's public
# audit event (shared by os.rename and os.replace). The marker proves that
# the injected failure was reached, rather than an unrelated CLI error.
FAIL_PUBLISH = r'''
import errno
import os
from pathlib import Path
import runpy
import sys

marker = Path(sys.argv[1])
target = os.path.normcase(os.path.realpath(sys.argv[2]))
sys.argv = sys.argv[3:]

def fail_publish(event, args):
    if event == "os.rename":
        destination = os.path.normcase(os.path.realpath(os.fsdecode(args[1])))
        if destination == target:
            marker.write_text(os.fsdecode(args[0]), encoding="utf-8")
            raise OSError(errno.EIO, "injected publication failure", args[1])

sys.addaudithook(fail_publish)
runpy.run_path(sys.argv[0], run_name="__main__")
'''


def unimplemented_main(argv: list[str] | None = None) -> int:
    """Test-local signature only; never implement production behavior here."""
    raise AssertionError("measure.py main(argv) is not implemented")


def remove_readonly(function, path, error):
    if not isinstance(error, PermissionError):
        raise error
    os.chmod(path, stat.S_IREAD | stat.S_IWRITE)
    function(path)


class MeasureOutContractMatrix(unittest.TestCase):
    def setUp(self):
        # Inherit the parent's ACL; TemporaryDirectory's 0700 can prevent the
        # Windows sandbox from reading its own synthetic inputs.
        self.root = Path(tempfile.gettempdir()) / ("arch-out-matrix-" + uuid4().hex)
        self.root.mkdir()
        self.addCleanup(shutil.rmtree, self.root, onexc=remove_readonly)
        self.repo = self.root / "input repo"
        for relative, text in {
            "src/lib.rs": "pub mod caller; pub mod target;\n",
            "src/caller.rs": "use crate::target; // fixture comment\n",
            "src/target.rs": "pub fn target() {}\n",
            "tests/check.rs": '#[ignore = "fixture reason"]\nfn ignored() {}\n',
            "notes.txt": "This input must not change.\n",
        }.items():
            path = self.repo / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8", newline="\n")
        self.output_dir = self.root / "output files"
        self.output_dir.mkdir()

    def snapshot(self, root):
        return {
            path.relative_to(root).as_posix(): (
                path.read_bytes() if path.is_file() else None,
                path.lstat().st_mtime_ns,
                path.lstat().st_mode,
            )
            for path in (root, *root.rglob("*"))
        }

    def invoke(self, out=None, *, json_flag=True, commit=COMMIT, fail_publish=None):
        args = [str(MEASURE), "--repo", str(self.repo)]
        if json_flag:
            args.append("--json")
        if commit is not None:
            args.extend(("--commit", commit))
        if out is not None:
            args.extend(("--out", str(out)))
        if not MEASURE.is_file():
            unimplemented_main(args[1:])
        command = [sys.executable, *args]
        if fail_publish is not None:
            command = [sys.executable, "-c", FAIL_PUBLISH, str(fail_publish), str(out), *args]
        environment = os.environ.copy()
        environment["PYTHONDONTWRITEBYTECODE"] = "1"
        for key in ("GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE"):
            environment.pop(key, None)
        environment["GIT_CONFIG_NOSYSTEM"] = "1"
        environment["GIT_CONFIG_GLOBAL"] = os.devnull
        try:
            return subprocess.run(
                command, cwd=self.root, env=environment, capture_output=True,
                check=False, timeout=30,
            )
        except (OSError, subprocess.TimeoutExpired) as error:
            self.fail(f"CLI could not run: {error}")

    def assert_success(self, result):
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stderr, b"")

    def stdout_json(self, **options):
        result = self.invoke(**options)
        self.assert_success(result)
        try:
            data = json.loads(result.stdout.decode("utf-8"))
        except (UnicodeError, json.JSONDecodeError) as error:
            self.fail(f"stdout must contain UTF-8 JSON: {error}")
        self.assertIsInstance(data, dict)
        self.assertEqual(data["top_modules"], ["caller", "target"])
        self.assertNotIn(b"\r", result.stdout, "JSON must use LF on every platform")
        self.assertTrue(result.stdout.endswith(b"\n"), "JSON needs a trailing LF")
        self.assertFalse(result.stdout.endswith(b"\n\n"))
        return result.stdout

    def assert_refused(self, out):
        before = self.snapshot(self.root)
        result = self.invoke(out)
        self.assertEqual(self.snapshot(self.root), before, "Refusal changed input/output files or mtimes")
        self.assertEqual(result.returncode, 2, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stdout, b"")
        message = result.stderr.decode("utf-8", "replace")
        self.assertEqual(len(message.splitlines()), 1, message)
        self.assertTrue(message.startswith("measure: "), message)
        self.assertTrue(message.endswith("\n"), message)
        # Diagnostics may name the supplied spelling or its resolved path.
        normalized = os.path.normcase(message)
        self.assertTrue(
            any(os.path.normcase(str(path)) in normalized for path in (out, out.resolve())),
            f"Diagnostic must name the offending path {out}: {message!r}",
        )

    def test_out_file_equals_stdout_json(self):
        """R01: --out redirects identical UTF-8/LF JSON, with optional flags."""
        before = self.snapshot(self.repo)
        for json_flag in (False, True):
            for commit in (None, COMMIT):
                with self.subTest(json=json_flag, commit=commit):
                    options = {"json_flag": json_flag, "commit": commit}
                    expected = self.stdout_json(**options)
                    out = self.output_dir / f"metrics-{json_flag}-{commit is None}.json"
                    result = self.invoke(out, **options)
                    self.assert_success(result)
                    self.assertEqual(result.stdout, b"")
                    self.assertTrue(out.is_file(), "--out must create the requested file")
                    self.assertEqual(out.read_bytes(), expected)
                    self.assertEqual(self.snapshot(self.repo), before)

        # A common textual prefix is not real-path containment.
        sibling = self.repo.with_name(self.repo.name + "-output")
        sibling.mkdir()
        out = sibling / "metrics.json"
        expected = self.stdout_json()
        result = self.invoke(out)
        self.assert_success(result)
        self.assertEqual(result.stdout, b"")
        self.assertEqual(out.read_bytes(), expected)
        self.assertEqual(self.snapshot(self.repo), before)

    def test_out_inside_repo_refused(self):
        """R02: containment uses resolved paths, not lexical prefixes."""
        for out in (
            self.repo,
            self.repo / "metrics.json",
            self.repo / "src" / "nested.json",
            self.repo / "src" / ".." / "dot-segment.json",
            self.output_dir / ".." / self.repo.name / "from-outside.json",
            self.repo / "notes.txt",  # Existing input must not be overwritten.
        ):
            with self.subTest(out=str(out)):
                self.assert_refused(out)
        if os.name == "nt":
            with self.subTest(case="Windows case-insensitive containment"):
                self.assert_refused(self.repo.with_name(self.repo.name.swapcase()) / "case.json")
        with self.subTest(case="resolved directory symlink"):
            alias = self.root / "repo-alias"
            try:
                alias.symlink_to(self.repo, target_is_directory=True)
            except (OSError, NotImplementedError) as error:
                self.skipTest(f"Directory symlinks are unavailable: {error}")
            self.assert_refused(alias / "symlink.json")

    def test_out_missing_parent_and_directory_refused(self):
        """R03: invalid destinations fail cleanly without creating anything."""
        directory = self.output_dir / "existing directory"
        directory.mkdir()
        (directory / "keep.txt").write_bytes(b"keep this directory intact\n")
        for out in (self.output_dir / "missing parent" / "metrics.json", directory):
            with self.subTest(out=str(out)):
                self.assert_refused(out)

    def test_out_overwrites_atomically(self):
        """R04: replace existing JSON; publish failures cannot expose partials."""
        expected = self.stdout_json()
        out = self.output_dir / "metrics.json"
        sentinel = b"old output must survive failed publication\n"
        out.write_bytes(sentinel)
        (self.output_dir / "keep.txt").write_bytes(b"unrelated sibling\n")
        before_repo = self.snapshot(self.repo)
        siblings = {path.name for path in self.output_dir.iterdir()}
        result = self.invoke(out)
        self.assert_success(result)
        self.assertEqual(result.stdout, b"")
        self.assertEqual(out.read_bytes(), expected)
        self.assertEqual({path.name for path in self.output_dir.iterdir()}, siblings)
        self.assertEqual((self.output_dir / "keep.txt").read_bytes(), b"unrelated sibling\n")
        self.assertEqual(self.snapshot(self.repo), before_repo)

        for existing in (False, True):
            with self.subTest(publication_error=True, existing=existing):
                failed_out = self.output_dir / f"failed-{existing}.json"
                if existing:
                    failed_out.write_bytes(sentinel)
                before_output = self.snapshot(self.output_dir)
                marker = self.root / f"publication-attempt-{existing}.txt"
                result = self.invoke(failed_out, fail_publish=marker)
                self.assertTrue(marker.is_file(), "Must attempt atomic rename, not write --out directly")
                temporary = Path(marker.read_text(encoding="utf-8"))
                if not temporary.is_absolute():
                    temporary = self.root / temporary
                self.assertEqual(temporary.parent.resolve(), failed_out.parent.resolve(), "Temporary must be a sibling")
                self.assertNotEqual(temporary.resolve(), failed_out.resolve(), "Must write a separate temporary file")
                self.assertNotEqual(result.returncode, 0, "Write errors must not report success")
                self.assertEqual(result.stdout, b"")
                if existing:
                    self.assertTrue(failed_out.is_file())
                    self.assertEqual(failed_out.read_bytes(), sentinel)
                else:
                    self.assertFalse(failed_out.exists(), "Failed publication left a partial destination")
                self.assertFalse(temporary.exists(), "Failed publication left its temporary sibling")
                self.assertEqual(
                    {path.name for path in self.output_dir.iterdir()},
                    {name for name in before_output if name != "."},
                    "Failed publication changed output directory entries",
                )
                self.assertEqual(self.snapshot(self.repo), before_repo)


if __name__ == "__main__":
    unittest.main()
