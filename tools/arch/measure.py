"""Read-only structural metrics for Rust source trees (Python 3.12, stdlib only).

This is a lexical measurement, not a Rust compiler: macro bodies and cfg-gated
code are counted as written. Comments and literals never create code findings.
Binary crate::/super:: paths resolve within that binary, not the lib graph;
only library-qualified paths in binary roots and their modules are reported.
"""

import argparse
from bisect import bisect_left
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from rustpaths import ResolutionError, module_graph, strongly_connected
import ratchet


IDENT = r"(?:r#)?[^\W\d]\w*"
TOKEN = re.compile(IDENT + r"|::|[^\s]", re.UNICODE)
RAW_STRING = re.compile(r'(?:br|r)(#*)"')
CHAR = re.compile(r"'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|[^\r\n])|[^'\\\r\n])'")
ESCAPE = re.compile(r"\\(?:u\{([0-9a-fA-F_]+)\}|x([0-9a-fA-F]{2})|\r?\n\s*|.)")


def unescape(value: str) -> str:
    """Decode Rust string escapes, including Unicode and line continuations."""
    def replace(match):
        if match[1] is not None:
            return chr(int(match[1].replace("_", ""), 16))
        if match[2] is not None:
            return chr(int(match[2], 16))
        escape = match[0][1:]
        if escape.startswith(("\n", "\r\n")):
            return ""
        return {"n": "\n", "r": "\r", "t": "\t", "0": "\0"}.get(escape, escape)

    return ESCAPE.sub(replace, value)


@dataclass(frozen=True)
class Token:
    text: str
    offset: int
    literal: str | None = None


@dataclass
class Source:
    code: str
    tokens: list[Token]
    line_comments: int


def scan(text: str) -> Source:
    """Blank comments/literals while preserving offsets and line breaks.

    Literal tokens have empty text, so only explicit reason extraction can
    access their decoded values; their contents are never scanned as code.
    """
    masked = list(text)
    literals = []
    line_comments = 0
    i = 0

    def blank(start, end):
        masked[start:end] = [c if c in "\r\n" else " " for c in text[start:end]]

    while i < len(text):
        start = i
        if text.startswith("//", i):
            if text.startswith("////", i) or not text.startswith(("///", "//!"), i):
                line_comments += 1
            end = text.find("\n", i)
            i = len(text) if end == -1 else end
        elif text.startswith("/*", i):
            depth = 1
            i += 2
            while i < len(text) and depth:
                if text.startswith("/*", i):
                    depth += 1
                    i += 2
                elif text.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    i += 1
        else:
            boundary = i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")
            raw = RAW_STRING.match(text, i) if boundary and text[i] in "br" else None
            if raw:
                closing = '"' + raw[1]
                end = text.find(closing, raw.end())
                i = len(text) if end == -1 else end + len(closing)
                value = text[raw.end():len(text) if end == -1 else end]
                literals.append(Token("", start, value))
            elif text[i] == '"' or (boundary and text.startswith('b"', i)):
                content = i + (2 if text[i] == "b" else 1)
                i = content
                while i < len(text) and text[i] != '"':
                    i += 2 if text[i] == "\\" else 1
                literals.append(Token("", start, unescape(text[content:i])))
                i = min(i + 1, len(text))
            else:
                quote = i + 1 if boundary and text.startswith("b'", i) else i
                char = CHAR.match(text, quote) if text[quote] == "'" else None
                if not char:
                    i += 1
                    continue
                i = char.end()
        blank(start, i)

    code = "".join(masked)
    tokens = [Token(m[0], m.start()) for m in TOKEN.finditer(code)]
    tokens.extend(literals)
    tokens.sort(key=lambda token: token.offset)
    return Source(code, tokens, line_comments)


def name(token: Token) -> str:
    return token.text.removeprefix("r#")


def delimiters(tokens: list[Token]) -> dict[int, int]:
    """Opening delimiter index -> closing index (literals are opaque)."""
    pairs = {}
    stack = []
    for i, token in enumerate(tokens):
        if token.text in ("(", "[", "{"):
            stack.append(i)
        elif stack and token.text == {"(": ")", "[": "]", "{": "}"}[tokens[stack[-1]].text]:
            pairs[stack.pop()] = i
    return pairs


def ignored_tests(source: Source, file: str) -> list[dict]:
    tokens = source.tokens
    pairs = delimiters(tokens)
    functions = list(re.finditer(r"\bfn\s+(" + IDENT + ")", source.code))
    positions = [match.start() for match in functions]
    result = []
    for i in range(len(tokens) - 3):
        if [t.text for t in tokens[i:i + 3]] != ["#", "[", "ignore"]:
            continue
        end = pairs.get(i + 1)
        if end is None or tokens[i + 3].text not in ("]", "="):
            continue
        reason = ""
        if i + 5 == end and tokens[i + 3].text == "=":
            reason = tokens[i + 4].literal or ""
        following = bisect_left(positions, tokens[end].offset)
        test = functions[following][1].removeprefix("r#") if following < len(functions) else ""
        result.append({"file": file, "test": test, "reason": reason})
    return result


