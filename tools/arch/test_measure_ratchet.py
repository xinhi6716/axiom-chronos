"""Fail-first E1 ratchet CLI contract; all inputs and outputs are temporary."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


MEASURE = Path(__file__).resolve().with_name("measure.py")
CASES = MEASURE.parent / "testdata" / "ratchet"
COMMIT = "1234567890abcdef1234567890abcdef12345678"
KEYS = ("version", "commit", "cycles", "sccs", "domain_edges", "big_files", "fan_out")
REASONS = {
    "new_pair": (
        "a new bidirectional dependency fuses two modules so neither can be layered, split or tested alone (A20 S1)",
        "remove one direction: move the shared item down to base or seams, add a seam trait, or pass the value as data",
    ),
    "scc_join": (
        "a growing strongly connected component prevents its modules from being layered, split or tested alone (A20 S1)",
        "break the cycle: move shared items down to base or seams, add a seam trait, or pass values as data",
    ),
    "domain_edge": (
        "orchestration and bridge code must not gain dependencies on research domain modules (A20 Pstack)",
        "move domain work to its domain module and call it through a seam trait or pass data",
    ),
    "big_file": (
        "a new source file over 1000 lines concentrates responsibilities and makes changes harder to review (D5)",
        "split the file into focused modules so each source file has at most 1000 lines",
    ),
    "fan_out": (
        "a growing host or orchestration dependency set increases coupling and the scope of changes (E1)",
        "remove the new dependency by moving shared items down, adding a seam trait, or passing data",
    ),
}

ATOMIC_PROBE = r'''
import errno
import json
import os
from pathlib import Path
import runpy
import sys

marker, destination, fail = Path(sys.argv[1]), Path(sys.argv[2]).resolve(), sys.argv[3] == "fail"
sys.argv = sys.argv[4:]

def audit(event, args):
    if event == "os.rename" and Path(os.fsdecode(args[1])).resolve() == destination:
        temporary = Path(os.fsdecode(args[0])).resolve()
        marker.write_text(json.dumps({
            "temporary": str(temporary),
            "old": destination.read_text(encoding="utf-8") if destination.exists() else None,
            "payload": temporary.read_text(encoding="utf-8"),
        }), encoding="utf-8")
        if fail:
            raise OSError(errno.EIO, "injected ratchet publication failure")

sys.addaudithook(audit)
runpy.run_path(sys.argv[0], run_name="__main__")
'''


def baseline(**updates):
    value = dict(version=1, commit=COMMIT, cycles=[], sccs=[], domain_edges=[], big_files=[], fan_out={})
    value.update(updates)
    return value


class MeasureRatchetContract(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="arch-ratchet-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.repo = self.root / "repo"
        self.path = self.root / "baseline.json"
        self.write_tree({"a": ""})
        self.save(baseline())

    def write_tree(self, modules, extra=None):
        if self.repo.exists():
            shutil.rmtree(self.repo)
        self.write("src/lib.rs", "".join(f"pub mod {name};\n" for name in sorted(modules)))
        for name, body in modules.items():
            self.write(f"src/{name}.rs", body)
        for path, body in (extra or {}).items():
            self.write(path, body)

    def write(self, relative, body):
        path = self.repo / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body, encoding="utf-8", newline="\n")

    def save(self, value):
        self.path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8", newline="\n")

    def load_json(self, path):
        self.assertTrue(path.is_file(), f"{path}: ratchet must create a baseline file")
        try:
            value = json.loads(path.read_bytes())
        except (OSError, UnicodeError, ValueError) as error:
            self.fail(f"{path}: expected readable UTF-8 JSON: {error}")
        self.assertIsInstance(value, dict, f"{path}: baseline must be an object")
        return value

    def invoke(self, option="--check", *, commit=COMMIT, extra=(), probe=None, fail=False):
        args = [str(MEASURE), option, str(self.path), "--repo", str(self.repo)]
        if commit is not None:
            args.extend(("--commit", commit))
        args.extend(str(arg) for arg in extra)
        command = [sys.executable, *args]
        if probe is not None:
            command = [sys.executable, "-c", ATOMIC_PROBE, str(probe), str(self.path),
                       "fail" if fail else "pass", *args]
        environment = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        environment.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
                           GIT_CEILING_DIRECTORIES=str(self.root), PYTHONDONTWRITEBYTECODE="1")
        try:
            return subprocess.run(command, cwd=self.root, env=environment, capture_output=True,
                                  encoding="utf-8", errors="replace", check=False, timeout=30)
        except (OSError, subprocess.TimeoutExpired) as error:
            self.fail(f"{MEASURE}: {option} subprocess could not run: {error}")

    def status(self, result, code, rule):
        self.assertEqual(result.returncode, code,
                         f"{self.path}: {rule}\nstdout:\n{result.stdout}\nstderr:\n{result.stderr}")

    def block(self, rule, modules, files):
        why, fix = REASONS[rule]
        return "\n".join([f"rule: {rule}", f"modules: {', '.join(modules)}",
                          *(f"file: {file}" for file in files), f"why: {why}", f"fix: {fix}", "", ""])

    def violation(self, rule, modules, files):
        result = self.invoke()
        self.status(result, 1, rule)
        self.assertIn(self.block(rule, modules, files), result.stdout, f"{self.path}: {rule} exact block")
        self.assertEqual(result.stderr, "", f"{self.path}: {rule} diagnostics belong on stdout")
        return result

    def use_case(self, case):
        shutil.rmtree(self.repo)
        shutil.copytree(CASES / case / "repo", self.repo)
        shutil.copyfile(CASES / case / "baseline.json", self.path)

    def test_new_pair(self):
        self.use_case("new_pair")
        self.violation("new_pair", ["a", "b"], ["src/a.rs", "src/b.rs"])

    def test_scc_join_three_node_without_pair(self):
        self.use_case("scc_join_three_node")
        self.violation("scc_join", ["a", "b", "c"], ["src/a.rs", "src/b.rs", "src/c.rs"])

    def test_scc_join_existing_component(self):
        self.write_tree({"a": "use crate::b;", "b": "use crate::a; use crate::c;", "c": "use crate::a;"})
        self.save(baseline(cycles=[["a", "b"]], sccs=[["a", "b"]]))
        self.violation("scc_join", ["c"], ["src/b.rs", "src/c.rs"])

    def test_scc_merge(self):
        self.use_case("scc_merge")
        self.violation("scc_join", ["c", "d"], ["src/b.rs", "src/c.rs", "src/d.rs"])

    def test_scc_merge_lists_smaller_component(self):
        self.write_tree({"a": "use crate::b;", "b": "use crate::c;", "c": "use crate::a; use crate::d;",
                         "d": "use crate::e;", "e": "use crate::d; use crate::a;"})
        self.save(baseline(cycles=[["d", "e"]], sccs=[["a", "b", "c"], ["d", "e"]]))
        self.violation("scc_join", ["d", "e"], ["src/c.rs", "src/d.rs", "src/e.rs"])

    def test_domain_edge_new_file_for_existing_pair(self):
        self.use_case("domain_edge")
        self.violation("domain_edge", ["orch", "paper"], ["src/orch.rs"])

    def test_domain_edge_new_module_pair(self):
        self.write_tree({"bridge": "use crate::research_workspace;", "research_workspace": ""})
        self.save(baseline(fan_out={"bridge": ["research_workspace"]}))
        self.violation("domain_edge", ["bridge", "research_workspace"], ["src/bridge.rs"])

    def test_big_file(self):
        self.use_case("big_file")
        self.violation("big_file", ["large"], ["src/large.rs"])

    def test_fan_out(self):
        self.use_case("fan_out")
        self.violation("fan_out", ["desktop", "extra"], ["src/desktop.rs"])

    def test_fan_out_each_guarded_module(self):
        for module in ("desktop", "cli", "orch", "bridge"):
            with self.subTest(module=module):
                self.write_tree({module: "use crate::extra;", "extra": ""})
                self.save(baseline())
                self.violation("fan_out", [module, "extra"], [f"src/{module}.rs"])

    def test_all_violations_reported(self):
        self.write_tree({"a": "use crate::b;", "b": "use crate::a;", "orch": "use crate::paper;",
                         "paper": "", "large": "\n" * 1001})
        result = self.invoke()
        self.status(result, 1, "all violations")
        expected = [self.block("new_pair", ["a", "b"], ["src/a.rs", "src/b.rs"]),
                    self.block("scc_join", ["a", "b"], ["src/a.rs", "src/b.rs"]),
                    self.block("domain_edge", ["orch", "paper"], ["src/orch.rs"]),
                    self.block("big_file", ["large"], ["src/large.rs"]),
                    self.block("fan_out", ["orch", "paper"], ["src/orch.rs"])]
        for block in expected:
            self.assertIn(block, result.stdout, f"{self.path}: missing violation {block}")
        self.assertEqual(result.stdout.count("rule: "), len(expected), "report each violation exactly once")

    def test_clean_tree(self):
        self.use_case("clean")
        before = self.path.read_bytes()
        result = self.invoke()
        self.status(result, 0, "clean")
        self.assertEqual(len(result.stdout.splitlines()), 1, "clean check needs one summary line")
        self.assertTrue(result.stdout.startswith("arch ratchet: ok"), result.stdout)
        self.assertTrue(any(char.isdigit() for char in result.stdout), "clean summary must contain counts")
        self.assertEqual(result.stderr, "")
        self.assertEqual(self.path.read_bytes(), before, "--check must not write baseline")

    def test_thousand_line_file_is_allowed(self):
        self.write_tree({"a": "\n" * 1000})
        result = self.invoke()
        self.status(result, 0, "big_file threshold")
        self.assertTrue(result.stdout.startswith("arch ratchet: ok"), result.stdout)

    def test_malformed_baseline(self):
        malformed = ["{", "null", "[]", '"baseline"']
        for key in KEYS:
            missing = baseline()
            del missing[key]
            malformed.append(json.dumps(missing))
        for key, wrong in (("version", "1"), ("version", 2), ("commit", 1), ("cycles", {}),
                           ("sccs", {}), ("domain_edges", {}), ("big_files", {}), ("fan_out", []),
                           ("cycles", [["a", 2]]), ("sccs", [["a", 2]]),
                           ("domain_edges", [{"from": "orch", "to": "paper"}]),
                           ("domain_edges", [{"from": "orch", "to": "paper", "files": [2]}]),
                           ("big_files", [{"path": "src/a.rs"}]),
                           ("big_files", [{"path": "src/a.rs", "lines": "1001"}]),
                           ("fan_out", {"desktop": "a"}), ("fan_out", {"desktop": [2]})):
            malformed.append(json.dumps(baseline(**{key: wrong})))
        for option in ("--check", "--ratchet"):
            for payload in malformed:
                with self.subTest(option=option, payload=payload):
                    self.path.write_text(payload, encoding="utf-8")
                    before = self.path.read_bytes()
                    result = self.invoke(option)
                    self.status(result, 2, "malformed baseline")
                    self.assertEqual(self.path.read_bytes(), before, "malformed baseline must remain unchanged")

    def test_unreadable_baseline(self):
        self.path.unlink()
        self.path.mkdir()
        for option in ("--check", "--ratchet"):
            with self.subTest(option=option):
                self.status(self.invoke(option), 2, "unreadable baseline")

    def test_check_missing_baseline(self):
        self.path.unlink()
        self.status(self.invoke(), 2, "missing baseline")
        self.assertFalse(self.path.exists(), "--check must never create a baseline")

    def test_unresolved_path(self):
        self.use_case("unresolved")
        for option in ("--check", "--ratchet"):
            with self.subTest(option=option):
                before = self.path.read_bytes()
                result = self.invoke(option)
                self.status(result, 2, "unresolved path")
                self.assertIn("measure: unresolved path src/a.rs:1:", result.stderr)
                self.assertEqual(result.stdout, "")
                self.assertEqual(self.path.read_bytes(), before)

    def test_ratchet_creates_baseline_view(self):
        self.use_case("scc_merge")
        self.write("src/orch.rs", "use crate::paper;\n")
        self.write("src/paper.rs", "")
        self.write("src/large.rs", "\n" * 1001)
        self.write("src/lib.rs", "pub mod a; pub mod b; pub mod c; pub mod d; pub mod orch; pub mod paper; pub mod large;\n")
        self.path.unlink()
        result = self.invoke("--ratchet")
        self.status(result, 0, "create baseline")
        data = self.load_json(self.path)
        self.assertEqual(tuple(data), KEYS, "baseline view key order")
        self.assertEqual(data, baseline(cycles=[["a", "b"], ["c", "d"]], sccs=[["a", "b", "c", "d"]],
                                       domain_edges=[{"from": "orch", "to": "paper", "files": ["src/orch.rs"]}],
                                       big_files=[{"path": "src/large.rs", "lines": 1001}],
                                       fan_out={"a": ["b"], "b": ["a", "c"], "c": ["d"], "d": ["a", "c"],
                                                "orch": ["paper"]}))
        self.assertEqual(self.path.read_bytes(), (json.dumps(data, indent=2) + "\n").encode("utf-8"))

    def test_ratchet_refuses_unknown_commit(self):
        for existing in (False, True):
            for commit in ("unknown", None):
                with self.subTest(existing=existing, commit=commit):
                    if existing:
                        self.save(baseline())
                    else:
                        self.path.unlink(missing_ok=True)
                    before = self.path.read_bytes() if existing else None
                    self.status(self.invoke("--ratchet", commit=commit), 2, "known commit required")
                    if existing:
                        self.assertEqual(self.path.read_bytes(), before)
                    else:
                        self.assertFalse(self.path.exists(), "unknown commit must not create baseline")

    def test_ratchet_better_tree_only_removes_entries(self):
        self.write_tree({"a": "use crate::b;", "b": "use crate::a;", "c": "use crate::d;", "d": "use crate::c;",
                         "e": "", "f": "", "orch": "mod keep;", "paper": "", "research_program": "",
                         "desktop": "use crate::a;", "helper": "use crate::a; use crate::b;",
                         "large": "\n" * 1001, "gone": "\n" * 1000, "new_leaf": ""},
                        {"src/orch/keep.rs": "use crate::paper;\n"})
        self.save(baseline(cycles=[["a", "b"], ["c", "d"], ["e", "f"]],
                           sccs=[["a", "b", "c", "d"], ["e", "f"]],
                           domain_edges=[{"from": "orch", "to": "paper", "files": ["src/orch/keep.rs", "src/orch/old.rs"]},
                                         {"from": "orch", "to": "research_program", "files": ["src/orch/old.rs"]}],
                           big_files=[{"path": "src/gone.rs", "lines": 1002}, {"path": "src/large.rs", "lines": 1002}],
                           fan_out={"a": ["b", "c"], "b": ["a"], "c": ["d"], "d": ["c"], "e": ["f"], "f": ["e"],
                                    "orch": ["paper", "research_program"], "desktop": ["a"], "helper": ["a"]}))
        result = self.invoke("--ratchet", commit="abcdef1234567890abcdef1234567890abcdef12")
        self.status(result, 0, "remove entries only")
        expected = baseline(commit="abcdef1234567890abcdef1234567890abcdef12",
                            cycles=[["a", "b"], ["c", "d"]], sccs=[["a", "b"], ["c", "d"]],
                            domain_edges=[{"from": "orch", "to": "paper", "files": ["src/orch/keep.rs"]}],
                            big_files=[{"path": "src/large.rs", "lines": 1001}],
                            fan_out={"a": ["b"], "b": ["a"], "c": ["d"], "d": ["c"],
                                     "orch": ["paper"], "desktop": ["a"], "helper": ["a"]})
        data = self.load_json(self.path)
        self.assertEqual(tuple(data), KEYS)
        self.assertEqual(data, expected, "better tree must shrink baseline, including split SCCs; allowed new edges are not added")

    def test_ratchet_worse_tree_preserves_bytes(self):
        for case in ("new_pair", "scc_join_three_node", "scc_merge", "domain_edge", "big_file", "fan_out"):
            with self.subTest(case=case):
                self.use_case(case)
                before = self.path.read_bytes()
                result = self.invoke("--ratchet")
                self.status(result, 1, case)
                self.assertIn("rule: ", result.stdout)
                self.assertEqual(self.path.read_bytes(), before, "worse tree must leave baseline byte-identical")

    def test_options_mutually_exclusive(self):
        for option, extra in (("--check", ("--ratchet", self.path)),
                              ("--check", ("--out", self.root / "metrics.json")),
                              ("--ratchet", ("--out", self.root / "metrics.json"))):
            with self.subTest(option=option, extra=extra):
                before = self.path.read_bytes()
                self.status(self.invoke(option, extra=extra), 2, "mutually exclusive options")
                self.assertEqual(self.path.read_bytes(), before)
                self.assertFalse((self.root / "metrics.json").exists())

    def test_ratchet_atomic_publication(self):
        for existing in (False, True):
            with self.subTest(existing=existing):
                if existing:
                    self.save(baseline(commit="f" * 40))
                else:
                    self.path.unlink(missing_ok=True)
                old = self.path.read_text(encoding="utf-8") if existing else None
                marker = self.root / "atomic.json"
                marker.unlink(missing_ok=True)
                result = self.invoke("--ratchet", probe=marker)
                self.status(result, 0, "atomic publication")
                record = self.load_json(marker)
                temporary = record.get("temporary")
                self.assertIsInstance(temporary, str, "publication must use a temporary file")
                self.assertEqual(Path(temporary).parent, self.path.parent, "temporary must be in baseline directory")
                self.assertNotEqual(Path(temporary), self.path)
                self.assertEqual(record.get("old"), old, "baseline changed before atomic replacement")
                data = self.load_json(self.path)
                payload = (json.dumps(data, indent=2) + "\n").encode("utf-8")
                self.assertEqual(self.path.read_bytes(), payload, "baseline must be UTF-8, LF, indent 2, one trailing newline")
                self.assertEqual(record.get("payload"), payload.decode("utf-8"))
                self.assertFalse(Path(temporary).exists(), "published temporary must not remain")

    def test_ratchet_failed_publication_preserves_baseline(self):
        before = self.path.read_bytes()
        marker = self.root / "failed-atomic.json"
        result = self.invoke("--ratchet", probe=marker, fail=True)
        record = self.load_json(marker)
        self.assertNotEqual(result.returncode, 0, "failed atomic replacement must not report success")
        self.assertEqual(self.path.read_bytes(), before, "failed replacement must preserve baseline bytes")
        temporary = record.get("temporary")
        self.assertIsInstance(temporary, str)
        self.assertFalse(Path(temporary).exists(), "failed replacement must clean up temporary")


if __name__ == "__main__":
    unittest.main()
