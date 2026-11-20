"""Preserve evidence and prove deterministic replay before any arm cleanup."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys

from freeze import file_sha256, policy_hash_mismatches
from score import load_run, score


def result_bytes(store, logs, tariff):
    return (json.dumps(score(load_run(store, logs), tariff), indent=2,
                       allow_nan=False) + "\n").encode("utf-8")


def frozen_configuration_errors(configuration_dir, tariff_path):
    configuration = Path(configuration_dir)
    manifest = json.loads((configuration / "manifest.json").read_text(encoding="utf-8"))
    errors = policy_hash_mismatches(manifest, configuration)
    if manifest.get("tariff_sha256") != file_sha256(tariff_path):
        errors.append("tariff_sha256: scoring tariff differs from the frozen tariff")
    return errors


def archive_run(store_dir, logs_dir, archive_dir, tariff_path,
                configuration_dir, accept_dir, repo, candidate_commits):
    out = Path(archive_dir).resolve()
    sources = [Path(p).resolve() for p in
               (store_dir, logs_dir, configuration_dir, accept_dir)]
    if out.exists():
        raise ValueError("Archive already exists; preserve the original")
    if any(out.is_relative_to(p) or p.is_relative_to(out) for p in sources):
        raise ValueError("Archive and source paths must not overlap")
    if not all(p.is_dir() for p in sources):
        raise ValueError("Store, logs, frozen configuration and ACCEPT directory required")
    required = ("events.jsonl", "receipts/runs.jsonl", "reports")
    if not all((sources[0] / p).exists() for p in required):
        raise ValueError("Missing arm events, receipts or reports")
    if not all((sources[2] / p).is_file() for p in
               ("manifest.json", "rules.md", "scoring.md", "tariff.json")):
        raise ValueError("Incomplete frozen configuration")
    if not any(p.is_file() for p in sources[3].rglob("*")):
        raise ValueError("ACCEPT evidence is empty")
    if not candidate_commits:
        raise ValueError("Every candidate commit must be listed")
    reachable = subprocess.run(["git", "-C", str(repo), "rev-list", "--all"],
                               capture_output=True, text=True, check=True).stdout.splitlines()
    if not set(candidate_commits) <= set(reachable):
        raise ValueError("Candidate commit is not reachable from archived refs")
    problems = frozen_configuration_errors(sources[2], tariff_path)
    if problems:
        raise ValueError("Frozen configuration mismatch: " + "; ".join(problems))
    tariff = json.loads(Path(tariff_path).read_text(encoding="utf-8"))
    expected = result_bytes(sources[0], sources[1], tariff)
    out.mkdir(parents=True)
    for source, name in zip(sources, ("store", "logs", "configuration", "accept")):
        shutil.copytree(source, out / name)
    shutil.copyfile(tariff_path, out / "tariff.json")
    shutil.copyfile(Path(__file__).with_name("score.py"), out / "score.py")
    subprocess.run(["git", "-C", str(repo), "bundle", "create",
                    str(out / "candidates.bundle"), "--all"],
                   capture_output=True, text=True, check=True)
    (out / "results.json").write_bytes(expected)
    index = {"version": 1, "scorer_sha256": file_sha256(out / "score.py"),
             "candidate_commits": sorted(set(candidate_commits)),
             "sha256": {p.relative_to(out).as_posix(): file_sha256(p)
                        for p in sorted(out.rglob("*")) if p.is_file()}}
    (out / "archive-manifest.json").write_bytes(
        (json.dumps(index, indent=2, allow_nan=False) + "\n").encode("utf-8"))
    errors = verify_archive(out)
    if errors:
        raise ValueError("Archive not safe for cleanup: " + "; ".join(errors))


def verify_archive(archive_dir):
    out = Path(archive_dir)
    try:
        index = json.loads((out / "archive-manifest.json").read_text(encoding="utf-8"))
        actual = {p.relative_to(out).as_posix(): file_sha256(p)
                  for p in sorted(out.rglob("*")) if p.is_file()
                  and p != out / "archive-manifest.json"}
        if actual != index["sha256"]:
            return ["archive sha256 manifest mismatch"]
        errors = frozen_configuration_errors(out / "configuration", out / "tariff.json")
        if errors:
            return errors
        replay = subprocess.run([sys.executable, "-B", str(out / "score.py"),
                                 str(out / "store"), "--logs", str(out / "logs"),
                                 "--tariff", str(out / "tariff.json"), "--json"],
                                capture_output=True, text=True, encoding="utf-8", check=True)
        if replay.stdout.encode("utf-8") != (out / "results.json").read_bytes():
            errors.append("results.json differs from archive recomputation")
        return errors
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
        return [f"archive invalid: {exc}"]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", type=Path)
    for name in ("store", "logs", "out", "tariff", "configuration", "accept", "repo"):
        parser.add_argument("--" + name, type=Path)
    parser.add_argument("--candidate-commit", action="append")
    args = parser.parse_args(argv)
    try:
        if args.verify:
            errors = verify_archive(args.verify)
            if errors:
                raise ValueError("; ".join(errors))
        else:
            required = ("store", "logs", "out", "tariff", "configuration", "accept", "repo", "candidate_commit")
            if any(getattr(args, name) is None for name in required):
                parser.error("archive creation requires all evidence paths and candidate commits")
            archive_run(args.store, args.logs, args.out, args.tariff, args.configuration,
                        args.accept, args.repo, args.candidate_commit)
        print("Archive verified; replay matches results.json byte for byte")
        return 0
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        print(f"Archive refused: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
