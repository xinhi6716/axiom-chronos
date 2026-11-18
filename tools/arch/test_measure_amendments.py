"""Additional CLI checks for root imports, module overrides and deep SCCs."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from uuid import uuid4


MEASURE = Path(__file__).resolve().with_name("measure.py")


class MeasureAmendmentBoundaries(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.gettempdir()) / ("arch-amendments-" + uuid4().hex)
        self.root.mkdir()
        self.addCleanup(shutil.rmtree, self.root)
        self.repo = self.root / "repo"
        self.write("src/lib.rs", "")

    def write(self, file, text):
        path = self.repo / file
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="\n")

    def invoke(self, *extra):
        environment = os.environ.copy()
        environment["PYTHONDONTWRITEBYTECODE"] = "1"
        return subprocess.run(
            [sys.executable, str(MEASURE), "--repo", str(self.repo), "--json", *extra],
            capture_output=True, env=environment, check=False, timeout=30,
        )

    def metrics(self):
        result = self.invoke()
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        self.assertEqual(result.stderr, b"")
        return json.loads(result.stdout)

    def test_root_external_imports_resolve_without_lib_edges(self):
        self.write("src/lib.rs", (
            "pub mod a;\nuse std::sync::Arc;\n"
            "pub use external_crate::Thing as External;\n"
            "pub type Number = u32;\npub static mut COUNT: u32 = 0;\n"
        ))
        self.write("src/a.rs", "use crate::{self, Arc, External, Number, COUNT};\n")
        metrics = self.metrics()
        self.assertEqual(metrics["edges"], [])
        self.assertEqual(metrics["reexports"], [])

    def test_path_override_target_file_and_restricted_reexport(self):
        self.write("src/lib.rs", "pub mod a; pub mod b;\n")
        self.write("src/b.rs", '#[path = "b/renamed.rs"] pub mod inner;\n')
        self.write("src/b/renamed.rs", "pub struct Thing;\n")
        self.write("src/a.rs", (
            "#[cfg(not(test))] pub(in crate) use crate::b::inner::Thing;\n"
            "#[cfg(all(unix, test))] fn check() { super::b::inner::Thing; }\n"
        ))
        metrics = self.metrics()
        self.assertEqual(metrics["edges"], [
            {"from": "a", "to": "b", "files": ["src/a.rs"], "test_only": False},
        ])
        self.assertEqual([row["target_file"] for row in metrics["uses"]],
                         ["src/b/renamed.rs", "src/b/renamed.rs"])
        self.assertEqual([row["test_only"] for row in metrics["uses"]], [False, True])
        self.assertEqual(metrics["reexports"], [
            {"file": "src/a.rs", "line": 1, "from": "a", "to": "b", "symbol": "b::inner::Thing"},
        ])

    def test_dollar_crate_diagnostics_preserve_existing_output(self):
        self.write("src/lib.rs", "pub mod a;\n")
        self.write("src/a.rs", "$crate::missing::call();\ncrate::other::call();\n")
        output = self.root / "metrics.json"
        output.write_bytes(b"existing output\n")
        result = self.invoke("--out", str(output))
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, b"")
        self.assertEqual(output.read_bytes(), b"existing output\n")
        lines = result.stderr.decode().splitlines()
        self.assertEqual(len(lines), 2)
        self.assertIn("src/a.rs:1: $crate::missing::call:", lines[0])
        self.assertIn("src/a.rs:2: crate::other::call:", lines[1])

    def test_scc_exceeds_python_recursion_depth(self):
        modules = [f"m{i:04d}" for i in range(1100)]
        self.write("src/lib.rs", "".join(f"mod {module};\n" for module in modules))
        for i, module in enumerate(modules):
            self.write(f"src/{module}.rs", f"use crate::{modules[(i + 1) % len(modules)]};\n")
        metrics = self.metrics()
        self.assertEqual(metrics["sccs"], [modules])
        self.assertEqual(metrics["cycles"], [])


if __name__ == "__main__":
    unittest.main()
