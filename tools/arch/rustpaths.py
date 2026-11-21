"""Lexical Rust module paths and occurrence metadata for measure.py."""

from bisect import bisect_right
from collections import deque
from dataclasses import dataclass
from pathlib import Path
import re
import tomllib


IDENT = re.compile(r"(?:r#)?[^\W\d]\w*", re.UNICODE)


def name(token):
    return token.text.removeprefix("r#")


class ResolutionError(Exception):
    """Complete diagnostics to print before publishing any metrics."""


def delimiter_pairs(tokens):
    pairs = {}
    stack = []
    for i, token in enumerate(tokens):
        if token.text in ("(", "[", "{"):
            stack.append(i)
        elif stack and token.text == {"(": ")", "[": "]", "{": "}"}[tokens[stack[-1]].text]:
            pairs[stack.pop()] = i
    return pairs


def test_attribute(texts):
    if texts == ["test"] or texts == ["cfg", "(", "test", ")"]:
        return True
    if texts[:4] != ["cfg", "(", "all", "("]:
        return False
    depth = 0
    for i in range(4, len(texts) - 2):
        token = texts[i]
        if token == "test" and depth == 0:
            if texts[i - 1] in ("(", ",") and texts[i + 1] in (",", ")"):
                return True
        if token in ("(", "[", "{"):
            depth += 1
        elif token in (")", "]", "}"):
            depth -= 1
    return False


class RustFile:
    def __init__(self, source):
        self.source = source
        self.tokens = tokens = source.tokens
        self.pairs = pairs = delimiter_pairs(tokens)
        self.reverse = {end: start for start, end in pairs.items()}
        self.newlines = [i for i, char in enumerate(source.code) if char == "\n"]
        self.inline = {}
        self.declarations = {}
        self.test_ranges = []
        self.exported_macros = set()
        attributes = {}
        i = 0
        while i + 1 < len(tokens):
            if tokens[i].text != "#" or tokens[i + 1].text != "[":
                i += 1
                continue
            start = i
            test = False
            path = None
            macro_export = False
            while i + 1 < len(tokens) and tokens[i].text == "#" and tokens[i + 1].text == "[":
                end = pairs.get(i + 1, i + 1)
                body = tokens[i + 2:end]
                test |= test_attribute([t.text for t in body])
                macro_export |= bool(body and body[0].text == "macro_export")
                if len(body) == 3 and [t.text for t in body[:2]] == ["path", "="]:
                    path = body[2].literal
                i = end + 1
            if macro_export and [t.text for t in tokens[i:i + 2]] == ["macro_rules", "!"]:
                self.exported_macros.add(name(tokens[i + 2]))
            header = []
            j = i
            while j < len(tokens) and tokens[j].text not in ("{", ";"):
                header.append(j)
                j = pairs.get(j, j) + 1
            end = pairs.get(j, j)
            if test:
                self.test_ranges.append((start, end))
            for index in header:
                if tokens[index].text == "mod":
                    attributes[index] = path
        for i in range(len(tokens) - 2):
            if tokens[i].text != "mod" or not IDENT.fullmatch(tokens[i + 1].text):
                continue
            if tokens[i + 2].text == "{":
                self.inline[i + 2] = name(tokens[i + 1])
            elif tokens[i + 2].text == ";":
                self.declarations[i] = (name(tokens[i + 1]), attributes.get(i))

    def line(self, index):
        return bisect_right(self.newlines, self.tokens[index].offset) + 1

    def walk(self):
        """Yield tokens with their enclosing inline module path and test region."""
        starts = {}
        ends = {}
        for start, end in self.test_ranges:
            starts[start] = starts.get(start, 0) + 1
            ends[end + 1] = ends.get(end + 1, 0) + 1
        active = 0
        scopes = []
        path = ()
        for i in range(len(self.tokens)):
            active += starts.get(i, 0) - ends.get(i, 0)
            while scopes and i >= scopes[-1][0]:
                _, path = scopes.pop()
            yield i, path, active > 0
            if i in self.inline:
                scopes.append((self.pairs.get(i, i), path))
                path += (self.inline[i],)

    def external_modules(self, file):
        path = Path(file)
        base = path.parent if path.name in ("lib.rs", "main.rs", "mod.rs") else path.with_suffix("")
        for i, inline, test in self.walk():
            if i not in self.declarations:
                continue
            module, explicit = self.declarations[i]
            if explicit is not None:
                candidates = [path.parent / explicit]
            else:
                stem = base.joinpath(*inline, module)
                candidates = [stem.with_suffix(".rs"), stem / "mod.rs"]
            yield inline + (module,), candidates, test, explicit is not None


@dataclass
class Leaf:
    segments: tuple
    index: int
    alias: str | None


