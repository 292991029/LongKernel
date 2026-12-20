"""Rebuild both local archives in a fresh path with spaces and Chinese characters. Offline only."""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

import kernel as k
from native.tools.package import FULL, SDK
from native.tools.verify import need


def run(directory, *args, marker=None, env=None):
    result = subprocess.run(
        [sys.executable, *args],
        cwd=directory,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    need(result.returncode == 0 and (not marker or marker in result.stdout), result.stdout[-2500:])
    if marker:
        print("PASS", marker, flush=True)


def verify_release():
    root = k.BUILD.resolve()
    root.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="试装 RV64 ", dir=root) as tmp:
        base = Path(tmp).resolve()
        need(base.parent == root, "Unexpected temporary directory")
        for z in [FULL, SDK]:
            with zipfile.ZipFile(z) as archive:
                for entry in archive.namelist():
                    need((base / entry).resolve().is_relative_to(base), entry)
                archive.extractall(base)
        native = base / "LongKernel-native"
        sdk = base / "LongKernel-SDK"
        need(
            not (native / "desk").exists() and not (native / "user").exists(),
            "Unexpected system components",
        )
        need(
            not (sdk / "kernel").exists() and not (sdk / "native").exists(),
            "SDK must be standalone",
        )
        tool = native / ".tools"
        cache = tool / "cache"
        cache.mkdir(parents=True)
        for f in (k.TOOLS / "cache").iterdir():
            if f.name.endswith((".tar.xz", ".whl", ".exe")):
                shutil.copyfile(f, cache / f.name)
        env = os.environ.copy()
        env["PYTHONUTF8"] = "1"

        def test(*args, marker=None):
            run(native, *args, marker=marker, env=env)

        test("tools/setup.py", "--offline", "--qemu-only", marker="QEMU emulator")
        need(not (tool / "rust").exists(), "Prebuilt test unexpectedly has a compiler")
        test("kernel.py", "run", "one", "--prebuilt", marker="ONE PASS")
        test("kernel.py", "run", "shared", "--prebuilt", "--harts", "4", marker="SHARED PASS")
        test(
            "kernel.py",
            "run",
            "bridge",
            "--module",
            "foreign-c",
            "--module",
            "foreign",
            "--prebuilt",
            "--harts",
            "4",
            marker="BRIDGE PASS",
        )
        test("tools/setup.py", "--offline", "--with-c", marker="0.14.1")
        test("kernel.py", "test", marker="PASS 34 QEMU boots")
        config = env.copy()
        config.update(
            RUSTC=str(tool / "rust/bin/rustc.exe"),
            LK_ZIG=str(tool / "c/ziglang/zig.exe"),
            LK_LLD=str(tool / "rust/lib/rustlib" / k.HOST / "bin/rust-lld.exe"),
            ZIG_GLOBAL_CACHE_DIR=str(tool / "zig-cache"),
            ZIG_LOCAL_CACHE_DIR=str(tool / "sdk-cache"),
        )
        manual = (sdk / "README.md").read_text(encoding="utf-8")
        snippet = manual.split("```c\n", 1)[1].split("```", 1)[0]
        (sdk / "first.c").write_text(snippet, encoding="utf-8")
        run(sdk, "build.py", "first.c", "-o", "first.elf", env=config)
        test("kernel.py", "run", sdk / "first.elf", "--prebuilt", marker="\n42\n")
        for file, output in [
            ("bridge.rs", "root.elf"),
            ("foreign.c", "worker.elf"),
            ("control.c", "controller.elf"),
        ]:
            run(sdk, "build.py", "examples/" + file, "-o", output, env=config)
        run(
            sdk,
            "build.py",
            "--bundle",
            "root.elf",
            "worker.elf",
            "-o",
            "standalone.lkb",
            env=config,
        )
        test(
            "kernel.py",
            "run",
            sdk / "standalone.lkb",
            "--prebuilt",
            "--harts",
            "4",
            marker="reply=42",
        )
        test("kernel.py", "run", sdk / "controller.elf", "--prebuilt", marker="CONTROL PASS")
        for source, elf in [("checker.rs", "checker.elf"), ("racer.c", "racer.elf")]:
            run(sdk, "build.py", "examples/" + source, "-o", elf, env=config)
        test(
            "kernel.py",
            "run",
            sdk / "checker.elf",
            "--module",
            sdk / "racer.elf",
            "--prebuilt",
            "--harts",
            "4",
            marker="CHECKER PASS",
        )
        print("PASS standalone SDK, source rebuild and compiler-free boot", flush=True)


if __name__ == "__main__":
    verify_release()
