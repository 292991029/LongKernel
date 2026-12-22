"""Independent six-node dataflow oracle for targeted incremental execution."""

from __future__ import annotations

import argparse
import hashlib
import itertools
import json
import struct
from pathlib import Path

import kernel as k

DERIVE_APPS = {
    "derive": "DERIVE PASS",
    "derive-c": "DERIVE C PASS",
    "extract": "EXTRACT PASS",
    "reroute": "REROUTE PASS",
    "deriveipc": "DERIVE IPC PASS",
    "derivedisk": "DERIVE DISK PASS",
    "deriveatom": "DERIVE ATOMIC PASS",
    "derivelife": "DERIVE LIFE PASS",
    "derivepool": "DERIVE POOL PASS",
}
DERIVE_DISK = {"derivedisk": 15}
ARCHIVE_APPS = {
    "archive": "ARCHIVE PASS",
    "archive-c": "ARCHIVE C PASS",
    "archivelife": "ARCHIVE LIFE PASS",
    "archivepool": "ARCHIVE POOL PASS",
    "archivedisk": "ARCHIVE DISK PASS",
}
ARCHIVE_DISK = {"archivedisk": 1}


def oracle(graph):
    """Forward evaluation carries provenance and both input vectors.
    A consumer must run when any operand changes, even if the sum agrees.
    """
    edges = iter((graph >> i) & 1 for i in range(15))
    data = []
    rerun = 0
    for i in range(6):
        parents = [j for j in range(i) if next(edges)]
        incoming = [tuple(data[j][mode] for j in parents) for mode in (0, 1)]
        if not i:
            incoming = [(0,), (1,)]
        if incoming[0] != incoming[1]:
            rerun |= 1 << i
        values = []
        for operands in incoming:
            v = sum(operands) % 256
            if i in (1, 3):
                v //= 2
            values.append((v + (i + 1) * 6) % 256)
        ancestors = 1 << i
        for j in parents:
            ancestors |= data[j][2]
        data.append((*values, ancestors))
    _, result, needed = data[-1]
    return struct.pack("<HBBB", graph, needed, needed & rerun, result)


def references():
    return [oracle(graph) for graph in range(1 << 15)]


def expected(batch):
    selected = sum(row[2].bit_count() for row in batch)
    redone = sum(row[3].bit_count() for row in batch)
    return dict(
        graphs=len(batch),
        selected=selected,
        redone=redone,
        reused=selected - redone,
        sum=sum(row[4] for row in batch),
    )


def marker(result, *, archive=False):
    label = "ARCHIVE" if archive else "DERIVE"
    return f"{label} MATRIX PASS | " + " ".join(f"{key}={n}" for key, n in result.items())


def verify_matrix(image, app, *, full=False):
    archive = app.stem == "archivematrix"
    rows = references()
    runs = []
    for i, (clock, harts) in enumerate(itertools.product(("count", "wall"), range(1, 5))):
        for first, stride in [(base, 4) for base in range(4)] if full else [(i, 8)]:
            batch = rows[first::stride]
            payload = b"".join(batch)
            summary = expected(batch)
            output = k.boot(
                app, kernel=image, payload=payload, clock=clock, harts=harts, timeout=480
            )
            if (
                marker(summary, archive=archive) not in output
                or "FAIL" in output
                or "PANIC" in output
            ):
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
            print(
                f"PASS {app.stem} reference {clock} harts={harts} first={first} | {len(batch)} graphs",
                flush=True,
            )
    total = {key: sum(run[key] for run in runs) for key in expected(rows)}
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
        "--full",
        action="store_true",
        help="Run every graph with every combination of clock and hart count",
    )
    cli.add_argument("--images", type=Path, default=k.DIST)
    cli.add_argument(
        "--archive",
        action="store_true",
        help="Destroy each source before building from its history",
    )
    cli.add_argument("-o", "--out", type=Path)
    opt = cli.parse_args()
    stem = "archive" if opt.archive else "derive"
    if opt.out is None:
        opt.out = k.BUILD / f"{stem}-matrix.json"
    if opt.out.suffix.lower() != ".json":
        cli.error("Use a .json output path")
    report = verify_matrix(
        opt.images / "LongKernel-rv64.elf", opt.images / f"probes/{stem}matrix.elf", full=opt.full
    )
    opt.out.parent.mkdir(parents=True, exist_ok=True)
    opt.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(stem.upper(), "MATRIX PASS", report["summary"])


if __name__ == "__main__":
    main()
