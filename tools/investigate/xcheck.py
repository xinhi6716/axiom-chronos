"""Independent lexical cross-check of crate dependency pairs."""

import argparse
import json
from pathlib import Path
import re


def mask(text):
    pattern = re.compile(r'//[^\n]*|/\*.*?\*/|r(\#*)".*?"\1|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])\'', re.S)
    return pattern.sub(lambda m: "".join("\n" if c == "\n" else " " for c in m.group()), text)


def references(text):
    for match in re.finditer(r"\b(?:crate|axiom)::(\w+)", text):
        yield match.group(1), text.count("\n", 0, match.start()) + 1, match.group()
    for match in re.finditer(r"\b(?:crate|axiom)::\{", text):
        depth, pos, start = 1, match.end(), match.end()
        while pos < len(text) and depth:
            char = text[pos]
            if depth == 1 and re.match(r"[A-Za-z_]", char) and (pos == start or not re.match(r"\w", text[pos - 1])):
                word = re.match(r"\w+", text[pos:]).group()
                prefix = text[start:pos].rstrip()
                if not prefix or prefix.endswith(","):
                    yield word, text.count("\n", 0, pos) + 1, "crate::{" + word + "}"
            depth += {"{": 1, "}": -1}.get(char, 0)
            pos += 1


def sources(root):
    src = Path(root) / "src"
    mods = {p.stem if p.is_file() else p.name for p in src.iterdir()
            if (p.is_file() and p.suffix == ".rs" and p.stem not in ("lib", "main"))
            or (p.is_dir() and p.name != "bin")}
    for path in sorted(src.rglob("*.rs")):
        parts = path.relative_to(src).parts
        owner = path.stem if len(parts) == 1 else parts[0]
        if owner in mods:
            yield owner, path, mods


def measure(root):
    edges, mods = {}, set()
    for owner, path, mods in sources(root):
        text = mask(path.read_text(encoding="utf-8"))
        for target, line, symbol in references(text):
            if target in mods and target != owner:
                edges.setdefault((owner, target), set()).add(path.relative_to(root).as_posix())
    return dict(top_modules=sorted(mods), edges=[dict(source=a, target=b, files=sorted(files))
        for (a, b), files in sorted(edges.items())], pairs=[list(pair) for pair in sorted(edges)
        if pair[0] < pair[1] and (pair[1], pair[0]) in edges],
        limits="lexical cross-check, not alias-resolved AST; authoritative R2 counts owned by arch-metrics")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repo", type=Path)
    print(json.dumps(measure(parser.parse_args().repo), indent=2))
