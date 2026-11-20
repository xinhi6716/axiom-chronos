"""Baseline validation and monotonic structural debt checks for measure.py."""

import re


KEYS = ("version", "commit", "cycles", "sccs", "domain_edges", "big_files", "fan_out")
GUARDED = ("desktop", "cli", "orch", "bridge")
REASONS = {
    "new_pair": (
        "a new bidirectional dependency fuses two modules so neither can be layered, split or tested alone (A20 S1)",
        "remove one direction: move the shared item down to base or seams, add a seam trait, or pass the value as data"),
    "scc_join": (
        "a growing strongly connected component prevents its modules from being layered, split or tested alone (A20 S1)",
        "break the cycle: move shared items down to base or seams, add a seam trait, or pass values as data"),
    "domain_edge": (
        "orchestration and bridge code must not gain dependencies on research domain modules (A20 Pstack)",
        "move domain work to its domain module and call it through a seam trait or pass data"),
    "big_file": (
        "a new source file over 1000 lines concentrates responsibilities and makes changes harder to review (D5)",
        "split the file into focused modules so each source file has at most 1000 lines"),
    "fan_out": (
        "a growing host or orchestration dependency set increases coupling and the scope of changes (E1)",
        "remove the new dependency by moving shared items down, adding a seam trait, or passing data"),
}
RULE_KEYS = ("layers", "upward", "fan_out_targets")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def strings(value):
    return isinstance(value, list) and all(isinstance(item, str) and item for item in value)


def validate(value):
    require(isinstance(value, dict), "baseline must be an object")
    require(all(key in value for key in KEYS), "baseline is missing a required view key")
    require(type(value["version"]) is int and value["version"] == 1, "baseline version must be 1")
    require(isinstance(value["commit"], str) and re.fullmatch(r"[0-9a-f]{40}", value["commit"]),
            "baseline needs a known 40-digit commit")
    for key in ("cycles", "sccs"):
        require(isinstance(value[key], list) and all(strings(row) and len(row) >= 2
                and (key != "cycles" or len(row) == 2) for row in value[key]), f"invalid {key}")
    for key in ("domain_edges", "big_files"):
        require(isinstance(value[key], list), f"invalid {key}")
        for row in value[key]:
            require(isinstance(row, dict), f"invalid {key} row")
            if key == "domain_edges":
                require(all(isinstance(row.get(k), str) and row[k] for k in ("from", "to"))
                        and strings(row.get("files")), "invalid domain edge")
            else:
                require(isinstance(row.get("path"), str) and row["path"]
                        and type(row.get("lines")) is int and row["lines"] > 1000, "invalid big file")
    require(isinstance(value["fan_out"], dict) and all(isinstance(k, str) and strings(v)
            for k, v in value["fan_out"].items()), "invalid fan_out")
    if any(key in value for key in RULE_KEYS):
        require(all(key in value for key in RULE_KEYS), "incomplete ruled baseline metadata")
        require(isinstance(value["layers"], list) and all(isinstance(layer, dict)
                and strings(layer.get("modules")) for layer in value["layers"]), "invalid layers")
        modules = {module for layer in value["layers"] for module in layer["modules"]}
        validate_rules(value, modules)
        targets = value["fan_out_targets"]
        require(isinstance(targets, dict) and set(targets) == modules
                and all(strings(row) and set(row) <= modules - {module}
                        for module, row in targets.items()), "invalid fan_out_targets")
    return value


def view(metrics):
    value = {key: metrics[key] for key in KEYS}
    value["domain_edges"] = [{key: row[key] for key in ("from", "to", "files")}
                             for row in metrics["domain_edges"]]
    return value


def violations(metrics, old):
    result = []

    def add(rule, modules, files):
        result.append((rule, list(modules) if rule in ("fan_out", "domain_edge") else sorted(modules),
                       sorted(set(files)), *REASONS[rule]))

    def edge_files(predicate):
        return [file for edge in metrics["edges"] if predicate(edge) for file in edge["files"]]

    for pair in metrics["cycles"]:
        if pair not in old["cycles"]:
            add("new_pair", pair, edge_files(lambda e: {e["from"], e["to"]} == set(pair)))
    for group in metrics["sccs"]:
        nodes = set(group)
        if any(nodes <= set(previous) for previous in old["sccs"]):
            continue
        candidates = sorted((nodes & set(previous) for previous in old["sccs"]),
                            key=lambda overlap: (-len(overlap), sorted(overlap)))
        joined = nodes - (candidates[0] if candidates else set())
        add("scc_join", joined, edge_files(lambda e: e["from"] in nodes and e["to"] in nodes
                                           and bool({e["from"], e["to"]} & joined)))
    allowed_domain = {(e["from"], e["to"]): set(e["files"]) for e in old["domain_edges"]}
    for edge in metrics["domain_edges"]:
        extra = set(edge["files"]) - allowed_domain.get((edge["from"], edge["to"]), set())
        if extra:
            add("domain_edge", [edge["from"], edge["to"]], extra)
    old_big = {row["path"] for row in old["big_files"]}
    for row in metrics["big_files"]:
        if row["path"] not in old_big:
            module = row["path"].split("/")[1].removesuffix(".rs")
            add("big_file", [module], [row["path"]])
    for module in GUARDED:
        allowed = set(old["fan_out"].get(module, [])) | set(old.get("fan_out_targets", {}).get(module, []))
        extra = set(metrics["fan_out"].get(module, [])) - allowed
        for target in sorted(extra):
            add("fan_out", [module, target], edge_files(lambda e: e["from"] == module and e["to"] == target))
    return result


