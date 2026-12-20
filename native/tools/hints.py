"""Persist a small ordered list of opaque scheduling hints outside the kernel."""

from __future__ import annotations

import json
import re
import struct
import tempfile
from pathlib import Path

from native.tools.replay import check, fields, fingerprint

FORMAT = "LongKernel/hints/1"
CAPACITY = 16


def valid_plan(plan):
    if not 1 <= plan & 255 <= 4:
        return False
    plan >>= 8
    while plan:
        if not 1 <= plan & 15 <= 8:
            return False
        plan >>= 4
    return True


def read_rows(rows):
    check(isinstance(rows, list) and len(rows) <= CAPACITY, "Invalid hint count")
    seen = set()
    result = []
    for r in rows:
        check(
            isinstance(r, dict)
            and set(r) == {"key", "plan"}
            and isinstance(r["key"], str)
            and re.fullmatch("[0-9a-f]{32}", r["key"])
            and isinstance(r["plan"], str)
            and re.fullmatch("0x[0-9a-f]{1,16}", r["plan"]),
            "Malformed schedule hint",
        )
        key = r["key"]
        plan = int(r["plan"], 16)
        check(key not in seen and valid_plan(plan), "Duplicate key or invalid schedule")
        result.append((int(key[:16], 16), int(key[16:], 16), plan))
        seen.add(key)
    return result


def load_table(path, kernel, format_id, rows):
    """Never silently replace an unrelated file or mix kernel builds."""
    version = fingerprint(kernel.read_bytes())
    if not path.exists():
        return {"format": format_id, "kernel_sha256": version, "entries": []}
    doc = json.loads(path.read_text(encoding="utf-8-sig"))
    check(
        isinstance(doc, dict)
        and doc.get("format") == format_id
        and set(doc) == {"format", "kernel_sha256", "entries"},
        f"Expected a {format_id} file",
    )
    check(
        doc["kernel_sha256"] == version,
        "Scheduling data belongs to another kernel build. Use another file.",
    )
    rows(doc["entries"])
    return doc


def profile(path, kernel):
    return load_table(path, kernel, FORMAT, read_rows)


def write_profile(path, doc, rows=read_rows):
    rows(doc["entries"])
    path.parent.mkdir(parents=True, exist_ok=True)
    # Write once after all requested cases have completed, never mid-trial.
    with tempfile.TemporaryDirectory(dir=path.parent, prefix="hints-") as temp:
        stage = Path(temp) / "schedule.json"
        stage.write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")
        stage.replace(path)


def trailer(doc):
    entries = read_rows(doc["entries"])
    # Kernel inserts at the front. Restore least recently used first.
    return struct.pack("<8sQ", b"LKADAPT1", len(entries)) + b"".join(
        struct.pack("<QQQ", *r) for r in reversed(entries)
    )


def exported(output):
    rows = []
    headers = []
    for line in output.splitlines():
        if line.startswith(("LKHINTS ", "LKSLOT ")):
            tag, *data = line.split()
            try:
                r = fields(data)
                if tag == "LKHINTS":
                    headers.append(r["count"])
                else:
                    rows.append({"key": f"{r['hi']:016x}{r['lo']:016x}", "plan": hex(r["plan"])})
            except (ValueError, KeyError) as exc:
                raise ValueError("Malformed schedule hint output") from exc
    check(headers == [len(rows)], "Expected one LKHINTS table from an opt-in controller")
    read_rows(rows)
    return rows


def decision(output, summary, paths):
    rows = exported(output)
    meta = [fields(line.split()[1:]) for line in output.splitlines() if line.startswith("LKHINT ")]
    check(len(meta) == 1 and meta[0]["count"] == len(rows), "Missing ADAPT result")
    event = meta[0]
    event["key"] = f"{event.pop('hi'):016x}{event.pop('lo'):016x}"
    predicted = event["predicted"]
    check(paths[0]["plan"] == (predicted or event["original"]), "Incorrect first schedule")
    if event["hits"]:
        check(
            predicted
            and event["hits"] == 1
            and not event["rejected"]
            and not event["learned"]
            and event["original_stop"] == 0
            and summary["winner"] == 1
            and len(paths) == 1
            and paths[0]["reason"] == "FINISHED",
            "A hit must succeed before retry",
        )
    else:
        original = int(bool(predicted))
        check(
            event["rejected"] == original
            and len(paths) > original
            and paths[original]["plan"] == event["original"]
            and paths[original]["stop"] == event["original_stop"],
            "Missing original order after miss",
        )
    if event["learned"]:
        check(
            summary["winner"] > 1 and paths[summary["winner"] - 1]["plan"] == event["learned"],
            "Only an accepted alternative may be learned",
        )
    keep = event["learned"] or (predicted if event["hits"] else 0)
    found = next((int(r["plan"], 16) for r in rows if r["key"] == event["key"]), 0)
    check(found == keep, "Unexpected hint after execution")
    return event, rows
