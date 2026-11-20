"""Fail-first CLI contracts L01-L13; all graph answers are hand-written.

Fixtures are independent of measure.py. Production internals are never imported.
"""

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest


ARCH = Path(__file__).resolve().parent
CLI = ARCH / "layers.py"
FIXTURES = ARCH / "testdata" / "layers"
COMMIT = "0123456789abcdef0123456789abcdef01234567"
OUTPUT_KEYS = (
    "version", "commit", "inputs", "provenance", "summary", "layers", "edges",
    "pairs", "sccs", "sccs_non_test", "same_layer_sccs", "upward",
    "same_layer_edges", "scaffold_sinks", "fan_out", "order", "alternatives",
)
SUMMARY = {
    "top_modules": 8, "edges": 11, "test_only_edges": 1, "pairs": 2,
    "sccs": [2, 2, 3], "upward_edges": 6, "upward_uses": 11,
    "upward_test_only_edges": 1, "same_layer_edges": 3, "down_edges": 2,
}
DIRECTIONS = {
    ("alpha", "beta"): (1, 1, "same"),
    ("alpha", "omega"): (1, 3, "up"),
    ("base", "gamma"): (0, 2, "up"),
    ("base", "omega"): (0, 3, "up"),
    ("beta", "alpha"): (1, 1, "same"),
    ("delta", "omega"): (2, 3, "up"),
    ("gamma", "base"): (2, 0, "down"),
    ("omega", "zeta"): (3, 3, "same"),
    ("seams", "delta"): (0, 2, "up"),
    ("seams", "gamma"): (0, 2, "up"),
    ("zeta", "delta"): (3, 2, "down"),
}
USE_KEYS = ("file", "line", "symbol", "test_only", "via")
USES = {
    ("alpha", "beta"): [("src/alpha/link.rs", 3, "beta::execute", False, "crate")],
    ("alpha", "omega"): [("src/alpha/request.rs", 5, "omega::read_status", False, "crate")],
    ("base", "gamma"): [
        ("src/base/types.rs", 7, "gamma::types::SharedThing", False, "crate"),
        ("src/base/types.rs", 8, "gamma::types::MAX_SIZE", False, "crate"),
    ],
    ("base", "omega"): [
        ("src/base/ops/deep.rs", 11, "omega::run_one", False, "super"),
        ("src/base/ops/other.rs", 12, "omega::run_two", False, "crate"),
        ("src/base/ops/special.rs", 13, "omega::run_three", False, "root"),
        ("src/base/tests.rs", 14, "omega::run_one", True, "crate"),
    ],
    ("beta", "alpha"): [("src/beta/link.rs", 4, "alpha::execute", False, "crate")],
    ("delta", "omega"): [
        ("src/delta/tests.rs", 17, "omega::probe_one", True, "crate"),
        ("src/delta/tests.rs", 18, "omega::probe_two", True, "crate"),
    ],
    ("gamma", "base"): [("src/gamma/root.rs", 2, "base::Root", False, "crate")],
    ("omega", "zeta"): [("src/omega/relay.rs", 6, "zeta::relay", False, "crate")],
    ("seams", "delta"): [("src/seams/request.rs", 9, "delta::read_value", False, "crate")],
    ("seams", "gamma"): [("src/seams/types.rs", 10, "gamma::types::SharedThing", False, "crate")],
    ("zeta", "delta"): [("src/zeta/relay.rs", 19, "delta::receive", False, "crate")],
}


