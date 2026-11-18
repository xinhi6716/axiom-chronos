"""Propose council layers from amended measure.py JSON; standard library only.

Measurements are consumed, never reimplemented. Anchors, ownership and naming
heuristics are proposals. Graph algorithms use only the supplied edges and uses.
No source files are opened, and input argument paths never enter the report.
"""

import argparse
from collections import Counter, defaultdict
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import sys
import tempfile


USE_KEYS = ("file", "line", "symbol", "test_only", "via")
IDENTIFIER = re.compile(r"(?:r#)?[^\W\d]\w*\Z", re.UNICODE)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def text(value, label):
    require(isinstance(value, str) and bool(value) and not any(
        ord(char) < 32 for char in value), f"{label}: expected nonempty single-line string")
    return value


def identifier(value, label):
    text(value, label)
    require(IDENTIFIER.fullmatch(value) is not None, f"{label}: invalid identifier {value!r}")
    return value


def relative_path(value, label, directory=False):
    text(value, label)
    path = PurePosixPath(value)
    require(not path.is_absolute() and "\\" not in value and ":" not in value
            and not any(part in ("", ".", "..") for part in value.rstrip("/").split("/"))
            and (directory or not value.endswith("/")),
            f"{label}: expected repository-relative forward-slash path")
    return value


def fields(value, keys, label):
    require(isinstance(value, dict), f"{label}: expected object")
    for key in keys:
        require(key in value, f"{label}: missing {key}")


def array(value, label):
    require(isinstance(value, list), f"{label}: expected array")
    return value


def read_input(path, label):
    raw = path.read_bytes()
    value = json.loads(raw.decode("utf-8"))
    require(isinstance(value, dict), f"{label}: expected object")
    return value, hashlib.sha256(raw).hexdigest()


def components(modules, edges):
    """Return sorted SCCs of size at least two using iterative Kosaraju walks."""
    graph = {module: [] for module in modules}
    reverse = {module: [] for module in modules}
    for a, b in edges:
        graph[a].append(b)
        reverse[b].append(a)
    for adjacency in (graph, reverse):
        for neighbors in adjacency.values():
            neighbors.sort()
    seen, finish = set(), []
    for start in sorted(modules):
        if start in seen:
            continue
        seen.add(start)
        stack = [(start, iter(graph[start]))]
        while stack:
            node, neighbors = stack[-1]
            neighbor = next(neighbors, None)
            if neighbor is None:
                finish.append(node)
                stack.pop()
            elif neighbor not in seen:
                seen.add(neighbor)
                stack.append((neighbor, iter(graph[neighbor])))
    seen, result = set(), []
    for start in reversed(finish):
        if start in seen:
            continue
        seen.add(start)
        pending, group = [start], []
        while pending:
            node = pending.pop()
            group.append(node)
            for neighbor in reverse[node]:
                if neighbor not in seen:
                    seen.add(neighbor)
                    pending.append(neighbor)
        if len(group) >= 2:
            result.append(sorted(group))
    return sorted(result)


