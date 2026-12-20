"""Transport learned predicates. The guest owns matching, experiments and updates."""

from __future__ import annotations

import struct

from native.tools import hints, rules
from native.tools.replay import check, fields

FORMAT = "LongKernel/conditions/1"
LIMIT = 48
STATES = ("required", "optional")


def read_rows(entries):
    check(isinstance(entries, list) and len(entries) <= rules.CAPACITY, "Invalid rule count")
    check(
        all(isinstance(e, dict) and set(e) == rules.KEYS | {"conditions"} for e in entries),
        "Malformed conditional rule",
    )
    base = rules.read_rows([{k: row[k] for k in rules.KEYS} for row in entries])
    result = []
    size = 0
    for edge, entry in zip(base, entries, strict=True):
        rows = entry["conditions"]
        check(isinstance(rows, list) and len(rows) <= LIMIT - size, "Invalid number of conditions")
        size += len(rows)
        seen = set()
        out = []
        for row in rows:
            check(
                isinstance(row, dict) and set(row) == {"when", "order"} and row["order"] in STATES,
                "Malformed condition",
            )
            inputs = row["when"]
            check(isinstance(inputs, list) and 1 <= len(inputs) <= 3, "Invalid input count")
            tag = 1 + STATES.index(row["order"])
            spans = []
            values = [0] * 3
            for i, item in enumerate(inputs):
                check(
                    isinstance(item, dict) and set(item) == {"address", "width", "value"},
                    "Malformed input",
                )
                start = rules.number(item["address"]) - rules.SHARED
                n = item["width"]
                value = rules.number(item["value"])
                check(
                    type(n) is int
                    and n in (1, 2, 4, 8)
                    and 0 <= start <= 8192 - n
                    and value < 1 << (8 * n),
                    "Invalid input",
                )
                check(
                    all(end <= start or start + n <= begin for begin, end in spans),
                    "Overlapping inputs",
                )
                site = (start << 8) | n
                if not i:
                    check(site == edge[3], "Missing primary input")
                else:
                    check(i == 1 or start > spans[-1][0], "Unordered auxiliary inputs")
                    tag |= site << (8 + 24 * (i - 1))
                spans.append((start, start + n))
                values[i] = value
            key = (tag >> 8, *values)
            check(key not in seen, "Duplicate condition")
            seen.add(key)
            out.append((tag, *values))
        result.append((edge, out))
    return result


def profile(path, kernel):
    return hints.load_table(path, kernel, FORMAT, read_rows)


def write_profile(path, doc):
    hints.write_profile(path, doc, read_rows)


def trailer(doc):
    edges = read_rows(doc["entries"])
    chunks = [struct.pack("<8sQ", b"LKCOND01", len(edges))]
    for edge, rows in reversed(edges):
        chunks.append(struct.pack("<6Q", *edge, len(rows)))
        chunks.extend(struct.pack("<4Q", *row) for row in reversed(rows))
    return b"".join(chunks)


def exported(output):
    entries = [dict(e, conditions=[]) for e in rules.exported(output)]
    counts = []
    total = 0
    for line in output.splitlines():
        if not line.startswith(("LKCONDITIONS ", "LKIF ")):
            continue
        kind, *words = line.split()
        try:
            info = fields(words)
            if kind == "LKCONDITIONS":
                counts.append(info["count"])
                continue
            index = info["rule"]
            tag = info["tag"]
            check(
                0 <= index < len(entries) and 0 <= tag < 1 << 56 and tag & 255 in (1, 2),
                "Invalid tag or edge",
            )
            e = entries[index]
            site = ((rules.number(e["address"]) - rules.SHARED) << 8) | e["width"]
            when = []
            for i, loc in enumerate((site, (tag >> 8) & 0xFFFFFF, tag >> 32)):
                v = info["xyz"[i]]
                if loc:
                    check(len(when) == i, "Input gap")
                    when.append(
                        dict(address=hex(rules.SHARED + (loc >> 8)), width=loc & 255, value=hex(v))
                    )
                else:
                    check(v == 0, "Extra value")
            e["conditions"].append(dict(when=when, order=STATES[(tag & 255) - 1]))
            total += 1
        except (IndexError, KeyError, TypeError) as exc:
            raise ValueError("Malformed condition output") from exc
    check(counts == [total], "Expected one complete LKCONDITIONS table")
    read_rows(entries)
    return entries
