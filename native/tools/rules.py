"""Transport a rule table for a cooperating controller. No task mapping here."""

from __future__ import annotations

import re
import struct

from native.tools import hints
from native.tools.replay import check, fields

FORMAT = "LongKernel/rules/1"
CAPACITY = 16
SHARED = 0x401E0000
KEYS = {"domain", "writer", "reader", "address", "width", "store_pc", "load_pc"}


def number(value):
    check(
        isinstance(value, str) and re.fullmatch("0x[0-9a-f]{1,16}", value),
        "Expected a hexadecimal word in a rule",
    )
    return int(value, 16)


def read_rows(rows):
    check(isinstance(rows, list) and len(rows) <= CAPACITY, "Invalid rule count")
    seen = set()
    result = []
    for row in rows:
        check(isinstance(row, dict) and set(row) == KEYS, "Malformed rule")
        domain, writer, reader, addr, store, load = (
            number(row[k]) for k in ("domain", "writer", "reader", "address", "store_pc", "load_pc")
        )
        width = row["width"]
        check(
            type(width) is int
            and domain
            and writer
            and reader
            and writer != reader
            and (domain, reader, addr, width) not in seen,
            "Ambiguous role or duplicate rule",
        )
        check(
            type(width) is int
            and width in (1, 2, 4, 8)
            and SHARED <= addr <= SHARED + 8192 - width
            and all(0x40000000 <= pc < 0x40200000 and pc % 2 == 0 for pc in (store, load)),
            "Invalid access site",
        )
        seen.add((domain, reader, addr, width))
        result.append(
            (domain, writer, reader, ((addr - SHARED) << 8) | width, (store << 32) | load)
        )
    return result


def profile(path, kernel):
    return hints.load_table(path, kernel, FORMAT, read_rows)


def write_profile(path, doc):
    hints.write_profile(path, doc, read_rows)


def trailer(doc):
    rows = read_rows(doc["entries"])
    return struct.pack("<8sQ", b"LKORDER1", len(rows)) + b"".join(
        struct.pack("<5Q", *row) for row in reversed(rows)
    )


def exported(output):
    rows = []
    counts = []
    for line in output.splitlines():
        if not line.startswith(("LKRULES ", "LKRULE ")):
            continue
        tag, *words = line.split()
        try:
            row = fields(words)
            if tag == "LKRULES":
                counts.append(row["count"])
            else:
                rows.append(
                    dict(
                        domain=hex(row["domain"]),
                        writer=hex(row["writer"]),
                        reader=hex(row["reader"]),
                        address=hex(SHARED + (row["site"] >> 8)),
                        width=row["site"] & 255,
                        store_pc=hex(row["pcs"] >> 32),
                        load_pc=hex(row["pcs"] & 0xFFFFFFFF),
                    )
                )
        except (KeyError, TypeError, ValueError) as exc:
            raise ValueError("Malformed rule output") from exc
    check(counts == [len(rows)], "Expected one LKRULES table from an opt-in controller")
    read_rows(rows)
    return rows
