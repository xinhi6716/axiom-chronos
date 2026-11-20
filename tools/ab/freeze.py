"""Freeze real fin inputs and bind the A/B policy files after pricing coverage."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from uuid import uuid4

from score import load_run, score


MODULES = ("wishes", "panels", "run", "modes", "shell", "mini", "overlays",
           "captures-final", "perf-final", "final")
BRANCHES = ("main", "r13/official", "r12/wishes", "r12/panels", "r12/run",
            "r12/modes", "r12/shell", "r12/mini", "r12/overlays")


def file_sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def tree_sha256(root):
    digest = hashlib.sha256()
    for path in sorted((p for p in root.rglob("*") if p.is_file()),
                       key=lambda p: p.relative_to(root).as_posix()):
        digest.update(f"{path.relative_to(root).as_posix()}\0{file_sha256(path)}\n".encode("utf-8"))
    return digest.hexdigest()


def policy_hash_mismatches(manifest, package):
    """Compare the policy files in package with the hashes the manifest froze."""
    mismatches = []
    for name, suffix in (("tariff", ".json"), ("rules", ".md"), ("scoring", ".md")):
        path = Path(package) / (name + suffix)
        field = name + "_sha256"
        if not path.is_file() or manifest.get(field) != file_sha256(path):
            mismatches.append(field + ": frozen policy mismatch")
    return mismatches


def verify(manifest_path, fin_store_dir) -> list:
    """Check that the current fin-store bytes match the frozen manifest."""
    manifest = json.loads(Path(manifest_path).read_text(encoding="utf-8"))
    root = Path(fin_store_dir)
    if not root.is_dir():
        raise ValueError("--fin-store must be an existing directory")
    expected = manifest.get("fin_store_sha256")
    actual = tree_sha256(root)
    mismatches = []
    if expected != actual:
        mismatches.append(f"fin_store_sha256: manifest={expected}, recomputed={actual}")
    package = Path(manifest_path).parent
    mismatches.extend(policy_hash_mismatches(manifest, package))
    rules = package / "rules.md"
    try:
        blocks = re.findall(r"```json\s*\n(.*?)\n```", rules.read_text(encoding="utf-8"), re.S)
        policies = [json.loads(block) for block in blocks]
        stops = [p["stop_rule"] for p in policies if "stop_rule" in p]
        if len(stops) != 1:
            raise ValueError("one numeric stop_rule required")
        stop = stops[0]
        if stop.get("signed_by_owner") is not True:
            mismatches.append("stop_rule.signed_by_owner: owner signature required")
        values = [stop.get("no_progress_s"), stop.get("no_verified_s")]
        if not all(type(v) is int and v > 0 for v in values) or values[0] > values[1]:
            mismatches.append("stop_rule: invalid numeric thresholds")
    except (OSError, ValueError, TypeError, KeyError) as exc:
        mismatches.append(f"stop_rule.signed_by_owner: invalid or missing stop rule: {exc}")
    return mismatches


def lint_candidate(prompt, paths):
    """Apply PL-032 only to candidate-visible material, never judge policies."""
    banned = re.compile(r"eval|test|judge|experiment|rubric|score|compare|benchmark|candidate|arena", re.I)
    mismatches = []
    for location, text in [("prompt", prompt), *(("path", str(p)) for p in paths)]:
        for match in banned.finditer(text):
            mismatches.append(f"{location}: banned word {match.group()}")
    return mismatches


def commit(repo, revision):
    result = subprocess.run(["git", "-C", str(repo), "rev-parse", "--verify", revision],
                            capture_output=True, text=True, check=False)
    if result.returncode:
        raise ValueError(f"Missing git revision: {revision}")
    return result.stdout.strip()


def accept_commands(path):
    commands = {}
    module = None
    with path.open(encoding="utf-8") as stream:
        for line in stream:
            section = re.match(r"^##\s+(\S+)\s*$", line)
            if section:
                module = section[1]
            elif line.startswith("#"):
                module = None
            elif module in MODULES:
                accept = re.search(r"^ACCEPT\s+\S+\s+`([^`]+)`", line)
                if accept:
                    if module in commands:
                        raise ValueError(f"Duplicate ACCEPT command: {module}")
                    commands[module] = accept[1]
    missing = set(MODULES) - commands.keys()
    if missing:
        raise ValueError("Missing ACCEPT command: " + ", ".join(sorted(missing)))
    return {module: commands[module] for module in MODULES}


def freeze(args):
    repo = args.repo.resolve()
    package = repo / "tools" / "ab"
    candidate_prompt = getattr(args, "candidate_prompt", None)
    leaks = lint_candidate(candidate_prompt.read_text(encoding="utf-8") if candidate_prompt else "",
                           getattr(args, "candidate_path", None) or [])
    if leaks:
        raise ValueError("Candidate blinding refused: " + "; ".join(leaks))
    manifest_path = package / "manifest.json"
    # No filesystem mutation occurs before the existing-manifest guard.
    if manifest_path.exists() and not args.force:
        raise ValueError("tools/ab/manifest.json already exists; use --force to replace it")
    if not args.fin_store.is_dir():
        raise ValueError("--fin-store must be an existing directory")
    source = args.fin_store.resolve()
    out = args.out.resolve()
    destination = out / "fin-store"
    resolved_destination = destination.resolve()
    # Verify the exact recursive-replacement target before touching it.
    if not resolved_destination.is_relative_to(out) or resolved_destination == out:
        raise ValueError("Output fin-store resolves outside --out")
    if (resolved_destination.is_relative_to(source)
            or source.is_relative_to(resolved_destination)):
        raise ValueError("Source and output fin-store must not overlap")
    if repo.is_relative_to(resolved_destination):
        raise ValueError("Output fin-store must not contain the repository")

    accept = accept_commands(args.contracts)
    branches = {name: commit(repo, f"refs/heads/{name}") for name in BRANCHES}
    head = commit(repo, "HEAD")
    policy_hashes = {f"{name}_sha256": file_sha256(package / (name + suffix))
                     for name, suffix in (("tariff", ".json"), ("rules", ".md"), ("scoring", ".md"))}
    tariff = json.loads(args.tariff.read_text(encoding="utf-8"))

    # Stage outside the output: failed coverage must leave even its directories
    # unchanged. Plain mkdir inherits Windows ACLs, unlike mode-0700 mkdtemp.
    temp_parent = Path(tempfile.gettempdir()).resolve()
    stage = temp_parent / ("ab-freeze-" + uuid4().hex)
    stage.mkdir()
    try:
        copied = stage / "fin-store"
        shutil.copytree(source, copied)
        metrics = score(load_run(copied, args.fin_logs), tariff)
        if metrics["unknown_usage"]:
            raise ValueError("Unpriced usage: " + json.dumps(metrics["unknown_usage"]))
        manifest = {
            "version": 1,
            "frozen_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
            "repo_commit": head,
            "branches": branches,
            "fin_store_sha256": tree_sha256(copied),
            "accept": accept,
            **policy_hashes,
        }
        content = json.dumps(manifest, indent=2, allow_nan=False) + "\n"
        # Recheck before publishing in case another freeze finished meanwhile.
        if manifest_path.exists() and not args.force:
            raise ValueError("tools/ab/manifest.json already exists; use --force to replace it")
        out.mkdir(parents=True, exist_ok=True)
        if destination.exists():
            if destination.resolve() != resolved_destination:
                raise ValueError("Output fin-store changed during freeze")
            shutil.rmtree(resolved_destination)
        shutil.move(str(copied), str(resolved_destination))
        with manifest_path.open("w" if args.force else "x", encoding="utf-8", newline="\n") as stream:
            stream.write(content)
    finally:
        if stage.resolve().parent != temp_parent:
            raise ValueError("Temporary staging path escaped its parent")
        shutil.rmtree(stage)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("repo", "fin-store", "out", "contracts"):
        parser.add_argument("--" + name, type=Path)
    parser.add_argument("--verify", action="store_true")
    parser.add_argument("--manifest", type=Path)
    parser.add_argument("--fin-logs", type=Path)
    parser.add_argument("--tariff", type=Path, default=Path(__file__).resolve().with_name("tariff.json"))
    parser.add_argument("--force", action="store_true")
    parser.add_argument("--candidate-prompt", type=Path)
    parser.add_argument("--candidate-path", action="append")
    args = parser.parse_args(argv)
    required = ("manifest", "fin_store") if args.verify else ("repo", "fin_store", "out", "contracts")
    missing = ["--" + name.replace("_", "-") for name in required if getattr(args, name) is None]
    if missing:
        parser.error("the following arguments are required: " + ", ".join(missing))
    try:
        if args.verify:
            mismatches = verify(args.manifest, args.fin_store)
            for mismatch in mismatches:
                print(mismatch, file=sys.stderr)
            if mismatches:
                return 1
            print("Verified")
        else:
            freeze(args)
            print("Wrote tools/ab/manifest.json")
    except (OSError, ValueError, KeyError) as exc:
        action = "Verify" if args.verify else "Freeze"
        print(f"{action} refused: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
