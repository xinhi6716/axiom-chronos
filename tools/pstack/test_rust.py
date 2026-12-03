"""Compatibility entry point for the mandated PY(tools/pstack) acceptance command.

All Pstack checks and assertions live in the Rust test target.
"""
import os
from pathlib import Path
import subprocess
import unittest


class RustPstackAcceptance(unittest.TestCase):
    def test_rust_upstream_contract(self):
        repo = Path(__file__).resolve().parents[2]
        result = subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--no-fail-fast",
             "--test", "pstack_drift", "fixture_upstream_"],
            cwd=repo, capture_output=True, text=True, env=os.environ.copy(),
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("test result: ok. 3 passed; 0 failed", result.stdout)