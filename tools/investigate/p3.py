"""Bounded P3 fault injection and evidence reduction (stdlib only)."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import tempfile
import time


def parse_gdb(text):
    records = []
    for block in re.split(r"(?m)(?=^Thread \d+ )", text):
        if not block.startswith("Thread "):
            continue
        name = re.search(r'"(p3-\d+)"', block.splitlines()[0])
        thread = name.group(1) if name else block.splitlines()[0].split(" (")[0]
        def frame(symbol, file, line=None):
            number = str(line) + r"\b" if line else r"\d+"
            return re.search(rf"(?m)^#\d+ .*\b{symbol}\b.* at (src/orch/{file}\.rs:{number})", block)
        wait, mapped = "unknown", None
        if frame("lock", "events"):
            wait, mapped = "events.lock", frame("lock", "events")
        elif frame("enter", "store"):
            wait, mapped = "store gate", frame("enter", "store")
        elif frame("acquire_once", "store"):
            wait, mapped = "store file lock", frame("acquire_once", "store")
        elif frame("dirty", "lifecycle") and frame("begin_inner", "lifecycle"):
            wait, mapped = "fake git child", frame("dirty", "lifecycle")
        else:
            for candidate, line in [("begin_inner", 597), ("finish_inner", 1092), ("release_claim", 829), ("waiting", 471)]:
                if frame(candidate, "lifecycle", line):
                    wait, mapped = "claims mutex", frame(candidate, "lifecycle", line)
                    break
        source = mapped or re.search(r" at (src/[^\s:]+\.rs:\d+)", block)
        records.append({"thread": thread, "wait": wait,
                        "source": source.group(1) if source else None,
                        "symbols_absent": source is None})
    return records


def summarize(calls, holder, frames, platform, injection):
    active = {}
    for row in calls:
        if row["state"] == "enter":
            active[row["thread"]] = {"thread": row["thread"], "call": row["call"],
                                     "wait": "unknown", "source": None, "symbols_absent": True}
        elif row["state"] == "exit":
            active.pop(row["thread"], None)
    for frame in frames:
        if frame["thread"] in active or frame["thread"].startswith("p3-"):
            active.setdefault(frame["thread"], {}).update(frame)
    for name, row in active.items():
        active[name] = {"thread": name, "call": row.get("call"), "wait": row.get("wait", "unknown"),
                        "source": row.get("source"), "symbols_absent": bool(row.get("symbols_absent", True))}
    mechanism = "unknown"
    if injection == "events" and "release_claim" in holder and any(
            row["wait"] == "events.lock" for row in active.values()):
        mechanism = "confirmed injected events wait"
    if injection == "slow_git" and any(row["wait"] == "fake git child" for row in active.values()):
        mechanism = "confirmed injected git wait"
    return {"status": "captured", "threads": sorted(active.values(), key=lambda r: r["thread"]),
            "fin_trigger": "unknown", "windows_dump": "NOT_RUN",
            "platform": platform, "injection": injection, "mechanism": mechanism,
            "holder_call": next((r[5:] for r in holder.splitlines() if r.startswith("call ")), None)}


def copy_store(source, destination):
    source, destination = Path(source).resolve(), Path(destination).resolve()
    if source == destination or source in destination.parents or destination in source.parents:
        raise ValueError("source and destination overlap")
    before = tree_hash(source)
    shutil.copytree(source, destination)
    units = destination / "units.tsv"
    lines = units.read_text(encoding="utf-8-sig").splitlines()
    rebound, missing = 0, 0
    for i in range(1, len(lines)):
        cells = lines[i].split("\t")
        if len(cells) >= 7 and cells[6]:
            brief = destination / "briefs" / cells[6].replace("\\", "/").rsplit("/", 1)[-1]
            if brief.is_file():
                cells[6] = str(brief)
                rebound += 1
            else:
                missing += 1
                cells[6] = str(destination / "missing-briefs" / cells[0])
            lines[i] = "\t".join(cells)
    units.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return {"status": "copied", "units": len(lines)-1, "rebound_briefs": rebound,
            "missing_briefs": missing, "input_sha256": before}


def tree_hash(root):
    digest = hashlib.sha256()
    for path in sorted(Path(root).rglob("*"), key=lambda p: p.relative_to(root).as_posix()):
        if path.is_file():
            digest.update(path.relative_to(root).as_posix().encode())
            digest.update(b"\0")
            digest.update(hashlib.sha256(path.read_bytes()).digest())
    return digest.hexdigest()


FAKE_GIT = r'''
use std::{env,fs,path::PathBuf,thread,time::{Instant,Duration}};
fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let root = PathBuf::from(env::var_os("P3_WORK").unwrap());
    if args.first().map(String::as_str) == Some("status") && root.join("git-arm").exists() {
        fs::write(root.join("git-entered"), "status under begin").unwrap();
        let start = Instant::now();
        while !root.join("git-release").exists() && start.elapsed() < Duration::from_secs(30) {
            thread::sleep(Duration::from_millis(10));
        }
    }
    if args.iter().any(|a| a == "--is-inside-work-tree") { println!("true"); }
    if args.first().map(String::as_str) == Some("write-tree") { println!("0000000000000000000000000000000000000000"); }
}
'''


def read_calls(root):
    path = root / "calls.jsonl"
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()] if path.exists() else []


def wait_file(path, child, deadline):
    while not path.exists():
        if child.poll() is not None:
            raise RuntimeError(f"child exited {child.returncode} before {path.name}")
        if time.monotonic() >= deadline:
            raise TimeoutError(f"watchdog deadline before {path.name}")
        time.sleep(0.02)


def capture(root, child, output, deadline):
    holder_path = root / "home/orchestrate/store/.orch.lock"
    holder = holder_path.read_text(encoding="utf-8") if holder_path.exists() else ""
    (output / "store-holder.txt").write_text(holder, encoding="utf-8")
    calls = read_calls(root)
    (output / "inflight.jsonl").write_text("".join(json.dumps(r) + "\n" for r in calls), encoding="utf-8")
    frames, dump = [], "NOT_RUN"
    if os.name != "nt" and shutil.which("gdb") and child.poll() is None:
        command = ["gdb", "-q", "-nx", "-batch", "-ex", "set pagination off", "-ex",
                   "thread apply all bt", "-p", str(child.pid)]
        result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                text=True, timeout=max(0.1, min(10, deadline-time.monotonic())))
        (output / "gdb.txt").write_text(result.stdout, encoding="utf-8")
        frames = parse_gdb(result.stdout)
        dump = "captured" if result.returncode == 0 and frames else "FAILED"
    db = sqlite3.connect(output / "capture.sqlite")
    with db:
        db.execute("CREATE TABLE calls (ordinal INTEGER, thread TEXT, call TEXT, state TEXT, record TEXT)")
        db.executemany("INSERT INTO calls VALUES (?, ?, ?, ?, ?)",
                       [(i, r["thread"], r["call"], r["state"], json.dumps(r)) for i, r in enumerate(calls)])
        db.execute("CREATE TABLE frames (thread TEXT, wait TEXT, source TEXT, symbols_absent INTEGER)")
        db.executemany("INSERT INTO frames VALUES (?, ?, ?, ?)",
                       [(r["thread"], r["wait"], r["source"], r["symbols_absent"]) for r in frames])
        queried_calls = [json.loads(row[0]) for row in db.execute("SELECT record FROM calls ORDER BY ordinal")]
        queried_frames = [dict(zip(["thread", "wait", "source", "symbols_absent"], row))
                          for row in db.execute("SELECT * FROM frames")]
    db.close()
    summary = summarize(queried_calls, holder, queried_frames, "windows" if os.name == "nt" else "linux",
                        os.environ.get("P3_INJECTION", "unknown"))
    summary["gdb"] = dump
    return summary


def scenario(binary, fake_git, source, output, injection, seconds):
    output.mkdir(parents=True)
    with tempfile.TemporaryDirectory(prefix="p3-") as tmp:
        root = Path(tmp)
        (root / "disposable-p3").touch()
        copied = copy_store(source, root / "home/orchestrate/store")
        env = dict(os.environ, P3_WORK=str(root), P3_INJECTION=injection, AXIOM_HOME=str(root / "home"))
        env["PATH"] = str(fake_git.parent) + os.pathsep + env["PATH"]
        children, handles, starts = [], [], []
        deadline = time.monotonic() + seconds
        def start(test, log):
            handle = (output / log).open("w", encoding="utf-8")
            handles.append(handle)
            child = subprocess.Popen([str(binary), "--ignored", "--exact", test, "--nocapture"],
                                     env=env, stdout=handle, stderr=subprocess.STDOUT)
            children.append(child)
            starts.append({"pid": child.pid, "started_ns": time.time_ns(), "role": test})
            return child
        child = start("p3_manual", "workload.log")
        result = {"injection": injection, "copy": copied, "fin_trigger": "unknown"}
        try:
            wait_file(root / "ready", child, deadline)
            if injection == "events":
                holder = start("p3_events_holder", "holder.log")
                wait_file(root / "events-held", holder, deadline)
                (output / "events-holder.txt").write_text((root / "events-held").read_text(), encoding="utf-8")
            if injection == "slow_git":
                (root / "git-arm").touch()
            (root / "go").touch()
            wait_file(root / "loaded", child, deadline)
            if injection != "none":
                until = min(deadline, time.monotonic()+2)
                while time.monotonic() < until:
                    time.sleep(0.02)
            os.environ["P3_INJECTION"] = injection
            result.update(capture(root, child, output, deadline))
            result["loaded_threads"] = 16
            result["injection_held_at_capture"] = injection != "none" and child.poll() is None
            released = time.monotonic()
            (root / "git-release").touch()
            (root / "events-release").touch()
            child.wait(timeout=max(0.1, deadline-time.monotonic()))
            result["recovered_after_release"] = child.returncode == 0 and (root / "done").exists()
            result["recovery_seconds"] = round(time.monotonic()-released, 3)
            calls = read_calls(root)
            result["completed_calls"] = sum(r["state"] == "exit" for r in calls)
            result["errors"] = [{"thread": r["thread"], "kind": r["result"].split(":", 1)[0]}
                                for r in calls if r["state"] == "exit" and r["result"].startswith("ERROR")]
            result["outcome"] = "completed" if child.returncode == 0 else "FAILED"
        except (TimeoutError, subprocess.TimeoutExpired, RuntimeError) as error:
            result.update(outcome="watchdog_or_setup_failure", error=str(error))
        finally:
            (root / "git-release").touch()
            (root / "events-release").touch()
            for process in children:
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=2)
            for handle in handles:
                handle.close()
            (output / "processes.json").write_text(json.dumps(starts, indent=2), encoding="utf-8")
            (output / "calls-final.jsonl").write_text("".join(json.dumps(r)+"\n" for r in read_calls(root)), encoding="utf-8")
        result["source_unchanged"] = tree_hash(source) == copied["input_sha256"]
        (output / "result.json").write_text(json.dumps(result, indent=2)+"\n", encoding="utf-8")
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--source-store", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--deadline", type=float, default=40)
    args = parser.parse_args()
    if args.deadline <= 0:
        parser.error("deadline must be positive")
    args.output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="p3-git-") as tmp:
        root = Path(tmp)
        source = root / "fake.rs"
        source.write_text(FAKE_GIT, encoding="utf-8")
        fake = root / ("git.exe" if os.name == "nt" else "git")
        subprocess.run(["rustc", str(source), "-o", str(fake)], check=True, timeout=60)
        results = [scenario(args.binary.resolve(), fake, args.source_store.resolve(), args.output / injection,
                            injection, args.deadline) for injection in ["none", "slow_git", "events"]]
    (args.output / "results.json").write_text(json.dumps(results, indent=2)+"\n", encoding="utf-8")
    print(json.dumps([{"injection": r["injection"], "outcome": r["outcome"],
                       "mechanism": r.get("mechanism"), "completed_calls": r.get("completed_calls"),
                       "errors": r.get("errors"), "fin_trigger": r["fin_trigger"]} for r in results], indent=2))
    return 0 if all(r["outcome"] == "completed" and r["source_unchanged"] and not r["errors"] for r in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
