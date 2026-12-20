"""Bundle a boot-tested pair of kernels and source. Exclude host toolchains."""

import json
import shutil
import subprocess
from zipfile import ZIP_DEFLATED, ZipFile

from .board import BUILD, CORE, DESK, DIST, KERNEL, PREBUILT, PULSE, ROOT, Board
from .protocol import parse
from .verify import alternate_programs, elf_info, require

ARCHIVE = DIST / "LongKernel-0.1.0.zip"
SOURCES = [
    "Cargo.toml",
    "Cargo.lock",
    "lab.py",
    "pyproject.toml",
    ".gitignore",
    "README.md",
    "启动龙核.cmd",
    "串口终端.cmd",
    "精简内核.cmd",
]
EVIDENCE = [
    "checks/result.json",
    "wall-checks/result.json",
    "sweep/result.json",
    "sweep/core.txt",
    "sweep/uart.txt",
    "observed/result.json",
    "observed/uart.txt",
    "observed/qemu.log",
    "rescue/results.csv",
    "rescue/uart.txt",
    "rescue/result.json",
    "ui/rescue.png",
    "ui/branch.png",
    "ui/desk.png",
    "ui/pilot.png",
    "ui/lock.png",
    "ui/periodic.png",
]


def paths():
    for relative in SOURCES:
        yield ROOT / relative
    for directory in ("abi", "user", "kernel", "desk", "host", "tools", "docs"):
        for path in (ROOT / directory).rglob("*"):
            if path.is_file() and path.suffix in {".rs", ".toml", ".S", ".ld", ".py", ".md"}:
                yield path
    yield from PREBUILT.values()
    yield DIST / "images.json"
    for name in EVIDENCE:
        if (BUILD / name).is_file():
            yield BUILD / name


def pack(objcopy):
    DIST.mkdir(exist_ok=True)
    manifests = {}
    for source, path in PREBUILT.items():
        if source in (CORE, KERNEL):
            subprocess.run([objcopy, "--strip-all", source, path], check=True)
            info = elf_info(path, 0x80000000)
            require(info["segments"] == elf_info(source, 0x80000000)["segments"], info)
            manifests[path.name] = info
        else:
            shutil.copyfile(source, path)
            manifests[path.name] = dict(entry="0x40000000", bytes=path.stat().st_size)
    with Board(kernel=PREBUILT[KERNEL], app=None) as standalone:
        require("app_pages=0" in standalone.banner, standalone.banner)
        require(parse(standalone.command("duel 3"))[0].slots == "ABABAB", "no-initrd")
        standalone.command("halt")
    with Board(kernel=PREBUILT[KERNEL], app=PREBUILT[DESK]) as lab:
        rows = parse(lab.command("compare 10 2 10"))
        require([r.result["a_end"] for r in rows] == [14, 4, 9, 4], rows)
        trials = parse(lab.command("pilot 6 3"))
        require([r.result["takeover"] for r in trials] == [0, 0, 1, 1], trials)
        require("WROTE" in lab.command("u put note guest"), "lab application")
        require("RECOVER" in lab.command("u crash"), "recovery")
        require(lab.command("u cat note").endswith("guest\n"), "recovered note")
        lab.command("halt")
    alternate_programs(kernel=PREBUILT[CORE], desk=PREBUILT[DESK], pulse=PREBUILT[PULSE])
    (DIST / "images.json").write_text(json.dumps(manifests, indent=2), encoding="utf-8")
    draft = ARCHIVE.with_suffix(".tmp")
    with ZipFile(draft, "w", ZIP_DEFLATED, compresslevel=9) as archive:
        for path in sorted(paths()):
            archive.write(path, "LongKernel/" + path.relative_to(ROOT).as_posix())
    with ZipFile(draft) as archive:
        require(archive.testzip() is None, "bad archive member")
        count = len(archive.namelist())
    draft.replace(ARCHIVE)
    print("Booted lab, core with LongDesk, core with Pulse.")
    print(ARCHIVE, count, "files", ARCHIVE.stat().st_size, "bytes")