def group_skips(source: Source) -> list[dict]:
    tokens = source.tokens
    pairs = delimiters(tokens)
    modules = {
        i + 2: name(tokens[i + 1])
        for i in range(len(tokens) - 2)
        if tokens[i].text == "mod" and tokens[i + 2].text == "{"
        and re.fullmatch(IDENT, tokens[i + 1].text)
    }
    scopes = []
    result = []
    for i, token in enumerate(tokens):
        if token.text == "{":
            scopes.append(modules.get(i))
        elif token.text == "}" and scopes:
            scopes.pop()
        if token.text != "group_tests" or i + 2 >= len(tokens) or tokens[i + 1].text != "!":
            continue
        opening = i + 2
        end = pairs.get(opening, opening)
        module = next((scope for scope in reversed(scopes) if scope), "")
        j = opening + 1
        while j < end:
            if (j + 2 < end and re.fullmatch(IDENT, tokens[j].text)
                    and tokens[j + 1].text == ":" and tokens[j + 2].literal is not None):
                group = f"{module}::{name(tokens[j])}" if module else name(tokens[j])
                result.append({"group": group, "reason": tokens[j + 2].literal})
            while j < end and tokens[j].text != ",":
                j = pairs.get(j, j) + 1
            j += 1
    return sorted(result, key=lambda row: row["group"])


def git_commit(repo: Path) -> str:
    try:
        result = subprocess.run(
            ["git", "-C", str(repo), "rev-parse", "HEAD"],
            capture_output=True, text=True, check=False, timeout=10,
        )
    except (OSError, subprocess.TimeoutExpired, UnicodeError):
        return "unknown"
    commit = result.stdout.strip().lower()
    return commit if result.returncode == 0 and re.fullmatch(r"[0-9a-f]{40}", commit) else "unknown"


def measure(repo: Path, commit: str | None = None) -> dict:
    src = repo / "src"
    top_modules = sorted({
        path.stem if path.is_file() else path.name
        for path in src.iterdir()
        if (path.is_file() and path.suffix == ".rs" and path.name not in ("lib.rs", "main.rs"))
        or (path.is_dir() and path.name != "bin")
    })
    sources = {}
    big_files = []
    ignored = []
    private_background = []
    line_comments = 0
    pub_mods = []
    skips = []
    files = sorted({*src.rglob("*.rs"), *(repo / "tests").rglob("*.rs")})
    for path in files:
        if not path.is_file():
            continue
        relative = path.relative_to(repo)
        file = relative.as_posix()
        text = path.read_text(encoding="utf-8")
        source = scan(text)
        ignored.extend(ignored_tests(source, file))
        if file == "tests/desktop_architecture.rs":
            skips = group_skips(source)
        if relative.parts[0] != "src":
            continue
        sources[file] = source
        line_comments += source.line_comments
        lines = len(text.splitlines())
        if lines > 1000:
            big_files.append({"path": file, "lines": lines})
        if file == "src/lib.rs":
            pub_mods = sorted({
                match[1].removeprefix("r#")
                for match in re.finditer(r"\bpub\s+mod\s+(" + IDENT + r")\s*;", source.code)
            })
        if not file.startswith("src/desktop/ux/real/"):
            private_background.extend(
                f"{file}:{line}"
                for line, code in enumerate(source.code.splitlines(), 1)
                if re.search(r"\bServiceBackground\b", code)
            )
    edges, occurrences, bin_uses, reexports = module_graph(repo, sources, top_modules, scan)
    edge_pairs = {(edge["from"], edge["to"]) for edge in edges}
    fan_out = {}
    for edge in edges:
        fan_out.setdefault(edge["from"], []).append(edge["to"])
    return {
        "version": 1,
        "commit": commit if commit is not None else git_commit(repo),
        "top_modules": top_modules,
        "edges": edges,
        "cycles": [[a, b] for a, b in sorted(edge_pairs) if a < b and (b, a) in edge_pairs],
        "fan_out": fan_out,
        "domain_edges": [edge for edge in edges if edge["from"] in ("orch", "bridge")
                         and edge["to"] in ("research_program", "research_workspace", "paper")],
        "big_files": sorted(big_files, key=lambda row: row["path"]),
        "pub_mods": pub_mods,
        "ignored": sorted(ignored, key=lambda row: (row["file"], row["test"])),
        "group_skips": skips,
        "private_service_background": sorted(private_background),
        "line_comments": line_comments,
        "sccs": strongly_connected(edges),
        "uses": occurrences,
        "bin_uses": bin_uses,
        "reexports": reexports,
    }


class Parser(argparse.ArgumentParser):
    def error(self, message):
        self.exit(2, f"error: {message}\n")


def output_error(path: Path, error: Exception) -> int:
    message = f"measure: {path}: {error}".replace("\r", "\\r").replace("\n", "\\n")
    print(message, file=sys.stderr)
    return 2