def validate_metrics(metrics):
    fields(metrics, ("edges", "sccs", "uses", "top_modules", "fan_out", "commit"), "metrics")
    if "version" in metrics:
        require(type(metrics["version"]) is int and metrics["version"] == 1,
                "metrics.version: expected 1")
    text(metrics["commit"], "metrics.commit")
    modules = array(metrics["top_modules"], "metrics.top_modules")
    for module in modules:
        identifier(module, "metrics.top_modules")
    require(len(set(modules)) == len(modules), "metrics.top_modules: duplicate module")
    module_set = set(modules)
    edges = {}
    for row in array(metrics["edges"], "metrics.edges"):
        fields(row, ("from", "to", "files", "test_only"), "metrics.edges row")
        a = identifier(row["from"], "edge.from")
        b = identifier(row["to"], "edge.to")
        require(a in module_set and b in module_set and a != b,
                f"edge {a}->{b}: expected distinct top modules")
        require((a, b) not in edges, f"edge {a}->{b}: duplicate")
        require(type(row["test_only"]) is bool, f"edge {a}->{b}: invalid test_only")
        files = array(row["files"], f"edge {a}->{b}.files")
        for file in files:
            relative_path(file, "edge.file")
        require(bool(files) and len(set(files)) == len(files), f"edge {a}->{b}: invalid files")
        edges[a, b] = row
    uses = defaultdict(list)
    identities, targets = set(), {}
    for row in array(metrics["uses"], "metrics.uses"):
        fields(row, ("from", "to", *USE_KEYS, "target_file"), "metrics.uses row")
        a = identifier(row["from"], "use.from")
        b = identifier(row["to"], "use.to")
        require((a, b) in edges, f"use {a}->{b}: missing edge")
        relative_path(row["file"], "use.file")
        relative_path(row["target_file"], "use.target_file")
        require(type(row["line"]) is int and row["line"] >= 1, "use.line: expected positive integer")
        require(type(row["test_only"]) is bool, "use.test_only: expected boolean")
        require(row["via"] in ("crate", "super", "root"), "use.via: expected crate, super or root")
        symbol = text(row["symbol"], "use.symbol")
        parts = symbol.split("::")
        require(parts[0] == b, f"use.symbol {symbol}: must start with {b}")
        for index, part in enumerate(parts):
            if part != "*" or index != len(parts) - 1:
                identifier(part, "use.symbol segment")
        identity = (a, b, row["file"], row["line"], symbol)
        require(identity not in identities, f"use {symbol}: duplicate occurrence")
        identities.add(identity)
        require(symbol not in targets or targets[symbol] == row["target_file"],
                f"use {symbol}: inconsistent target_file")
        targets[symbol] = row["target_file"]
        uses[a, b].append(row)
    for pair, edge in edges.items():
        rows = uses[pair]
        require(bool(rows), f"edge {pair[0]}->{pair[1]}: missing uses")
        require(set(edge["files"]) == {row["file"] for row in rows},
                f"edge {pair[0]}->{pair[1]}: files disagree with uses")
        require(edge["test_only"] == all(row["test_only"] for row in rows),
                f"edge {pair[0]}->{pair[1]}: test_only disagrees with uses")
        rows.sort(key=lambda row: (row["file"], row["line"], row["symbol"]))
    groups = []
    for group in array(metrics["sccs"], "metrics.sccs"):
        array(group, "metrics.sccs group")
        for module in group:
            identifier(module, "metrics.sccs module")
            require(module in module_set, f"metrics.sccs: unknown module {module}")
        require(len(group) >= 2 and len(set(group)) == len(group), "metrics.sccs: invalid group")
        groups.append(sorted(group))
    require(sorted(groups) == components(modules, edges), "metrics.sccs: inconsistent with edges")
    cycles = sorted([a, b] for a, b in edges if a < b and (b, a) in edges)
    if "cycles" in metrics:
        actual = []
        for pair in array(metrics["cycles"], "metrics.cycles"):
            array(pair, "metrics.cycles pair")
            require(len(pair) == 2, "metrics.cycles: expected pair")
            for module in pair:
                identifier(module, "metrics.cycles module")
            actual.append(sorted(pair))
        require(sorted(actual) == cycles, "metrics.cycles: inconsistent with edges")
    fan_out = metrics["fan_out"]
    require(isinstance(fan_out, dict), "metrics.fan_out: expected object")
    current = defaultdict(set)
    for a, b in edges:
        current[a].add(b)
    for module, targets in fan_out.items():
        require(module in module_set, f"metrics.fan_out: unknown module {module}")
        array(targets, f"metrics.fan_out.{module}")
        for target in targets:
            identifier(target, f"metrics.fan_out.{module} target")
            require(target in module_set, f"metrics.fan_out.{module}: unknown target {target}")
        require(targets == sorted(set(targets)),
                f"metrics.fan_out.{module}: expected sorted unique targets")
        require(targets == sorted(current[module]),
                f"metrics.fan_out.{module}: targets disagree with edges")
    missing = sorted(current.keys() - fan_out.keys())
    require(not missing, f"metrics.fan_out: missing outgoing modules {', '.join(missing)}")
    return sorted(modules), edges, uses, cycles, sorted(groups)


