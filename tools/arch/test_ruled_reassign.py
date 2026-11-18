"""Ruled owner reassignment through --rules: tightening is allowed, growth is refused."""

import json
import unittest

import test_ruled_ratchet as r2


class RuledReassignContract(unittest.TestCase):
    setUp = r2.RuledRatchetContract.setUp
    write_tree = r2.RuledRatchetContract.write_tree
    write = r2.RuledRatchetContract.write
    save = r2.RuledRatchetContract.save
    invoke = r2.RuledRatchetContract.invoke
    status = r2.RuledRatchetContract.status
    load_json = r2.RuledRatchetContract.load_json
    initialize = r2.RuledRatchetContract.initialize

    def reapply(self, mutate, expected):
        rules = json.loads(self.rules.read_text(encoding="utf-8"))
        mutate(rules)
        self.rules.write_text(json.dumps(rules), encoding="utf-8")
        before = self.path.read_bytes()
        result = self.invoke("--ratchet", extra=("--rules", self.rules))
        self.status(result, expected, "reapplying ruled metadata")
        return result, before

    def test_added_owner_and_files_are_recorded(self):
        self.initialize()
        self.write("src/a.rs", "mod first; mod second;")
        self.write("src/a/first.rs", "use crate::b;")
        self.write("src/a/second.rs", "use crate::b;")

        def mutate(rules):
            rules["upward"][0].update(owners=["owner-a", "owner-b"], owner_files={
                "owner-a": ["src/a/first.rs"], "owner-b": ["src/a/second.rs"]})
        self.reapply(mutate, 0)
        row = self.load_json(self.path)["upward"][0]
        self.assertEqual(row["owners"], ["owner-a", "owner-b"], "reassignment adds the new owner")
        self.assertEqual(row["owner_files"]["owner-b"], ["src/a/second.rs"], "reassignment records owner files")
        result = self.invoke(extra=("--merging", "owner-b"))
        self.status(result, 1, "the added owner is gated on its importer file")
        self.assertIn("file: src/a/second.rs", result.stdout)

    def test_dropping_an_owner_is_refused(self):
        self.initialize()
        result, before = self.reapply(lambda rules: rules["upward"][0].update(owners=["someone-else"]), 2)
        self.assertIn("ruled owners may only be extended", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

    def test_method_change_is_refused(self):
        self.initialize()
        result, before = self.reapply(lambda rules: rules["upward"][0].update(method="rewrite"), 2)
        self.assertIn("ruled method and break side cannot change", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

    def test_layer_change_is_refused(self):
        self.initialize()
        result, before = self.reapply(lambda rules: rules["layers"].reverse(), 2)
        self.assertIn("existing ruled metadata cannot be changed", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

    def test_returning_upward_row_is_refused(self):
        self.initialize()
        self.write("src/a.rs", "use crate::base; use crate::seams;")
        self.status(self.invoke("--ratchet"), 0, "resolve the ruled debt")
        self.write("src/a.rs", "use crate::base; use crate::seams; use crate::b;")
        result, before = self.reapply(lambda rules: None, 2)
        self.assertIn("ruled upward edge returned", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

    def test_raised_fan_out_target_is_refused(self):
        self.initialize()
        result, before = self.reapply(lambda rules: rules["fan_out_additions"].update(b=["a"]), 2)
        self.assertIn("ruled fan-out target cannot be raised", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

    def test_resolved_row_stays_resolved_when_rules_are_reapplied(self):
        self.initialize()
        self.write("src/a.rs", "use crate::base; use crate::seams;")
        self.status(self.invoke("--ratchet"), 0, "resolve the ruled debt")
        self.reapply(lambda rules: None, 0)
        self.assertEqual(self.load_json(self.path)["upward"], [], "a resolved row is not restored")

    def test_reference_accepts_added_owner_but_not_replacement(self):
        self.initialize()
        reference = self.root / "integrator.json"
        reference.write_bytes(self.path.read_bytes())
        data = self.load_json(self.path)
        data["upward"][0]["owners"] = ["owner-a", "owner-b"]
        self.save(data)
        self.status(self.invoke(extra=("--reference", reference)), 0, "added owner only tightens the gate")
        data["upward"][0]["owners"] = ["owner-b"]
        self.save(data)
        result = self.invoke(extra=("--reference", reference))
        self.status(result, 1, "replacing an integrator owner is growth")
        self.assertIn("rule: baseline_growth", result.stdout)


if __name__ == "__main__":
    unittest.main()
