"""Freeze real fin inputs and bind the A/B policy files after pricing coverage."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
from uuid import uuid4

from score import SCORER_PYTHON, jsonl, load_run, score


MODULES = ("wishes", "panels", "run", "modes", "shell", "mini", "overlays",
           "captures-final", "perf-final", "final")
BRANCHES = ("main", "r13/official", "r12/wishes", "r12/panels", "r12/run",
            "r12/modes", "r12/shell", "r12/mini", "r12/overlays")
PROGRESS_EVENT_KINDS = ("unit_state", "module_verified", "module_released")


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


def interpreter_pin():
    return {"version": platform.python_version(),
            "sha256": file_sha256(Path(sys.executable))}


def interpreter_pins(pins):
    if not isinstance(pins, dict):
        raise ValueError("interpreter: missing platform pins")
    if "version" in pins and isinstance(pins.get("sha256"), dict):
        pins = {name: {"version": pins["version"], "sha256": digest}
                for name, digest in pins["sha256"].items()}
    if not pins:
        raise ValueError("interpreter: missing platform pins")
    for name, pin in pins.items():
        if (not re.fullmatch(r"[a-z0-9_]+", name)
                or not isinstance(pin, dict) or set(pin) != {"version", "sha256"}
                or not isinstance(pin["version"], str)
                or not re.fullmatch(r"3\.12\.\d+", pin["version"])
                or not isinstance(pin["sha256"], str)
                or not re.fullmatch(r"[0-9a-f]{64}", pin["sha256"])):
            raise ValueError(f"interpreter: invalid platform pin for {name!r}")
    return pins


def read_stop_rule(rules):
    blocks = re.findall(r"```json\s*\n(.*?)\n```", rules.read_text(encoding="utf-8"), re.S)
    policies = [json.loads(block) for block in blocks]
    stops = [policy["stop_rule"] for policy in policies
             if isinstance(policy, dict) and "stop_rule" in policy]
    if len(stops) != 1 or not isinstance(stops[0], dict):
        raise ValueError("one numeric stop_rule required")
    stop = stops[0]
    if not all(type(stop.get(name)) is int and stop[name] > 0
               for name in ("no_progress_s", "no_module_progress_s")):
        raise ValueError("invalid numeric stop_rule thresholds")
    return stop


def progress_gaps(root):
    observations = []
    for event in jsonl(root / "events.jsonl"):
        if not isinstance(event, dict) or not isinstance(event.get("kind"), str):
            raise ValueError("invalid event record")
        if event["kind"] in PROGRESS_EVENT_KINDS:
            timestamp = event.get("ts_ms")
            module = event.get("module")
            if type(timestamp) is not int or not isinstance(module, str) or not module.strip():
                raise ValueError("progress event needs integer ts_ms and a module")
            observations.append((timestamp, module))

    last_global = None
    last_by_module = {}
    global_gap = 0
    module_gap = None
    for timestamp, module in sorted(observations):
        if last_global is not None:
            global_gap = max(global_gap, timestamp - last_global)
        last_global = timestamp
        if module in last_by_module:
            gap = timestamp - last_by_module[module]
            module_gap = gap if module_gap is None else max(module_gap, gap)
        last_by_module[module] = timestamp
    if module_gap is None:
        raise ValueError("no consecutive observations within any module")
    return global_gap, module_gap


def _verify(manifest_path, fin_store_dir):
    manifest = json.loads(Path(manifest_path).read_text(encoding="utf-8"))
    if not isinstance(manifest, dict):
        raise ValueError("manifest must be an object")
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
    if sys.version_info[:2] != SCORER_PYTHON:
        mismatches.append("interpreter.version: Python 3.12 required")
    else:
        try:
            pinned = interpreter_pins(manifest.get("interpreter")).get(sys.platform, {})
        except ValueError as exc:
            mismatches.append(str(exc))
        else:
            current = interpreter_pin()
            if pinned.get("version") != current["version"]:
                mismatches.append("interpreter.version: frozen Python version mismatch")
            if pinned.get("sha256") != current["sha256"]:
                mismatches.append(f"interpreter.sha256: frozen executable mismatch for {sys.platform}")

    diagnostics = []
    rules = package / "rules.md"
    try:
        stop = read_stop_rule(rules)
        if json.dumps(manifest.get("stop_rule"), sort_keys=True) != json.dumps(stop, sort_keys=True):
            mismatches.append("manifest.stop_rule: differs from the frozen rules.md")
        if stop.get("signed_by_owner") is not True:
            mismatches.append("stop_rule.signed_by_owner: owner signature required")
        if stop.get("arms") != ["A", "B"]:
            mismatches.append("stop_rule.arms: a shared Arm A and Arm B policy is required")
        if stop.get("progress_event_kinds") != list(PROGRESS_EVENT_KINDS):
            mismatches.append("stop_rule.progress_event_kinds: frozen progress kinds mismatch")
        thresholds = (stop["no_progress_s"], stop["no_module_progress_s"])
    except (OSError, ValueError, TypeError, KeyError) as exc:
        mismatches.append(f"stop_rule: invalid or missing stop rule: {exc}")
        return mismatches, diagnostics

    if expected == actual:
        try:
            gaps = progress_gaps(root)
        except (OSError, ValueError) as exc:
            mismatches.append(f"fin progress evidence: {exc}")
            return mismatches, diagnostics
        for label, threshold, gap_ms in zip(("T1", "T2"), thresholds, gaps):
            seconds, millis = divmod(gap_ms, 1000)
            diagnostics.append(f"{label}: threshold={threshold} s, measured fin gap={seconds}.{millis:03d} s")
            if threshold * 1000 < gap_ms:
                mismatches.append(f"{label}: threshold below measured fin gap")
    return mismatches, diagnostics


def verify(manifest_path, fin_store_dir) -> list:
    """Return mismatches in the frozen input, policy, interpreter and stop rule."""
    return _verify(manifest_path, fin_store_dir)[0]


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
    stop = read_stop_rule(package / "rules.md")
    pins = {}
    if args.force and manifest_path.exists():
        previous = json.loads(manifest_path.read_text(encoding="utf-8"))
        if not isinstance(previous, dict):
            raise ValueError("manifest must be an object")
        if "interpreter" in previous:
            pins = interpreter_pins(previous["interpreter"])
    pins[sys.platform] = interpreter_pin()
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
            "interpreter": pins,
            "stop_rule": stop,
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
            mismatches, diagnostics = _verify(args.manifest, args.fin_store)
            for line in diagnostics:
                print(line, flush=True)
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
