import json
from pathlib import Path
import tempfile
import unittest

import layers
import scorer
import symbols
import xcheck


class SourceTests(unittest.TestCase):
    def test_source_pairs_and_locations_ignore_comments_and_literals(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "src").mkdir()
            (root / "src/a.rs").write_text('use crate::{b::{X, Y}};\n// crate::ghost::Z\nlet s = r#"crate::ghost"#;\n', encoding="utf-8")
            (root / "src/b.rs").write_text('use crate::a::Z;\n', encoding="utf-8")
            (root / "src/ghost.rs").write_text('', encoding="utf-8")
            self.assertEqual(xcheck.measure(root)["pairs"], [["a", "b"]],
                             "scratch xcheck must reproduce pairs independently of comments and strings")
            self.assertEqual([row["location"] for row in symbols.symbols(root, "a", "b")], ["src/a.rs:1"],
                             "PL-108: symbols must resolve to relative file and line")

    def test_layers_reject_unranked_and_preserve_same_layer(self):
        metrics = {"top_modules": ["a", "b", "c"], "edges": [dict(source="a", target="b"), dict(source="b", target="c")]}
        result = layers.classify(metrics, dict(a=0, b=1, c=1))
        self.assertEqual(len(result["upward"]), 1, "upward edges use lower-to-higher ruled ranks")
        self.assertEqual(len(result["same"]), 1)
        self.assertEqual(layers.classify(metrics, dict(a=0))["unranked"], ["b", "c"])

    def test_scorer_contract_is_loaded_from_explicit_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "score.py").write_text('def load_run(*args): return "fixture"\ndef score(*args): return {"idle_tokens": None}\n', encoding="utf-8")
            module = scorer.load(root)
            self.assertIsNotNone(module, "P1/P6 must load ab-freeze scorer instead of duplicating metrics")
            self.assertEqual(module.score()["idle_tokens"], None)


if __name__ == "__main__":
    unittest.main()
