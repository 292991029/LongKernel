"""Boot the actual freestanding images and compare guest results with QEMU trap logs."""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import tempfile
import tomllib
from collections import Counter
from pathlib import Path

import kernel as k
from native.tools.header import HEADER, generate

VERSION = tomllib.loads((k.SRC / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
SDK_VERSION = tomllib.loads((k.SDK / "Cargo.toml").read_text(encoding="utf-8"))["package"][
    "version"
]
ABI = ".".join(SDK_VERSION.split(".")[:2])

IMAGE = "LongKernel-rv64.elf"
IMAGES = k.BUILD / "images"
LOGS = k.BUILD / "checks"
INTERRUPT = re.compile(
    r"hart:(\d+), async:([01]), cause:([0-9a-fA-F]+), epc:(0x[0-9a-fA-F]+), tval:(0x[0-9a-fA-F]+), desc=(\w+)"
)


def need(ok, message):
    if not ok:
        raise RuntimeError(message)


def strip(src, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run([k.LINK / "rust-objcopy.exe", "--strip-all", src, dest], env=k.env(), check=True)
    return dest


def clients(out):
    """Produce the exact stripped binaries used both for testing and distribution."""
    need(
        HEADER.read_text(encoding="utf-8") == generate(),
        "Run python native/tools/header.py to update the C bindings",
    )
    public = generate()
    parts = re.findall(r"^#define LK_ABI_(?:MAJOR|MINOR) \((\d+)UL\)$", public, re.MULTILINE)
    need(
        VERSION == SDK_VERSION and ".".join(parts) == ABI,
        "Kernel release, SDK, and ABI major/minor must agree",
    )
    manual = (k.SDK / "README.md").read_text(encoding="utf-8")
    native = (k.SRC / "README.md").read_text(encoding="utf-8")
    need(
        manual.splitlines()[0] == f"# LongKernel SDK {SDK_VERSION} · ABI {ABI}"
        and native.splitlines()[0] == f"# 龙核 LongKernel Native {VERSION}"
        and all(
            (k.SDK / p).read_text(encoding="utf-8").startswith(f"# LongKernel SDK {SDK_VERSION} · ")
            for p in (
                "GUARD.md",
                "REPLAY.md",
                "ADAPT.md",
                "INFER.md",
                "GRAPH.md",
                "CONTEXT.md",
                "BRANCH.md",
                "MERGE.md",
                "PARTIAL.md",
                "DERIVE.md",
                "HISTORY.md",
            )
        )
        and f"[ABI {ABI} " in native,
        "Native and SDK manuals must match the release and ABI",
    )
    declared = {
        name: number
        for name, number in re.findall(r"#define LK_OP_(\w+) \(0x([a-f0-9]+)UL\)", public)
    }
    documented = {
        name: number
        for number, name in re.findall(
            r"^\| ([a-f0-9]{4}) \| `(\w+)\(",
            manual,
            re.MULTILINE,
        )
    }
    need(
        declared == documented and len(set(declared.values())) == len(declared) == 70,
        "Mismatch between the public ABI numbers, C wrappers and SDK manual",
    )
    from native.tools.replay import OPS

    for name, number in OPS.items():
        op = "DISK" if name == "crash" else name.upper()
        need(int(declared[op], 16) == number, f"LKRUN1 controller opcode mismatch for {name}")
    k.BUILD.mkdir(parents=True, exist_ok=True)
    strip(k.KERNEL, out / IMAGE)
    files = sorted(p for p in k.PROBES.iterdir() if p.suffix in (".rs", ".c"))
    with tempfile.TemporaryDirectory(prefix="clients-", dir=k.BUILD) as directory:
        built = {}
        for src in sorted(files, key=lambda p: p.stem == "dynamic"):
            name = src.stem + ("-c" if src.suffix == ".c" else "")
            extra = {"LK_ELF": str(built["foreign-c"])} if name == "dynamic" else {}
            raw = k.build_client(
                src,
                Path(directory) / (name + ".elf"),
                extra_env=extra,
                debug=name in ("racer-c", "observer", "consumer"),
            )
            if name in ("racer-c", "observer", "consumer"):
                (out / (src.stem + ".debug.elf")).write_bytes(raw.read_bytes())
            built[name] = strip(raw, out / "probes" / raw.name)
    return built


def audit(path, name, output):
    counts = Counter()
    derive_pcs = []
    if name.startswith("derive-count-"):
        derive_pcs = [int(pc, 16) for pc in re.findall(r"DERIVE YIELD pc=(0x[0-9a-f]+)", output)]
        need(len(derive_pcs) == 3 and len(set(derive_pcs)) == 1, "Missing unique DERIVE worker PC")
    guard = []
    sample = {}
    stores = 0
    shared_faults = set()
    handover = re.search(
        r"HANDOVER fault_pc=(0x[0-9a-f]+) emit_pc=(0x[0-9a-f]+) hart=(\d+) yield_pc=(0x[0-9a-f]+)",
        output,
    )
    expected = []
    if name.startswith("resume-"):
        need(handover, "Missing handover PCs")
        expected = [
            (0, 2, int(handover[1], 16)),
            (int(handover[3]), 8, int(handover[2], 16)),
            (0, 8, int(handover[4], 16)),
        ]
    handover_events = []
    with path.open(encoding="utf-8", errors="replace") as log:
        for line in log:
            match = INTERRUPT.search(line)
            if not match:
                continue
            hart, interrupt, number, pc, address, desc = match.groups()
            cpu = int(hart)
            cause = int(number, 16)
            va = int(address, 16)
            pc = int(pc, 16)
            label = f"hart{cpu}_{desc}"
            counts[label] += 1
            need(
                desc
                in {
                    "user_ecall",
                    "s_timer",
                    "store_page_fault",
                    "load_page_fault",
                    "m_software",
                    "s_software",
                }
                or (
                    desc == "illegal_instruction"
                    and handover
                    and interrupt == "0"
                    and cause == 2
                    and pc == int(handover[1], 16)
                ),
                f"{name} unexpected trap {line}",
            )
            if expected and expected[0] == (cpu, cause, pc):
                handover_events.append(line.strip())
                expected.pop(0)
            if desc == "user_ecall":
                need(cause == 8 and interrupt == "0", line)
                if derive_pcs and pc == derive_pcs[0]:
                    counts["derive_yield_ecall"] += 1
                    sample.setdefault("derive_yield_ecall", line.strip())
            if desc == "s_timer":
                need(cause == 5 and interrupt == "1", line)
            if desc == "load_page_fault":
                need(cause == 13 and interrupt == "0", line)
                need(0x401E0000 <= va < 0x401E2000, f"{name} load fault outside SHARED {line}")
            if desc == "m_software":
                need(cause == 3 and interrupt == "1", line)
                need(
                    0x40000000 <= pc < 0x401E0000 or 0x80000000 <= pc < 0x80E00000,
                    f"{name} m_software outside valid text {line}",
                )
            elif desc == "s_software":
                need(cause == 1 and interrupt == "1", line)
                need(0x40000000 <= pc < 0x401E0000, f"{name} trap outside U text {line}")
            else:
                need(0x40000000 <= pc < 0x401E0000, f"{name} trap outside U text {line}")
            if desc == "store_page_fault":
                need(cause == 15 and interrupt == "0", line)
                if va == 0x401FA000:
                    guard.append(pc)
                    label += "_guard"
                elif not (0x401E0000 <= va < 0x401E2000):
                    stores += 1
            if desc in {"load_page_fault", "store_page_fault"} and 0x401E0000 <= va < 0x401E2000:
                shared_faults.add((desc, va, pc))
            sample.setdefault(label, line.strip())
    need(counts["hart0_user_ecall"] > 0, f"{name} no U-mode syscalls in QEMU log")
    need(not expected, f"{name} failed to match GUARD handover in QEMU {expected}")
    if derive_pcs:
        # 32 yields on three reference runs, three old branches and
        # precisely ONE replayed worker. No second-generation replays.
        need(
            counts["derive_yield_ecall"] == (3 + 3 + 1) * 32,
            f"{name} incorrect DERIVE guest executions {counts}",
        )
    if handover_events:
        sample.update(
            zip(("primary_fault", "accepted_emit", "continued_yield"), handover_events, strict=True)
        )
    if name == "race-4":
        need(counts["hart0_m_software"] > 0, "Missing CLINT IPI (m_software) on hart 0")
        for h in (1, 2, 3):
            for desc in ("user_ecall", "s_timer", "m_software"):
                need(counts[f"hart{h}_{desc}"] > 0, f"Missing {desc} on hart {h}")
    if name in ("pages", "recover", "hunt", "hunt-4"):
        need(len(guard) == 1, f"Expected one guard fault, saw {guard}")
        if name == "pages":
            result = re.search(r"cow_faults=(\d+)", output)
            need(result and int(result[1]) == stores, f"COW count mismatch, QEMU reported {stores}")
        if name in ("recover", "hunt", "hunt-4"):
            need(f"fault_pc={guard[0]:#x}" in output, "Faulting PC differs from QEMU")
    if name == "cancel-4":
        pc = re.search(r"ipi_pc=(0x[0-9a-f]+)", output)
        need(
            pc and counts["hart1_s_software"] > 0 and pc[1] in sample["hart1_s_software"],
            "Cancellation trace must match the interrupted PC on hart 1",
        )
    if name == "hunt-4":
        need(counts["hart0_m_software"] > 0, "Missing CLINT IPI (m_software) on hart 0")
        need(
            sum(counts[f"hart{h}_s_software"] for h in (1, 2, 3)) > 0,
            "Missing s_software cancellation IPI on secondary harts",
        )
    if name in ("subpage", "subpage-4"):
        for kind in ("load_page_fault", "store_page_fault"):
            need(any(x[0] == kind for x in shared_faults), f"Missing shared {kind} in {name}")
        pc = re.search(r"race_pc=(0x[0-9a-f]+)", output)
        va = re.search(r"race_va=(0x[0-9a-f]+)", output)
        need(
            pc
            and va
            and int(va[1], 16) == 0x401E0008
            and ("load_page_fault", int(va[1], 16), int(pc[1], 16)) in shared_faults,
            f"Missing exact subpage race PC/VA in QEMU for {name}",
        )
    if name == "subpage-4":
        need(counts["hart0_m_software"] > 0, "Missing CLINT IPI (m_software) on hart 0")
        need(
            sum(counts[f"hart{h}_s_software"] for h in (1, 2, 3)) > 0,
            "Missing s_software cancellation IPI in subpage-4",
        )
    if name in ("checker", "checker-4", "shared-4"):
        for kind in ("load_page_fault", "store_page_fault"):
            need(any(x[0] == kind for x in shared_faults), f"Missing shared {kind} in {name}")
        pc = re.search(r"race_pc=(0x[0-9a-f]+)", output)
        need(pc and any(x[2] == int(pc[1], 16) for x in shared_faults), "Missing race PC in QEMU")
        if name == "shared-4":
            need(
                ("load_page_fault", 0x401E1000, int(pc[1], 16)) in shared_faults,
                "Reported PC must be the racing load on page 1",
            )
        else:
            checks = re.findall(r"conflict_pc=(0x[0-9a-f]+)", output)
            need(
                len(checks) == 2
                and all(
                    ("load_page_fault", 0x401E0000, int(v, 16)) in shared_faults for v in checks
                ),
                "DFS must report the racing load on page 0",
            )
    if name == "checker-4":
        need(counts["hart0_m_software"] > 0, "Missing CLINT IPI (m_software) on hart 0")
        need(
            sum(counts[f"hart{h}_s_software"] for h in (1, 2, 3)) > 0,
            "Missing s_software cancellation IPI in checker-4",
        )
    if name == "registers-4":
        pc = re.search(r"resumed_pc=(0x[0-9a-f]+)", output)
        need(
            pc and pc[1] in sample["hart0_s_timer"], "Resume PC differs from the initial timer trap"
        )
        need(
            counts["hart1_user_ecall"] >= 2 and counts["hart1_s_timer"] > 0,
            "Missing secondary task activity",
        )
    if name == "one":
        loc = re.search(r"event=6 cpu=\d+ charged=0 wake=1 at=(0x[0-9a-f]+)", output)
        need(loc and counts["hart0_s_timer"] > 0, "Single dispatch did not unlock as expected")
        pc = int(loc[1], 16)
        ecalls = (
            m
            for m in INTERRUPT.finditer(path.read_text(encoding="utf-8", errors="replace"))
            if m[6] == "user_ecall"
        )
        need(
            any(int(m[4], 16) == pc for m in ecalls),
            "No QEMU ecall at the reported unlock instruction",
        )
    return {"counts": dict(sorted(counts.items())), "samples": sample}


def version(exe):
    return subprocess.check_output([exe, "--version"], env=k.env(), text=True).splitlines()[0]


def verify():
    LOGS.mkdir(parents=True, exist_ok=True)
    images = clients(IMAGES)
    kernel = IMAGES / IMAGE
    records = []
    transcript = []

    def case(
        name,
        marker,
        *,
        app="",
        harts=1,
        clock="count",
        modules=(),
        disk=None,
        fail_write=None,
        trace=False,
        failure=False,
        payload=None,
        input_file=None,
    ):
        target = images[app or name] if not failure else (kernel if app == "kernel" else None)
        if input_file is not None:
            target = input_file
        path = LOGS / (name + ".log") if trace else None
        output = k.boot(
            target,
            kernel=kernel,
            modules=[images[m] for m in modules],
            harts=harts,
            clock=clock,
            disk=disk,
            fail_write=fail_write,
            trace=path,
            success=not failure,
            payload=payload,
            timeout=60,
        )
        need(
            marker in output and "FAIL" not in output and "PANIC" not in output,
            f"{name} missing '{marker}'\n{output}",
        )
        if not failure:
            banner = output.splitlines()[0]
            need(
                f"ABI {ABI} | RV64 Sv39 | harts={harts} |" in banner
                and banner.endswith(f"release={VERSION}"),
                output,
            )
        data = {
            "name": name,
            "app": target.name if target else None,
            "harts": harts,
            "clock": clock,
            "modules": list(modules),
            "fail_write": fail_write,
            "expected_failure": failure,
            "input_bytes": len(payload) if payload is not None else None,
            "output": output.strip(),
        }
        if trace:
            data["hardware"] = audit(path, name, output)
        transcript.append(f"[{name}] harts={harts} clock={clock}\n{output.rstrip()}\n")
        records.append(data)
        print(f"{len(records):02d} {name}  {output.strip().splitlines()[-1]}", flush=True)
        return output

    hello = case("hello", "HELLO PASS")
    need(f"external rust | abi={ABI} " in hello, "INFO must report the actual kernel ABI")
    case("hello-c", "C ABI PASS")
    case("control-c", "CONTROL PASS")
    one = case("one", "ONE PASS", trace=True)
    values = [int(n) for n in re.findall(r"A.finish=(\d+)", one)]
    need(
        len(values) == 2 and values[0] > 100000 > values[1],
        "Expected the single override to meet the 10 ms example deadline",
    )
    case("search", "SEARCH PASS | min_overrides=3")
    case("chain", "CHAIN PASS")
    case("registers", "REGISTERS PASS")
    case("registers-4", "REGISTERS PASS", app="registers", harts=4, trace=True)
    case("budget", "BUDGET PASS", trace=True)
    for h in (2, 3, 4):
        case(f"budget-{h}", "BUDGET PASS", app="budget", harts=h, trace=True)
    case("pages", "PAGES PASS", trace=True)
    case("rollback", "ROLLBACK PASS")
    case("recover", "RECOVER PASS", trace=True)
    case("capacity", "CAPACITY PASS")
    case("dynamic", "DYNAMIC PASS")
    case("dynamic-4", "DYNAMIC PASS", app="dynamic", harts=4)
    case("bridge-c", "BRIDGE PASS", app="bridge", modules=("foreign-c",))
    case("bridge-rust", "BRIDGE PASS", app="bridge", modules=("foreign",))
    for pair in (("foreign-c", "foreign"), ("foreign", "foreign-c")):
        case("bridge-" + pair[0] + "-4", "reply=54", app="bridge", harts=4, modules=pair)
    case("race-offline", "RACE OFFLINE", app="race")
    case("race-4", "RACE PASS", app="race", harts=4, trace=True)
    case("cancel-4", "CANCEL PASS", app="cancel", harts=4, trace=True)
    for h in (2, 3, 4):
        case(f"storm-{h}", "STORM PASS", app="storm", harts=h)
    case("storm-wall", "STORM PASS", app="storm", harts=4, clock="wall")
    case("hunt", "HUNT PASS", trace=True)
    case("hunt-4", "HUNT PASS", app="hunt", harts=4, trace=True)
    case("checker", "CHECKER PASS", modules=("racer-c",), trace=True)
    case("checker-4", "CHECKER PASS", app="checker", modules=("racer-c",), harts=4, trace=True)
    case("shared", "SHARED PASS")
    case("shared-4", "SHARED PASS", app="shared", harts=4, trace=True)
    case("subpage", "SUBPAGE PASS", trace=True)
    case("subpage-4", "SUBPAGE PASS", app="subpage", harts=4, trace=True)
    case("history", "HISTORY PASS")
    case("history-4", "HISTORY PASS", app="history", harts=4)
    retry = case("retry", "COMMIT RETRY PASS", fail_write=1)
    need("kind=1 lba=1 status=1" in retry, "Missing injected VirtIO sector write failure")
    case("crash-offline", "DISK OFFLINE", app="crash")
    disk1 = LOGS / "crash-1.img"
    disk1.write_bytes(b"\x00" * 65536)
    case("crash", "CRASH PASS", app="crash", disk=disk1, trace=True)
    case("crash-reboot", "CRASH REBOOT VERIFY PASS", app="crash", disk=disk1)
    disk4 = LOGS / "crash-4.img"
    disk4.write_bytes(b"\x00" * 65536)
    case("crash-4", "CRASH PASS", app="crash", harts=4, disk=disk4)
    bench = case("snapbench", "SNAPBENCH PASS")
    need(bench.count("copied=0 directory=") == 2, "Unchanged shadow pages were copied")
    case("snapshots", "SNAPSHOTS PASS")
    case("overlay", "OVERLAY PASS", fail_write=1)
    case("overlay-4", "OVERLAY PASS", app="overlay", harts=4, fail_write=1)
    case("snapshots-4", "SNAPSHOTS PASS", app="snapshots", harts=4)
    fixture = bytes(range(256)) * 256
    case("causal", "CAUSAL PASS", payload=fixture[:71])
    case(
        "causal-4",
        "CAUSAL PASS",
        app="causal",
        harts=4,
        fail_write=1,
        payload=fixture[:149],
        trace=True,
    )
    branch_apps = {
        "branch": "BRANCH PASS",
        "branchlife": "BRANCH LIFE PASS",
        "branchsync": "BRANCH SYNC PASS",
        "branchdisk": "BRANCH DISK PASS",
        "branchcap": "BRANCH CAPACITY PASS",
        "budget-c": "BUDGET C PASS",
    }

    def branch_suite(apps, failures, file, title, matrix=None):
        start = len(records)
        for clock in ("count", "wall"):
            for h in range(1, 5):
                for app, marker in apps.items():
                    case(
                        f"{app}-{clock}-{h}",
                        marker,
                        app=app,
                        harts=h,
                        clock=clock,
                        fail_write=failures.get(app),
                        trace=app == "derive" and clock == "count" and h in (1, 4),
                    )
        runs = records[start:]
        summary = {
            "version": VERSION,
            "abi": ABI,
            "boots": len(runs),
            "sha256": {
                path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                for path in [kernel, *(images[a] for a in apps)]
            },
            "cases": runs,
        }
        rows = [
            f"# LongKernel {VERSION} · {title}",
            "",
            f"以下 {len(runs)} 次独立启动已计入基础实验。[完整串口记录和镜像摘要]({file}.json)",
            "",
            "计时模式 | 核数 | 独立 ELF | 客体输出",
            "---|---|---|---",
        ]
        for run in runs:
            result = run["output"].splitlines()[-1].replace("|", "·")
            rows.append(f"{run['clock']} | {run['harts']} | {run['app']} | {result}")
        if matrix:
            summary["matrix"] = matrix
            totals = matrix["summary"]
        if matrix and file in ("derivations", "histories"):
            rows += [
                "",
                "## 六任务目标提取和增量重执行",
                "",
                f"另用 {totals['boots']} 次启动遍历 {totals['graphs']} 张前向图，以任务 6 退出为目标。"
                f"共选中 {totals['selected']} 个任务实例，其中 {totals['redone']} 个重新执行，{totals['reused']} 个完全复用。",
                "",
                "宿主按拓扑顺序分别计算新旧输入、每个任务的操作数和祖先集合。独立 RV64 程序核对入选范围、重算任务、退出值，再从当前主线直接派发入选任务并比较逻辑指纹及页数。",
                "",
                (
                    "每张图先保留历史，销毁来源分支并确认其 ID 失效。构建成功后核对使用次数与实际派发，再释放历史并比较独立结果分支。"
                    if file == "histories"
                    else "单核和四核的 count 记录额外核对 QEMU 陷入日志。每次启动在同一条 YIELD 指令上应有 224 次用户态调用，分别来自三次来源执行、三次直接对照、一次重算，每次 32 条。"
                ),
                "",
                "计时模式 | 核数 | 图数 | 入选 | 重算 | 完全复用",
                "---|---|---|---|---|---",
            ]
            for trial in matrix["cases"]:
                rows.append(
                    f"{trial['clock']} | {trial['harts']} | {trial['graphs']} | {trial['selected']} | {trial['redone']} | {trial['reused']}"
                )
        elif matrix and file == "slices":
            rows += [
                "",
                "## 六个任务的前向依赖图",
                "",
                f"另用 {totals['boots']} 次启动遍历 {totals['graphs']} 张图。任务 1 读取的输入被主线改写，每张图有一个直接冲突。"
                f"共有 {totals['downstream']} 个下游任务被舍弃，{totals['kept']} 个独立任务被保留，{totals['empty']} 张图没有可合并的工作。",
                "",
                "宿主分别用新旧输入执行六个任务，比较各自结果。客体逐图核对保留集合、冲突来源、共享区读回和输出消息。",
                "",
                "计时模式 | 核数 | 图数 | 无独立工作 | 保留任务数 | 下游舍弃数",
                "---|---|---|---|---|---",
            ]
            for trial in matrix["cases"]:
                rows.append(
                    f"{trial['clock']} | {trial['harts']} | {trial['graphs']} | {trial['empty']} | {trial['kept']} | {trial['downstream']}"
                )
        elif matrix:
            rows += [
                "",
                "## 四个任务的读写图",
                "",
                f"另用 {totals['boots']} 次启动遍历 {totals['graphs']} 张图。每个任务写自己的字节，可读取其他任务的任意子集。"
                f"其中 {totals['complete']} 张能按序全部合并，{totals['graphs'] - totals['complete']} 张有环。"
                f"按最优兼容子集应用后，共核对 {totals['receipts']} 条消息。",
                "",
                "宿主枚举候选子集及执行顺序，逐次模拟读值。客体独立核对严格模式、允许排序的全选和最优子集，以及合并后的内存和消息。",
                "",
                "计时模式 | 核数 | 图数 | 可全部合并 | 消息数",
                "---|---|---|---|---",
            ]
            for trial in matrix["cases"]:
                rows.append(
                    f"{trial['clock']} | {trial['harts']} | {trial['graphs']} | {trial['complete']} | {trial['receipts']}"
                )
        (LOGS / f"{file}.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
        (LOGS / f"{file}.md").write_text("\n".join(rows) + "\n", encoding="utf-8")

    from native.tools import derive_test
    from native.tools.merge_test import MERGE_APPS, MERGE_DISK, verify_matrix
    from native.tools.slice_test import SLICE_APPS, SLICE_DISK
    from native.tools.slice_test import verify_matrix as verify_slices

    branch_suite(branch_apps, {"branchdisk": 1}, "branches", "执行分支")
    matrix = verify_matrix(kernel, images["mergematrix"])
    branch_suite(MERGE_APPS, MERGE_DISK, "merges", "执行分支的因果合并", matrix)
    slices = verify_slices(kernel, images["slicematrix"])
    branch_suite(SLICE_APPS, SLICE_DISK, "slices", "沿因果关系部分合并", slices)
    derivations = derive_test.verify_matrix(kernel, images["derivematrix"])
    branch_suite(
        derive_test.DERIVE_APPS,
        derive_test.DERIVE_DISK,
        "derivations",
        "按目标提取与增量重执行",
        derivations,
    )
    histories = derive_test.verify_matrix(kernel, images["archivematrix"])
    need(histories["summary"] == derivations["summary"], "History and live derivations differ")
    branch_suite(
        derive_test.ARCHIVE_APPS,
        derive_test.ARCHIVE_DISK,
        "histories",
        "执行历史对象",
        histories,
    )
    case("cause-c", "CAUSE C PASS")
    case("cause-c-4", "CAUSE C PASS", app="cause-c", harts=4, payload=fixture)
    case("cause-c-tail", "CAUSE C PASS", app="cause-c", payload=fixture[:33])
    for h in range(1, 5):
        case(f"rescue-{h}", "RESCUE PASS", app="rescue", harts=h)
        case(f"resume-{h}", "RESUME PASS", app="resume", harts=h, trace=h in (1, 4))
        case(f"switch-{h}", "SWITCH PASS", app="switch", harts=h)
        case(f"gates-c-{h}", "GATES C PASS", app="gates-c", harts=h)
        case(f"knot-{h}", "KNOT PASS", app="knot", harts=h)
        case(f"split-{h}", "SPLIT PASS", app="split", harts=h)
        case(f"join-c-{h}", "JOIN C PASS", app="join-c", harts=h)
        case(f"precedence-{h}", "PRECEDENCE PASS", app="precedence", harts=h)
        case(f"relay-{h}", "RELAY PASS", app="relay", harts=h)
    case("rescue-wall", "RESCUE PASS", app="rescue", harts=4, clock="wall")
    for h in (1, 4):
        case(f"refute-{h}", "REFUTE PASS", app="refute", harts=h)
        case(f"infer-c-{h}", "INFER C PASS", app="infer-c", harts=h)
        case(f"lessons-{h}", "LESSONS PASS", app="lessons", harts=h)
        case(f"guardcheck-{h}", "GUARD LIMITS PASS", app="guardcheck", harts=h)
        case(f"guarddisk-{h}", "GUARD DISK PASS", app="guarddisk", harts=h, fail_write=1)
        c_result = case(f"salvage-c-{h}", "SALVAGE C PASS", app="salvage-c", harts=h)
        need("ADAPT C PASS" in c_result, "Missing adaptive C check")
    # Give QEMU an actual malformed length, independent of host SDK validation.
    broken = LOGS / "invalid-input.lkb"
    k.bundle([images["cause-c"]], broken, payload=b"short")
    data = bytearray(broken.read_bytes())
    data[16:20] = (len(fixture) + 1).to_bytes(4, "little")
    broken.write_bytes(data)
    case("invalid-input", "LK ELF boot image lengths", failure=True, input_file=broken)
    case("no-client", "LK BOOT expected", failure=True)
    case("wrong-layout", "LK ELF LOAD outside SDK layout", app="kernel", failure=True)
    from native.tools.context_test import verify_context
    from native.tools.graph_test import verify_graph
    from native.tools.inference_test import verify_inference
    from native.tools.learning_test import verify_learning
    from native.tools.replay_test import verify_recordings

    replay = verify_recordings(kernel, images, LOGS)
    learning = verify_learning(kernel, images, LOGS, records)
    inference = verify_inference(kernel, images, LOGS)
    graph = verify_graph(kernel, images, LOGS)
    context = verify_context(kernel, images, LOGS)
    report = {
        "merge": matrix["summary"],
        "slice": slices["summary"],
        "derive": derivations["summary"],
        "history": histories["summary"],
        "context": context,
        "graph": graph,
        "inference": inference,
        "learning": learning,
        "replay": replay,
        "total_boots": len(records)
        + replay["boots"]
        + learning["boots"]
        + inference["boots"]
        + graph["boots"]
        + context["boots"]
        + matrix["summary"]["boots"]
        + slices["summary"]["boots"]
        + derivations["summary"]["boots"]
        + histories["summary"]["boots"],
        "kernel": kernel.name,
        "bytes": kernel.stat().st_size,
        "version": VERSION,
        "sdk_version": SDK_VERSION,
        "abi": ABI,
        "qemu": version(k.QEMU),
        "rust": version(k.RUST / "bin/rustc.exe"),
        "passed": len(records),
        "cases": records,
    }
    (LOGS / "report.json").write_text(
        json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (LOGS / "transcript.txt").write_text("\n".join(transcript), encoding="utf-8")
    print(
        f"PASS {len(records)} QEMU boots, {len(images)} external ELFs, kernel {report['bytes']} bytes"
    )
    print(
        f"PASS {report['total_boots']} total boots incl. replay, analysis, adaptive scheduling, causal inference, conditional graphs, branch merges, causal cuts and derivations"
    )
    return kernel, images, report
