"""Compare one identical U-mode ELF per load against the 1.4 and current native releases."""

from __future__ import annotations

import argparse
import json
import re
import statistics
import struct
import tempfile
import time
import zipfile
from pathlib import Path

import kernel as k
from native.tools.replay import check, fingerprint


def footprint(blob):
    ph = struct.unpack_from("<Q", blob, 32)[0]
    count = struct.unpack_from("<H", blob, 56)[0]
    segments = [struct.unpack_from("<IIQQQQQQ", blob, ph + 56 * i) for i in range(count)]
    return max(s[3] + s[6] for s in segments if s[0] == 1) - 0x80000000


def measure(baseline, current, runs):
    check(1 <= runs <= 100, "Use 1..100 samples")
    k.BUILD.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=k.BUILD, prefix="bench-") as temp:
        base = Path(temp)
        old = base / "previous.elf"
        with zipfile.ZipFile(baseline) as z:
            old.write_bytes(z.read("LongKernel-native/dist/native/LongKernel-rv64.elf"))
        kernels = {"baseline": old, "current": current}
        info = {
            "method": "1 warm-up per kernel and load, alternating order, single hart, icount, host ms including fresh VM",
            "runs": runs,
            "kernels": {
                name: {
                    "static_bytes": footprint(f.read_bytes()),
                    "sha256": fingerprint(f.read_bytes()),
                }
                for name, f in kernels.items()
            },
            "loads": {},
        }
        for load in ("sparse", "dense"):
            elf = k.build_client(
                k.PROBES / "snapbench.rs",
                base / (load + ".elf"),
                extra_env={"LK_SNAPSHOT_LOAD": load},
            )
            trial = {"elf_sha256": fingerprint(elf.read_bytes())}
            samples = {name: [] for name in kernels}
            for i in range(runs + 1):
                order = list(kernels)
                if i % 2:
                    order.reverse()
                for name in order:
                    start = time.perf_counter()
                    out = k.boot(elf, kernel=kernels[name], timeout=60)
                    elapsed = time.perf_counter() - start
                    parsed = re.search(
                        r"words=(\d+) rounds=(\d+) pages=(\d+) released=(\d+) digest=(\S+)", out
                    )
                    check(parsed and "SNAPBENCH PASS" in out, out)
                    words, rounds, pages, released, digest = parsed.groups()
                    check(
                        digest == trial.setdefault("digest", digest) and released == pages,
                        "State changed",
                    )
                    trial.update(words=int(words), rounds=int(rounds))
                    if name == "current":
                        stats = re.search(
                            r"blocks=(\d+) retained=(\d+) copied=(\d+) directory=(\d+)", out
                        )
                        check(stats and int(stats[3]) == 0, "Expected zero history COW copies")
                        blocks, kept, copies, size = map(int, stats.groups())
                        trial["history"] = {
                            "active_bytes": blocks * 4096,
                            "retains": kept,
                            "cow": copies,
                            "directory_bytes": size,
                            "directory_bytes_saved_to_marks": size * int(rounds),
                        }
                    info["kernels"][name]["release"] = out.split("release=")[1].split()[0]
                    if i:
                        samples[name].append(round(elapsed * 1000, 3))
            check(
                info["kernels"]["baseline"]["release"] == "1.4.0",
                "Use the 1.4.0 archive for the original history layout",
            )
            # v1.4.0 Word contains 6 x [u64;9]. SAVE and full RESTORE each
            # copy every touched Word. Do not count metadata or application pages.
            trial["estimated_old_history_bytes_copied"] = int(words) * 432 * 2 * int(rounds)
            trial["samples_ms"] = samples
            trial["median_ms"] = {name: statistics.median(times) for name, times in samples.items()}
            info["loads"][load] = trial
            print(load, trial["median_ms"], trial["history"], flush=True)
        return info


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--baseline", type=Path, default=k.ROOT / "dist/LongKernel-native-1.4.0.zip")
    cli.add_argument("--kernel", type=Path, default=k.DIST / "LongKernel-rv64.elf")
    cli.add_argument("--runs", type=int, default=9)
    cli.add_argument("-o", "--out", type=Path, default=k.BUILD / "snapshot-bench.json")
    opt = cli.parse_args()
    metrics = measure(opt.baseline, opt.kernel, opt.runs)
    opt.out.parent.mkdir(exist_ok=True, parents=True)
    opt.out.write_text(json.dumps(metrics, indent=2) + "\n", encoding="utf-8")
    print("BENCH PASS", opt.out)


if __name__ == "__main__":
    main()
