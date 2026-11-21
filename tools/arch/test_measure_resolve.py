"""R01-R13 amended resolution contract, exercised only through CLI subprocesses.

Rust snippets are independent input data; production internals are never imported.
"""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from uuid import uuid4


ARCH = Path(__file__).resolve().parent
MEASURE = ARCH / "measure.py"
REPOSITORY = ARCH.parent.parent
KEYS = (
    "version", "commit", "top_modules", "edges", "cycles", "fan_out",
    "domain_edges", "big_files", "pub_mods", "ignored", "group_skips",
    "private_service_background", "line_comments", "sccs", "uses", "bin_uses",
    "reexports",
)
EDGE_FIELDS = ("from", "to", "files", "test_only")
USE_FIELDS = ("from", "to", "file", "line", "symbol", "test_only", "via", "target_file")
BIN_FIELDS = ("file", "line", "module", "symbol")
REEXPORT_FIELDS = ("file", "line", "from", "to", "symbol")


class MeasureResolveContract(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.gettempdir()) / ("arch-resolve-" + uuid4().hex)
        self.root.mkdir()
        self.addCleanup(shutil.rmtree, self.root)

    def repo(self, files):
        repo = self.root / "input repo"
        for relative, text in {"src/lib.rs": "", **files}.items():
            path = repo / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8", newline="\n")
        return repo

    def invoke(self, repo, *, out=None):
        args = [sys.executable, str(MEASURE), "--repo", str(repo), "--json"]
        if out is not None:
            args.extend(("--out", str(out)))
        environment = os.environ.copy()
        environment["PYTHONDONTWRITEBYTECODE"] = "1"
        for key in list(environment):
            if key.startswith("GIT_"):
                environment.pop(key)
        environment["GIT_CONFIG_NOSYSTEM"] = "1"
        environment["GIT_CONFIG_GLOBAL"] = os.devnull
        environment["GIT_CEILING_DIRECTORIES"] = str(self.root)
        try:
            return subprocess.run(
                args, cwd=self.root, env=environment, capture_output=True,
                check=False, timeout=30,
            )
        except (OSError, subprocess.TimeoutExpired) as error:
            self.fail(f"CLI could not run: {error}")

    def measure(self, repo):
        result = self.invoke(repo)
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stderr, b"")
        try:
            metrics = json.loads(result.stdout.decode("utf-8"))
        except (UnicodeError, json.JSONDecodeError) as error:
            self.fail(f"stdout must contain a UTF-8 JSON object: {error}")
        self.assertIsInstance(metrics, dict)
        return metrics

    def rows(self, metrics, key):
        rows = metrics.get(key)
        self.assertIsInstance(rows, list, key)
        for row in rows:
            self.assertIsInstance(row, dict, key)
        return rows

    def edge(self, source, target, file, *, test_only=False):
        return {"from": source, "to": target, "files": [file], "test_only": test_only}

    def use(self, source, target, file, line, symbol, *, test_only=False,
            via="crate", target_file=None):
        return {
            "from": source, "to": target, "file": file, "line": line,
            "symbol": symbol, "test_only": test_only, "via": via,
            "target_file": target_file or f"src/{target}.rs",
        }

    def assert_unresolved(self, result, occurrences):
        self.assertEqual(result.returncode, 2, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stdout, b"")
        lines = result.stderr.decode("utf-8", "replace").splitlines()
        self.assertEqual(len(lines), len(occurrences), lines)
        for line, (location, path) in zip(lines, occurrences):
            self.assertTrue(line.startswith("measure: unresolved path "), line)
            self.assertIn(f"{location}: {path}:", line)
            self.assertTrue(line.rsplit(":", 1)[-1].strip(), line)

    def test_r01_super_nested_reaches_crate_root(self):
        """R01: two super segments in a::b resolve a -> c via super."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod c;\n",
            "src/a.rs": "mod b;\n",
            "src/a/b.rs": "fn f() { super::super::c::f(); }\n",
            "src/c.rs": "pub fn f() {}\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("a", "c", "src/a/b.rs")])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "c", "src/a/b.rs", 1, "c::f", via="super"),
        ])

    def test_r01_super_stays_inside_top_module(self):
        """R01: super::x in a::b stays in a and creates no edge."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod x;\n",
            "src/a.rs": "mod b; mod x {}\n",
            "src/a/b.rs": "use super::x;\n",
            "src/x.rs": "",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [])
        self.assertEqual(metrics.get("uses"), [])

    def test_r01_super_from_top_module(self):
        """R01: one super in a resolves a -> b."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n",
            "src/a.rs": "fn f() { super::b::f(); }\n", "src/b.rs": "",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("a", "b", "src/a.rs")])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "b", "src/a.rs", 1, "b::f", via="super"),
        ])

    def test_r01_super_above_root_is_error(self):
        """R01: a super chain above the crate root fails with a source location."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n",
            "src/a.rs": "\nfn f() { super::super::b::f(); }\n", "src/b.rs": "",
        })
        result = self.invoke(repo)
        self.assert_unresolved(result, [("src/a.rs:2", "super::super::b::f")])
        self.assertIn("climbs above the crate root", result.stderr.decode("utf-8"))

    def test_r02_inline_module_extends_path(self):
        """R02: an ordinary inline tests module extends a::b to a::b::tests."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod c;\n", "src/a.rs": "mod b;\n",
            "src/a/b.rs": "mod tests { use super::super::super::c; }\n",
            "src/c.rs": "",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("a", "c", "src/a/b.rs")])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "c", "src/a/b.rs", 1, "c", via="super"),
        ])

    def test_r02_cfg_test_inline_module(self):
        """R02: cfg(test) on an inline module marks its super use test-only."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod c;\n", "src/a.rs": "mod b;\n",
            "src/a/b.rs": "#[cfg(test)]\nmod tests { use super::super::super::c; }\n",
            "src/c.rs": "",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [
            self.edge("a", "c", "src/a/b.rs", test_only=True),
        ])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "c", "src/a/b.rs", 2, "c", via="super", test_only=True),
        ])

    def test_r03_path_attribute_uses_declared_module_path(self):
        """R03: a path target belongs to d::keys::accept and inherits cfg(test)."""
        repo = self.repo({
            "src/lib.rs": "pub mod d; pub mod e;\n", "src/d/mod.rs": "mod keys;\n",
            "src/d/keys.rs": '#[cfg(test)] #[path = "keys_accept.rs"] mod accept;\n',
            "src/d/keys_accept.rs": "fn f() { super::super::super::e::f(); }\n",
            "src/e.rs": "",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [
            self.edge("d", "e", "src/d/keys_accept.rs", test_only=True),
        ])
        self.assertEqual(metrics.get("uses"), [
            self.use("d", "e", "src/d/keys_accept.rs", 1, "e::f",
                     via="super", test_only=True),
        ])

    def test_r04_bin_lib_paths_have_exact_lines(self):
        """R04: lib-qualified binary calls produce bin rows at lines 9, 11, 12."""
        repo = self.repo({
            "Cargo.toml": '[package]\nname = "fixture"\n[lib]\nname = "axiom"\n',
            "src/lib.rs": "pub mod cli; pub mod desktop;\n",
            "src/cli.rs": "", "src/desktop.rs": "",
            "src/bin/chronos.rs": "\n" * 7 + (
                "fn main() {\n"
                "    axiom::cli::main(());\n"
                "\n"
                "    axiom::desktop::parse_options(());\n"
                "    axiom::desktop::run(());\n"
                "}\n"
            ),
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("bin_uses"), [
            {"file": "src/bin/chronos.rs", "line": line, "module": module, "symbol": symbol}
            for line, module, symbol in (
                (9, "cli", "cli::main"), (11, "desktop", "desktop::parse_options"),
                (12, "desktop", "desktop::run"),
            )
        ])
        self.assertEqual(metrics.get("edges"), [])
        self.assertEqual(metrics.get("uses"), [])

    def test_r04_main_group_produces_two_bin_rows(self):
        """R04: a lib-qualified group in src/main.rs has one bin row per leaf."""
        repo = self.repo({
            "Cargo.toml": '[lib]\nname = "axiom"\n',
            "src/lib.rs": "pub mod cli; pub mod desktop;\n",
            "src/cli.rs": "", "src/desktop.rs": "",
            "src/main.rs": "use axiom::{cli, desktop};\nfn main() {}\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("bin_uses"), [
            {"file": "src/main.rs", "line": 1, "module": module, "symbol": module}
            for module in ("cli", "desktop")
        ])
        self.assertEqual(metrics.get("edges"), [])

    def test_r04_bin_unknown_lib_path_is_error(self):
        """R04: an unresolved lib-qualified binary path is an error."""
        repo = self.repo({
            "Cargo.toml": '[lib]\nname = "axiom"\n',
            "src/bin/tool.rs": "fn main() { axiom::nope::f(); }\n",
        })
        self.assert_unresolved(self.invoke(repo), [("src/bin/tool.rs:1", "axiom::nope::f")])

    def test_r04_bin_without_manifest_is_error(self):
        """R04: binary roots require a readable library name from Cargo.toml."""
        repo = self.repo({"src/bin/tool.rs": "fn main() {}\n"})
        result = self.invoke(repo)
        self.assertEqual(result.returncode, 2, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stdout, b"")
        self.assertIn("Cargo.toml", result.stderr.decode("utf-8", "replace"))

    def test_r04_package_name_fallback_and_binary_module(self):
        """R04: package hyphens become underscores in a binary's declared module."""
        repo = self.repo({
            "Cargo.toml": '[package]\nname = "my-lib"\n',
            "src/lib.rs": "pub mod a;\n", "src/a.rs": "",
            "src/bin/tool/main.rs": "mod worker;\nfn main() {}\n",
            "src/bin/tool/worker.rs": "fn f() { ::my_lib::a::f(); crate::a::f(); }\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("bin_uses"), [
            {"file": "src/bin/tool/worker.rs", "line": 1, "module": "a", "symbol": "a::f"},
        ])
        self.assertEqual(metrics.get("edges"), [])

    def test_r04_explicit_bin_path(self):
        """R04: an explicit Cargo bin path outside src/bin is a binary root."""
        repo = self.repo({
            "Cargo.toml": (
                '[lib]\nname = "axiom"\n[[bin]]\nname = "tool"\npath = "app/entry.rs"\n'
            ),
            "src/lib.rs": "pub mod a;\n", "src/a.rs": "",
            "app/entry.rs": "fn main() { axiom::a::f(); }\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("bin_uses"), [
            {"file": "app/entry.rs", "line": 1, "module": "a", "symbol": "a::f"},
        ])
        self.assertEqual(metrics.get("edges"), [])

    def test_r05_real_repository_binary_uses(self):
        """R05: the real tree resolves and reports Chronos calls on lines 9, 11, 12."""
        metrics = self.measure(REPOSITORY)
        rows = self.rows(metrics, "bin_uses")
        for line, module, symbol in (
            (9, "cli", "cli::main"), (11, "desktop", "desktop::parse_options"),
            (12, "desktop", "desktop::run"),
        ):
            self.assertIn(
                {"file": "src/bin/chronos.rs", "line": line, "module": module, "symbol": symbol},
                rows,
            )

    def test_r06_root_reexports_resolve_aliases(self):
        """R06: root reexports resolve original symbols with via=root and crate rows."""
        repo = self.repo({
            "src/lib.rs": (
                "pub mod a;\npub mod b;\npub mod c;\n"
                "pub use b::Thing;\npub use crate::c::Other as Alias;\n"
            ),
            "src/a.rs": "use crate::Thing;\nuse crate::Alias;\n",
            "src/b.rs": "pub struct Thing;\n", "src/c.rs": "pub struct Other;\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [
            self.edge("a", "b", "src/a.rs"), self.edge("a", "c", "src/a.rs"),
        ])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "b", "src/a.rs", 1, "b::Thing", via="root"),
            self.use("a", "c", "src/a.rs", 2, "c::Other", via="root"),
        ])
        self.assertEqual(metrics.get("reexports"), [
            {"file": "src/lib.rs", "line": 4, "from": "crate", "to": "b", "symbol": "b::Thing"},
            {"file": "src/lib.rs", "line": 5, "from": "crate", "to": "c", "symbol": "c::Other"},
        ])

    def test_r07_module_public_reexport(self):
        """R07: a public module reexport contributes both an edge and a reexport row."""
        repo = self.repo({
            "src/lib.rs": "pub mod b; pub mod c;\n", "src/b.rs": "pub struct Thing;\n",
            "src/c/mod.rs": "pub use crate::b::Thing;\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("c", "b", "src/c/mod.rs")])
        self.assertEqual(metrics.get("reexports"), [
            {"file": "src/c/mod.rs", "line": 1, "from": "c", "to": "b", "symbol": "b::Thing"},
        ])

    def test_r07_private_import_is_not_reexport(self):
        """R07: a private module import contributes an edge but no reexport row."""
        repo = self.repo({
            "src/lib.rs": "pub mod b; pub mod c;\n", "src/b.rs": "pub struct Thing;\n",
            "src/c/mod.rs": "use crate::b::Thing;\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("c", "b", "src/c/mod.rs")])
        self.assertEqual(metrics.get("reexports"), [])

    def test_r08_all_unresolved_occurrences_are_reported(self):
        """R08: ordinary and grouped unknown paths each report file, line and path."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n", "src/a.rs": "",
            "src/b.rs": "fn f() { crate::missing::f(); }\nuse crate::{a, missing};\n",
        })
        self.assert_unresolved(self.invoke(repo), [
            ("src/b.rs:1", "crate::missing::f"), ("src/b.rs:2", "crate::missing"),
        ])

    def test_r08_unresolved_does_not_write_out(self):
        """R08: unresolved paths emit no stdout and never publish an --out file."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n", "src/a.rs": "",
            "src/b.rs": "fn f() { crate::missing::f(); }\nuse crate::{a, missing};\n",
        })
        output = self.root / "metrics.json"
        result = self.invoke(repo, out=output)
        self.assertFalse(output.exists(), "Unresolved paths must not publish --out")
        self.assert_unresolved(result, [
            ("src/b.rs:1", "crate::missing::f"), ("src/b.rs:2", "crate::missing"),
        ])

    def test_r08_root_items_are_not_unresolved_or_edges(self):
        """R08: crate-root functions, constants and exported macros resolve without edges."""
        repo = self.repo({
            "src/lib.rs": (
                "pub mod a;\npub fn helper() {}\npub const LIMIT: u32 = 1;\n"
                "#[macro_export] macro_rules! m { () => {}; }\n"
            ),
            "src/a.rs": (
                "mod nested { #[macro_export] macro_rules! nested_macro { () => {}; } }\n"
                "fn f() { crate::helper(); let _ = crate::LIMIT; crate::m!(); crate::nested_macro!(); }\n"
            ),
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [])
        self.assertEqual(metrics.get("uses"), [])

    def test_r09_cfg_test_region_makes_edge_test_only(self):
        """R09: an edge used only inside cfg(test) is test-only."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n", "src/b.rs": "",
            "src/a.rs": "#[cfg(test)] mod tests { use crate::b; }\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("a", "b", "src/a.rs", test_only=True)])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "b", "src/a.rs", 1, "b", test_only=True),
        ])

    def test_r09_production_use_keeps_test_row(self):
        """R09: a production use clears edge test_only while the test use stays true."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n", "src/b.rs": "",
            "src/a.rs": (
                "#[cfg(test)] mod tests { use crate::b; }\n"
                "fn f() { crate::b::f(); }\n"
            ),
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("a", "b", "src/a.rs")])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "b", "src/a.rs", 1, "b", test_only=True),
            self.use("a", "b", "src/a.rs", 2, "b::f"),
        ])

    def test_r09_test_function_is_test_only(self):
        """R09: a module-level #[test] function is a test-only region."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod c;\n", "src/c.rs": "",
            "src/a.rs": "#[test] fn t() { crate::c::f(); }\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("a", "c", "src/a.rs", test_only=True)])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "c", "src/a.rs", 1, "c::f", test_only=True),
        ])

    def test_r09_cfg_any_test_is_production(self):
        """R09: cfg(any(test, feature)) does not imply test-only."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod d;\n", "src/d.rs": "",
            "src/a.rs": '#[cfg(any(test, feature = "x"))] use crate::d;\n',
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("a", "d", "src/a.rs")])
        self.assertEqual(metrics.get("uses"), [self.use("a", "d", "src/a.rs", 1, "d")])

    def test_r09_cfg_all_test_is_test_only(self):
        """R09: cfg(all(test, unix)) implies test-only even on a bodyless item."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n", "src/b.rs": "",
            "src/a.rs": "#[cfg(all(test, unix))] use crate::b;\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [self.edge("a", "b", "src/a.rs", test_only=True)])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "b", "src/a.rs", 1, "b", test_only=True),
        ])

    def test_r09_test_only_file_inherits_to_descendants(self):
        """R09: cfg(test) on an external module propagates to it and its children."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b; pub mod c;\n",
            "src/a/mod.rs": "#[cfg(test)] mod accept;\n",
            "src/a/accept.rs": "mod deep;\nuse crate::b;\n",
            "src/a/accept/deep.rs": "use crate::c;\n", "src/b.rs": "", "src/c.rs": "",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("edges"), [
            self.edge("a", "b", "src/a/accept.rs", test_only=True),
            self.edge("a", "c", "src/a/accept/deep.rs", test_only=True),
        ])
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "b", "src/a/accept.rs", 2, "b", test_only=True),
            self.use("a", "c", "src/a/accept/deep.rs", 1, "c", test_only=True),
        ])

    def test_r10_three_node_cycle_is_scc_without_pair(self):
        """R10: a -> b -> c -> a has one SCC and no bidirectional cycles."""
        repo = self.repo({
            "src/lib.rs": "pub mod c; pub mod a; pub mod b;\n",
            "src/a.rs": "use crate::b;\n", "src/b.rs": "use crate::c;\n",
            "src/c.rs": "use crate::a;\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("cycles"), [])
        self.assertEqual(metrics.get("sccs"), [["a", "b", "c"]])

    def test_r10_pair_excludes_unrelated_chain(self):
        """R10: a two-node pair is the only SCC beside an unrelated chain."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b; pub mod c; pub mod d; pub mod e;\n",
            "src/a.rs": "use crate::b;\n", "src/b.rs": "use crate::a;\n",
            "src/c.rs": "use crate::d;\n", "src/d.rs": "use crate::e;\n", "src/e.rs": "",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("cycles"), [["a", "b"]])
        self.assertEqual(metrics.get("sccs"), [["a", "b"]])

    def test_r10_sccs_are_sorted_and_include_test_edges(self):
        """R10: SCC members and components are sorted, including test-only edges."""
        repo = self.repo({
            "src/lib.rs": "pub mod z; pub mod y; pub mod b; pub mod a;\n",
            "src/z.rs": "use crate::y;\n", "src/y.rs": "use crate::z;\n",
            "src/b.rs": "use crate::a;\n",
            "src/a.rs": "#[cfg(test)] use crate::b;\n",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("cycles"), [["a", "b"], ["y", "z"]])
        self.assertEqual(metrics.get("sccs"), [["a", "b"], ["y", "z"]])

    def test_r11_nested_group_leaf_symbols_and_lines(self):
        """R11: nested group leaves have their own token line, full symbol and target file."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod orch; pub mod bridge;\n",
            "src/a.rs": (
                "use crate::{\n"
                "    orch::{\n"
                "        events::{\n"
                "            self,\n"
                "            Event as E,\n"
                "        },\n"
                "        store::lock,\n"
                "    },\n"
                "    bridge,\n"
                "};\n"
            ),
            "src/orch/mod.rs": "pub mod events; pub mod store;\n",
            "src/orch/events.rs": "pub struct Event;\n",
            "src/orch/store.rs": "pub fn lock() {}\n", "src/bridge.rs": "",
        })
        metrics = self.measure(repo)
        self.assertEqual(metrics.get("uses"), [
            self.use("a", "bridge", "src/a.rs", 9, "bridge"),
            self.use("a", "orch", "src/a.rs", 4, "orch::events", target_file="src/orch/events.rs"),
            self.use("a", "orch", "src/a.rs", 5, "orch::events::Event", target_file="src/orch/events.rs"),
            self.use("a", "orch", "src/a.rs", 7, "orch::store::lock", target_file="src/orch/store.rs"),
        ])

    def test_r11_generic_arguments_end_path(self):
        """R11: a turbofish ends the reported symbol before generic arguments."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n", "src/a.rs": "pub struct Thing;\n",
            "src/b.rs": "fn f<T>() { crate::a::Thing::<T>::new(); }\n",
        })
        self.assertEqual(self.measure(repo).get("uses"), [
            self.use("b", "a", "src/b.rs", 1, "a::Thing"),
        ])

    def test_r11_glob_keeps_star_and_module_root_fallback(self):
        """R11: a glob keeps ::* and falls back to the top module's defining file."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n",
            "src/a/mod.rs": "pub mod events {}\n", "src/b.rs": "use crate::a::events::*;\n",
        })
        self.assertEqual(self.measure(repo).get("uses"), [
            self.use("b", "a", "src/b.rs", 1, "a::events::*", target_file="src/a/mod.rs"),
        ])

    def test_r11_alias_is_dropped(self):
        """R11: an as alias is excluded from the reported symbol."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b;\n", "src/a.rs": "pub struct Thing;\n",
            "src/b.rs": "use crate::a::Thing as Local;\n",
        })
        self.assertEqual(self.measure(repo).get("uses"), [
            self.use("b", "a", "src/b.rs", 1, "a::Thing"),
        ])

    def test_r11_uses_are_sorted_and_unique(self):
        """R11: uses are unique and ordered by from, to, file, line, symbol."""
        repo = self.repo({
            "src/lib.rs": "pub mod a; pub mod b; pub mod c;\n",
            "src/a.rs": "mod z;\nfn f() { crate::c::z(); crate::b::z(); crate::b::a(); crate::b::a(); }\n",
            "src/a/z.rs": "use crate::b;\n", "src/b.rs": "use crate::c;\n", "src/c.rs": "",
        })
        self.assertEqual(self.measure(repo).get("uses"), [
            self.use("a", "b", "src/a.rs", 2, "b::a"),
            self.use("a", "b", "src/a.rs", 2, "b::z"),
            self.use("a", "b", "src/a/z.rs", 1, "b"),
            self.use("a", "c", "src/a.rs", 2, "c::z"),
            self.use("b", "c", "src/b.rs", 1, "c"),
        ])

    def test_r12_top_level_key_order(self):
        """R12: the output has exactly the contract's seventeen keys in order."""
        self.assertEqual(tuple(self.measure(self.repo({}))), KEYS)

    def test_r12_edge_and_domain_edge_fields(self):
        """R12: edge and domain edge rows have exactly the ordered four fields."""
        repo = self.repo({
            "src/lib.rs": "pub mod orch; pub mod paper;\n",
            "src/orch.rs": "use crate::paper;\n", "src/paper.rs": "",
        })
        metrics = self.measure(repo)
        for key in ("edges", "domain_edges"):
            with self.subTest(rows=key):
                rows = self.rows(metrics, key)
                self.assertEqual(len(rows), 1)
                self.assertEqual(tuple(rows[0]), EDGE_FIELDS)
                self.assertIs(type(rows[0].get("test_only")), bool)

    def test_r12_use_bin_and_reexport_fields(self):
        """R12: uses, bin_uses and reexports have exactly their ordered fields."""
        repo = self.repo({
            "Cargo.toml": '[lib]\nname = "axiom"\n',
            "src/lib.rs": "pub mod a; pub mod b;\n", "src/a.rs": "pub struct Thing;\n",
            "src/b.rs": "pub use crate::a::Thing;\n",
            "src/main.rs": "fn main() { axiom::a::f(); }\n",
        })
        metrics = self.measure(repo)
        for key, fields in (("uses", USE_FIELDS), ("bin_uses", BIN_FIELDS),
                            ("reexports", REEXPORT_FIELDS)):
            with self.subTest(rows=key):
                rows = self.rows(metrics, key)
                self.assertEqual(len(rows), 1)
                self.assertEqual(tuple(rows[0]), fields)

    def test_r13_domain_edges_only_orch_or_bridge(self):
        """R13: cli -> research_program and desktop -> paper are not domain edges."""
        repo = self.repo({
            "src/lib.rs": (
                "pub mod cli; pub mod desktop; pub mod orch; pub mod bridge; "
                "pub mod research_program; pub mod paper;\n"
            ),
            "src/cli.rs": "use crate::research_program;\n",
            "src/desktop.rs": "use crate::paper;\n",
            "src/orch.rs": "use crate::research_program;\n",
            "src/bridge.rs": "use crate::paper;\n", "src/research_program.rs": "", "src/paper.rs": "",
        })
        metrics = self.measure(repo)
        edges = self.rows(metrics, "edges")
        self.assertEqual([(row.get("from"), row.get("to")) for row in edges], [
            ("bridge", "paper"), ("cli", "research_program"),
            ("desktop", "paper"), ("orch", "research_program"),
        ])
        domain_edges = self.rows(metrics, "domain_edges")
        self.assertEqual([(row.get("from"), row.get("to")) for row in domain_edges], [
            ("bridge", "paper"), ("orch", "research_program"),
        ])