def validate_anchors(anchors, modules):
    fields(anchors, ("version", "source", "layers"), "anchors")
    require(type(anchors["version"]) is int and anchors["version"] == 1, "anchors.version: expected 1")
    text(anchors["source"], "anchors.source")
    ranks, levels = {}, set()
    layers = []
    for row in array(anchors["layers"], "anchors.layers"):
        fields(row, ("layer", "name", "modules"), "anchors.layers row")
        level = row["layer"]
        require(type(level) is int and level not in levels, "anchors.layer: expected unique integer")
        levels.add(level)
        text(row["name"], "anchors.name")
        for module in array(row["modules"], "anchors.modules"):
            identifier(module, "anchors.module")
            require(module not in ranks, f"anchors: duplicate module {module}")
            require(module in modules, f"anchors: unknown module {module}")
            ranks[module] = level
        layers.append({key: row[key] for key in ("layer", "name", "modules")})
    missing = sorted(set(modules) - ranks.keys())
    require(not missing, f"anchors: missing modules {', '.join(missing)}")
    return sorted(layers, key=lambda row: row["layer"]), ranks


def validate_owners(owners):
    if owners is None:
        return {}
    fields(owners, ("version", "source", "modules"), "owners")
    require(type(owners["version"]) is int and owners["version"] == 1, "owners.version: expected 1")
    text(owners["source"], "owners.source")
    require(isinstance(owners["modules"], dict), "owners.modules: expected object")
    for owner, paths in owners["modules"].items():
        text(owner, "owners.module id")
        require("|" not in owner, "owners.module id: cannot contain |")
        for path in array(paths, f"owners.modules.{owner}"):
            relative_path(path, "owners.path", directory=True)
    return owners["modules"]


def file_owner(file, owners):
    """Exact files beat directories, longer directory prefixes win, ties join sorted IDs."""
    matches = []
    for owner, paths in owners.items():
        for path in paths:
            if path == file or (path.endswith("/") and file.startswith(path)):
                matches.append(((not path.endswith("/"), len(path)), owner))
    if not matches:
        return "arch-layers", "unowned"
    best = max(score for score, _ in matches)
    return "|".join(sorted({owner for score, owner in matches if score == best})), "owners"


def proposal_owner(rows, break_side, owners):
    """Vote once per non-test source file, or per distinct symbol's target when moving down.

    The most frequent file-owner wins; tied winning IDs are sorted and joined.
    No eligible file or no ownership match yields arch-layers/unowned.
    """
    if break_side == "from":
        files = sorted({row["file"] for row in rows if not row["test_only"]})
    else:
        files = [file for _, file in sorted({(row["symbol"], row["target_file"]) for row in rows})]
    votes = Counter(file_owner(file, owners) for file in files)
    if not votes:
        return "arch-layers", "unowned"
    winners = sorted(key for key, count in votes.items() if count == max(votes.values()))
    owner = "|".join(sorted({part for name, _ in winners for part in name.split("|")}))
    source = "unowned" if all(source == "unowned" for _, source in winners) else "owners"
    return owner, source


def type_or_constant(symbol):
    """A CamelCase or UPPER_CASE last segment is treated as a type or constant."""
    return re.fullmatch(r"(?:[A-Z][a-zA-Z0-9]*|[A-Z][A-Z0-9_]*)", symbol.split("::")[-1]) is not None


def snake_symbol(symbol):
    """A lowercase identifier with optional underscore segments is a function candidate."""
    return re.fullmatch(r"[a-z][a-z0-9]*(?:_[a-z0-9]+)*", symbol.split("::")[-1]) is not None


