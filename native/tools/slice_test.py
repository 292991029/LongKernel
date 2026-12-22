"""Recompute all six-job forward dataflow graphs and compare with RV64 cuts."""

from __future__ import annotations

import argparse
import hashlib
import itertools
import json
import struct
from pathlib import Path

import kernel as k

SLICE_APPS = {
    "slice": "SLICE PASS",
    "prefix": "PREFIX PASS",
    "sliceorder": "SLICE ORDER PASS",
    "slicedisk": "SLICE DISK PASS",
    "slicequeue": "SLICE QUEUE PASS",
    "slicesync": "SLICE SYNC PASS",
    "slicelife": "SLICE LIFE PASS",
    "slicemulti": "SLICE MULTI PASS",
    "slicedag": "SLICE DAG PASS",
    "sliceatom": "SLICE ATOMIC PASS",
    "prune-c": "SLICE C PASS",
}
SLICE_DISK = {"slicedisk": 2, "slicequeue": 15}


def oracle(graph):
    # Two direct executions of ordinary loads and stores, without looking
    # at the kernel's conflict reasons or tracing a dependency graph.
    def execute(seed):
        values = []
        bits = graph
        for job in range(6):
            result = 1 << job
            if job == 0:
                result |= seed
            for value in values:
                if bits & 1:
                    result |= value
                bits >>= 1
            values.append(result)
        return values

    unchanged = sum(
        1 << i
        for i, (old, new) in enumerate(zip(execute(0), execute(128), strict=True))
        if old == new
    )
    return struct.pack("<HB", graph, unchanged)


def expected(rows):
    kept = sum(row[2].bit_count() for row in rows)
    empty = sum(row[2] == 0 for row in rows)
    downstream = len(rows) * 5 - kept
    return dict(graphs=len(rows), empty=empty, kept=kept, downstream=downstream)


def marker(summary):
    return "SLICE MATRIX PASS | " + " ".join(f"{key}={value}" for key, value in summary.items())


def references():
    return [oracle(graph) for graph in range(1 << 15)]


def verify_matrix(image, app, *, full=False):
    rows = references()
    runs = []
    for i, (clock, harts) in enumerate(itertools.product(("count", "wall"), range(1, 5))):
        # Three-byte records. LKB2 accepts up to 64 KiB per boot.
        for first, stride in [(0, 2), (1, 2)] if full else [(i, 8)]:
            batch = rows[first::stride]
            payload = b"".join(batch)
            summary = expected(batch)
            output = k.boot(
                app, kernel=image, payload=payload, clock=clock, harts=harts, timeout=360
            )
            if marker(summary) not in output or "FAIL" in output or "PANIC" in output:
                raise RuntimeError(output[-1800:])
            runs.append(
                dict(
                    clock=clock,
                    harts=harts,
                    first=first,
                    stride=stride,
                    **summary,
                    input_sha256=hashlib.sha256(payload).hexdigest(),
                    output=output.strip(),
                )
            )
            print(f"PASS slice reference {clock} harts={harts} | {len(batch)} graphs", flush=True)
    total = {key: sum(row[key] for row in runs) for key in expected(rows)}
    return dict(
        kernel_sha256=hashlib.sha256(image.read_bytes()).hexdigest(),
        client_sha256=hashlib.sha256(app.read_bytes()).hexdigest(),
        oracle_sha256=hashlib.sha256(b"".join(rows)).hexdigest(),
        summary=dict(boots=len(runs), **total),
        cases=runs,
    )


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument(
        "--full", action="store_true", help="Run all 32768 graphs at each clock and hart count"
    )
    cli.add_argument("--images", type=Path, default=k.DIST)
    cli.add_argument("-o", "--out", type=Path, default=k.BUILD / "slice-matrix.json")
    opt = cli.parse_args()
    if opt.out.suffix.lower() != ".json":
        cli.error("Use a .json output path")
    data = verify_matrix(
        opt.images / "LongKernel-rv64.elf", opt.images / "probes/slicematrix.elf", full=opt.full
    )
    opt.out.parent.mkdir(parents=True, exist_ok=True)
    opt.out.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    print("SLICE MATRIX PASS", data["summary"])


if __name__ == "__main__":
    main()
