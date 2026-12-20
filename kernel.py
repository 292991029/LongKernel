"""Build, boot, and probe the native RV64 kernel. Independent of the 0.1 lab."""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

from native.sdk.build import bundle, compile_client

ROOT = Path(__file__).resolve().parent
SRC = ROOT / "native"
TOOLS = ROOT / ".tools"
BUILD = ROOT / "build" / "native"
RUST = TOOLS / "rust"
HOST = "x86_64-pc-windows-msvc"
TARGET = "riscv64imac-unknown-none-elf"
QEMU = TOOLS / "qemu" / "qemu-system-riscv64.exe"
TARGET_DIR = ROOT / "target" / "native"
RELEASE = TARGET_DIR / TARGET / "release"
LINK = RUST / "lib" / "rustlib" / HOST / "bin"
KERNEL = RELEASE / "longkernel-native"
SDK = SRC / "sdk"
ZIG = TOOLS / "c" / "ziglang" / "zig.exe"
PROBES = SRC / "probes"
DIST = ROOT / "dist" / "native"
FLAGS = [
    "-C",
    "relocation-model=static",
    "-C",
    "code-model=medium",
    "-C",
    "force-frame-pointers=yes",
]


def env():
    config = os.environ.copy()
    config.update(
        RUSTC=str(RUST / "bin/rustc.exe"),
        PATH=str(RUST / "bin") + os.pathsep + config.get("PATH", ""),
        CARGO_HOME=str(TOOLS / "cargo"),
        CARGO_TARGET_DIR=str(TARGET_DIR),
        ZIG_GLOBAL_CACHE_DIR=str(TOOLS / "zig-cache"),
        ZIG_LOCAL_CACHE_DIR=str(BUILD / "zig-local"),
    )
    return config


def cargo(task="build"):
    BUILD.mkdir(parents=True, exist_ok=True)
    if task == "fmt":
        subprocess.run([RUST / "bin/cargo.exe", task, "--all"], cwd=SRC, env=env(), check=True)
        return
    cfg = env()
    flags = [*FLAGS, "-C", f"link-arg=-T{SRC / 'rv64.ld'}"]
    cfg["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    args = [
        RUST / "bin/cargo.exe",
        task,
        "--workspace",
        "--offline",
        "--release",
        "--target",
        TARGET,
    ]
    if task == "clippy":
        args += ["--", "-D", "warnings"]
    subprocess.run(args, cwd=SRC, env=cfg, check=True)


def build_client(src: Path, dest: Path, *, extra_env=None):
    config = env()
    config.update(extra_env or {})
    if ZIG.exists():
        config.setdefault("LK_ZIG", str(ZIG))
    config.setdefault("LK_LLD", str(LINK / "rust-lld.exe"))
    return compile_client(src, dest, config)


def compiled(src: Path, dest=None):
    if src.suffix not in (".c", ".rs"):
        return src
    stem = src.stem + ("-c" if src.suffix == ".c" else "")
    return build_client(src, dest or BUILD / (stem + ".elf"))


def machine(kernel, app, harts=1, clock="count", trace=None):
    args = [
        QEMU,
        "-machine",
        "virt",
        "-cpu",
        "rv64,sstc=true",
        "-accel",
        "tcg,thread=" + ("single" if clock == "count" else "multi"),
        "-smp",
        str(harts),
        "-m",
        "128M",
        "-bios",
        "none",
        "-nodefaults",
        "-no-reboot",
        "-display",
        "none",
        "-monitor",
        "none",
        "-nic",
        "none",
        "-serial",
        "stdio",
        "-kernel",
        kernel,
    ]
    if app is not None:
        args += ["-initrd", app]
    if clock == "count":
        args += ["-icount", "shift=3,sleep=off"]
    if trace:
        args += ["-d", "int,in_asm", "-D", trace]
    return args


