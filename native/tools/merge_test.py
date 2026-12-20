"""Differentially test branch merge against every permutation of four workers."""

from __future__ import annotations

import argparse
import hashlib
import itertools
import json
import struct
from pathlib import Path

import kernel as k

MERGE_APPS = {
    "merge": "MERGE PASS",
    "mergeorder": "MERGE ORDER PASS",
    "mergelife": "MERGE LIFE PASS",
    "mergecap": "MERGE CAPACITY PASS",
    "mergeatom": "MERGE ATOMIC PASS",
    "mergeio": "MERGE DISK PASS",
    "mergesync": "MERGE SYNC PASS",
    "combine-c": "MERGE C PASS",
    "mergedag": "MERGE DAG PASS",
    "mergerank": "MERGE RANK PASS",
}
MERGE_DISK = {"mergeio": 1, "mergedag": 15}

EDGES = [(i, j) for i in range(4) for j in range(4) if i != j]
SUBSETS = sorted(range(1, 16), key=lambda mask: (-mask.bit_count(), mask))
ORDERS = {
    mask: list(itertools.permutations(i for i in range(4) if mask >> i & 1)) for mask in SUBSETS
}


def oracle(graph):
    # Independent reference. Start with all bytes zero, execute a sequence
    # and reject it as soon as any read returns a nonzero byte.
    inputs = [0] * 4
    for bit, (reader, writer) in enumerate(EDGES):
        if graph >> bit & 1:
            inputs[reader] |= 1 << writer

    def same_reads(order):
        written = 0
        for worker in order:
            if inputs[worker] & written:
                return False
            written |= 1 << worker
        return True

    strict = next(
        mask for mask in SUBSETS if all(not inputs[i] & mask for i in range(4) if mask >> i & 1)
    )
    for mask in SUBSETS:
        for order in ORDERS[mask]:
            if same_reads(order):
                packed = sum((task + 1) << (4 * i) for i, task in enumerate(order))
                return struct.pack("<HBBH", graph, strict, mask, packed)
    raise AssertionError("A single worker is always an admissible subset")


def verify_matrix(image, app, *, full=False):
    reference = [oracle(i) for i in range(1 << len(EDGES))]
    assert sum(row[3] == 15 for row in reference) == 543
    runs = []
    for i, (clock, harts) in enumerate(itertools.product(("count", "wall"), range(1, 5))):
        rows = reference if full else reference[i::8]
        payload = b"".join(rows)
        accepted = sum(r[3] == 15 for r in rows)
        receipts = sum(r[3].bit_count() for r in rows)
        marker = f"MERGE MATRIX PASS | graphs={len(rows)} full={accepted} cycles={len(rows) - accepted} receipts={receipts}"
        serial = k.boot(app, kernel=image, payload=payload, clock=clock, harts=harts, timeout=180)
        if marker not in serial or "FAIL" in serial or "PANIC" in serial:
            raise RuntimeError(serial[-1600:])
        runs.append(
            dict(
                clock=clock,
                harts=harts,
                first=0 if full else i,
                stride=1 if full else 8,
                graphs=len(rows),
                complete=accepted,
                receipts=receipts,
                input_sha256=hashlib.sha256(payload).hexdigest(),
                output=serial.strip(),
            )
        )
        print(f"PASS merge reference {clock} harts={harts} | {len(rows)} graphs", flush=True)
    return dict(
        kernel_sha256=hashlib.sha256(image.read_bytes()).hexdigest(),
        client_sha256=hashlib.sha256(app.read_bytes()).hexdigest(),
        oracle_sha256=hashlib.sha256(b"".join(reference)).hexdigest(),
        summary=dict(
            boots=len(runs),
            graphs=sum(r["graphs"] for r in runs),
            complete=sum(r["complete"] for r in runs),
            receipts=sum(r["receipts"] for r in runs),
        ),
        cases=runs,
    )


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument(
        "--full", action="store_true", help="Run all 4096 graphs at each clock and hart count"
    )
    cli.add_argument("--images", type=Path, default=k.DIST)
    cli.add_argument("-o", "--out", type=Path, default=k.BUILD / "merge-matrix.json")
    opt = cli.parse_args()
    if opt.out.suffix.lower() != ".json":
        cli.error("Use a .json output path")
    data = verify_matrix(
        opt.images / "LongKernel-rv64.elf", opt.images / "probes/mergematrix.elf", full=opt.full
    )
    opt.out.parent.mkdir(parents=True, exist_ok=True)
    opt.out.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    print("MERGE MATRIX PASS", data["summary"])


if __name__ == "__main__":
    main()
