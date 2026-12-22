"""Build both native archives from the same verified release. No desktop applications or toolchains."""

from __future__ import annotations

import shutil
import zipfile
from pathlib import Path

import kernel as k
from native.tools.replay_test import ARTIFACTS
from native.tools.verify import LOGS, SDK_VERSION, VERSION, verify

FULL = k.DIST.parent / f"LongKernel-native-{VERSION}.zip"
SDK = k.DIST.parent / f"LongKernel-SDK-{SDK_VERSION}.zip"
ALLOWED = {".rs", ".toml", ".lock", ".ld", ".h", ".c", ".py", ".md"}


def sources(directory):
    return [
        f
        for f in directory.rglob("*")
        if f.is_file()
        and (f.suffix in ALLOWED or (f.suffix == ".json" and f.parent == k.PROBES / "plans"))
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
    files = [
        kernel,
        *apps.values(),
        LOGS / "report.json",
        LOGS / "transcript.txt",
        *(LOGS / name for name in ARTIFACTS),
    ]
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
        "先看 [执行历史对象](native/sdk/HISTORY.md)、[按目标提取与增量重执行](native/sdk/DERIVE.md)、[内核与复现实验](native/README.md)、[部分合并](native/sdk/PARTIAL.md)、[分支合并](native/sdk/MERGE.md)、[执行分支](native/sdk/BRANCH.md)、[按条件选图](native/sdk/CONTEXT.md)、[动态依赖图](native/sdk/GRAPH.md)、[读写约束](native/sdk/INFER.md)、[跨启动调度经验](native/sdk/ADAPT.md)、[自动回滚与采纳](native/sdk/GUARD.md)、[外部接口](native/sdk/README.md) 和 [重放协议](native/sdk/REPLAY.md)。\n\n"
        "Windows x64 首次使用可运行 `python tools/setup.py --qemu-only`，然后运行 "
        "`python kernel.py run archive --prebuilt --harts 4`。[历史对象测试记录](dist/native/checks/histories.md)、[推导测试记录](dist/native/checks/derivations.md)、[部分合并测试记录](dist/native/checks/slices.md)、[合并测试记录](dist/native/checks/merges.md)和[分支测试记录](dist/native/checks/branches.md)包含两种计时模式下的单核到四核实验。源码构建请运行 `python tools/setup.py --with-c`。\n"
    )
    archive(FULL, "LongKernel-native", full)
    api = {f.relative_to(k.SDK).as_posix(): f for f in sources(k.SDK)}
    api.update({"examples/" + p.relative_to(k.PROBES).as_posix(): p for p in sources(k.PROBES)})
    archive(SDK, "LongKernel-SDK", api)
