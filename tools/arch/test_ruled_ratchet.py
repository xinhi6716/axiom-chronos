"""R2 known-answer gates, with temporary trees and no shared-home access."""

import json
import unittest

import test_measure_ratchet as e1


class RuledRatchetContract(unittest.TestCase):
    setUp = e1.MeasureRatchetContract.setUp
    write_tree = e1.MeasureRatchetContract.write_tree
    write = e1.MeasureRatchetContract.write
    save = e1.MeasureRatchetContract.save
    invoke = e1.MeasureRatchetContract.invoke
    status = e1.MeasureRatchetContract.status
    load_json = e1.MeasureRatchetContract.load_json

    def initialize(self):
        self.write_tree({"a": "use crate::b;", "b": "", "base": "", "seams": ""})
        self.rules = self.root / "rules.json"
        rules = {"layers": [{"layer": 0, "name": "base", "modules": ["base", "seams"]},
                            {"layer": 1, "name": "a", "modules": ["a"]},
                            {"layer": 2, "name": "b", "modules": ["b"]}],
                 "upward": [{"from": "a", "to": "b", "owners": ["owner-a"],
                             "method": "seam trait", "break_side": "from"}],
                 "fan_out_additions": {"a": ["base", "seams"]}}
        self.rules.write_text(json.dumps(rules), encoding="utf-8")
        self.path.unlink()
        result = self.invoke("--ratchet", extra=("--rules", self.rules))
        self.status(result, 0, "R2 initialize ruled debt")
        data = self.load_json(self.path)
        self.assertEqual(data.get("upward"), rules["upward"], "R2 baseline retains ruled importer owners")
        self.assertEqual(data.get("fan_out_targets", {}).get("a"), ["base", "seams"],
                         "R2 fan-out targets count both base and seams replacements")
        return data

    def test_ruled_edge_allowed_and_removed_only(self):
        self.initialize()
        self.status(self.invoke(), 0, "listed upward edge is temporarily allowed")
        self.write("src/a.rs", "use crate::base; use crate::seams;")
        self.status(self.invoke("--ratchet"), 0, "ruled break with both sink edges")
        self.assertEqual(self.load_json(self.path)["upward"], [], "R2 ratchet removes resolved upward edge")
        self.write("src/a.rs", "use crate::b;")
        before = self.path.read_bytes()
        result = self.invoke("--ratchet")
        self.status(result, 1, "removed debt cannot return")
        self.assertIn("rule: upward_edge", result.stdout)
        self.assertEqual(self.path.read_bytes(), before)

    def test_new_upward_and_same_layer_cycle(self):
        data = self.initialize()
        self.write("src/base.rs", "use crate::b;")
        result = self.invoke()
        self.status(result, 1, "unlisted upward edge")
        self.assertIn("rule: upward_edge", result.stdout)
        self.assertIn("file: src/base.rs", result.stdout)
        self.write("src/base.rs", "use crate::seams;")
        self.write("src/seams.rs", "use crate::base;")
        data["cycles"] = [["base", "seams"]]
        data["sccs"] = [["base", "seams"]]
        self.save(data)
        result = self.invoke()
        self.status(result, 1, "same-layer cycles fail independently of E1 allowances")
        self.assertIn("rule: same_layer_scc", result.stdout)

    def test_reference_and_owner_merge(self):
        data = self.initialize()
        reference = self.root / "integrator.json"
        reference.write_bytes(self.path.read_bytes())
        result = self.invoke(extra=("--merging", "owner-a"))
        self.status(result, 1, "owner merge must remove its assigned edge")
        self.assertIn("rule: assigned_upward_edge", result.stdout)
        data["upward"][0]["owners"] = ["someone-else"]
        self.save(data)
        result = self.invoke(extra=("--reference", reference))
        self.status(result, 1, "candidate cannot reassign integrator debt")
        self.assertIn("rule: baseline_growth", result.stdout)

    def test_fan_out_count_and_final_gate(self):
        self.initialize()
        result = self.invoke(extra=("--final",))
        self.status(result, 1, "final gate requires all upward edges gone")
        self.assertIn("rule: upward_edge", result.stdout)
        self.write_tree({"a": "use crate::{base, seams, b};", "b": "", "base": "", "seams": ""})
        self.status(self.invoke(), 0, "target plus outstanding debt permits staged breaks")
        data = self.load_json(self.path)
        data["fan_out_targets"]["a"] = ["base"]
        self.save(data)
        result = self.invoke()
        self.status(result, 1, "fan-out counts base and seams even before closure")
        self.assertIn("rule: fan_out_target", result.stdout)

    def test_coowners_only_gate_their_importer_files(self):
        data = self.initialize()
        data["upward"][0].update(owners=["owner-a", "owner-b"], owner_files={
            "owner-a": ["src/a/first.rs"], "owner-b": ["src/a/second.rs"]})
        self.save(data)
        self.write("src/a.rs", "mod first; mod second;")
        self.write("src/a/first.rs", "use crate::base;")
        self.write("src/a/second.rs", "use crate::b;")
        self.status(self.invoke(extra=("--merging", "owner-a")), 0,
                    "co-owner can merge after its own importer is clean")
        result = self.invoke(extra=("--merging", "owner-b"))
        self.status(result, 1, "remaining co-owner importer is still enforced")
        self.assertIn("file: src/a/second.rs", result.stdout)
        self.assertNotIn("file: src/a/first.rs", result.stdout)


if __name__ == "__main__":
    unittest.main()