def move_test(rows):
    """When every use is test_only, move the test to the higher module or tests/."""
    return all(row["test_only"] for row in rows)


def move_down(symbols):
    """When every last segment is CamelCase or UPPER_CASE, move items below from, to base."""
    return all(type_or_constant(symbol) for symbol in symbols)


def seam_trait(symbols):
    """A module-alone symbol or at least three distinct snake_case function paths needs a seam."""
    return any("::" not in symbol for symbol in symbols) or len({
        symbol for symbol in symbols if "::" in symbol and snake_symbol(symbol)
    }) >= 3


def pass_as_data():
    """If no earlier rule fires, break the from side by passing data; no sink is selected."""
    return "pass as data", "from", None, "Fallback rule: pass data across the from-side boundary."


def choose_method(rows, symbols):
    if move_test(rows):
        return "move test", "from", None, "Every-use-test rule: move tests to the higher module or tests/."
    if move_down(symbols):
        return "move down", "to", "base", "All-type-or-constant rule: move target items below the source into base."
    if seam_trait(symbols):
        return "seam trait", "from", "seams", "Module-alone-or-three-functions rule: introduce a from-side seam trait."
    return pass_as_data()


def scaffold_candidates(upward, uses):
    """A symbol named by at least two distinct lower modules is a shared-types scaffold.

    Type/constant and snake_case candidates land in base at stage S2; other
    spellings remain candidates with no selected destination.
    """
    named = defaultdict(list)
    for edge in upward:
        for row in uses[edge["from"], edge["to"]]:
            named[row["symbol"]].append(row)
    result = []
    for symbol, rows in sorted(named.items()):
        modules = sorted({row["from"] for row in rows})
        if len(modules) >= 2:
            result.append({
                "symbol": symbol, "target_file": rows[0]["target_file"],
                "named_by_modules": modules,
                "named_by_files": sorted({row["file"] for row in rows}),
                "destination": "base" if type_or_constant(symbol) or snake_symbol(symbol) else None,
                "landed_by": "shared-types",
            })
    return result


def greedy_order(modules, edges):
    """Weighted Eades-Lin-Smyth: peel sinks, sources, then maximum out-minus-in.

    Lexical ties choose the smallest module. Reverse the usual source-first
    order so dependency sinks have low layer positions and forward edges are up.
    Only non-test edges participate, weighted by their full use counts.
    """
    remaining, left, right = set(modules), [], []
    while remaining:
        incoming = Counter()
        outgoing = Counter()
        for edge in edges:
            a, b = edge["from"], edge["to"]
            if a in remaining and b in remaining:
                weight = len(edge["uses"])
                outgoing[a] += weight
                incoming[b] += weight
        sinks = sorted(module for module in remaining if not outgoing[module])
        sources = sorted(module for module in remaining if not incoming[module])
        if sinks:
            node = sinks[0]
            right.append(node)
        elif sources:
            node = sources[0]
            left.append(node)
        else:
            node = min(remaining, key=lambda module: (incoming[module] - outgoing[module], module))
            left.append(node)
        remaining.remove(node)
    return right + list(reversed(left))


