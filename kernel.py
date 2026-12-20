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


def build_client(src: Path, dest: Path, *, extra_env=None, debug=False):
    config = env()
    config.update(extra_env or {})
    if ZIG.exists():
        config.setdefault("LK_ZIG", str(ZIG))
    config.setdefault("LK_LLD", str(LINK / "rust-lld.exe"))
    return compile_client(src, dest, config, debug=debug)


def compiled(src: Path, dest=None):
    if src.suffix not in (".c", ".rs"):
        return src
    stem = src.stem + ("-c" if src.suffix == ".c" else "")
    return build_client(src, dest or BUILD / (stem + ".elf"))


def machine(kernel, app, harts=1, clock="count", trace=None, disk=None):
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
    if disk is not None:
        args += [
            "-global",
            "virtio-mmio.force-legacy=false",
            "-drive",
            f"file={disk},if=none,format=raw,id=hd0",
            "-device",
            "virtio-blk-device,drive=hd0,bus=virtio-mmio-bus.0",
        ]
    if clock == "count":
        args += ["-icount", "shift=3,sleep=off"]
    if trace:
        args += ["-d", "int,in_asm", "-D", trace]
    return args


def boot(
    app,
    *,
    modules=(),
    kernel=KERNEL,
    harts=1,
    clock="count",
    trace=None,
    disk=None,
    fail_write=None,
    timeout=15,
    success=True,
    payload=None,
):
    # Keep Win32 QEMU's arguments ASCII, even under a non-ASCII project path.
    import tempfile

    BUILD.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="vm-", dir=BUILD) as work:
        vm = Path(work)
        shutil.copyfile(kernel, vm / "kernel.elf")
        if app:
            bundle([app, *modules], vm / "external.elf", payload=payload)
        disk_arg = None
        if fail_write is not None:
            if disk is not None or not 0 <= fail_write < 16:
                raise ValueError("One-shot faults require a disposable disk and LBA 0..15")
            (vm / "disk.img").write_bytes(bytes(65536))
            (vm / "fault.conf").write_text(
                '[inject-error]\nevent = "write_aio"\nerrno = "5"\n'
                f'sector = "{fail_write}"\nonce = "on"\nimmediately = "off"\n',
                encoding="ascii",
            )
            disk_arg = "blkdebug:fault.conf:disk.img"
        elif disk is not None:
            shutil.copyfile(disk, vm / "disk.img")
            disk_arg = "disk.img"
        flags = machine(
            "kernel.elf",
            "external.elf" if app else None,
            harts,
            clock,
            "trap.log" if trace else None,
            disk_arg,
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
            if disk is not None and (vm / "disk.img").exists():
                shutil.copyfile(vm / "disk.img", disk)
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
        choices=[
            "build",
            "run",
            "client",
            "lint",
            "fmt",
            "test",
            "pack",
            "report",
            "record",
            "replay",
            "analyze",
            "rescue",
            "adapt",
        ],
        nargs="?",
        default="build",
    )
    cli.add_argument("app", type=Path, nargs="?")
    cli.add_argument("-o", "--out", type=Path)
    cli.add_argument("--harts", type=int, choices=range(1, 5))
    cli.add_argument("--clock", choices=["wall", "count"])
    cli.add_argument(
        "--module",
        action="append",
        type=Path,
        default=[],
        help="Independent task image or source, up to two",
    )
    disks = cli.add_mutually_exclusive_group()
    disks.add_argument("--disk", type=Path, help="Optional raw VirtIO block image file")
    disks.add_argument(
        "--fail-write",
        type=int,
        metavar="LBA",
        help="Fail the first write to LBA 0..15 on a disposable VirtIO disk",
    )
    cli.add_argument("--timeout", type=float, default=30, help="Host timeout per QEMU run, seconds")
    cli.add_argument("--trace", action="store_true")
    cli.add_argument("--input", type=Path, help="Opaque data for the U-mode controller")
    cli.add_argument("--no-build", action="store_true")
    cli.add_argument("--kernel", type=Path)
    cli.add_argument(
        "--prebuilt", action="store_true", help="Run packaged ELF files without compiling anything"
    )
    cli.add_argument("--plan", type=Path, help="JSON experiment plan for record")
    cli.add_argument("--case", help="Select a recorded case for replay, analyze, rescue or adapt")
    cli.add_argument(
        "--hints", type=Path, help="Schedule hints for adapt or a cooperating run controller"
    )
    cli.add_argument(
        "--rules",
        type=Path,
        help="Inferred store-before-load rules for a cooperating run controller",
    )
    cli.add_argument(
        "--conditions",
        type=Path,
        help="Dependency rules with entry predicates for a cooperating controller",
    )
    opt = cli.parse_args()
    if sum(bool(x) for x in (opt.hints, opt.rules, opt.conditions)) > 1:
        cli.error("Use one controller protocol per run (--rules, --conditions or --hints)")
    if (opt.rules or opt.conditions) and (opt.action != "run" or opt.input):
        cli.error("Use --rules or --conditions with run, separately from --input")
    table = opt.hints or opt.rules or opt.conditions
    if table:
        if opt.action not in ("adapt", "run") or opt.input:
            cli.error("Use --hints with adapt or run, separately from --input")
        if table.suffix.lower() != ".json" or any(
            table.resolve() == p.resolve()
            for p in (opt.app, opt.out, opt.disk, opt.kernel, *opt.module)
            if p
        ):
            cli.error("Choose a dedicated .json file for scheduling data")
    if opt.action in ("record", "replay", "analyze", "rescue", "adapt"):
        from native.tools.session import command

        return command(opt)
    if opt.plan or opt.case:
        cli.error("--plan and --case are used with record or replay analysis")
    opt.harts = opt.harts or 1
    opt.clock = opt.clock or "count"
    if opt.input and opt.action != "run":
        cli.error("--input is used with run")
    if opt.action in ["fmt", "lint"]:
        return cargo("fmt" if opt.action == "fmt" else "clippy")
    if opt.module and opt.action not in ("run", "report"):
        cli.error("--module is used with run or report")
    if (opt.disk or opt.fail_write is not None) and opt.action not in ("run", "report"):
        cli.error("Disk options are used with run or report")
    if opt.fail_write is not None and not 0 <= opt.fail_write < 16:
        cli.error("--fail-write requires an LBA in 0..15")
    if opt.prebuilt:
        if opt.action != "run" or opt.kernel or opt.out:
            cli.error("Use --prebuilt with run and without --kernel or --out")
        opt.kernel = DIST / "LongKernel-rv64.elf"
        opt.app = bundled(opt.app or Path("hello"))
        opt.module = [bundled(m) for m in opt.module]
    if opt.kernel and opt.action not in ("run", "report"):
        cli.error("--kernel is used with run or report")
    if opt.action == "client" and (not opt.app or opt.app.suffix not in (".c", ".rs")):
        cli.error("client requires an independent .c or .rs source")
    if opt.action in ("run", "report") and opt.timeout <= 0:
        cli.error("--timeout must be positive")
    if len(opt.module) > 2:
        cli.error("At most two --module inputs are supported")
    if opt.out and (
        opt.action not in ("client", "run", "report")
        or (opt.action != "report" and opt.app and opt.app.suffix not in (".c", ".rs"))
    ):
        cli.error("-o is used to compile a .rs or .c source or write a report")
    if opt.action != "client" and not opt.no_build and opt.kernel is None:
        cargo()
    if opt.action == "build":
        print(KERNEL)
        return
    if opt.action == "report":
        from native.tools.report import generate_report

        if opt.app is None and not opt.module:
            opt.module = [PROBES / "racer.c"]
        out_path = generate_report(
            opt.app or (PROBES / "checker.rs"),
            modules=opt.module,
            harts=opt.harts,
            disk=opt.disk,
            fail_write=opt.fail_write,
            kernel=opt.kernel or KERNEL,
            clock=opt.clock,
            timeout=opt.timeout,
            out=opt.out,
        )
        print(out_path)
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
        kernel = opt.kernel or KERNEL
        payload = opt.input.read_bytes() if opt.input else None
        if table:
            from native.tools import conditions, hints, rules

            protocol = conditions if opt.conditions else rules if opt.rules else hints
            profile = protocol.profile(table, kernel)
            payload = protocol.trailer(profile)
        output = boot(
            app,
            modules=modules,
            timeout=opt.timeout,
            kernel=kernel,
            harts=opt.harts,
            clock=opt.clock,
            disk=opt.disk,
            fail_write=opt.fail_write,
            trace=BUILD / "trap.log" if opt.trace else None,
            payload=payload,
        )
        print(output, end="")
        if table:
            profile["entries"] = protocol.exported(output)
            protocol.write_profile(table, profile)
            label = "CONDITIONS" if opt.conditions else "RULES" if opt.rules else "HINTS"
            print(f"{label} entries={len(profile['entries'])} file={table}")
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
