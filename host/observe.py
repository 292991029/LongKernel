"""Observe the guest from QEMU's TCG logs independently of LongKernel's prints."""

import json
import re
import subprocess
from collections import Counter

from .board import BUILD, QEMU, Board, guest_path
from .protocol import parse
from .verify import require

TRAP = re.compile(
    r"async:(\d+), cause:([0-9a-f]+), epc:(0x[0-9a-f]+), "
    r"tval:(0x[0-9a-f]+), desc=(\w+)"
)


def inspect_machine(clock="count"):
    out = BUILD / "observed"
    out.mkdir(parents=True, exist_ok=True)
    path = out / "qemu.log"
    board = Board(clock)
    board.args.extend(["-d", "in_asm,int", "-D", guest_path(path)])
    with board as vm:
        transcript = [vm.banner]

        def ask(command):
            response = vm.command(command)
            transcript.append("lk> " + response)
            return response

        duel = parse(ask("duel 3"))[0]
        require(duel.slots == "ABABAB", duel.slots)
        require("WROTE" in ask("u put note retained"), "file write")
        require("RECOVER cause=15" in ask("u crash"), "file service trap")
        require(ask("u cat note").endswith("\nretained\n"), "retained text")
        service = parse(ask("service 2 7"))[0]
        require(service.tasks["A"]["value"] == 75, service.result)
        pilot = parse(ask("pilot 6 3"))
        require([r.result["takeover"] for r in pilot] == [0, 0, 1, 1], "takeover")
        require(pilot[-1].slots[6] == "D", "timeout")
        ask("halt")
        require(vm.proc.wait(timeout=3) == 0, "halt")

    (out / "uart.txt").write_text("".join(transcript), encoding="utf-8")
    raw = path.read_text(encoding="utf-8", errors="replace")
    boot = {}
    for insn in ("mret", "sfence.vma", "sret"):
        found = re.search(r"^0x8[0-9a-f]+:\s+[0-9a-f]+\s+" + re.escape(insn) + r"\b", raw, re.M)
        require(found, insn)
        boot[insn] = found[0]
    trips = []
    for line in raw.splitlines():
        m = TRAP.search(line)
        if not m:
            continue
        irq, cause, pc, addr, label = m.groups()
        require(0x40000000 <= int(pc, 16) < 0x401FB000, line)
        code = (int(irq), int(cause, 16))
        expected = {(1, 5): "s_timer", (0, 8): "user_ecall", (0, 15): "store_page_fault"}
        require(expected.get(code) == label, line)
        if label == "store_page_fault":
            require(int(addr, 16) == 0x401FD000, line)
        trips.append((label, line))
    counts = Counter(name for name, _ in trips)
    faults = [line for name, line in trips if name == "store_page_fault"]
    require(len(faults) == 3 and len(set(faults)) == 3, faults)
    charged = sum(len(r.slots) - r.slots.count("-") for r in [duel, service, *pilot])
    # EXIT in the duel and CHOOSE from every successful user-mode decision.
    choices = sum(sum(e["kind"] == "choice" for e in r.events) for r in pilot)
    require(counts["s_timer"] >= charged and counts["user_ecall"] >= 2 + choices, (counts, charged))
    require([n for n, _ in trips[:6]] == ["s_timer"] * 6, "duel did not start with six IRQs")
    info = dict(
        emulator=subprocess.check_output([QEMU, "--version"], text=True).splitlines()[0],
        clock=clock,
        translated=boot,
        traps=dict(counts),
        scheduler_choices=choices,
        charged_slots=charged,
        first_traps=[line for _, line in trips[:8]],
        fault_sites=faults,
        file_content_after_recovery="retained",
    )
    (out / "result.json").write_text(json.dumps(info, indent=2), encoding="utf-8")
    print("Observed", dict(counts), "charged", charged)
    print(*faults, sep="\n")
    print(out)