def build_report(metrics, anchors, owners, hashes):
    modules, indexed, uses, cycles, sccs = validate_metrics(metrics)
    layers, ranks = validate_anchors(anchors, modules)
    owners = validate_owners(owners)
    edges = []
    for (a, b), edge in sorted(indexed.items()):
        edges.append({
            "from": a, "to": b, "from_layer": ranks[a], "to_layer": ranks[b],
            "direction": "up" if ranks[a] < ranks[b] else "same" if ranks[a] == ranks[b] else "down",
            "test_only": edge["test_only"], "files": sorted(edge["files"]),
            "uses": [{key: row[key] for key in USE_KEYS} for row in uses[a, b]],
        })
    by_pair = {(edge["from"], edge["to"]): edge for edge in edges}
    pairs = []
    for a, b in cycles:
        pairs.append({
            "a": a, "b": b, "a_layer": ranks[a], "b_layer": ranks[b],
            "up": f"{a}->{b}" if ranks[a] < ranks[b] else f"{b}->{a}" if ranks[b] < ranks[a] else None,
            "a_to_b": {key: by_pair[a, b][key] for key in ("test_only", "uses")},
            "b_to_a": {key: by_pair[b, a][key] for key in ("test_only", "uses")},
        })
    up_edges = sorted((edge for edge in edges if edge["direction"] == "up"),
                      key=lambda edge: (edge["from_layer"], edge["from"], edge["to"]))
    sinks = scaffold_candidates(up_edges, uses)
    shared = {row["symbol"]: row for row in sinks}
    upward = []
    for edge in up_edges:
        a, b = edge["from"], edge["to"]
        symbols = sorted({row["symbol"] for row in edge["uses"]})
        method, side, sink, rationale = choose_method(uses[a, b], symbols)
        owner, source = proposal_owner(uses[a, b], side, owners)
        scaffold = any(symbol in shared for symbol in symbols)
        if any(shared[symbol]["destination"] == "base" for symbol in symbols if symbol in shared):
            sink = "base"
        if scaffold:
            rationale = rationale.rstrip(".") + "; the shared-symbol rule also proposes a shared-types scaffold."
        upward.append({
            "from": a, "to": b, "from_layer": ranks[a], "to_layer": ranks[b],
            "test_only": edge["test_only"], "files": edge["files"],
            "symbols": symbols, "uses": edge["uses"],
            "proposal": {"break_side": side, "method": method, "owner": owner,
                         "owner_source": source, "scaffold_sink": scaffold,
                         "sink": sink, "rationale": rationale},
        })
    same = [edge for edge in edges if edge["direction"] == "same"]
    non_test = [edge for edge in edges if not edge["test_only"]]
    summary = {
        "top_modules": len(modules), "edges": len(edges),
        "test_only_edges": sum(edge["test_only"] for edge in edges),
        "pairs": len(pairs), "sccs": [len(group) for group in sccs],
        "upward_edges": len(upward), "upward_uses": sum(len(edge["uses"]) for edge in upward),
        "upward_test_only_edges": sum(edge["test_only"] for edge in upward),
        "same_layer_edges": len(same), "down_edges": sum(edge["direction"] == "down" for edge in edges),
    }
    fan_out = {}
    for a in sorted({edge["from"] for edge in edges}):
        outgoing = [edge for edge in edges if edge["from"] == a]
        fan_out[a] = {"current": len(outgoing),
                      "after_breaks": sum(edge["direction"] != "up" for edge in outgoing)}
    order = [{"step": 1, "kind": "scaffold sinks", "owner": "shared-types",
              "edges": sorted(f'{edge["from"]}->{edge["to"]}' for edge in upward
                              if edge["proposal"]["scaffold_sink"])}]
    owned = defaultdict(list)
    for edge in upward:
        owned[edge["proposal"]["owner"]].append(edge)
    for owner in sorted(owned, key=lambda name: (min(edge["from_layer"] for edge in owned[name]), name)):
        order.append({"step": len(order) + 1, "kind": "edge breaks", "owner": owner,
                      "edges": sorted(f'{edge["from"]}->{edge["to"]}' for edge in owned[owner])})
    order.append({"step": len(order) + 1, "kind": "close", "owner": "arch-close", "edges": []})
    greedy = greedy_order(modules, non_test)
    positions = {module: index for index, module in enumerate(greedy)}
    greedy_up = [edge for edge in non_test if positions[edge["from"]] < positions[edge["to"]]]
    return {
        "version": 1, "commit": metrics["commit"], "inputs": hashes,
        "provenance": {
            "tested": ["commit", "inputs", "summary.top_modules", "summary.edges",
                       "summary.test_only_edges", "summary.pairs", "summary.sccs",
                       "edges.from", "edges.to", "edges.test_only", "edges.files", "edges.uses",
                       "pairs.a_to_b", "pairs.b_to_a", "sccs", "sccs_non_test", "fan_out.current"],
            "proposed": ["layers", "summary.upward_edges", "summary.upward_uses",
                         "summary.upward_test_only_edges", "summary.same_layer_edges", "summary.down_edges",
                         "edges.from_layer", "edges.to_layer", "edges.direction",
                         "pairs.a_layer", "pairs.b_layer", "pairs.up", "same_layer_sccs", "upward", "same_layer_edges",
                         "scaffold_sinks", "fan_out", "order", "alternatives"],
            "note": "[tested] is computed by tested code from measure.py output; [proposed] is a heuristic proposal for council round 2, including all anchor-dependent counts.",
        },
        "summary": summary, "layers": layers, "edges": edges, "pairs": pairs, "sccs": sccs,
        "sccs_non_test": components(modules, ((edge["from"], edge["to"]) for edge in non_test)),
        "same_layer_sccs": components(modules, ((edge["from"], edge["to"]) for edge in same)),
        "upward": upward, "same_layer_edges": same, "scaffold_sinks": sinks,
        "fan_out": fan_out, "order": order,
        "alternatives": [
            {"name": "anchored", "upward_edges": summary["upward_edges"], "upward_uses": summary["upward_uses"]},
            {"name": "greedy feedback-arc-set", "order": greedy, "upward_edges": len(greedy_up),
             "upward_uses": sum(len(edge["uses"]) for edge in greedy_up)},
        ],
    }