def shrink(metrics, old):
    result = view(metrics)
    result["fan_out"] = {module: sorted(set(targets) & set(metrics["fan_out"].get(module, [])))
                         for module, targets in old["fan_out"].items()
                         if set(targets) & set(metrics["fan_out"].get(module, []))}
    if "layers" in old:
        present = {(row["from"], row["to"]) for row in metrics["edges"]}
        result.update(layers=old["layers"], upward=[row for row in old["upward"]
                      if (row["from"], row["to"]) in present], fan_out_targets=old["fan_out_targets"])
    return result


def validate_rules(rules, modules):
    from layers import validate_anchors
    require(isinstance(rules, dict), "rules must be an object")
    _, ranks = validate_anchors({"version": 1, "source": "council-ruled baseline",
                                "layers": rules.get("layers")}, sorted(modules))
    require(isinstance(rules.get("upward"), list), "invalid ruled upward list")
    seen = set()
    for row in rules["upward"]:
        require(isinstance(row, dict), "invalid ruled upward row")
        a, b = row.get("from"), row.get("to")
        require(a in ranks and b in ranks and ranks[a] < ranks[b] and (a, b) not in seen,
                "ruled upward rows need distinct upward edges")
        require(strings(row.get("owners")) and bool(row["owners"])
                and isinstance(row.get("method"), str) and row["method"]
                and isinstance(row.get("break_side"), str) and row["break_side"], "invalid ruled owner/method")
        if "owner_files" in row:
            require(isinstance(row["owner_files"], dict) and set(row["owner_files"]) == set(row["owners"])
                    and all(strings(files) and bool(files) for files in row["owner_files"].values()),
                    "owner_files must map each importer owner to its files")
        seen.add((a, b))
    return ranks


def edge_files_map(metrics):
    return {(edge["from"], edge["to"]): set(edge["files"]) for edge in metrics["edges"]}


def covered_owner_files(row):
    return {file for files in row["owner_files"].values() for file in files}


def tightening_problem(old, new, measured_files=None):
    if (old["method"], old["break_side"]) != (new["method"], new["break_side"]):
        return "ruled method and break side cannot change"
    if not set(old["owners"]) <= set(new["owners"]):
        return "ruled owners may only be extended"
    active = None if measured_files is None else set(measured_files)
    if "owner_files" in old:
        before, after = old["owner_files"], new.get("owner_files", {})
        if not all(set(files) <= set(after.get(owner, [])) for owner, files in before.items()):
            return "ruled owner files may only be extended"
    if "owner_files" in new:
        if active is not None and not (active <= covered_owner_files(new)):
            return "owner_files must cover all measured importer files"
        if "owner_files" not in old and (
                active is None or not all(active <= set(new["owner_files"].get(owner, []))
                                          for owner in old["owners"])):
            return "ruled owner files cannot narrow an unpartitioned owner"
    return None


def attach_rules(metrics, old, rules):
    ranks = validate_rules(rules, metrics["top_modules"])
    ruled = {(row["from"], row["to"]) for row in rules["upward"]}
    edge_files = edge_files_map(metrics)
    for row in rules["upward"]:
        if "owner_files" in row:
            measured = edge_files.get((row["from"], row["to"]), set())
            require(measured <= covered_owner_files(row),
                    "owner_files must cover all measured importer files")
    additions = rules.get("fan_out_additions", {})
    require(isinstance(additions, dict) and set(additions) <= set(ranks), "invalid fan_out_additions")
    for module, targets in additions.items():
        require(strings(targets) and all(target in ranks and target != module
                and ranks[target] <= ranks[module] for target in targets), "invalid projected sink edge")
    if "layers" in old:
        require(old["layers"] == rules["layers"], "existing ruled metadata cannot be changed")
        incoming = {(row["from"], row["to"]): row for row in rules["upward"]}
        kept = []
        for row in old["upward"]:
            key = (row["from"], row["to"])
            require(key in incoming, "existing ruled metadata cannot be changed")
            problem = tightening_problem(row, incoming[key], edge_files.get(key, set()))
            require(problem is None, problem)
            kept.append(incoming[key])
        known = {(row["from"], row["to"]) for row in old["upward"]}
        present = set(edge_files)
        require(not (set(incoming) - known) & present, "ruled upward edge returned after it was resolved")
        for module, targets in additions.items():
            require(set(targets) <= set(old["fan_out_targets"].get(module, [])),
                    "ruled fan-out target cannot be raised")
        return dict(old, upward=kept)
    result = dict(old)
    result.update(layers=rules["layers"], upward=rules["upward"], fan_out_targets={
        module: sorted(({target for target in metrics["fan_out"].get(module, [])
                         if (module, target) not in ruled} | set(additions.get(module, []))) - {module})
        for module in metrics["top_modules"]})
    return result


