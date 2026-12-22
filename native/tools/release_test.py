"""Rebuild both local archives in a fresh path with spaces and Chinese characters. Offline only."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

import kernel as k
from native.tools import derive_test, slice_test
from native.tools.merge_test import MERGE_APPS, MERGE_DISK, oracle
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


def merge_examples(sdk, config, test, name="MERGE"):
    """Run both SDK snippets. For PARTIAL one START has also happened on MAIN."""
    manual = (sdk / f"{name}.md").read_text(encoding="utf-8")

    def snippet(language):
        return manual.split("```" + language + "\n", 1)[1].split("```", 1)[0]

    rust = (
        "#![no_std]\n#![no_main]\n"
        + snippet("rust")
        + """
extern "C" fn task(_: usize, tid: usize) -> ! {
    k::exit(tid)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let mut ids = [0; 2];
    for _ in 0..2 {
        k::spawn(task, 0, 1, 0, true).result().unwrap();
    }
    for (i,id) in ids.iter_mut().enumerate() {
        *id = k::branch_create(0, 20, 100000, 8, 0, 0).result().unwrap().a;
        k::branch_ctl(*id, k::branch::START, i+1, 0, 0, 0).result().unwrap();
    }
    @RUST_CHECK@
    assert_eq!(k::ready().a,3);
    k::println!("MERGE MANUAL RUST PASS");
    k::exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { k::exit(1) }
"""
    )
    c = (
        snippet("c")
        + r"""
static _Noreturn void task(lk_word arg, lk_word tid) { lk_exit(arg + tid); }
__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    for (lk_word i = 1; i <= 2; ++i) {
        if (lk_spawn(task, 0, 1, 0, 1).a != i) lk_exit(1);
    }
    for (lk_word i = 1; i <= 2; ++i) {
        lk_word id = lk_branch_create(0, 20, 100000, 8, 0, 0).a;
        if (lk_branch_ctl(id, LK_BRANCH_START, i, 0, 0, 0).code) lk_exit(1);
    }
    if (@C_CHECK@ || lk_ready().a != 3) lk_exit(1);
    static const char msg[] = "MERGE MANUAL C PASS\n";
    lk_write(msg, sizeof(msg)-1);
    lk_exit(0);
}
"""
    )
    rust_check, c_check = {
        "PARTIAL": (
            "k::start(1).result().unwrap(); assert_eq!(merge_pair(ids[1],ids[0]),2);",
            "lk_start(1).code || merge_current() != 2",
        ),
        "MERGE": ("assert!(merge_pair(ids[1],ids[0]));", "merge_current() != 3"),
    }[name]
    for suffix, code, lang in [
        ("rs", rust.replace("@RUST_CHECK@", rust_check), "RUST"),
        ("c", c.replace("@C_CHECK@", c_check), "C"),
    ]:
        code = code.replace("MERGE MANUAL", f"{name} MANUAL")
        source = "manual." + suffix
        (sdk / source).write_text(code, encoding="utf-8")
        run(sdk, "build.py", source, "-o", "manual.elf", env=config)
        test(
            "kernel.py",
            "run",
            sdk / "manual.elf",
            "--prebuilt",
            marker=f"{name} MANUAL {lang} PASS",
        )


def derive_examples(sdk, config, test, name="DERIVE"):
    """The two snippets are complete public clients. Compile exactly what the reader sees."""
    manual = (sdk / f"{name}.md").read_text(encoding="utf-8")
    for language, suffix in (("rust", "rs"), ("c", "c")):
        code = manual.split("```" + language + "\n", 1)[1].split("```", 1)[0]
        source = "manual." + suffix
        (sdk / source).write_text(code, encoding="utf-8")
        run(sdk, "build.py", source, "-o", "manual.elf", env=config)
        test(
            "kernel.py",
            "run",
            sdk / "manual.elf",
            "--prebuilt",
            marker=f"{name} MANUAL {language.upper()} PASS",
        )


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
        examples = derive_test.DERIVE_APPS | derive_test.ARCHIVE_APPS
        devices = derive_test.DERIVE_DISK | derive_test.ARCHIVE_DISK
        for name in (
            "derive",
            "extract",
            "reroute",
            "derive-c",
            "derivedisk",
            *derive_test.ARCHIVE_APPS,
        ):
            extra = ["--fail-write", str(devices[name])] if name in devices else []
            test(
                "kernel.py",
                "run",
                name,
                "--prebuilt",
                "--harts",
                "4",
                *extra,
                marker=examples[name],
            )
        test("kernel.py", "run", "shared", "--prebuilt", "--harts", "4", marker="SHARED PASS")
        test("kernel.py", "run", "subpage", "--prebuilt", "--harts", "4", marker="SUBPAGE PASS")
        test("kernel.py", "run", "history", "--prebuilt", "--harts", "4", marker="page_rollback=4")
        test(
            "kernel.py",
            "run",
            "slicequeue",
            "--prebuilt",
            "--harts",
            "4",
            "--fail-write",
            "15",
            marker="SLICE QUEUE PASS",
        )
        test(
            "kernel.py",
            "run",
            "retry",
            "--prebuilt",
            "--fail-write",
            "1",
            marker="COMMIT RETRY PASS",
        )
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
        # Cold, compiler-free playback. The manifest and guest ELF members
        # travel together and need no registry, build directory or sources.
        recording = native / "dist/native/checks/counterexample.lkr"
        test("kernel.py", "replay", recording, "--harts", "1", marker="REPLAY PASS | cases=2")
        test("kernel.py", "run", "merge", "--prebuilt", "--harts", "4", marker="MERGE PASS")
        test("kernel.py", "run", "combine-c", "--prebuilt", marker="MERGE C PASS")
        test("kernel.py", "run", "slice", "--prebuilt", "--harts", "4", marker="SLICE PASS")
        test("kernel.py", "run", "prune-c", "--prebuilt", marker="SLICE C PASS")
        test("kernel.py", "run", "branch", "--prebuilt", "--harts", "4", marker="BRANCH PASS")
        test("kernel.py", "run", "budget-c", "--prebuilt", marker="BUDGET C PASS")
        test("kernel.py", "run", "resume", "--prebuilt", "--harts", "4", marker="RESUME PASS")
        test("kernel.py", "run", "relay", "--prebuilt", "--harts", "3", marker="RELAY PASS")
        test("kernel.py", "run", "salvage-c", "--prebuilt", marker="SALVAGE C PASS")
        test(
            "kernel.py",
            "rescue",
            "dist/native/checks/initialization.lkr",
            "--harts",
            "2",
            marker="RESCUE early-read RECOVERED",
        )
        for h, marker in [
            (4, "conditions=3 attempts=6"),
            (1, "conditions=5 attempts=6"),
            (2, "flags=3 route=1 status=1"),
            (3, "flags=1 route=1 status=1"),
        ]:
            test(
                "kernel.py",
                "run",
                "switch",
                "--prebuilt",
                "--conditions",
                "conditions.json",
                "--harts",
                str(h),
                marker=marker,
            )
        for h, marker in [
            (4, "status=3 edges=3 cycle=7"),
            (1, "removed=4 left=2 attempts=6 winner=6"),
            (2, "removed=0 left=2 attempts=1 winner=1"),
        ]:
            test(
                "kernel.py",
                "run",
                "knot",
                "--prebuilt",
                "--rules",
                "knot.json",
                "--harts",
                str(h),
                marker=marker,
            )
        for h, marker in [(4, "hits=0 rejected=0 learned=1"), (1, "hits=1 rejected=0 learned=0")]:
            test(
                "kernel.py",
                "run",
                "precedence",
                "--prebuilt",
                "--rules",
                "order.json",
                "--harts",
                str(h),
                marker=marker,
            )
        for h, hits in ((4, 94), (1, 96)):
            test(
                "kernel.py",
                "run",
                "relay",
                "--prebuilt",
                "--hints",
                "live.json",
                "--harts",
                str(h),
                marker=f"hits={hits} committed=96",
            )
        for h, decision in ((4, "RECOVERED"), (1, "PREDICTED")):
            test(
                "kernel.py",
                "adapt",
                "dist/native/checks/priorities.lkr",
                "--harts",
                str(h),
                "--hints",
                "reuse.json",
                "-o",
                "evidence.json",
                marker=f"ADAPT reader-priority {decision}",
            )
            result = json.loads((native / "evidence.json").read_bytes())
            need(
                len(result["cases"]) == 2
                and all(r["decision"] == decision and r["boots"] == 1 for r in result["cases"]),
                "Inconsistent portable scheduling hints",
            )
        for case, decision in (("cycle", "RECOVERED"), ("race", "EXHAUSTED")):
            dest = native / (case + ".rescue.json")
            test(
                "kernel.py",
                "rescue",
                recording,
                *(
                    ["--kernel", "dist/native/LongKernel-rv64.elf"]
                    if case == "cycle"
                    else ["--prebuilt"]
                ),
                "--case",
                case,
                "--harts",
                "4",
                "-o",
                dest,
                marker=f"RESCUE {case} {decision}",
            )
            result = json.loads(dest.read_bytes())
            need(
                result["format"] == "LongKernel/rescue/1"
                and len(result["cases"]) == 1
                and result["cases"][0]["decision"] == decision
                and result["cases"][0]["recorded_kernel_sha256"]
                == result["cases"][0]["tested_kernel_sha256"],
                "Unexpected packaged GUARD result",
            )
        test(
            "kernel.py",
            "record",
            "--prebuilt",
            "--harts",
            "4",
            "-o",
            "captured.lkr",
            marker="RECORD PASS",
        )
        test(
            "kernel.py", "analyze", "captured.lkr", "--harts", "1", marker="ANALYZE PASS | cases=2"
        )
        for path in (
            native / "captured.json",
            recording.with_suffix(".json"),
            recording.with_suffix(".replay.json"),
        ):
            doc = json.loads(path.read_bytes())
            need(
                doc.get("format") == "LongKernel/result/1"
                and len(doc["cases"]) == 2
                and all(len(c["actions"]) == len(c["run"]["steps"]) for c in doc["cases"]),
                f"Inconsistent external results in {path.name}",
            )
        test(
            "kernel.py",
            "replay",
            "dist/native/checks/observer.lkr",
            "--harts",
            "2",
            marker="REPLAY PASS | cases=1",
        )
        # The disk need not survive capture. Only the visible sectors travel.
        plan = json.loads((native / "native/probes/plans/crash.json").read_bytes())
        plan.pop("disk")
        (native / "power.json").write_text(json.dumps(plan), encoding="utf-8")
        source = native / "original.img"
        content = bytes([0x29]) * 8192 + bytes([0x76]) * 57344
        source.write_bytes(content)
        test(
            "kernel.py",
            "record",
            "--prebuilt",
            "--module",
            "storage",
            "--disk",
            source,
            "--plan",
            "power.json",
            "-o",
            "power.lkr",
            marker="RECORD PASS",
        )
        need(source.read_bytes() == content, "record changed the source image")
        with zipfile.ZipFile(native / "power.lkr") as saved:
            need(saved.read("sectors.bin") == content[:8192], "Wrong visible disk snapshot")
        source.write_bytes(bytes(len(content)))
        test("kernel.py", "replay", "power.lkr", "--harts", "4", marker="REPLAY PASS | cases=2")
        need(not (tool / "rust").exists(), "Portable replay tried to install a compiler")
        test("tools/setup.py", "--offline", "--with-c", marker="0.14.1")
        test("kernel.py", "test", marker="PASS 651 total boots")
        test("kernel.py", "report", "--no-build", "--harts", "4", "-o", "replay.md")
        replay = (native / "replay.md").read_text(encoding="utf-8")
        locations = [row for row in replay.splitlines() if row.startswith("| `race_pc` |")]
        need(
            len(locations) == 1 and "1 · racer.c" in locations[0] and "sh[0] + 10" in locations[0],
            f"Ambiguous shared PC {locations}",
        )
        need("| race |" in replay and "| cycle |" in replay, "Missing replay steps")
        print("PASS image-specific counterexample replay", flush=True)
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
            ("cause.c", "cause.elf"),
            ("causal.rs", "causal.elf"),
            ("replay.rs", "replay.elf"),
            ("salvage.c", "salvage.elf"),
            ("resume.rs", "resume.elf"),
            ("guarded.rs", "guarded.elf"),
            ("lessons.rs", "lessons.elf"),
            ("infer.c", "infer.elf"),
            ("precedence.rs", "precedence.elf"),
            ("refute.rs", "refute.elf"),
            ("join.c", "join.elf"),
            ("gates.c", "gates.elf"),
            ("branch.rs", "branch.elf"),
            ("budget.c", "budget-c.elf"),
            ("branchcap.rs", "branchcap.elf"),
            ("branchlife.rs", "branchlife.elf"),
            ("branchsync.rs", "branchsync.elf"),
            ("branchdisk.rs", "branchdisk.elf"),
            ("switch.rs", "switch.elf"),
            ("knot.rs", "knot.elf"),
            ("split.rs", "split.elf"),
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
        test(
            "kernel.py",
            "run",
            sdk / "salvage.elf",
            "--prebuilt",
            "--harts",
            "4",
            marker="SALVAGE C PASS",
        )
        test(
            "kernel.py",
            "run",
            sdk / "resume.elf",
            "--prebuilt",
            "--harts",
            "4",
            marker="RESUME PASS",
        )
        test(
            "kernel.py",
            "run",
            sdk / "lessons.elf",
            "--prebuilt",
            "--harts",
            "2",
            marker="LESSONS PASS",
        )
        for app, marker in [
            ("infer.elf", "INFER C PASS"),
            ("refute.elf", "REFUTE PASS"),
            ("knot.elf", "KNOT PASS"),
            ("join.elf", "JOIN C PASS"),
            ("gates.elf", "GATES C PASS"),
            ("branch.elf", "BRANCH PASS"),
            ("budget-c.elf", "BUDGET C PASS"),
            ("branchsync.elf", "BRANCH SYNC PASS"),
            ("branchcap.elf", "BRANCH CAPACITY PASS"),
            ("branchlife.elf", "BRANCH LIFE PASS"),
            ("switch.elf", "SWITCH PASS"),
            ("split.elf", "SPLIT PASS"),
            ("precedence.elf", "PRECEDENCE PASS"),
        ]:
            test("kernel.py", "run", sdk / app, "--prebuilt", "--harts", "4", marker=marker)
        test(
            "kernel.py",
            "run",
            sdk / "branchdisk.elf",
            "--prebuilt",
            "--harts",
            "4",
            "--fail-write",
            "1",
            marker="BRANCH DISK PASS",
        )
        merge_examples(sdk, config, test)
        merge_examples(sdk, config, test, "PARTIAL")
        derive_examples(sdk, config, test)
        derive_examples(sdk, config, test, "HISTORY")
        disks = MERGE_DISK | slice_test.SLICE_DISK | devices
        for name, marker in (MERGE_APPS | slice_test.SLICE_APPS | examples).items():
            src = name[:-2] + ".c" if name.endswith("-c") else name + ".rs"
            app = name + ".elf"
            run(sdk, "build.py", "examples/" + src, "-o", app, env=config)
            extra = ["--fail-write", str(disks[name])] if name in disks else []
            test("kernel.py", "run", sdk / app, "--prebuilt", "--harts", "4", *extra, marker=marker)
        (sdk / "graphs.bin").write_bytes(b"".join(oracle(i) for i in range(4096)))
        run(sdk, "build.py", "examples/mergematrix.rs", "-o", "mergematrix.elf", env=config)
        run(
            sdk,
            "build.py",
            "--bundle",
            "mergematrix.elf",
            "--input",
            "graphs.bin",
            "-o",
            "graphs.lkb",
            env=config,
        )
        test(
            "kernel.py",
            "run",
            sdk / "graphs.lkb",
            "--prebuilt",
            "--harts",
            "4",
            "--timeout",
            "180",
            marker="MERGE MATRIX PASS | graphs=4096 full=543 cycles=3553 receipts=11909",
        )
        for suite, name in (
            (slice_test, "slicematrix"),
            (derive_test, "derivematrix"),
            (derive_test, "archivematrix"),
        ):
            batch = suite.references()[::8]
            (sdk / f"{name}.bin").write_bytes(b"".join(batch))
            run(sdk, "build.py", f"examples/{name}.rs", "-o", f"{name}.elf", env=config)
            run(
                sdk,
                "build.py",
                "--bundle",
                f"{name}.elf",
                "--input",
                f"{name}.bin",
                "-o",
                f"{name}.lkb",
                env=config,
            )
            test(
                "kernel.py",
                "run",
                sdk / f"{name}.lkb",
                "--prebuilt",
                "--harts",
                "4",
                "--timeout",
                "180",
                marker=suite.marker(suite.expected(batch), archive=True)
                if name == "archivematrix"
                else suite.marker(suite.expected(batch)),
            )
        (sdk / "input.bin").write_bytes(bytes(range(256)))
        for app, marker in [("cause.elf", "CAUSE C PASS"), ("causal.elf", "CAUSAL PASS")]:
            run(
                sdk,
                "build.py",
                "--bundle",
                app,
                "--input",
                "input.bin",
                "-o",
                "data.lkb",
                env=config,
            )
            test("kernel.py", "run", sdk / "data.lkb", "--prebuilt", marker=marker)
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