def cell(value):
    if value is None:
        return "—"
    if isinstance(value, bool):
        return str(value).lower()
    if isinstance(value, list):
        return "; ".join(cell(item) for item in value) or "—"
    return str(value).replace("&", "&amp;").replace("<", "&lt;").replace(
        ">", "&gt;").replace("|", "&#124;").replace("\n", " ")


def evidence(rows):
    return [f'{row["file"]}:{row["line"]} {row["symbol"]}' +
            (" [test]" if row["test_only"] else "") for row in rows]


def apply_ruling(report, metrics, rules):
    import ratchet
    metadata = ratchet.attach_rules(metrics, ratchet.view(metrics), rules)
    indexed = {(row["from"], row["to"]): row for row in rules["upward"]}
    require(all((row["from"], row["to"]) in indexed for row in report["upward"]),
            "measured upward edge is absent from the council ruling")
    for row in report["upward"]:
        row["ruling"] = indexed[row["from"], row["to"]]
    for module, targets in metadata["fan_out_targets"].items():
        report["fan_out"][module] = {"current": len(metrics["fan_out"].get(module, [])),
                                     "after_breaks": len(targets), "targets": targets}
    report["ruling"] = {"source": rules.get("source", "council ruling"),
                         "upward": rules["upward"], "fan_out_additions": rules.get("fan_out_additions", {}),
                         "fan_out_targets": metadata["fan_out_targets"],
                         "projection": "Remove the 24 ruled upward edges, then union the explicit base/seams and moved-code targets. Count every distinct target, including base and seams; retain all other measured edges."}
    report["provenance"]["note"] += " Ruling metadata overrides heuristic owners/methods; fan-out.after_breaks uses explicit ruled-break projections."
    return report


