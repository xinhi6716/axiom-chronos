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
        extra = set(metrics["fan_out"].get(module, [])) - set(old["fan_out"].get(module, []))
        for target in sorted(extra):
            add("fan_out", [module, target], edge_files(lambda e: e["from"] == module and e["to"] == target))
    return result


def shrink(metrics, old):
    result = view(metrics)
    result["fan_out"] = {module: sorted(set(targets) & set(metrics["fan_out"].get(module, [])))
                         for module, targets in old["fan_out"].items()
                         if set(targets) & set(metrics["fan_out"].get(module, []))}
    return result


def diagnostic(rows):
    for rule, modules, files, why, fix in rows:
        print("\n".join([f"rule: {rule}", f"modules: {', '.join(modules)}",
                         *(f"file: {file}" for file in files), f"why: {why}", f"fix: {fix}", "", ""]))