def tightened_row(row, reference_rows, measured_files=None):
    return any((old["from"], old["to"]) == (row["from"], row["to"])
               and tightening_problem(old, row, measured_files) is None
               for old in reference_rows)


def reference_failures(candidate, reference, metrics=None):
    failures = []
    allowed = (all(pair in reference["cycles"] for pair in candidate["cycles"])
               and all(any(set(group) <= set(old) for old in reference["sccs"])
                       for group in candidate["sccs"])
               and {row["path"] for row in candidate["big_files"]} <= {row["path"] for row in reference["big_files"]})
    old_domain = {(row["from"], row["to"]): set(row["files"]) for row in reference["domain_edges"]}
    allowed &= all(set(row["files"]) <= old_domain.get((row["from"], row["to"]), set())
                   for row in candidate["domain_edges"])
    allowed &= all(set(targets) <= set(reference["fan_out"].get(module, []))
                   for module, targets in candidate["fan_out"].items())
    if "layers" in reference:
        edge_files = None if metrics is None else edge_files_map(metrics)
        allowed &= (candidate.get("layers") == reference["layers"]
                    and candidate.get("fan_out_targets") == reference["fan_out_targets"]
                    and "upward" in candidate
                    and all(tightened_row(row, reference["upward"],
                                          None if edge_files is None
                                          else edge_files.get((row["from"], row["to"]), set()))
                            for row in candidate["upward"]))
    if not allowed:
        failures.append(("baseline_growth", [], ["engine/arch/baseline.json"],
                         "candidate baseline increases or reassigns integrator debt",
                         "restore the integrator metadata and only remove resolved entries"))
    return failures


def ruled_failures(metrics, old, merging=(), final=False):
    if "layers" not in old:
        require(not merging and not final, "merge/final checks require a ruled baseline")
        return []
    from rustpaths import strongly_connected
    ranks = validate_rules(old, metrics["top_modules"])
    allowed = {(row["from"], row["to"]): row for row in old["upward"]}
    failures = []

    def add(rule, modules, files, why, fix):
        failures.append((rule, sorted(modules), sorted(set(files)), why, fix))

    for edge in metrics["edges"]:
        a, b = edge["from"], edge["to"]
        if ranks[a] < ranks[b]:
            if final or (a, b) not in allowed:
                add("upward_edge", [a, b], edge["files"], "unlisted upward dependencies violate the ruled layer order",
                    "break this edge using the R2-3 method; never add an allowance")
            else:
                assignment = allowed[a, b]
                if "owner_files" in assignment:
                    uncovered = set(edge["files"]) - covered_owner_files(assignment)
                    if uncovered:
                        add("upward_edge", [a, b], uncovered,
                            "importer files not covered by owner_files violate the ruled partition",
                            "remove the upward import or assign the importer file through a council ruling")
                owners = set(assignment["owners"]) & set(merging)
                owned_files = set(edge["files"])
                if "owner_files" in assignment:
                    owned_files &= {file for owner in owners for file in assignment["owner_files"][owner]}
                if owners and owned_files:
                    add("assigned_upward_edge", [a, b], owned_files, "the merging owner still carries its assigned upward import",
                        "finish the assigned importer files before merging; other owners retain their own debt")
    same = [edge for edge in metrics["edges"] if ranks[edge["from"]] == ranks[edge["to"]]]
    for group in strongly_connected(same):
        add("same_layer_scc", group, [file for edge in same if edge["from"] in group
                                     and edge["to"] in group for file in edge["files"]],
            "same-layer SCCs are independently forbidden by R2-1", "break a direction inside this same-layer cycle")
    if final:
        for group in metrics["sccs"]:
            add("final_scc", group, [file for edge in metrics["edges"] if edge["from"] in group
                                    and edge["to"] in group for file in edge["files"]],
                "arch-close requires a DAG", "remove all remaining cycles")
    for module in metrics["top_modules"]:
        debt = sum(edge["from"] == module and ranks[module] < ranks[edge["to"]] for edge in metrics["edges"])
        target = len(old["fan_out_targets"][module])
        if len(metrics["fan_out"].get(module, [])) > target + (0 if final else debt):
            add("fan_out_target", [module], [file for edge in metrics["edges"] if edge["from"] == module
                                           for file in edge["files"]],
                f"fan-out exceeds ruled target {target} including base and seams (remaining upward debt {debt})",
                "reduce distinct targets; do not raise the ruled fan-out target")
    return failures


def diagnostic(rows):
    for rule, modules, files, why, fix in rows:
        print("\n".join([f"rule: {rule}", f"modules: {', '.join(modules)}",
                         *(f"file: {file}" for file in files), f"why: {why}", f"fix: {fix}", "", ""]))