def boot(
    app, *, modules=(), kernel=KERNEL, harts=1, clock="count", trace=None, timeout=15, success=True
):
    # Keep Win32 QEMU's arguments ASCII, even under a non-ASCII project path.
    import tempfile

    BUILD.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="vm-", dir=BUILD) as work:
        vm = Path(work)
        shutil.copyfile(kernel, vm / "kernel.elf")
        if app:
            bundle([app, *modules], vm / "external.elf")
        flags = machine(
            "kernel.elf",
            "external.elf" if app else None,
            harts,
            clock,
            "trap.log" if trace else None,
        )
        try:
            r = subprocess.run(
                flags,
                cwd=vm,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                creationflags=subprocess.CREATE_NO_WINDOW,
                timeout=timeout,
            )
        except subprocess.TimeoutExpired as ex:
            raise RuntimeError(f"Guest exceeded {timeout}s\n{(ex.stdout or b'')[-2500:]!r}") from ex
        finally:
            if trace and (vm / "trap.log").exists():
                shutil.copyfile(vm / "trap.log", trace)
    output = r.stdout.decode("utf-8", errors="replace").replace("\r", "")
    if success != (r.returncode == 0):
        raise RuntimeError(f"Unexpected QEMU exit {r.returncode}\n{output[-4000:]}")
    return output


def bundled(path: Path) -> Path:
    if path.suffix in (".c", ".rs"):
        raise ValueError("Use an ELF or a packaged probe name with --prebuilt")
    if path.parent == Path(".") and not path.suffix:
        return DIST / "probes" / (path.name + ".elf")
    return path


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument(
        "action",
        choices=["build", "run", "client", "lint", "fmt", "test", "pack"],
        nargs="?",
        default="build",
    )
    cli.add_argument("app", type=Path, nargs="?")
    cli.add_argument("-o", "--out", type=Path)
    cli.add_argument("--harts", type=int, choices=range(1, 5), default=1)
    cli.add_argument("--clock", choices=["wall", "count"], default="count")
    cli.add_argument(
        "--module",
        action="append",
        type=Path,
        default=[],
        help="Independent task image or source, up to two",
    )
    cli.add_argument("--timeout", type=float, default=30, help="Host timeout per QEMU run, seconds")
    cli.add_argument("--trace", action="store_true")
    cli.add_argument("--no-build", action="store_true")
    cli.add_argument("--kernel", type=Path)
    cli.add_argument(
        "--prebuilt", action="store_true", help="Run packaged ELF files without compiling anything"
    )
    opt = cli.parse_args()
    if opt.action in ["fmt", "lint"]:
        return cargo("fmt" if opt.action == "fmt" else "clippy")
    if opt.module and opt.action != "run":
        cli.error("--module is used with run")
    if opt.prebuilt:
        if opt.action != "run" or opt.kernel or opt.out:
            cli.error("Use --prebuilt with run and without --kernel or --out")
        opt.kernel = DIST / "LongKernel-rv64.elf"
        opt.app = bundled(opt.app or Path("hello"))
        opt.module = [bundled(m) for m in opt.module]
    if opt.kernel and opt.action != "run":
        cli.error("--kernel is used with run")
    if opt.action == "client" and (not opt.app or opt.app.suffix not in (".c", ".rs")):
        cli.error("client requires an independent .c or .rs source")
    if opt.action == "run" and opt.timeout <= 0:
        cli.error("--timeout must be positive")
    if len(opt.module) > 2:
        cli.error("At most two --module inputs are supported")
    if opt.out and (
        opt.action not in ("client", "run") or (opt.app and opt.app.suffix not in (".c", ".rs"))
    ):
        cli.error("-o is used to compile a .rs or .c source")
    if opt.action != "client" and not opt.no_build and opt.kernel is None:
        cargo()
    if opt.action == "build":
        print(KERNEL)
        return
    if opt.action in ("run", "client"):
        app = opt.app or (PROBES / "hello.rs")
        app = compiled(app, opt.out)
        modules = [
            compiled(m, BUILD / f"module-{i}-{m.stem}.elf") for i, m in enumerate(opt.module, 1)
        ]
        if opt.action == "client":
            print(app)
            return
        print(
            boot(
                app,
                modules=modules,
                timeout=opt.timeout,
                kernel=opt.kernel or KERNEL,
                harts=opt.harts,
                clock=opt.clock,
                trace=BUILD / "trap.log" if opt.trace else None,
            ),
            end="",
        )
        return
    if opt.action == "test":
        from native.tools.verify import verify

        verify()
    elif opt.action == "pack":
        from native.tools.package import pack

        pack()


if __name__ == "__main__":
    try:
        main()
    except (ValueError, RuntimeError, FileNotFoundError, subprocess.CalledProcessError) as exc:
        print(exc, file=sys.stderr)
        sys.exit(1)
