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

    def initialize_with_owner_files(self, tree, owners, owner_files):
        self.write_tree(tree)
        self.rules = self.root / "rules.json"
        rules = {"layers": [{"layer": 0, "name": "base", "modules": ["base", "seams"]},
                            {"layer": 1, "name": "a", "modules": ["a"]},
                            {"layer": 2, "name": "b", "modules": ["b"]}],
                 "upward": [{"from": "a", "to": "b", "owners": owners,
                             "owner_files": owner_files,
                             "method": "seam trait", "break_side": "from"}],
                 "fan_out_additions": {"a": ["base", "seams"]}}
        self.rules.write_text(json.dumps(rules), encoding="utf-8")
        self.path.unlink()
        result = self.invoke("--ratchet", extra=("--rules", self.rules))
        self.status(result, 0, "initialize ruled debt with owner_files")
        return self.load_json(self.path)

    def test_added_owner_and_files_are_recorded(self):
        self.initialize_with_owner_files(
            {"a": "mod first; mod second;", "a/first": "use crate::b;", "a/second": "",
             "b": "", "base": "", "seams": ""},
            ["owner-a"], {"owner-a": ["src/a/first.rs"]},
        )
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

    def test_shrinking_or_dropping_owner_files_is_refused(self):
        self.initialize_with_owner_files(
            {"a": "mod first; mod second;", "a/first": "use crate::b;", "a/second": "use crate::b;",
             "b": "", "base": "", "seams": ""},
            ["owner-a"], {"owner-a": ["src/a/first.rs", "src/a/second.rs"]},
        )
        reference = self.root / "integrator.json"
        reference.write_bytes(self.path.read_bytes())

        def reassign_file(rules):
            rules["upward"][0].update(owners=["owner-a", "owner-b"], owner_files={
                "owner-a": ["src/a/first.rs"], "owner-b": ["src/a/second.rs"]})
        result, before = self.reapply(reassign_file, 2)
        self.assertIn("ruled owner files may only be extended", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

        def drop_map(rules):
            rules["upward"][0].pop("owner_files", None)
        result, before = self.reapply(drop_map, 2)
        self.assertIn("ruled owner files may only be extended", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

        data = self.load_json(self.path)
        data["upward"][0].update(owners=["owner-a", "owner-b"], owner_files={
            "owner-a": ["src/a/first.rs"], "owner-b": ["src/a/second.rs"]})
        self.save(data)
        result = self.invoke(extra=("--reference", reference))
        self.status(result, 1, "reference refuses shrinking an existing owner_files entry")
        self.assertIn("rule: baseline_growth", result.stdout)

        data = json.loads(reference.read_text(encoding="utf-8"))
        data["upward"][0].pop("owner_files", None)
        self.save(data)
        result = self.invoke(extra=("--reference", reference))
        self.status(result, 1, "reference refuses dropping an existing owner_files map")
        self.assertIn("rule: baseline_growth", result.stdout)

    def test_narrowing_unpartitioned_owner_with_owner_files_is_refused(self):
        self.initialize()
        self.write("src/a.rs", "mod first; mod second;")
        self.write("src/a/first.rs", "use crate::b;")
        self.write("src/a/second.rs", "use crate::b;")
        reference = self.root / "integrator.json"
        reference.write_bytes(self.path.read_bytes())

        def narrow_to_dummy(rules):
            rules["upward"][0]["owner_files"] = {"owner-a": ["src/a/first.rs"]}
        result, before = self.reapply(narrow_to_dummy, 2)
        self.assertIn("owner_files must cover all measured importer files", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

        def offload_to_new_owner(rules):
            rules["upward"][0].update(owners=["owner-a", "owner-b"], owner_files={
                "owner-a": ["src/a/first.rs"], "owner-b": ["src/a/second.rs"]})
        result, before = self.reapply(offload_to_new_owner, 2)
        self.assertIn("ruled owner files cannot narrow an unpartitioned owner", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

        data = self.load_json(self.path)
        data["upward"][0]["owner_files"] = {"owner-a": ["src/a/first.rs"]}
        self.save(data)
        result = self.invoke(extra=("--reference", reference))
        self.status(result, 1, "reference refuses partial owner_files on unpartitioned owner")
        self.assertIn("rule: baseline_growth", result.stdout)

        data = json.loads(reference.read_text(encoding="utf-8"))
        data["upward"][0].update(owners=["owner-a", "owner-b"], owner_files={
            "owner-a": ["src/a/first.rs"], "owner-b": ["src/a/second.rs"]})
        self.save(data)
        result = self.invoke(extra=("--reference", reference))
        self.status(result, 1, "reference refuses offloading an unpartitioned owner's active files")
        self.assertIn("rule: baseline_growth", result.stdout)

    def test_uncovered_importer_file_is_refused_on_init_reapply_check_and_reference(self):
        self.write_tree({"a": "mod first; mod second;", "a/first": "use crate::b;",
                         "a/second": "use crate::b;", "b": "", "base": "", "seams": ""})
        self.rules = self.root / "rules.json"
        rules = {"layers": [{"layer": 0, "name": "base", "modules": ["base", "seams"]},
                            {"layer": 1, "name": "a", "modules": ["a"]},
                            {"layer": 2, "name": "b", "modules": ["b"]}],
                 "upward": [{"from": "a", "to": "b", "owners": ["owner-a"],
                             "owner_files": {"owner-a": ["src/a/first.rs"]},
                             "method": "seam trait", "break_side": "from"}],
                 "fan_out_additions": {"a": ["base", "seams"]}}
        self.rules.write_text(json.dumps(rules), encoding="utf-8")
        self.path.unlink()
        result = self.invoke("--ratchet", extra=("--rules", self.rules))
        self.status(result, 2, "init refuses owner_files that omit a measured importer file")
        self.assertIn("owner_files must cover all measured importer files", result.stderr)

        self.write("src/a/second.rs", "")
        self.status(self.invoke("--ratchet", extra=("--rules", self.rules)), 0, "init succeeds when covered")
        reference = self.root / "integrator.json"
        reference.write_bytes(self.path.read_bytes())

        self.write("src/a/second.rs", "use crate::b;")
        result, before = self.reapply(lambda _: None, 2)
        self.assertIn("owner_files must cover all measured importer files", result.stderr)
        self.assertEqual(self.path.read_bytes(), before)

        result = self.invoke()
        self.status(result, 1, "check refuses uncovered importer file")
        self.assertIn("rule: upward_edge", result.stdout)
        self.assertIn("file: src/a/second.rs", result.stdout)

        result = self.invoke(extra=("--reference", reference))
        self.status(result, 1, "reference refuses uncovered importer file")
        self.assertIn("rule: baseline_growth", result.stdout)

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