def write_output(path: Path, payload: bytes) -> None:
    """Publish complete bytes with a same-directory atomic replacement."""
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="wb", dir=path.parent, prefix=".measure-", suffix=".tmp", delete=False,
        ) as stream:
            temporary = Path(stream.name)
            stream.write(payload)
        # Close before replacing: Windows cannot rename an open temporary file.
        os.replace(temporary, path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def main(argv: list[str] | None = None) -> int:
    parser = Parser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True)
    parser.add_argument("--json", action="store_true", help="JSON output (also the default)")
    parser.add_argument(
        "--commit", action="append",
        help="Commit id (7 to 40 hex digits or unknown); defaults to Git HEAD or unknown",
    )
    output_options = parser.add_mutually_exclusive_group()
    output_options.add_argument("--out", type=Path, help="Write JSON atomically to a file outside --repo")
    output_options.add_argument("--check", type=Path, help="Check structural debt against a baseline")
    output_options.add_argument("--ratchet", type=Path, help="Atomically create or shrink a baseline")
    parser.add_argument("--rules", type=Path, help="Initialize council-ruled layer metadata")
    parser.add_argument("--reference", type=Path, help="Integrator baseline; candidate debt can only shrink")
    parser.add_argument("--merging", action="append", default=[], help="Owner module whose assigned edges must be gone")
    parser.add_argument("--final", action="store_true", help="Require the final DAG and fan-out targets")
    args = parser.parse_args(argv)
    if args.rules and not args.ratchet:
        parser.error("--rules requires --ratchet")
    if (args.reference or args.merging or args.final) and not (args.check or args.ratchet):
        parser.error("--reference, --merging and --final require --check or --ratchet")
    if args.commit is not None:
        if len(args.commit) > 1:
            parser.exit(2, "measure: --commit was given more than once\n")
        commit = args.commit[0]
        if commit != "unknown" and not re.fullmatch(r"[0-9a-fA-F]{7,40}", commit):
            parser.exit(2, f"measure: {commit!r}: expected a commit id (7 to 40 hex digits or unknown)\n")
        args.commit = commit.lower()
    if not args.repo.is_dir():
        parser.error("--repo is missing or is not a directory")
    if not (args.repo / "src").is_dir():
        parser.error("--repo must contain a src/ directory")
    if args.out is not None:
        try:
            output = args.out.resolve()
            # WindowsPath containment is case-insensitive; resolve follows links
            # and collapses '..'. Write to this real path, not an input symlink.
            if output.is_relative_to(args.repo.resolve()):
                raise ValueError("output path resolves inside --repo")
            if not output.parent.is_dir():
                raise ValueError("output parent directory does not exist")
            if output.is_dir():
                raise ValueError("output path is an existing directory")
        except (OSError, ValueError, RuntimeError) as error:
            return output_error(args.out, error)
    try:
        metrics = measure(args.repo, args.commit)
    except ResolutionError as error:
        print(str(error), file=sys.stderr)
        return 2
    baseline = args.check or args.ratchet
    if baseline is not None:
        try:
            old = ratchet.validate(json.loads(baseline.read_bytes())) if baseline.exists() else None
            if args.check and old is None:
                raise ValueError("baseline does not exist")
            if args.ratchet and not re.fullmatch(r"[0-9a-f]{40}", metrics["commit"]):
                raise ValueError("ratchet requires a known 40-digit commit")
            if args.rules:
                old = ratchet.attach_rules(metrics, old or ratchet.view(metrics), json.loads(args.rules.read_bytes()))
            if (args.merging or args.final) and old is None:
                raise ValueError("merge/final checks require a ruled baseline")
            failures = ratchet.violations(metrics, old) if old is not None else []
            if old is not None:
                failures.extend(ratchet.ruled_failures(metrics, old, args.merging, args.final))
            if args.reference:
                if old is None:
                    raise ValueError("reference comparison needs a candidate baseline")
                failures.extend(ratchet.reference_failures(
                    old, ratchet.validate(json.loads(args.reference.read_bytes())), metrics))
            if failures:
                ratchet.diagnostic(failures)
                return 1
            if args.ratchet:
                value = ratchet.shrink(metrics, old) if old is not None else ratchet.view(metrics)
                baseline.parent.mkdir(parents=True, exist_ok=True)
                write_output(baseline, (json.dumps(value, indent=2) + "\n").encode("utf-8"))
            print(f"arch ratchet: ok ({len(metrics['cycles'])} pairs, {len(metrics['sccs'])} SCCs)")
            return 0
        except (OSError, ValueError, UnicodeError, TypeError, KeyError) as error:
            return output_error(baseline, error)
    # Binary output fixes both the encoding and LF newline on every platform.
    payload = (json.dumps(metrics, indent=2) + "\n").encode("utf-8")
    if args.out is None:
        sys.stdout.buffer.write(payload)
    else:
        try:
            write_output(output, payload)
        except OSError as error:
            return output_error(args.out, error)
    return 0


if __name__ == "__main__":
    sys.exit(main())
