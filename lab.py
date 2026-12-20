"""Build LongKernel and run it on a diskless RISC-V virt machine."""

import argparse
import os
import subprocess

from host import board
from host.board import BUILD, CORE, CORE_PROMPT, KERNEL, RELEASE, ROOT, TARGET, TOOLS, Board
from host.protocol import parse

RUST = TOOLS / "rust"
OBJCOPY = RUST / "lib" / "rustlib" / "x86_64-pc-windows-msvc" / "bin" / "rust-objcopy.exe"


def environment():
    env = os.environ.copy()
    env["PATH"] = str(RUST / "bin") + os.pathsep + env.get("PATH", "")
    env["CARGO_HOME"] = str(TOOLS / "cargo")
    env["CARGO_TARGET_DIR"] = str(ROOT / "target")
    env["RUSTC"] = str(RUST / "bin" / "rustc.exe")
    env["LONG_USER_IMAGE"] = str(BUILD / "worker.bin")
    return env


def cargo(package, script, cmd="build"):
    args = [
        RUST / "bin" / "cargo.exe",
        cmd,
        "--offline",
        "--release",
        "-p",
        package,
        "--target",
        TARGET,
    ]
    env = environment()
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(
        [
            "-C",
            f"link-arg=-T{ROOT / script}",
            "-C",
            "relocation-model=static",
            "-C",
            "code-model=medium",
            "-C",
            "force-frame-pointers=yes",
        ]
    )
    if cmd == "clippy":
        args.extend(["--", "-D", "warnings"])
    subprocess.run(args, check=True, cwd=ROOT, env=env)


def user_image(name):
    binary = BUILD / (name + ".bin")
    image = subprocess.check_output([OBJCOPY, "-O", "binary", RELEASE / name, "-"])
    if not binary.exists() or binary.read_bytes() != image:
        binary.write_bytes(image)


def build():
    BUILD.mkdir(exist_ok=True)
    cargo("worker", "user/link.ld")
    cargo("desk", "user/link.ld")
    user_image("worker")
    user_image("desk")
    user_image("pulse")
    cargo("longkernel", "kernel/link.ld")


def terminal(vm, commands):
    prompt = vm.prompt.decode("ascii")
    print(vm.banner, end="")
    if commands:
        for line in commands:
            print(prompt + vm.command(line), end="")
            if line == "halt":
                return
    else:
        while True:
            try:
                line = input(prompt).strip()
            except (KeyboardInterrupt, EOFError):
                break
            try:
                reply = vm.command(line)
            except ValueError as error:
                print(error)
                continue
            print(reply.removeprefix(line + "\n"), end="")
            if line == "halt":
                break


def smoke(vm):
    print(vm.banner, end="")
    for command in ("duel 5", "compare 10 2 10", "chain 8 3 10", "replay pi", "mem", "clear"):
        reply = vm.command(command)
        for r in parse(reply):
            assert r.result["complete"] and len(r.slots) == r.result["ticks"]
            assert r.result["dropped"] == 0
            print(r.meta["case"], r.meta["policy"], r.slots, "A", r.result["a_us"], "us")
    vm.command("halt")
    assert vm.proc.wait(timeout=3) == 0
    print("SMOKE PASS")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "action",
        choices=[
            "build",
            "run",
            "core",
            "pulse",
            "smoke",
            "lint",
            "test",
            "sweep",
            "ui",
            "inspect",
            "explore",
            "pack",
        ],
        nargs="?",
        default="run",
    )
    parser.add_argument("commands", nargs="*", help="guest commands, one per quoted argument")
    parser.add_argument("--clock", choices=["count", "wall"], default="count")
    parser.add_argument("--no-build", action="store_true", help="run an existing ELF")
    parser.add_argument("--prebuilt", action="store_true", help="use images in dist, without Cargo")
    parser.add_argument(
        "--offscreen-test", action="store_true", help="exercise the UI without opening a window"
    )
    opt = parser.parse_args()
    use_images = opt.action in {"run", "ui", "smoke", "core", "pulse", "inspect", "explore"}
    if opt.prebuilt and not use_images:
        parser.error("This command needs an actual source build.")
    if opt.action not in ("build", "lint") and not board.QEMU.exists():
        parser.error(
            "QEMU is missing. Run python tools/setup.py --qemu-only or python tools/setup.py"
        )
    local_rust = (RUST / "bin" / "rustc.exe").is_file()
    packaged = all(p.is_file() for p in board.PREBUILT.values())
    if opt.prebuilt or (use_images and not local_rust and packaged and not opt.no_build):
        if not packaged:
            parser.error("Bundled images missing. Create them with python lab.py pack")
        board.use_prebuilt()
    elif not opt.no_build:
        if not local_rust:
            parser.error("Rust is missing. Run python tools/setup.py")
        build()
    if opt.action == "build":
        print(KERNEL, CORE, sep="\n")
    elif opt.action == "pack":
        from host.package import pack

        pack(OBJCOPY)
    elif opt.action == "core":
        with Board(opt.clock, kernel=CORE, prompt=CORE_PROMPT) as vm:
            terminal(vm, opt.commands)
    elif opt.action == "pulse":
        from host.board import run_pulse

        print(run_pulse(clock=opt.clock), end="")
    elif opt.action == "ui":
        if opt.offscreen_test:
            from host.ui_checks import check_ui

            return check_ui()
        from host.desktop import main as gui

        raise SystemExit(gui(opt.clock))
    elif opt.action in ("test", "sweep"):
        from host.verify import verify

        verify(sweep=opt.action == "sweep", clock=opt.clock)
    elif opt.action == "explore":
        from host.explore import report

        report(clock=opt.clock)
    elif opt.action == "inspect":
        from host.observe import inspect_machine

        inspect_machine(opt.clock)
    elif opt.action == "lint":
        cargo("worker", "user/link.ld", "clippy")
        cargo("desk", "user/link.ld", "clippy")
        cargo("longkernel", "kernel/link.ld", "clippy")
    else:
        with Board(opt.clock) as vm:
            if opt.action == "smoke":
                smoke(vm)
            else:
                terminal(vm, opt.commands)


if __name__ == "__main__":
    main()
