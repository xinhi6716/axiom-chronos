"""Replay wait events from a captured store to compute per-site p99s."""

import argparse
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path)
    parser.parse_args()
    parser.exit(1, "not_implemented\n")


if __name__ == "__main__":
    main()