def path_leaves(info, start):
    """Expand a path/group; each leaf retains its own branch's name token."""
    tokens, pairs = info.tokens, info.pairs
    leaves = []
    pending = [(start, ())]
    consumed = start
    while pending:
        i, prefix = pending.pop()
        index = i
        parts = list(prefix)
        while i < len(tokens):
            text = tokens[i].text
            if text == "{":
                end = pairs.get(i, i)
                children = []
                j = i + 1
                while j < end:
                    if tokens[j].text != ",":
                        children.append((j, tuple(parts)))
                        while j < end and tokens[j].text != ",":
                            j = pairs.get(j, j) + 1
                    j += 1
                pending.extend(reversed(children))
                consumed = max(consumed, end + 1)
                break
            if not IDENT.fullmatch(text) and text != "*":
                break
            parts.append(name(tokens[i]))
            i += 1
            if i + 1 < len(tokens) and tokens[i].text == "::" and (
                    IDENT.fullmatch(tokens[i + 1].text) or tokens[i + 1].text in ("{", "*")):
                i += 1
                continue
            alias = None
            if i + 1 < len(tokens) and tokens[i].text == "as":
                alias = name(tokens[i + 1])
                i += 2
            if parts[-1] == "self":
                parts.pop()
            leaves.append(Leaf(tuple(parts), index, alias))
            consumed = max(consumed, i)
            break
    return leaves, consumed


def public_use(info, index):
    tokens = info.tokens
    before = index - 1
    if before >= 0 and tokens[before].text == ")":
        before = info.reverse.get(before, before) - 1
    return before >= 0 and tokens[before].text == "pub"


def root_bindings(info):
    """Names defined/imported at the actual crate root, excluding item bodies."""
    items = set()
    imports = {}
    if info is None:
        return items, imports
    tokens = info.tokens
    i = 0
    definitions = {"fn", "struct", "enum", "union", "trait", "type", "const", "static", "mod"}
    while i < len(tokens):
        text = tokens[i].text
        if text in definitions and i + 1 < len(tokens):
            j = i + 1
            if text == "static" and tokens[j].text == "mut":
                j += 1
            if j < len(tokens) and IDENT.fullmatch(tokens[j].text):
                items.add(name(tokens[j]))
        elif text == "macro_rules" and i + 2 < len(tokens) and tokens[i + 1].text == "!":
            items.add(name(tokens[i + 2]))
        elif text == "use":
            leaves, end = path_leaves(info, i + 1 + (tokens[i + 1].text == "::"))
            for leaf in leaves:
                parts = leaf.segments
                anchored = bool(parts and parts[0] in ("crate", "self"))
                if anchored:
                    parts = parts[1:]
                if not parts:
                    continue
                local = leaf.alias or parts[-1]
                items.add(local)
                imports[local] = (parts, anchored)
            i = max(i, end - 1)
        i = info.pairs.get(i, i) + 1
    return items, imports


def strongly_connected(edges):
    """Iterative Kosaraju; includes all edge kinds without a recursion limit."""
    graph = {}
    reverse = {}
    for edge in edges:
        a, b = edge["from"], edge["to"]
        graph.setdefault(a, []).append(b)
        graph.setdefault(b, [])
        reverse.setdefault(b, []).append(a)
        reverse.setdefault(a, [])
    seen = set()
    order = []
    for root in sorted(graph):
        if root in seen:
            continue
        seen.add(root)
        stack = [(root, iter(graph[root]))]
        while stack:
            node, children = stack[-1]
            child = next(children, None)
            if child is None:
                order.append(node)
                stack.pop()
            elif child not in seen:
                seen.add(child)
                stack.append((child, iter(graph[child])))
    seen.clear()
    result = []
    for root in reversed(order):
        if root in seen:
            continue
        seen.add(root)
        component = []
        stack = [root]
        while stack:
            node = stack.pop()
            component.append(node)
            for child in reverse[node]:
                if child not in seen:
                    seen.add(child)
                    stack.append(child)
        if len(component) >= 2:
            result.append(sorted(component))
    return sorted(result)


