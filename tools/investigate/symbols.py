"""Resolve lexical dependency references to source lines."""

import argparse
import json
from pathlib import Path

from xcheck import mask, references, sources

def symbols(root, owner, target):
    result = []
    for candidate, path, _ in sources(root):
        if candidate == owner:
            for found, line, symbol in references(mask(path.read_text(encoding="utf-8"))):
                if found == target:
                    result.append(dict(location=f"{path.relative_to(root).as_posix()}:{line}", symbol=symbol,
                                       status="source_reference", proof="lexical_reference"))
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repo", type=Path)
    parser.add_argument("owner")
    parser.add_argument("target")
    args = parser.parse_args()
    print(json.dumps(symbols(args.repo, args.owner, args.target), indent=2))
