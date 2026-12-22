"""Run as python -m docs.examples.history_trace_115 after building the 1.15 images."""

import hashlib
import itertools
import json
import re
from pathlib import Path

import kernel as k
from native.tools.verify import IMAGE, IMAGES, INTERRUPT


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    kernel = IMAGES / IMAGE
    src = Path(__file__).with_suffix(".rs")
    client = k.compiled(src)
    cases = []
    for clock, harts, copies, change in itertools.product(
        ("count", "wall"), (1, 4), (0, 1, 8, 32), (0, 1)
    ):
        trace = k.BUILD / f"hist-{clock}-{harts}-{copies}-{change}.log"
        output = k.boot(
            client,
            kernel=kernel,
            harts=harts,
            clock=clock,
            payload=bytes([copies, change]),
            trace=trace,
            timeout=60,
        )
        marker = re.search(r"HISTORY TRACE PASS \| pc=(0x[0-9a-f]+)", output)
        if not marker:
            raise RuntimeError(output)
        target = int(marker[1], 16)
        hits = 0
        with trace.open(encoding="utf8") as log:
            for line in log:
                m = INTERRUPT.search(line)
                if m and m[6] == "user_ecall" and int(m[4], 16) == target:
                    if (m[1], m[2], int(m[3], 16)) != ("0", "0", 8):
                        raise RuntimeError(line)
                    hits += 1
        if hits != 64 * (1 + change):
            raise RuntimeError((trace, hits, output))
        cases.append(
            dict(
                clock=clock,
                harts=harts,
                copies=copies,
                change=change,
                trace=trace.name,
                trace_sha256=digest(trace),
                worker_yield_ecalls=hits,
                output=output.strip(),
            )
        )
        print("PASS", clock, harts, copies, change, hits, flush=True)
    report = dict(
        kernel_sha256=digest(kernel),
        source_sha256=digest(src),
        client_sha256=digest(client),
        boots=len(cases),
        cases=cases,
    )
    (k.BUILD / "history-trace-1.15.0.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