class LayersContract(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="arch-layers-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.runs = 0
        self.fixture_snapshot = self.snapshot(FIXTURES)

    def tearDown(self):
        self.assertEqual(self.snapshot(FIXTURES), self.fixture_snapshot,
                         "Fixture inputs, including timestamps, must stay unchanged")

    @staticmethod
    def snapshot(directory):
        return {
            path.relative_to(directory).as_posix(): (path.read_bytes(), path.stat().st_mtime_ns)
            for path in directory.rglob("*") if path.is_file()
        }

    def read_json(self, path):
        self.assertTrue(path.is_file(), f"Missing JSON file: {path.name}")
        try:
            value = json.loads(path.read_bytes().decode("utf-8"))
        except (OSError, UnicodeError, json.JSONDecodeError) as error:
            self.fail(f"Expected readable UTF-8 JSON in {path.name}: {error}")
        self.assertIsInstance(value, dict)
        return value

    def invoke(self, *, metrics=None, anchors=None, owners=True):
        metrics = metrics or FIXTURES / "metrics.json"
        anchors = anchors or FIXTURES / "anchors.json"
        owner_path = FIXTURES / "owners.json" if owners is True else owners
        output = self.root / f"output-{self.runs}"
        self.runs += 1
        output.mkdir()
        out_json, out_md = output / "layers.json", output / "layers.md"
        command = [sys.executable, str(CLI), "--metrics", str(metrics),
                   "--anchors", str(anchors), "--out-json", str(out_json),
                   "--out-md", str(out_md)]
        inputs = [metrics, anchors]
        if owner_path:
            command.extend(("--owners", str(owner_path)))
            inputs.append(owner_path)
        before = {str(path): (path.read_bytes(), path.stat().st_mtime_ns) for path in inputs}
        environment = os.environ.copy()
        environment["PYTHONDONTWRITEBYTECODE"] = "1"
        try:
            result = subprocess.run(command, cwd=self.root, env=environment,
                                    capture_output=True, timeout=30, check=False)
        except (OSError, subprocess.TimeoutExpired) as error:
            self.fail(f"CLI could not run: {error}")
        self.assertEqual(
            {str(path): (path.read_bytes(), path.stat().st_mtime_ns) for path in inputs},
            before, "CLI changed an input",
        )
        return result, out_json, out_md

    def output(self, **options):
        result, out_json, out_md = self.invoke(**options)
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stderr, b"")
        self.assertTrue(out_md.is_file(), "Missing Markdown output")
        return self.read_json(out_json), out_json, out_md

    def rows(self, data, key):
        self.assertIn(key, data)
        rows = data.get(key)
        self.assertIsInstance(rows, list)
        for row in rows:
            self.assertIsInstance(row, dict)
        return rows

    def edge_rows(self, data, key="edges"):
        rows = self.rows(data, key)
        indexed = {}
        for row in rows:
            pair = (row.get("from"), row.get("to"))
            self.assertNotIn(pair, indexed, "Each directed edge occurs once")
            indexed[pair] = row
        return indexed

    def assert_uses(self, actual, pair):
        self.assertIsInstance(actual, list)
        for use in actual:
            self.assertIsInstance(use, dict)
        self.assertEqual([tuple(use.get(key) for key in USE_KEYS) for use in actual], USES[pair])

    def proposals(self, data):
        edges = self.edge_rows(data, "upward")
        self.assertEqual(set(edges), {
            ("alpha", "omega"), ("base", "gamma"), ("base", "omega"),
            ("delta", "omega"), ("seams", "delta"), ("seams", "gamma"),
        })
        for row in edges.values():
            self.assertIsInstance(row.get("proposal"), dict)
        return {pair: row.get("proposal") for pair, row in edges.items()}

    def variant(self, source, filename):
        value = self.read_json(FIXTURES / source)
        return value, self.root / filename

    @staticmethod
    def write_variant(path, value):
        path.write_text(json.dumps(value, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")

    def assert_error(self, *, name, **options):
        result, out_json, out_md = self.invoke(**options)
        self.assertEqual(result.returncode, 2, result.stderr.decode("utf-8", "replace"))
        self.assertIn(name, result.stderr.decode("utf-8", "replace"))
        self.assertFalse(out_json.exists(), "Invalid input must not publish JSON")
        self.assertFalse(out_md.exists(), "Invalid input must not publish Markdown")
        self.assertEqual(list(out_json.parent.iterdir()), [], "Invalid input left output artifacts")

    def test_l01_direction_and_evidence(self):
        """L01: Every anchored edge has its direction, layers and complete use evidence."""
        data, _, _ = self.output()
        edges = self.edge_rows(data)
        self.assertEqual(set(edges), set(DIRECTIONS))
        for pair, expected in DIRECTIONS.items():
            row = edges.get(pair, {})
            self.assertEqual(tuple(row.get(key) for key in ("from_layer", "to_layer", "direction")), expected)
            self.assertIs(row.get("test_only"), pair == ("delta", "omega"))
            self.assertEqual(row.get("files"), sorted({use[0] for use in USES[pair]}))
            self.assert_uses(row.get("uses"), pair)
        same = self.edge_rows(data, "same_layer_edges")
        self.assertEqual(set(same), {("alpha", "beta"), ("beta", "alpha"), ("omega", "zeta")})
        for pair, row in same.items():
            self.assertEqual(row, edges.get(pair))

    def test_l02_pairs(self):
        """L02: Each bidirectional pair appears once, including both uses and its up side."""
        data, _, _ = self.output()
        pairs = self.rows(data, "pairs")
        self.assertEqual([(row.get("a"), row.get("b")) for row in pairs],
                         [("alpha", "beta"), ("base", "gamma")])
        for row, layers, up in zip(pairs, [(1, 1), (0, 2)], [None, "base->gamma"]):
            self.assertEqual((row.get("a_layer"), row.get("b_layer")), layers)
            self.assertIn("up", row)
            self.assertEqual(row.get("up"), up)
            for key, pair in (("a_to_b", (row.get("a"), row.get("b"))),
                              ("b_to_a", (row.get("b"), row.get("a")))):
                direction = row.get(key)
                self.assertIsInstance(direction, dict)
                self.assertIs(direction.get("test_only"), False)
                self.assert_uses(direction.get("uses"), pair)

    def test_l03_sccs(self):
        """L03: Removing the test edge splits the three-node SCC; same-layer cycles remain."""
        data, _, _ = self.output()
        self.assertEqual(data.get("sccs"), [["alpha", "beta"], ["base", "gamma"], ["delta", "omega", "zeta"]])
        self.assertEqual(data.get("sccs_non_test"), [["alpha", "beta"], ["base", "gamma"]])
        self.assertEqual(data.get("same_layer_sccs"), [["alpha", "beta"]])

    def test_l04_proposal_methods(self):
        """L04: Test, type/constant, three-function and single-function edges select four rules."""
        data, _, _ = self.output()
        proposals = self.proposals(data)
        expected = {
            ("alpha", "omega"): ("pass as data", "from", None),
            ("base", "gamma"): ("move down", "to", "base"),
            ("base", "omega"): ("seam trait", "from", "seams"),
            ("delta", "omega"): ("move test", "from", None),
            ("seams", "delta"): ("pass as data", "from", None),
            ("seams", "gamma"): ("move down", "to", "base"),
        }
        for pair, answer in expected.items():
            proposal = proposals.get(pair, {})
            self.assertEqual(tuple(proposal.get(key) for key in ("method", "break_side", "sink")), answer)
            self.assertIn("sink", proposal)
            rationale = proposal.get("rationale")
            self.assertIsInstance(rationale, str)
            self.assertTrue(rationale.strip(), "Each proposal names the rule in a rationale")
        for pair, row in self.edge_rows(data, "upward").items():
            self.assertEqual(row.get("symbols"), sorted({use[2] for use in USES[pair]}))
            self.assert_uses(row.get("uses"), pair)

    def test_l05_owners_precedence_and_unowned(self):
        """L05: Exact target ownership beats directory; longer from-prefix wins; gaps are unowned."""
        data, _, _ = self.output()
        proposals = self.proposals(data)
        for pair in (("base", "gamma"), ("seams", "gamma")):
            self.assertEqual(proposals.get(pair, {}).get("owner"), "gamma-types")
        self.assertEqual(proposals.get(("base", "omega"), {}).get("owner"), "ops-long")
        self.assertEqual(proposals.get(("seams", "delta"), {}).get("owner"), "data-owner")
        for pair in (("alpha", "omega"), ("delta", "omega")):
            proposal = proposals.get(pair, {})
            self.assertEqual(proposal.get("owner"), "arch-layers")
            self.assertEqual(proposal.get("owner_source"), "unowned")

    def test_l05_without_owners(self):
        """L05: Omitting --owners assigns every upward proposal to arch-layers/unowned."""
        data, _, _ = self.output(owners=None)
        for proposal in self.proposals(data).values():
            self.assertEqual((proposal.get("owner"), proposal.get("owner_source")),
                             ("arch-layers", "unowned"))
        inputs = data.get("inputs")
        self.assertIsInstance(inputs, dict)
        self.assertIn("owners_sha256", inputs)
        self.assertIsNone(inputs.get("owners_sha256"))

    def test_l06_scaffold_sinks(self):
        """L06: Two lower modules sharing a symbol flag both edges and one shared-types sink."""
        data, _, _ = self.output()
        proposals = self.proposals(data)
        for pair, proposal in proposals.items():
            self.assertIs(proposal.get("scaffold_sink"), pair in {("base", "gamma"), ("seams", "gamma")})
        self.assertEqual(data.get("scaffold_sinks"), [{
            "symbol": "gamma::types::SharedThing", "target_file": "src/gamma/types.rs",
            "named_by_modules": ["base", "seams"],
            "named_by_files": ["src/base/types.rs", "src/seams/types.rs"],
            "destination": "base", "landed_by": "shared-types",
        }])

    def test_l07_fan_out(self):
        """L07: Current fan-out counts targets; after_breaks retains only down/same targets."""
        data, _, _ = self.output()
        self.assertEqual(data.get("fan_out"), {
            "alpha": {"current": 2, "after_breaks": 1},
            "base": {"current": 2, "after_breaks": 0},
            "beta": {"current": 1, "after_breaks": 1},
            "delta": {"current": 1, "after_breaks": 0},
            "gamma": {"current": 1, "after_breaks": 1},
            "omega": {"current": 1, "after_breaks": 1},
            "seams": {"current": 2, "after_breaks": 0},
            "zeta": {"current": 1, "after_breaks": 1},
        })

    def test_l08_order(self):
        """L08: Scaffold first, owner breaks by lowest layer then owner, arch-close last."""
        data, _, _ = self.output()
        order = self.rows(data, "order")
        expected = [
            (1, "scaffold sinks", "shared-types", {"base->gamma", "seams->gamma"}),
            (2, "edge breaks", "data-owner", {"seams->delta"}),
            (3, "edge breaks", "gamma-types", {"base->gamma", "seams->gamma"}),
            (4, "edge breaks", "ops-long", {"base->omega"}),
            (5, "edge breaks", "arch-layers", {"alpha->omega", "delta->omega"}),
            (6, "close", "arch-close", set()),
        ]
        self.assertEqual(len(order), len(expected))
        for row, (step, kind, owner, edges) in zip(order, expected):
            self.assertEqual((row.get("step"), row.get("kind"), row.get("owner")), (step, kind, owner))
            actual_edges = row.get("edges")
            self.assertIsInstance(actual_edges, list)
            self.assertCountEqual(actual_edges, edges)

    def test_l09_alternatives(self):
        """L09: Anchored counts match summary; greedy order covers modules once with no more up uses."""
        data, _, _ = self.output()
        alternatives = self.rows(data, "alternatives")
        self.assertEqual([row.get("name") for row in alternatives], ["anchored", "greedy feedback-arc-set"])
        anchored, greedy = alternatives
        self.assertEqual(anchored, {"name": "anchored", "upward_edges": 6, "upward_uses": 11})
        summary = data.get("summary")
        self.assertIsInstance(summary, dict)
        for key in ("upward_edges", "upward_uses"):
            self.assertEqual(anchored.get(key), summary.get(key))
        order = greedy.get("order")
        self.assertIsInstance(order, list)
        self.assertCountEqual(order, ["alpha", "base", "beta", "delta", "gamma", "omega", "seams", "zeta"])
        upward_uses = greedy.get("upward_uses")
        self.assertIsInstance(upward_uses, int)
        self.assertGreaterEqual(upward_uses, 0)
        self.assertLessEqual(upward_uses, 11)
        self.assertIsInstance(greedy.get("upward_edges"), int)
        positions = {module: index for index, module in enumerate(order)}
        counted_edges = counted_uses = 0
        for pair, uses in USES.items():
            if pair != ("delta", "omega") and positions[pair[0]] < positions[pair[1]]:
                counted_edges += 1
                counted_uses += len(uses)
        self.assertEqual((greedy.get("upward_edges"), upward_uses), (counted_edges, counted_uses))

    def test_l10_missing_anchor(self):
        """L10: A top module absent from anchors exits 2, names it, and writes nothing."""
        anchors, path = self.variant("anchors.json", "missing-anchor.json")
        anchors["layers"][0]["modules"].remove("base")
        self.write_variant(path, anchors)
        self.assert_error(anchors=path, name="base")

    def test_l10_unknown_anchor(self):
        """L10: An anchored module outside top_modules exits 2 and names the extra module."""
        anchors, path = self.variant("anchors.json", "unknown-anchor.json")
        anchors["layers"][0]["modules"].append("ghost")
        self.write_variant(path, anchors)
        self.assert_error(anchors=path, name="ghost")

    def test_l10_duplicate_anchor(self):
        """L10: A module listed twice exits 2, names the duplicate and writes nothing."""
        anchors, path = self.variant("anchors.json", "duplicate-anchor.json")
        anchors["layers"][1]["modules"].append("base")
        self.write_variant(path, anchors)
        self.assert_error(anchors=path, name="base")

    def test_l10_missing_sccs(self):
        """L10: Metrics without the amended sccs key exits 2 and names sccs."""
        metrics, path = self.variant("metrics.json", "missing-sccs.json")
        del metrics["sccs"]
        self.write_variant(path, metrics)
        self.assert_error(metrics=path, name="sccs")

    def test_l10_missing_uses(self):
        """L10: Metrics without the amended uses key exits 2 and names uses."""
        metrics, path = self.variant("metrics.json", "missing-uses.json")
        del metrics["uses"]
        self.write_variant(path, metrics)
        self.assert_error(metrics=path, name="uses")

    def test_l11_markdown(self):
        """L11: Markdown carries commit, provenance, all sections/evidence and tagged numeric/table lines."""
        _, _, out_md = self.output()
        try:
            markdown = out_md.read_bytes().decode("utf-8")
        except (OSError, UnicodeError) as error:
            self.fail(f"Expected UTF-8 Markdown: {error}")
        self.assertIn(COMMIT, markdown)
        self.assertRegex(markdown, r"(?m)^#\s+\S")
        self.assertIn("[tested]", markdown)
        self.assertIn("[proposed]", markdown)
        self.assertIn("computed by tested code from measure.py output", markdown)
        self.assertIn("heuristic proposal for council round 2", markdown)
        for heading in (
            "Summary", "Layers", "Bidirectional pairs", "SCCs", "Upward edges",
            "Same-layer edges", "Scaffold sink candidates", "Fan-out",
            "Proposed order", "Alternatives", "Appendix",
        ):
            self.assertRegex(markdown, rf"(?m)^#{{1,6}}\s+(?:\[(?:tested|proposed)\]\s+)?{re.escape(heading)}(?:\b|:)")
        for uses in USES.values():
            for file, line, symbol, test_only, _ in uses:
                evidence = f"{file}:{line} {symbol}" + (" [test]" if test_only else "")
                self.assertIn(evidence, markdown)
        for line in markdown.splitlines():
            if "|" in line or re.search(r"\d", line):
                self.assertRegex(line, r"\[(?:tested|proposed)\]", f"Untagged table/number line: {line}")

    def test_l12_determinism_and_hygiene(self):
        """L12: Outputs are deterministic UTF-8/LF, portable, ordered, hash-bound and count-correct."""
        data, json_one, md_one = self.output()
        _, json_two, md_two = self.output()
        for first, second in ((json_one, json_two), (md_one, md_two)):
            raw = first.read_bytes()
            self.assertEqual(raw, second.read_bytes())
            self.assertNotIn(b"\r", raw)
            self.assertFalse(raw.startswith(b"\xef\xbb\xbf"), "UTF-8 outputs must not have a BOM")
            try:
                text = raw.decode("utf-8")
            except UnicodeError as error:
                self.fail(f"Invalid UTF-8 output: {error}")
            for directory in (self.root, ARCH.parent.parent):
                for spelling in (str(directory), directory.as_posix(), str(directory).replace("\\", "\\\\")):
                    self.assertNotIn(spelling.casefold(), text.casefold())
        self.assertEqual(tuple(data), OUTPUT_KEYS)
        self.assertEqual(data.get("version"), 1)
        self.assertEqual(data.get("commit"), COMMIT)
        self.assertEqual(data.get("summary"), SUMMARY)
        self.assertEqual(data.get("layers"), self.read_json(FIXTURES / "anchors.json").get("layers"))
        self.assertEqual(data.get("inputs"), {
            f"{name}_sha256": hashlib.sha256((FIXTURES / f"{name}.json").read_bytes()).hexdigest()
            for name in ("metrics", "anchors", "owners")
        })
        provenance = data.get("provenance")
        self.assertIsInstance(provenance, dict)
        for key in ("tested", "proposed"):
            self.assertIsInstance(provenance.get(key), list)
            self.assertTrue(provenance.get(key))
        self.assertIsInstance(provenance.get("note"), str)
        self.assertTrue(provenance.get("note").strip())

    def test_l13_default_anchors(self):
        """L13: The default proposal anchor table has exactly 34 distinct modules at layers 0-8."""
        anchors = self.read_json(ARCH / "layers_anchor.json")
        self.assertEqual(anchors.get("version"), 1)
        self.assertEqual(anchors.get("source"), "Potato 9.4 proposal 1 extended to every top-level module (Plan B architect scratch layers.py); a proposal for council round 2")
        self.assertEqual(anchors.get("layers"), [
            {"layer": 0, "name": "base", "modules": ["base", "seams"]},
            {"layer": 1, "name": "infra", "modules": ["linux", "provenance", "storage", "usage", "codegraph", "memory"]},
            {"layer": 2, "name": "services", "modules": ["graph", "hook", "codex", "engine"]},
            {"layer": 3, "name": "domain", "modules": ["goal", "setup", "routines", "review", "council", "laya"]},
            {"layer": 4, "name": "orchestration", "modules": ["orch", "evolve", "session", "modes", "board", "compute", "workshop"]},
            {"layer": 5, "name": "hosts", "modules": ["bridge", "host", "service", "app"]},
            {"layer": 6, "name": "research", "modules": ["paper", "research_program", "research_workspace"]},
            {"layer": 7, "name": "desktop", "modules": ["desktop"]},
            {"layer": 8, "name": "cli", "modules": ["cli"]},
        ])
        modules = [module for layer in anchors.get("layers", []) for module in layer.get("modules", [])]
        self.assertEqual(len(modules), 34)
        self.assertEqual(len(set(modules)), 34)


    def test_l10_count_valued_fan_out(self):
        """L10: Count-valued fan_out is refused with exit 2 and no output."""
        metrics, path = self.variant("metrics.json", "count-fan-out.json")
        metrics["fan_out"] = {module: len(targets) for module, targets in metrics["fan_out"].items()}
        self.write_variant(path, metrics)
        self.assert_error(metrics=path, name="metrics.fan_out.alpha: expected array")

    def test_l10_invalid_fan_out_targets(self):
        """L10: Fan-out targets must be sorted, unique, valid and agree with edges."""
        for targets in (["omega", "beta"], ["beta", "beta", "omega"],
                        ["ghost"], [1], ["beta"], []):
            with self.subTest(targets=targets):
                metrics, path = self.variant("metrics.json", "invalid-fan-out.json")
                metrics["fan_out"]["alpha"] = targets
                self.write_variant(path, metrics)
                self.assert_error(metrics=path, name="metrics.fan_out.alpha")
        metrics, path = self.variant("metrics.json", "missing-fan-out.json")
        del metrics["fan_out"]["alpha"]
        self.write_variant(path, metrics)
        self.assert_error(metrics=path, name="missing outgoing modules alpha")

    def test_l14_reads_real_measure_output(self):
        """L14: Real measure.py output feeds layers with hand-counted graph totals."""
        repo = self.root / "repo"
        source = repo / "src"
        source.mkdir(parents=True)
        files = {
            "lib.rs": "pub mod alpha;\npub mod beta;\npub mod gamma;\n",
            "alpha.rs": (
                "pub fn run() {\n"
                "    crate::beta::run();\n"
                "    crate::beta::stop();\n"
                "}\n"
            ),
            "beta.rs": (
                "pub fn run() { crate::alpha::run(); }\n"
                "pub fn stop() {}\n"
                "#[cfg(test)]\n"
                "mod tests {\n"
                "    #[test]\n"
                "    fn probe() { crate::gamma::run(); }\n"
                "}\n"
            ),
            "gamma.rs": "pub fn run() { crate::alpha::run(); }\n",
        }
        for name, content in files.items():
            (source / name).write_text(content, encoding="utf-8", newline="\n")
        metrics = self.root / "m.json"
        result = subprocess.run(
            [sys.executable, str(ARCH / "measure.py"), "--repo", str(repo),
             "--json", "--out", str(metrics)],
            cwd=self.root, capture_output=True, timeout=30, check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        anchors = self.root / "anchors.json"
        self.write_variant(anchors, {
            "version": 1, "source": "L14 hand-written anchors",
            "layers": [
                {"layer": 0, "name": "lower", "modules": ["alpha"]},
                {"layer": 1, "name": "middle", "modules": ["beta"]},
                {"layer": 2, "name": "upper", "modules": ["gamma"]},
            ],
        })
        data, _, _ = self.output(metrics=metrics, anchors=anchors, owners=None)
        self.assertEqual(data.get("summary"), {
            "top_modules": 3, "edges": 4, "test_only_edges": 1, "pairs": 1,
            "sccs": [3], "upward_edges": 2, "upward_uses": 3,
            "upward_test_only_edges": 1, "same_layer_edges": 0, "down_edges": 2,
        })

    def test_l15_deddcbde_measurement(self):
        """L15: The recorded real measurement is accepted without owners."""
        metrics = ARCH.parent.parent / "docs" / "architecture" / "data" / "metrics-deddcbde.json"
        data, _, _ = self.output(metrics=metrics, anchors=ARCH / "layers_anchor.json", owners=None)
        summary = data.get("summary")
        self.assertIsInstance(summary, dict)
        for key, expected in {
            "top_modules": 34, "edges": 218, "pairs": 21,
            "sccs": [20, 2], "test_only_edges": 1,
        }.items():
            self.assertEqual(summary.get(key), expected, key)


if __name__ == "__main__":
    unittest.main()
