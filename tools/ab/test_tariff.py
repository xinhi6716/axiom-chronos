"""AM-32/40 regressions through the public scoring entry point."""

import json
from pathlib import Path
import subprocess
import sys
import unittest

from test_ab import AB_DIR, file_sha256, temporary_directory, write_json, write_store


class FrozenTariff(unittest.TestCase):
    def score(self, store, tariff=AB_DIR / "tariff.json"):
        return subprocess.run(
            [sys.executable, "-B", str(AB_DIR / "score.py"), str(store),
             "--tariff", str(tariff), "--json"],
            capture_output=True, text=True, encoding="utf-8", check=False,
        )

    def test_ruled_models_score_at_frozen_rates(self):
        manifest = json.loads((AB_DIR / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["tariff_sha256"], file_sha256(AB_DIR / "tariff.json"),
                         "AM-40: the manifest must bind the priced tariff")
        with temporary_directory(prefix="ab-am40-models-") as tmp:
            for model, expected in (
                ("gpt-6.2-sol", 2.0 + 0.1 + 1.5 * 10.0),
                ("gpt-6.2-astra", 8.0 + 0.4 + 1.5 * 40.0),
                ("gemini-4-neon-high", 3.0 + 0.15 + 1.5 * 15.0),
                ("gemini-4-neon-xhigh", 3.0 + 0.15 + 1.5 * 15.0),
            ):
                with self.subTest(model=model):
                    store = write_store(Path(tmp) / model, reports={"unit.json": {
                        "run_started_ms": 1000, "model": model,
                        "usage": {"inputTokens": 2_000_000, "cachedInputTokens": 1_000_000,
                                  "outputTokens": 1_500_000},
                    }})
                    result = self.score(store)
                    self.assertEqual(result.returncode, 0,
                                     f"AM-40: {model} must price successfully: {result.stderr}")
                    metrics = json.loads(result.stdout)
                    self.assertAlmostEqual(metrics["priced_cost_usd"], expected)
                    self.assertEqual(metrics["unknown_usage"], [])

    def test_scorer_reports_provisional_tariff_rows(self):
        with temporary_directory(prefix="ab-am40-provenance-") as tmp:
            root = Path(tmp)
            tariff = root / "custom-tariff.json"
            write_json(tariff, {"models": {"sample-z": {"provisional": True},
                                          "sample-n": {"provisional": False},
                                          "sample-a": {"provisional": True}}})
            for path, models in (
                (AB_DIR / "tariff.json", ["gemini-4-neon-high", "gemini-4-neon-xhigh"]),
                (tariff, ["sample-a", "sample-z"]),
            ):
                with self.subTest(tariff=path.name):
                    result = self.score(root, path)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(json.loads(result.stdout).get("provisional_tariff_models"), models,
                                     "AM-40: score.py reports every provisional row in the given tariff")
