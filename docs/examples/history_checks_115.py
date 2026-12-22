"""Additional history-object experiments. Use python -m docs.examples.history_checks_115.

Requires the local 1.14.0 native package for the two unchanged worker pairs
and 1.15.0 build/native/images from python kernel.py test or pack.
"""

import itertools
import json
import tempfile
import zipfile
from pathlib import Path

import kernel as k
from native.tools.verify import IMAGE, IMAGES, VERSION

from .history_trace_115 import digest
from .history_trace_115 import main as audit_traps


def cases(name, modules_dir):
    src = Path(__file__).with_name(f"history_{name}_115.rs")
    kernel = IMAGES / IMAGE
    client = k.compiled(src)
    runs = []
    readers = ("consumer", "observer") if name == "modules" else ("",)
    for reader, clock, harts in itertools.product(readers, ("count", "wall"), range(1, 5)):
        modules = [modules_dir / "racer-c.elf", modules_dir / f"{reader}.elf"] if reader else []
        log = k.boot(
            client,
            kernel=kernel,
            modules=modules,
            payload=b"\x01" if reader == "observer" else None,
            clock=clock,
            harts=harts,
            timeout=60,
        )
        if f"HISTORY {name.upper()} PASS" not in log:
            raise RuntimeError(log)
        runs.append(
            dict(
                reader=reader,
                clock=clock,
                harts=harts,
                modules={f.name: digest(f) for f in modules},
                output=log.strip(),
            )
        )
    report = dict(
        kernel_sha256=digest(kernel),
        source_sha256=digest(src),
        client_sha256=digest(client),
        boots=len(runs),
        cases=runs,
    )
    (k.BUILD / f"history-{name}-{VERSION}.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"PASS {name} | {len(runs)} boots", flush=True)


def main():
    if VERSION != "1.15.0":
        raise RuntimeError("These comparison reports are for the 1.15.0 kernel")
    baseline = k.DIST.parent / "LongKernel-native-1.14.0.zip"
    with tempfile.TemporaryDirectory(dir=k.BUILD) as folder, zipfile.ZipFile(baseline) as old:
        for worker in ("racer-c.elf", "consumer.elf", "observer.elf"):
            (Path(folder) / worker).write_bytes(
                old.read("LongKernel-native/dist/native/probes/" + worker)
            )
        for name in ("limits", "partial", "modules"):
            cases(name, Path(folder))
    audit_traps()


if __name__ == "__main__":
    main()