def markdown(report):
    lines = ["# Architecture layer proposal", "", f'[tested] Commit: {report["commit"]}', "",
             "[tested] = computed by tested code from measure.py output.",
             "[proposed] = heuristic proposal for council round 2.", "",
             "Anchor-dependent directions/counts and ownership are proposed; underlying use evidence is tested.", "",
             "## Provenance and heuristic legend", ""]
    for function in (type_or_constant, snake_symbol, move_test, move_down, seam_trait,
                     pass_as_data, file_owner, proposal_owner, scaffold_candidates, greedy_order):
        lines.append(f'[proposed] **{function.__name__}**: {" ".join(function.__doc__.split())}')
    lines.extend(["", "[proposed] Method rules run in order: move test, move down, seam trait, pass as data; the scaffold rule then adjusts the sink.",
                  "[proposed] Source ownership counts distinct non-test files; test-only breaks with no eligible files are unowned. owner_source is owners when any winning vote is mapped, otherwise unowned.",
                  "[proposed] Ordering: edges by (from, to); upward by (from_layer, from, to); uses by (file, line, symbol); SCCs lexically; sinks by symbol; owner steps by (lowest from_layer, owner). Anchored module order is retained.", ""])

    def table(title, headers, rows, tag="proposed", row_tags=None):
        lines.extend([f"## {title}", ""])
        lines.append("<table>")
        lines.append("<thead><tr>" + "".join(
            f"<th>{cell(header)}</th>" for header in ["Provenance [" + tag + "]", *headers]
        ) + "</tr></thead>")
        lines.append("<tbody>")
        for index, row in enumerate(rows):
            row_tag = row_tags[index] if row_tags else tag
            lines.append(f"<tr><td>[{row_tag}]</td>" + "".join(
                f"<td>{cell(item)}</td>" for item in row
            ) + "</tr>")
        lines.extend(["</tbody>", "</table>"])
        if not rows:
            lines.append(f"[{tag}] None.")
        lines.append("")

    measured_summary = {"top_modules", "edges", "test_only_edges", "pairs", "sccs"}
    if "ruling" in report:
        lines.extend(["## Council round 2 ruling", "", report["ruling"]["source"], "",
                      "This table governs owners and methods; heuristic proposal columns below remain diagnostic only.", "",
                      report["ruling"]["projection"], ""])
        table("Ruled upward edges", ["Edge", "Importer owners", "Side", "Method", "Full symbols [tested]"], [
            (f'{row["from"]} → {row["to"]}', row["ruling"]["owners"], row["ruling"]["break_side"],
             row["ruling"]["method"], row["symbols"]) for row in report["upward"]], tag="ruled")
        table("Ruled fan-out projection", ["Module", "Target count", "All targets (including base/seams)"], [
            (module, len(targets), targets) for module, targets in report["ruling"]["fan_out_targets"].items()], tag="ruled")
    table("Summary", ["Metric", "Value"], list(report["summary"].items()), row_tags=[
        "tested" if key in measured_summary else "proposed" for key in report["summary"]])
    table("Layers", ["Layer", "Name", "Modules"], [
        (row["layer"], row["name"], row["modules"]) for row in report["layers"]])
    table("Bidirectional pairs", ["Pair", "Layers", "Up", "a → b [tested]", "b → a [tested]"], [
        (f'{row["a"]} ↔ {row["b"]}', f'{row["a_layer"]}, {row["b_layer"]}', row["up"],
         evidence(row["a_to_b"]["uses"]), evidence(row["b_to_a"]["uses"])) for row in report["pairs"]])
    table("SCCs", ["Graph", "Components"], [
        ("All edges [tested]", [", ".join(group) for group in report["sccs"]]),
        ("Non-test edges [tested]", [", ".join(group) for group in report["sccs_non_test"]]),
        ("Same-layer edges", [", ".join(group) for group in report["same_layer_sccs"]]),
    ], row_tags=["tested", "tested", "proposed"])
    table("Upward edges", ["Edge", "Layers", "Test only [tested]", "Locations [tested]",
                           "Symbols [tested]", "Break side", "Method", "Owner", "Sink", "Rationale"], [
        (f'{row["from"]} → {row["to"]}', f'{row["from_layer"]} → {row["to_layer"]}', row["test_only"],
         sorted({f'{use["file"]}:{use["line"]}' for use in row["uses"]}), row["symbols"],
         row["proposal"]["break_side"], row["proposal"]["method"], row["proposal"]["owner"],
         row["proposal"]["sink"], row["proposal"]["rationale"]) for row in report["upward"]])
    table("Same-layer edges", ["Edge", "Layer", "Test only [tested]", "Files [tested]", "Uses [tested]"], [
        (f'{row["from"]} → {row["to"]}', row["from_layer"], row["test_only"], row["files"], len(row["uses"]))
        for row in report["same_layer_edges"]])
    table("Scaffold sink candidates", ["Symbol [tested]", "Target file [tested]", "Named by modules [tested]",
                                       "Named by files [tested]", "Destination", "Landed by"], [
        tuple(row[key] for key in ("symbol", "target_file", "named_by_modules", "named_by_files", "destination", "landed_by"))
        for row in report["scaffold_sinks"]])
    table("Fan-out", ["Module", "Current [tested]", "After breaks"], [
        (module, counts["current"], counts["after_breaks"]) for module, counts in report["fan_out"].items()])
    table("Proposed order", ["Step", "Kind", "Owner", "Edges"], [
        (row["step"], row["kind"], row["owner"], row["edges"]) for row in report["order"]])
    table("Alternatives", ["Name", "Upward edges", "Upward uses", "Order"], [
        (row["name"], row["upward_edges"], row["upward_uses"], row.get("order")) for row in report["alternatives"]])
    lines.extend(["[proposed] Anchored counts include test-only edges; the greedy comparison excludes test-only edges, uses full use counts as weights, and assigns each module position as its layer. Neither ordering is an optimality claim.",
                  "", "## Appendix: every cross-module edge", ""])
    for edge in report["edges"]:
        lines.extend([f'### [tested] {edge["from"]} → {edge["to"]}', ""])
        lines.extend(f"- [tested] {use}" for use in evidence(edge["uses"]))
        lines.append("")
    return "\n".join(lines)