def module_graph(repo, sources, top_modules, scanner):
    """Resolve lib occurrences and binary lib calls before aggregating edges."""
    infos = {file: RustFile(source) for file, source in sources.items()}
    manifest = {}
    manifest_error = None
    try:
        manifest = tomllib.loads((repo / "Cargo.toml").read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        manifest_error = error
    roots = {file for file in infos if file == "src/main.rs"
             or (file.startswith("src/bin/") and
                 (len(Path(file).parts) == 3 or
                  (len(Path(file).parts) == 4 and Path(file).name == "main.rs")))}
    for binary in manifest.get("bin", []):
        if "path" in binary and (repo / binary["path"]).is_file():
            roots.add((repo / binary["path"]).resolve().relative_to(repo.resolve()).as_posix())
    lib_name = manifest.get("lib", {}).get("name") or manifest.get("package", {}).get("name")
    if roots and (not isinstance(lib_name, str) or not lib_name):
        detail = str(manifest_error) if manifest_error else "missing library/package name"
        raise ResolutionError(f"measure: Cargo.toml: {detail}")
    if lib_name:
        lib_name = lib_name.replace("-", "_")

    def load(file):
        if file not in infos:
            infos[file] = RustFile(scanner((repo / file).read_text(encoding="utf-8")))
        return infos[file]

    def declarations(file):
        for suffix, candidates, test, explicit in load(file).external_modules(file):
            for candidate in candidates:
                target = (repo / candidate).resolve()
                if target.is_file() and target.is_relative_to(repo.resolve()):
                    yield suffix, target.relative_to(repo.resolve()).as_posix(), test, explicit
                    break

    binaries = set()
    queue = deque(sorted(roots))
    while queue:
        file = queue.popleft()
        if file in binaries:
            continue
        binaries.add(file)
        queue.extend(target for _, target, _, _ in declarations(file))
    lib_files = {file for file in infos if file.startswith("src/")
                 and not file.startswith("src/bin/") and file not in binaries}
    relations = {}
    seeds = set()
    for file in sorted(lib_files):
        for suffix, target, test, explicit in declarations(file):
            if target not in lib_files:
                continue
            if explicit or target not in relations:
                relations[target] = (file, suffix)
            if test:
                seeds.add(target)

    def physical_path(file):
        parts = Path(file).relative_to("src").with_suffix("").parts
        return parts[:-1] if parts[-1] in ("lib", "mod") else parts

    module_paths = {}
    children = {}
    for target, (parent, suffix) in relations.items():
        children.setdefault(parent, []).append((target, suffix))
    queue = deque((file, physical_path(file)) for file in sorted(lib_files) if file not in relations)
    while queue:
        file, module = queue.popleft()
        if file in module_paths:
            continue
        module_paths[file] = module
        queue.extend((target, module + suffix) for target, suffix in children.get(file, []))
    for file in lib_files - module_paths.keys():
        module_paths[file] = physical_path(file)
    test_files = set(seeds)
    queue = deque(seeds)
    while queue:
        parent = queue.popleft()
        for target, _ in children.get(parent, []):
            if target not in test_files:
                test_files.add(target)
                queue.append(target)
    test_modules = [module_paths[file] for file in test_files]
    test_files.update(file for file, module in module_paths.items()
                      if any(module[:len(prefix)] == prefix for prefix in test_modules))
    defining_files = {}
    for file, module in sorted(module_paths.items()):
        defining_files[module] = file
        for _, inline, _ in infos[file].walk():
            if inline:
                defining_files.setdefault(module + inline, file)
    modules = set(top_modules)
    root_items, imports = root_bindings(infos.get("src/lib.rs"))
    for file in lib_files:
        root_items.update(infos[file].exported_macros)
    errors = []
    uses = []
    bin_uses = []
    reexports = []

    def imported_paths(info, base):
        bindings = []
        scopes = []
        for i, inline, _ in info.walk():
            while scopes and i >= scopes[-1][1]:
                scopes.pop()
            if info.tokens[i].text == "use" and i + 1 < len(info.tokens):
                start = i + 1 + (info.tokens[i + 1].text == "::")
                leaves, _ = path_leaves(info, start)
                for leaf in leaves:
                    if leaf.segments and leaf.segments[-1] != "*":
                        bindings.append((leaf.alias or leaf.segments[-1], leaf.segments,
                                         base + inline, scopes[-1] if scopes else (-1, len(info.tokens))))
            if info.tokens[i].text == "{" and i in info.pairs:
                scopes.append((i, info.pairs[i]))
        return bindings

    def imported_target(bindings, local, index, module, visited=()):
        matches = [row for row in bindings if row[0] == local and row[2] == module
                   and row[3][0] < index < row[3][1]]
        if not matches:
            return None
        binding = max(matches, key=lambda row: row[3][0])
        if binding in visited:
            return None
        parts = binding[1]
        if parts[0] == "crate":
            return parts[1:]
        if parts[0] == "self":
            return module + parts[1:]
        if parts[0] == "super":
            count = 0
            while count < len(parts) and parts[count] == "super":
                count += 1
            return module[:-count] + parts[count:] if count <= len(module) else None
        imported = imported_target(bindings, parts[0], index, module, (*visited, binding))
        return imported + parts[1:] if imported else None

    def resolve(parts, via):
        visited = set()
        while parts and parts[0] not in modules:
            first = parts[0]
            if first in visited:
                return None, via, "cyclic crate-root import"
            visited.add(first)
            if first in imports:
                imported, anchored = imports[first]
                if not anchored and imported[0] not in modules | root_items:
                    return None, via, None
                parts = imported + parts[1:]
                via = "root"
            elif first in root_items:
                return None, via, None
            else:
                return None, via, f"unknown crate-root name {first}"
        return parts, via, None

    def target_file(parts):
        for length in range(len(parts), 0, -1):
            if parts[:length] in defining_files:
                return defining_files[parts[:length]]
        return f"src/{parts[0]}.rs"

    for file in sorted(lib_files | binaries):
        info = infos[file]
        tokens = info.tokens
        binary = file in binaries
        base = module_paths.get(file, ())
        owner = base[0] if base else "crate"
        bindings = imported_paths(info, base)
        consumed = 0
        public_end = 0
        for i, inline, test in info.walk():
            if i < consumed:
                continue
            text = tokens[i].text
            module = base + inline
            public = False
            prefix = None
            via = "crate"
            count = 0
            imported = None
            if text == "use":
                public = public_use(info, i)
                if public:
                    public_end = i + 1
                    while public_end < len(tokens) and tokens[public_end].text != ";":
                        public_end = info.pairs.get(public_end, public_end) + 1
                if not binary and not module and i + 1 < len(tokens):
                    start = i + 1 + (tokens[i + 1].text == "::")
                    if tokens[start].text not in ("crate", "self", "super"):
                        prefix = ""
            if prefix is None:
                if i + 1 >= len(tokens) or tokens[i + 1].text != "::":
                    continue
                if binary:
                    if text != lib_name:
                        continue
                elif text not in ("crate", "super"):
                    imported = imported_target(bindings, name(tokens[i]), i, module)
                    if imported is None:
                        continue
                if i > 0 and tokens[i - 1].text == "::" and i > 1 and IDENT.fullmatch(tokens[i - 2].text):
                    continue
                prefix = text
                if text == "crate" and i > 0 and tokens[i - 1].text == "$":
                    prefix = "$crate"
                start = i + 2
                if text == "super":
                    via = "super"
                    count = 1
                    while start + 1 < len(tokens) and tokens[start].text == "super" and tokens[start + 1].text == "::":
                        count += 1
                        start += 2
                    prefix = "::".join(["super"] * count)
            leaves, consumed = path_leaves(info, start)
            for leaf in leaves:
                if not leaf.segments:
                    continue
                if prefix == "" and leaf.segments[0] not in modules | root_items:
                    continue
                written = "::".join(filter(None, (prefix, "::".join(leaf.segments))))
                line = info.line(leaf.index)
                reason = None
                if count > len(module):
                    reason = "climbs above the crate root"
                    parts = None
                    resolved_via = via
                elif count and count < len(module):
                    continue
                else:
                    parts, resolved_via, reason = resolve(
                        imported + leaf.segments if imported is not None else leaf.segments, via)
                if reason:
                    errors.append((file, tokens[leaf.index].offset,
                                   f"measure: unresolved path {file}:{line}: {written}: {reason}"))
                    continue
                if not parts:
                    continue
                target = parts[0]
                symbol = "::".join(parts)
                if binary:
                    bin_uses.append({"file": file, "line": line, "module": target, "symbol": symbol})
                else:
                    if owner in modules and target != owner:
                        uses.append({"from": owner, "to": target, "file": file, "line": line,
                                     "symbol": symbol, "test_only": file in test_files or test,
                                     "via": resolved_via, "target_file": target_file(parts)})
                    if (public or i < public_end) and target != owner:
                        reexports.append({"file": file, "line": line, "from": owner,
                                          "to": target, "symbol": symbol})
    if errors:
        raise ResolutionError("\n".join(row[2] for row in sorted(errors)))

    def unique(rows, fields):
        records = {}
        for row in rows:
            identity = tuple(row[field] for field in fields)
            if identity in records and "test_only" in row:
                records[identity]["test_only"] &= row["test_only"]
            else:
                records[identity] = row
        return [records[key] for key in sorted(records)]

    uses = unique(uses, ("from", "to", "file", "line", "symbol"))
    bin_uses = unique(bin_uses, ("file", "line", "symbol"))
    reexports = unique(reexports, ("file", "line", "from", "to", "symbol"))
    grouped = {}
    for row in uses:
        grouped.setdefault((row["from"], row["to"]), []).append(row)
    edges = [{"from": a, "to": b, "files": sorted({row["file"] for row in rows}),
              "test_only": all(row["test_only"] for row in rows)}
             for (a, b), rows in sorted(grouped.items())]
    return edges, uses, bin_uses, reexports
