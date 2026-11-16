"""not_implemented stub for the layer proposal CLI; no proposal logic exists yet."""

import argparse
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--metrics", required=True)
    parser.add_argument("--anchors", required=True)
    parser.add_argument("--owners")
    parser.add_argument("--out-json", required=True)
    parser.add_argument("--out-md", required=True)
    args = parser.parse_args()
    Path(args.out_json).write_text("{}\n", encoding="utf-8", newline="\n")
    Path(args.out_md).write_text("", encoding="utf-8", newline="\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
