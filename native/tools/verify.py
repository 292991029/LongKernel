"""Boot the actual freestanding images and compare guest results with QEMU trap logs."""

from __future__ import annotations

import json
import re
import subprocess
import tempfile
import tomllib
from collections import Counter
from pathlib import Path

import kernel as k
from native.tools.header import HEADER, generate

VERSION = tomllib.loads((k.SRC / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
SDK_VERSION = tomllib.loads((k.SDK / "Cargo.toml").read_text(encoding="utf-8"))["package"][
    "version"
]
ABI = ".".join(SDK_VERSION.split(".")[:2])

IMAGE = "LongKernel-rv64.elf"
IMAGES = k.BUILD / "images"
LOGS = k.BUILD / "checks"
INTERRUPT = re.compile(
    r"hart:(\d+), async:([01]), cause:([0-9a-fA-F]+), epc:(0x[0-9a-fA-F]+), tval:(0x[0-9a-fA-F]+), desc=(\w+)"
)


def need(ok, message):
    if not ok:
        raise RuntimeError(message)


def strip(src, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run([k.LINK / "rust-objcopy.exe", "--strip-all", src, dest], env=k.env(), check=True)
    return dest


def clients(out):
    """Produce the exact stripped binaries used both for testing and distribution."""
    need(
        HEADER.read_text(encoding="utf-8") == generate(),
        "Run python native/tools/header.py to update the C bindings",
    )
    public = generate()
    parts = re.findall(r"^#define LK_ABI_(?:MAJOR|MINOR) \((\d+)UL\)$", public, re.MULTILINE)
    need(
        VERSION == SDK_VERSION and ".".join(parts) == ABI,
        "Kernel release, SDK, and ABI major/minor must agree",
    )
    manual = (k.SDK / "README.md").read_text(encoding="utf-8")
    native = (k.SRC / "README.md").read_text(encoding="utf-8")
    need(
        manual.splitlines()[0] == f"# LongKernel SDK {SDK_VERSION} · ABI {ABI}"
        and native.splitlines()[0] == f"# 龙核 LongKernel Native {VERSION}"
        and f"[ABI {ABI} " in native,
        "Native and SDK manuals must match the release and ABI",
    )
    declared = {
        name: number
        for name, number in re.findall(r"#define LK_OP_(\w+) \(0x([a-f0-9]+)UL\)", public)
    }
    documented = {
        name: number
        for number, name in re.findall(
            r"^\| ([a-f0-9]{4}) \| `(\w+)\(",
            manual,
            re.MULTILINE,
        )
    }
    need(
        declared == documented and len(set(declared.values())) == len(declared) == 40,
        "Mismatch between the public ABI numbers, C wrappers and SDK manual",
    )
    k.BUILD.mkdir(parents=True, exist_ok=True)
    strip(k.KERNEL, out / IMAGE)
    files = sorted(p for p in k.PROBES.iterdir() if p.suffix in (".rs", ".c"))
    with tempfile.TemporaryDirectory(prefix="clients-", dir=k.BUILD) as directory:
        built = {}
        for src in sorted(files, key=lambda p: p.stem == "dynamic"):
            name = src.stem + ("-c" if src.suffix == ".c" else "")
            extra = {"LK_ELF": str(built["foreign-c"])} if name == "dynamic" else {}
            raw = k.build_client(src, Path(directory) / (name + ".elf"), extra_env=extra)
            built[name] = strip(raw, out / "probes" / raw.name)
    return built


def audit(path, name, output):
    counts = Counter()
    guard = []
    sample = {}
    stores = 0
    shared_faults = set()
    with path.open(encoding="utf-8", errors="replace") as log:
        for line in log:
            match = INTERRUPT.search(line)
            if not match:
                continue
            hart, interrupt, number, pc, address, desc = match.groups()
            cpu = int(hart)
            cause = int(number, 16)
            va = int(address, 16)
            pc = int(pc, 16)
            label = f"hart{cpu}_{desc}"
            counts[label] += 1
            need(
                desc
                in {
                    "user_ecall",
                    "s_timer",
                    "store_page_fault",
                    "load_page_fault",
                    "m_software",
                    "s_software",
                },
                f"{name} unexpected trap {line}",
            )
            if desc == "user_ecall":
                need(cause == 8 and interrupt == "0", line)
            if desc == "s_timer":
                need(cause == 5 and interrupt == "1", line)
            if desc == "load_page_fault":
                need(cause == 13 and interrupt == "0", line)
                need(0x401E0000 <= va < 0x401E2000, f"{name} load fault outside SHARED {line}")
            if desc == "m_software":
                need(cause == 3 and interrupt == "1", line)
                need(
                    0x40000000 <= pc < 0x401E0000 or 0x80000000 <= pc < 0x80E00000,
                    f"{name} m_software outside valid text {line}",
                )
            elif desc == "s_software":
                need(cause == 1 and interrupt == "1", line)
                need(0x40000000 <= pc < 0x401E0000, f"{name} trap outside U text {line}")
            else:
                need(0x40000000 <= pc < 0x401E0000, f"{name} trap outside U text {line}")
            if desc == "store_page_fault":
                need(cause == 15 and interrupt == "0", line)
                if va == 0x401FA000:
                    guard.append(pc)
                    label += "_guard"
                elif not (0x401E0000 <= va < 0x401E2000):
                    stores += 1
            if desc in {"load_page_fault", "store_page_fault"} and 0x401E0000 <= va < 0x401E2000:
                shared_faults.add((desc, va, pc))
            sample.setdefault(label, line.strip())
    need(counts["hart0_user_ecall"] > 0, f"{name} no U-mode syscalls in QEMU log")
    if name == "race-4":
        need(counts["hart0_m_software"] > 0, "Missing CLINT IPI (m_software) on hart 0")
        for h in (1, 2, 3):
            for desc in ("user_ecall", "s_timer", "m_software"):
                need(counts[f"hart{h}_{desc}"] > 0, f"Missing {desc} on hart {h}")
    if name in ("pages", "recover", "hunt", "hunt-4"):
        need(len(guard) == 1, f"Expected one guard fault, saw {guard}")
        if name == "pages":
            result = re.search(r"cow_faults=(\d+)", output)
            need(result and int(result[1]) == stores, f"COW count mismatch, QEMU reported {stores}")
        if name in ("recover", "hunt", "hunt-4"):
            need(f"fault_pc={guard[0]:#x}" in output, "Faulting PC differs from QEMU")
    if name == "cancel-4":
        pc = re.search(r"ipi_pc=(0x[0-9a-f]+)", output)
        need(
            pc and counts["hart1_s_software"] > 0 and pc[1] in sample["hart1_s_software"],
            "Cancellation trace must match the interrupted PC on hart 1",
        )
    if name == "hunt-4":
        need(counts["hart0_m_software"] > 0, "Missing CLINT IPI (m_software) on hart 0")
        need(
            sum(counts[f"hart{h}_s_software"] for h in (1, 2, 3)) > 0,
            "Missing s_software cancellation IPI on secondary harts",
        )
    if name in ("checker", "checker-4", "shared-4"):
        for kind in ("load_page_fault", "store_page_fault"):
            need(any(x[0] == kind for x in shared_faults), f"Missing shared {kind} in {name}")
        pc = re.search(r"race_pc=(0x[0-9a-f]+)", output)
        need(pc and any(x[2] == int(pc[1], 16) for x in shared_faults), "Missing race PC in QEMU")
        if name == "shared-4":
            need(
                ("load_page_fault", 0x401E1000, int(pc[1], 16)) in shared_faults,
                "Reported PC must be the racing load on page 1",
            )
        else:
            checks = re.findall(r"conflict_pc=(0x[0-9a-f]+)", output)
            need(
                len(checks) == 2
                and all(
                    ("load_page_fault", 0x401E0000, int(v, 16)) in shared_faults for v in checks
                ),
                "DFS must report the racing load on page 0",
            )
    if name == "checker-4":
        need(counts["hart0_m_software"] > 0, "Missing CLINT IPI (m_software) on hart 0")
        need(
            sum(counts[f"hart{h}_s_software"] for h in (1, 2, 3)) > 0,
            "Missing s_software cancellation IPI in checker-4",
        )
    if name == "registers-4":
        pc = re.search(r"resumed_pc=(0x[0-9a-f]+)", output)
        need(
            pc and pc[1] in sample["hart0_s_timer"], "Resume PC differs from the initial timer trap"
        )
        need(
            counts["hart1_user_ecall"] >= 2 and counts["hart1_s_timer"] > 0,
            "Missing secondary task activity",
        )
    if name == "one":
        loc = re.search(r"event=6 cpu=\d+ charged=0 wake=1 at=(0x[0-9a-f]+)", output)
        need(loc and counts["hart0_s_timer"] > 0, "Single dispatch did not unlock as expected")
        pc = int(loc[1], 16)
        ecalls = (
            m
            for m in INTERRUPT.finditer(path.read_text(encoding="utf-8", errors="replace"))
            if m[6] == "user_ecall"
        )
        need(
            any(int(m[4], 16) == pc for m in ecalls),
            "No QEMU ecall at the reported unlock instruction",
        )
    return {"counts": dict(sorted(counts.items())), "samples": sample}


def version(exe):
    return subprocess.check_output([exe, "--version"], env=k.env(), text=True).splitlines()[0]


def verify():
    LOGS.mkdir(parents=True, exist_ok=True)
    images = clients(IMAGES)
    kernel = IMAGES / IMAGE
    records = []
    transcript = []

    def case(
        name, marker, *, app="", harts=1, clock="count", modules=(), trace=False, failure=False
    ):
        target = images[app or name] if not failure else (kernel if app == "kernel" else None)
        path = LOGS / (name + ".log") if trace else None
        output = k.boot(
            target,
            kernel=kernel,
            modules=[images[m] for m in modules],
            harts=harts,
            clock=clock,
            trace=path,
            success=not failure,
            timeout=60,
        )
        need(
            marker in output and "FAIL" not in output and "PANIC" not in output,
            f"{name} missing '{marker}'\n{output}",
        )
        if not failure:
            banner = output.splitlines()[0]
            need(
                f"ABI {ABI} | RV64 Sv39 | harts={harts} |" in banner
                and banner.endswith(f"release={VERSION}"),
                output,
            )
        data = {
            "name": name,
            "app": target.name if target else None,
            "harts": harts,
            "clock": clock,
            "modules": list(modules),
            "expected_failure": failure,
            "output": output.strip(),
        }
        if trace:
            data["hardware"] = audit(path, name, output)
        transcript.append(f"[{name}] harts={harts} clock={clock}\n{output.rstrip()}\n")
        records.append(data)
        print(f"{len(records):02d} {name}  {output.strip().splitlines()[-1]}", flush=True)
        return output

    case("hello", "HELLO PASS")
    case("hello-c", "C ABI PASS")
    case("control-c", "CONTROL PASS")
    one = case("one", "ONE PASS", trace=True)
    values = [int(n) for n in re.findall(r"A.finish=(\d+)", one)]
    need(
        len(values) == 2 and values[0] > 100000 > values[1],
        "Expected the single override to meet the 10 ms example deadline",
    )
    case("search", "SEARCH PASS | min_overrides=3")
    case("chain", "CHAIN PASS")
    case("registers", "REGISTERS PASS")
    case("registers-4", "REGISTERS PASS", app="registers", harts=4, trace=True)
    case("budget", "BUDGET PASS", trace=True)
    case("pages", "PAGES PASS", trace=True)
    case("rollback", "ROLLBACK PASS")
    case("recover", "RECOVER PASS", trace=True)
    case("capacity", "CAPACITY PASS")
    case("dynamic", "DYNAMIC PASS")
    case("dynamic-4", "DYNAMIC PASS", app="dynamic", harts=4)
    case("bridge-c", "BRIDGE PASS", app="bridge", modules=("foreign-c",))
    case("bridge-rust", "BRIDGE PASS", app="bridge", modules=("foreign",))
    for pair in (("foreign-c", "foreign"), ("foreign", "foreign-c")):
        case("bridge-" + pair[0] + "-4", "reply=54", app="bridge", harts=4, modules=pair)
    case("race-offline", "RACE OFFLINE", app="race")
    case("race-4", "RACE PASS", app="race", harts=4, trace=True)
    case("cancel-4", "CANCEL PASS", app="cancel", harts=4, trace=True)
    for h in (2, 3, 4):
        case(f"storm-{h}", "STORM PASS", app="storm", harts=h)
    case("storm-wall", "STORM PASS", app="storm", harts=4, clock="wall")
    case("hunt", "HUNT PASS", trace=True)
    case("hunt-4", "HUNT PASS", app="hunt", harts=4, trace=True)
    case("checker", "CHECKER PASS", modules=("racer-c",), trace=True)
    case("checker-4", "CHECKER PASS", app="checker", modules=("racer-c",), harts=4, trace=True)
    case("shared", "SHARED PASS")
    case("shared-4", "SHARED PASS", app="shared", harts=4, trace=True)
    case("no-client", "LK BOOT expected", failure=True)
    case("wrong-layout", "LK ELF LOAD outside SDK layout", app="kernel", failure=True)
    report = {
        "kernel": kernel.name,
        "bytes": kernel.stat().st_size,
        "version": VERSION,
        "sdk_version": SDK_VERSION,
        "abi": ABI,
        "qemu": version(k.QEMU),
        "rust": version(k.RUST / "bin/rustc.exe"),
        "passed": len(records),
        "cases": records,
    }
    (LOGS / "report.json").write_text(
        json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (LOGS / "transcript.txt").write_text("\n".join(transcript), encoding="utf-8")
    print(
        f"PASS {len(records)} QEMU boots, {len(images)} external ELFs, kernel {report['bytes']} bytes"
    )
    return kernel, images, report
