"""Build one standalone LongKernel client or combine up to three ELF files. No kernel tree required."""

from __future__ import annotations

import argparse
import os
import struct
import subprocess
import tempfile
from pathlib import Path

SDK = Path(__file__).resolve().parent
TARGET = "riscv64imac-unknown-none-elf"
FLAGS = [
    "-C",
    "relocation-model=static",
    "-C",
    "code-model=medium",
    "-C",
    "force-frame-pointers=yes",
    "-C",
    "panic=abort",
    "-C",
    "opt-level=2",
]


def bundle(images, dest):
    if not 1 <= len(images) <= 3:
        raise ValueError("Expected a controller and zero, one or two workers")
    data = [Path(f).read_bytes() for f in images]
    lengths = [len(b) for b in data] + [0] * (3 - len(data))
    header = struct.pack("<4sIII", b"LKB1", *lengths) if len(images) > 1 else b""
    dest = Path(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(header + b"".join(data))
    return dest


def compile_client(source, dest, env=None):
    """Override tools with RUSTC, LK_ZIG, LK_CLANG and LK_LLD."""
    cfg = os.environ.copy() if env is None else env
    src = Path(source).resolve()
    dest = Path(dest).resolve()
    if src == dest:
        raise ValueError("Source and output must differ")
    dest.parent.mkdir(exist_ok=True, parents=True)
    script = SDK / "user.ld"

    def run(args):
        subprocess.run(args, check=True, env=cfg)

    with tempfile.TemporaryDirectory(dir=dest.parent, prefix="lk-client-") as tmp:
        work = Path(tmp)
        if src.suffix == ".rs":
            common = [cfg.get("RUSTC", "rustc"), "--edition=2021", "--target", TARGET, *FLAGS]
            lib = work / "liblk.rlib"
            run(
                [
                    *common,
                    "--crate-name",
                    "lk",
                    "--crate-type",
                    "rlib",
                    SDK / "src/lib.rs",
                    "-o",
                    lib,
                ]
            )
            run(
                [
                    *common,
                    "--crate-name",
                    "external_app",
                    "-C",
                    f"link-arg=-T{script}",
                    "--extern",
                    f"lk={lib}",
                    src,
                    "-o",
                    dest,
                ]
            )
        elif src.suffix == ".c":
            obj = work / "client.o"
            if cfg.get("LK_ZIG"):
                cc = [
                    cfg["LK_ZIG"],
                    "cc",
                    "-target",
                    "riscv64-freestanding-none",
                    "-mcpu=generic_rv64+m+a+c",
                ]
            else:
                cc = [
                    cfg.get("LK_CLANG", "clang"),
                    "--target=riscv64-unknown-elf",
                    "-march=rv64imac",
                    "-mabi=lp64",
                ]
            run(
                [
                    *cc,
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-ffreestanding",
                    "-nostdlib",
                    "-fno-stack-protector",
                    "-fno-pic",
                    "-fno-builtin",
                    "-mcmodel=medany",
                    "-msmall-data-limit=0",
                    "-O2",
                    "-g0",
                    "-I",
                    SDK / "include",
                    "-c",
                    src,
                    "-o",
                    obj,
                ]
            )
            run(
                [
                    cfg.get("LK_LLD", "ld.lld"),
                    "-flavor",
                    "gnu",
                    "-m",
                    "elf64lriscv",
                    "--no-relax",
                    "-T",
                    script,
                    obj,
                    "-o",
                    dest,
                ]
            )
        else:
            raise ValueError(f"Expected .rs or .c, got {src}")
    return dest


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("source", type=Path, nargs="+")
    cli.add_argument("-o", "--out", type=Path, required=True)
    cli.add_argument(
        "--bundle",
        action="store_true",
        help="Bundle a controller ELF and up to two worker ELFs as one -initrd",
    )
    opt = cli.parse_args()
    if opt.bundle:
        print(bundle(opt.source, opt.out))
    elif len(opt.source) == 1:
        print(compile_client(opt.source[0], opt.out))
    else:
        cli.error("Choose a single source file or use --bundle for multiple ELFs")


if __name__ == "__main__":
    main()
