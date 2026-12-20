"""Build both native archives from the same verified release. No desktop applications or toolchains."""

from __future__ import annotations

import shutil
import zipfile
from pathlib import Path

import kernel as k
from native.tools.verify import LOGS, SDK_VERSION, VERSION, verify

FULL = k.DIST.parent / f"LongKernel-native-{VERSION}.zip"
SDK = k.DIST.parent / f"LongKernel-SDK-{SDK_VERSION}.zip"
ALLOWED = {".rs", ".toml", ".lock", ".ld", ".h", ".c", ".py", ".md"}


def sources(directory):
    return [
        f
        for f in directory.rglob("*")
        if f.is_file()
        and f.suffix in ALLOWED
        and not any(
            part in ("target", "__pycache__", ".tools", ".git", "build")
            for part in f.relative_to(directory).parts
        )
    ]


def archive(path, folder, items):
    # Store only named inputs. Identical inputs produce identical archives.
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
        for name, src in sorted(items.items()):
            item = zipfile.ZipInfo(folder + "/" + name, (2026, 1, 1, 0, 0, 0))
            item.compress_type = zipfile.ZIP_DEFLATED
            output.writestr(item, src.read_bytes() if isinstance(src, Path) else src)
    print(f"{path}  ({len(items)} files, {path.stat().st_size} bytes)")


def pack():
    kernel, apps, _ = verify()
    files = [kernel, *apps.values(), LOGS / "report.json", LOGS / "transcript.txt"]
    packaged = []
    for f in files:
        sub = "checks" if f.parent == LOGS else "probes" if f != kernel else ""
        dest = k.DIST / sub / f.name
        dest.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(f, dest)
        packaged.append(dest)

    shared = [k.ROOT / "kernel" / "src" / n for n in ["start.S", "arch.rs", "uart.rs", "fdt.rs"]]
    files = [
        k.ROOT / "kernel.py",
        k.ROOT / "tools/setup.py",
        k.ROOT / "pyproject.toml",
        k.ROOT / ".gitignore",
        *shared,
        *sources(k.SRC),
        *packaged,
    ]
    full = {f.relative_to(k.ROOT).as_posix(): f for f in files}
    full["README.md"] = (
        f"# 龙核 LongKernel Native {VERSION}\n\n"
        "先看 [内核与复现实验](native/README.md) 和 [外部接口](native/sdk/README.md)。\n\n"
        "Windows x64 首次使用可运行 `python tools/setup.py --qemu-only`，然后运行 "
        "`python kernel.py run one --prebuilt`。源码构建请运行 `python tools/setup.py --with-c`。\n"
    )
    archive(FULL, "LongKernel-native", full)
    api = {f.relative_to(k.SDK).as_posix(): f for f in sources(k.SDK)}
    api.update({"examples/" + p.relative_to(k.PROBES).as_posix(): p for p in sources(k.PROBES)})
    archive(SDK, "LongKernel-SDK", api)