def check_outputs(inputs, outputs):
    resolved = [path.resolve() for path in inputs + outputs]
    for index in range(len(inputs), len(resolved)):
        for earlier in range(index):
            same = resolved[index] == resolved[earlier]
            if resolved[index].exists() and resolved[earlier].exists():
                same = same or os.path.samefile(resolved[index], resolved[earlier])
            require(not same, "output paths must be distinct from each other and all inputs")


def write_outputs(outputs):
    """Stage UTF-8/LF files beside their destinations, then atomically replace each file."""
    pending = []
    try:
        for path, content in outputs:
            path.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", newline="\n",
                                             dir=path.parent, prefix=f".{path.name}.",
                                             suffix=".tmp", delete=False) as stream:
                temporary = Path(stream.name)
                pending.append((temporary, path))
                stream.write(content)
        for temporary, path in pending:
            os.replace(temporary, path)
    finally:
        for temporary, _ in pending:
            temporary.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--metrics", required=True, type=Path)
    parser.add_argument("--anchors", type=Path, default=Path(__file__).with_name("layers_anchor.json"))
    parser.add_argument("--owners", type=Path)
    parser.add_argument("--rules", type=Path)
    parser.add_argument("--out-json", required=True, type=Path)
    parser.add_argument("--out-md", required=True, type=Path)
    args = parser.parse_args()
    try:
        inputs = [args.metrics, args.anchors] + ([args.owners] if args.owners else []) + ([args.rules] if args.rules else [])
        check_outputs(inputs, [args.out_json, args.out_md])
        metrics, metrics_hash = read_input(args.metrics, "metrics")
        anchors, anchors_hash = read_input(args.anchors, "anchors")
        owners, owners_hash = read_input(args.owners, "owners") if args.owners else (None, None)
        report = build_report(metrics, anchors, owners, {
            "metrics_sha256": metrics_hash, "anchors_sha256": anchors_hash, "owners_sha256": owners_hash,
        })
        if args.rules:
            rules, rules_hash = read_input(args.rules, "rules")
            require(rules.get("layers") == report["layers"], "rules and anchors must have the same layers")
            report = apply_ruling(report, metrics, rules)
            report["inputs"]["rules_sha256"] = rules_hash
        write_outputs([(args.out_json, json.dumps(report, ensure_ascii=False, indent=2) + "\n"),
                       (args.out_md, markdown(report))])
    except (ValueError, OSError, UnicodeError) as error:
        print(f"layers: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
