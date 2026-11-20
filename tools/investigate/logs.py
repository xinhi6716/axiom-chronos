"""Stream-json tools indexed by their explicit tool-use id."""

from datetime import datetime
import json
from pathlib import Path


def records(path):
    if Path(path).is_file():
        with Path(path).open(encoding="utf-8") as stream:
            for line, text in enumerate(stream, 1):
                if text.strip():
                    yield line, json.loads(text)


def milliseconds(timestamp):
    return int(datetime.fromisoformat(timestamp.replace("Z", "+00:00")).timestamp() * 1000) if timestamp else None


def blocks(record):
    message = record.get("message")
    content = message.get("content", []) if isinstance(message, dict) else []
    return content if isinstance(content, list) else []


def content_text(content):
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(content_text(x.get("text", x)) if isinstance(x, dict) and "text" in x
                         else json.dumps(x, ensure_ascii=False) for x in content)
    return json.dumps(content, ensure_ascii=False)


def calls(directory):
    pending, completed = {}, {}
    for path in sorted(Path(directory).glob("*.jsonl")):
        for line, record in records(path):
            for block in blocks(record):
                source = f"logs/{path.name}:{line}"
                if block.get("type") == "tool_use":
                    pending.setdefault(block["id"], dict(name=block["name"], input=block.get("input") or {},
                        start_ms=milliseconds(record.get("timestamp")), source=source))
                elif block.get("type") == "tool_result":
                    key = block.get("tool_use_id")
                    if key in pending:
                        completed.setdefault(key, {**pending[key], "end_ms": milliseconds(record.get("timestamp")),
                            "result_source": source, "text": content_text(block.get("content")),
                            "is_error": block.get("is_error", False)})
    return list(completed.values())