class ImportedModuleContract(unittest.TestCase):
    setUp = MeasureResolveContract.setUp
    repo = MeasureResolveContract.repo
    invoke = MeasureResolveContract.invoke
    measure = MeasureResolveContract.measure
    def test_r2_module_import_symbols(self):
        for declaration in ("use crate::orch;", "use crate::{goal, orch};",
                            "use crate::orch as units;", "use crate::orch::{self};"):
            with self.subTest(declaration=declaration):
                alias = "units" if " as units" in declaration else "orch"
                repo = self.repo({"src/lib.rs": "pub mod a; pub mod orch; pub mod goal;",
                                  "src/a.rs": declaration + f"\nfn f(_: {alias}::Brief) {{ {alias}::store::load(); }}\n",
                                  "src/orch/mod.rs": "pub struct Brief; pub mod store;",
                                  "src/orch/store.rs": "pub fn load() {}", "src/goal.rs": ""})
                rows = self.measure(repo)["uses"]
                symbols = {row["symbol"] for row in rows if row["from"] == "a" and row["to"] == "orch"}
                self.assertTrue({"orch::Brief", "orch::store::load"} <= symbols,
                                f"R2-5: imported-module qualified symbols must be recorded: {declaration}: {symbols}")
                full = next(row for row in rows if row["symbol"] == "orch::store::load")
                self.assertEqual((full["file"], full["line"], full["target_file"]),
                                 ("src/a.rs", 2, "src/orch/store.rs"))

    def test_r2_alias_scope_and_test_metadata(self):
        repo = self.repo({"src/lib.rs": "pub mod a; pub mod orch; pub mod goal;",
                          "src/a.rs": "use crate::orch as unit;\nfn f() { unit::load(); }\n"
                          "#[cfg(test)] mod tests { use crate::goal as unit; fn f() { unit::load(); } }\n"
                          "mod other { fn f() { unit::external(); } }\n",
                          "src/orch.rs": "pub fn load() {}", "src/goal.rs": "pub fn load() {}"})
        rows = self.measure(repo)["uses"]
        self.assertTrue(any(row["symbol"] == "orch::load" and not row["test_only"] for row in rows),
                        "R2-5: parent module alias must resolve in its function")
        self.assertTrue(any(row["symbol"] == "goal::load" and row["test_only"] for row in rows),
                        "R2-5: nested module alias keeps its own target and test-only metadata")
        self.assertFalse(any("external" in row["symbol"] for row in rows),
                         "R2-5: module imports must not leak into child modules")


if __name__ == "__main__":
    unittest.main()
