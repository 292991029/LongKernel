"""Portable Win64 cross compiler and RV64 emulator. No system installer is run."""

from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

BASE = Path(__file__).resolve().parents[1] / ".tools"
CACHE = BASE / "cache"
RUST = BASE / "rust"
QEMU = BASE / "qemu"
DIST = "https://static.rust-lang.org/dist/2026-11-27/"
MACHINE = "x86_64-pc-windows-msvc"
TARGET = "riscv64imac-unknown-none-elf"
RUST_COMPONENTS = {
    "rustc": "89d7f3846c892f5c025dfbb8b9a0291895cf51c80441b9e9e4a1139b7218ea6c",
    "cargo": "2b11b1e1838b7a4725d3a1c9a8ada9224725a288a7aefaa2f63a172f2428fc1c",
    "rustfmt": "da68c5a10f0dab0bdedde5f7772b146b3baf5fdfa2418a61624157a3995eba5f",
    "clippy": "78502889fbea917ea9facd92a7a6dda57126740da06b3ebab67fb1ad6e4bfb57",
    "rust-std": "2306e6b356520361da13340ba9883245ef693011364b8a113ecba258e59d2bec",
}
QEMU_URL = "https://qemu.weilnetz.de/w64/qemu-w64-setup-20261218.exe"
QEMU_DIGEST = (
    "ce9e978ccf715a9cb987c7097ce7e99eb60567af771672eb215895943e89e3e0"
    "fa86dafa21394cd4dcfcb9b3f796515c43daa3dd1bef8983917bcc0466a6d2c8"
)


def package(url: str, expected: str, offline: bool) -> Path:
    path = CACHE / url.rsplit("/", 1)[1]
    if not path.is_file():
        if offline:
            raise SystemExit(f"Offline cache missing: {path}")
        tmp = path.with_suffix(path.suffix + ".part")
        subprocess.run(
            ["curl.exe", "-fLS", "--retry", "2", "--connect-timeout", "20", "-o", str(tmp), url],
            check=True,
        )
    else:
        tmp = path
    with tmp.open("rb") as source:
        digest = hashlib.file_digest(source, "sha512" if len(expected) == 128 else "sha256")
    if digest.hexdigest() != expected:
        raise SystemExit(f"Unexpected upstream package: {tmp}")
    if tmp != path:
        tmp.replace(path)
    return path


def unpack_rust(package_file: Path):
    # Each upstream archive has <distribution>/<component>/{bin,lib,...}.
    print(f"Installing {package_file.name}", flush=True)
    with tarfile.open(package_file, "r|xz") as source:
        for entry in source:
            parts = entry.name.split("/")
            if len(parts) < 4 or parts[2] not in ("bin", "lib", "share") or not entry.isfile():
                continue
            entry.name = "/".join(parts[2:])
            source.extract(entry, RUST, filter="data")


def locate_7zip(explicit):
    candidates = [explicit, shutil.which("7z"), shutil.which("7zz")]
    for key in ("ProgramFiles", "ProgramFiles(x86)"):
        root = Path(os.environ.get(key, ""))
        candidates.extend(
            [root / "7-Zip" / "7z.exe", root / "NVIDIA Corporation" / "NVIDIA app" / "7z.exe"]
        )
    for item in candidates:
        if item and Path(item).is_file():
            return str(item)
    raise SystemExit("7-Zip needed to extract Windows QEMU. Pass --seven-zip <path-to-7z.exe>.")


def install_c(offline: bool):
    """Optional project-local C frontend for independent LongKernel clients."""
    dest = BASE / "c"
    exe = dest / "ziglang" / "zig.exe"
    if not exe.is_file():
        wheel = CACHE / "ziglang-0.14.1-py3-none-win_amd64.whl"
        pip = [sys.executable, "-m", "pip", "--isolated", "--disable-pip-version-check"]
        if not wheel.is_file():
            if offline:
                raise SystemExit(f"Offline cache missing: {wheel}")
            subprocess.run(
                [
                    *pip,
                    "download",
                    "--no-deps",
                    "--only-binary=:all:",
                    "--index-url",
                    "https://pypi.org/simple",
                    "--dest",
                    CACHE,
                    "ziglang==0.14.1",
                ],
                check=True,
            )
        subprocess.run(
            [*pip, "install", "--no-index", "--no-deps", "--target", dest, wheel], check=True
        )
    subprocess.run([exe, "version"], check=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--seven-zip")
    p.add_argument("--qemu-only", action="store_true", help="Use prebuilt guest images, skip Rust")
    p.add_argument(
        "--with-c",
        action="store_true",
        help="Also install a local Zig C compiler for the native SDK",
    )
    p.add_argument("--offline", action="store_true", help="Use the local .tools/cache only")
    opt = p.parse_args()
    seven_zip = locate_7zip(opt.seven_zip)
    CACHE.mkdir(parents=True, exist_ok=True)
    if not opt.qemu_only:
        for name, digest in RUST_COMPONENTS.items():
            arch = TARGET if name == "rust-std" else MACHINE
            url = DIST + f"{name}-1.100.1-{arch}.tar.xz"
            unpack_rust(package(url, digest, opt.offline))
    image = package(QEMU_URL, QEMU_DIGEST, opt.offline)
    QEMU.mkdir(exist_ok=True)
    subprocess.run(
        [
            seven_zip,
            "x",
            "-y",
            "-bsp0",
            "-bso0",
            f"-o{QEMU}",
            str(image),
            "qemu-system-riscv64.exe",
            "*.dll",
            "COPYING*",
        ],
        check=True,
    )
    if not opt.qemu_only:
        for name in ("rustc", "cargo", "rustfmt"):
            subprocess.run([RUST / "bin" / (name + ".exe"), "--version"], check=True)
    subprocess.run([QEMU / "qemu-system-riscv64.exe", "--version"], check=True)
    if opt.with_c:
        install_c(opt.offline)


if __name__ == "__main__":
    main()
