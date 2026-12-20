"""A QEMU virt board with a private Win32 UART pipe. No disk or TCP transport."""

from __future__ import annotations

import ctypes
import msvcrt
import subprocess
import time
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / ".tools"
BUILD = ROOT / "build"
DIST = ROOT / "dist"
TARGET = "riscv64imac-unknown-none-elf"
RELEASE = ROOT / "target" / TARGET / "release"
QEMU = TOOLS / "qemu" / "qemu-system-riscv64.exe"
KERNEL = RELEASE / "longkernel"
CORE = RELEASE / "longcore"
DESK = BUILD / "desk.bin"
PULSE = BUILD / "pulse.bin"
PROMPT = b"lk> "
CORE_PROMPT = b"desk> "
PREBUILT = {
    KERNEL: DIST / "LongKernel-rv64.elf",
    CORE: DIST / "LongCore-rv64.elf",
    DESK: DIST / "LongDesk.bin",
    PULSE: DIST / "Pulse.bin",
}
_image_map = {}


def use_prebuilt():
    _image_map.update(PREBUILT)


def check_line(line):
    if len(line.encode("utf-8")) > 191 or any(ord(c) < 32 or ord(c) == 127 for c in line):
        raise ValueError("请输入单行文字，最多 191 个 UTF-8 字节。")


def child_job(proc):
    """Let Windows collect this particular VM if its console is closed abruptly."""
    try:
        import pywintypes
        import win32job
    except ImportError:
        return None
    try:
        job = win32job.CreateJobObject(None, "longkernel-" + uuid.uuid4().hex)
        kind = win32job.JobObjectExtendedLimitInformation
        settings = win32job.QueryInformationJobObject(job, kind)
        settings["BasicLimitInformation"]["LimitFlags"] |= (
            win32job.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        )
        win32job.SetInformationJobObject(job, kind, settings)
        win32job.AssignProcessToJobObject(job, int(proc._handle))
        return job
    except pywintypes.error:
        # A parent job may disallow nesting. Normal shutdown still uses halt.
        return None


def guest_path(path):
    # Win32 QEMU may convert absolute UTF-8 paths via the local ANSI codepage.
    # The child already runs from ROOT, so only ASCII path components are needed.
    p = Path(path)
    return str(p.relative_to(ROOT) if p.is_relative_to(ROOT) else p)


def machine(serial="stdio", *, clock="count", kernel=KERNEL, app=DESK):
    kernel = _image_map.get(kernel, kernel)
    app = _image_map.get(app, app)
    args = [
        str(QEMU),
        "-machine",
        "virt",
        "-cpu",
        "rv64,sstc=true",
        "-accel",
        "tcg,thread=single",
        "-smp",
        "1",
        "-m",
        "128M",
        "-bios",
        "none",
        "-kernel",
        guest_path(kernel),
        "-nodefaults",
        "-no-reboot",
        "-display",
        "none",
        "-monitor",
        "none",
        "-nic",
        "none",
        "-serial",
        serial,
    ]
    if clock == "count":
        args.extend(["-icount", "shift=3,sleep=on"])
    if app is not None:
        args.extend(["-initrd", guest_path(app)])
    return args


def run_pulse(*, clock="count", kernel=CORE, app=PULSE):
    result = subprocess.run(
        machine(kernel=kernel, app=app, clock=clock),
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        creationflags=subprocess.CREATE_NO_WINDOW,
        timeout=10,
        cwd=ROOT,
        check=True,
    )
    return result.stdout.decode("utf-8").replace("\r", "")


class Board:
    def __init__(self, clock="count", kernel=KERNEL, app=DESK, *, prompt=PROMPT):
        self.clock = clock
        self.prompt = prompt
        self.pipe = None
        self.proc = None
        self.job = None
        self.banner = ""
        self.name = "longkernel-" + uuid.uuid4().hex
        self.args = machine("pipe:" + self.name, clock=clock, kernel=kernel, app=app)

    def __enter__(self):
        self.proc = subprocess.Popen(
            self.args,
            cwd=ROOT,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        try:
            self.job = child_job(self.proc)
            end = time.monotonic() + 8
            while not self.pipe:
                self._alive()
                try:
                    self.pipe = open("\\\\.\\pipe\\" + self.name, "r+b", buffering=0)
                except FileNotFoundError:
                    if time.monotonic() > end:
                        raise TimeoutError("QEMU did not create its UART pipe")
                    time.sleep(0.01)
            self.handle = ctypes.c_void_p(msvcrt.get_osfhandle(self.pipe.fileno()))
            self.banner = self._read()
            return self
        except BaseException:
            self.close()
            raise

    def _alive(self):
        if self.proc.poll() is not None:
            text = self.proc.stdout.read().decode(errors="replace")
            raise RuntimeError(f"QEMU exited ({self.proc.returncode}) {text}")

    def _read(self, *, halt=False, timeout=10):
        response = bytearray()
        end = time.monotonic() + timeout
        size = ctypes.c_uint()
        while True:
            ok = ctypes.windll.kernel32.PeekNamedPipe(
                self.handle, None, 0, None, ctypes.byref(size), None
            )
            if ok and size.value:
                block = self.pipe.read(size.value)
                response.extend(block)
                if response.endswith(b"\r\n" + self.prompt) or (
                    halt and response.endswith(b"HALT\r\n")
                ):
                    break
                continue
            if not ok or self.proc.poll() is not None:
                if halt and self.proc.wait(timeout=2) == 0:
                    break
                try:
                    self.proc.wait(timeout=0.25)
                except subprocess.TimeoutExpired:
                    raise RuntimeError(f"UART disconnected: {response[-2048:]!r}") from None
                self._alive()
            if time.monotonic() >= end:
                raise TimeoutError(f"No guest prompt after {timeout}s: {response[-2048:]!r}")
            time.sleep(0.002)
        return response.removesuffix(self.prompt).decode(errors="replace").replace("\r", "")

    def command(self, line: str, *, timeout=10) -> str:
        line = line.strip()
        if not line:
            return ""
        check_line(line)
        self._alive()
        self.pipe.write((line + "\n").encode("utf-8"))
        return self._read(halt=line == "halt", timeout=timeout)

    def close(self):
        if self.proc is not None:
            if self.proc.poll() is None:
                try:
                    if self.pipe:
                        self.pipe.write(b"halt\n")
                    self.proc.wait(timeout=1)
                except (OSError, subprocess.TimeoutExpired):
                    self.proc.kill()
                    self.proc.wait(timeout=3)
            if self.pipe:
                self.pipe.close()
                self.pipe = None
            self.proc.stdout.close()
            self.proc = None
            if self.job:
                self.job.Close()
                self.job = None

    def __exit__(self, *args):
        self.close()
