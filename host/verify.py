"""Independent host checks on the UART transcript, never linked into the guest."""

from __future__ import annotations

import json
import random
import struct
import time
from collections import Counter
from datetime import datetime, timezone
from itertools import product
from pathlib import Path

from .board import BUILD, CORE, CORE_PROMPT, DESK, KERNEL, PULSE, RELEASE, Board, run_pulse
from .protocol import Run, fields, parse


def require(ok, detail):
    if not ok:
        raise AssertionError(detail)


def elf_info(path: Path, entry: int):
    data = path.read_bytes()
    magic, typ, arch, _version, pc, ph, _sh, flags, _, size, count = struct.unpack_from(
        "<16sHHIQQQIHHH", data
    )
    require(magic[:6] == b"\x7fELF\x02\x01" and (typ, arch, pc) == (2, 243, entry), path)
    regions = []
    for i in range(count):
        kind, attrs, start, va, pa, stored, memory = struct.unpack_from(
            "<IIQQQQQ", data, ph + i * size
        )
        if kind == 1:
            require(va == pa and start + stored <= len(data) and stored <= memory, path)
            regions.append(dict(address=hex(va), bytes=stored, memory=memory, flags=attrs))
        require(kind != 3, f"Unexpected ELF interpreter in {path}")
    require(any(int(x["address"], 16) == entry and x["flags"] & 1 for x in regions), regions)
    return dict(
        entry=hex(pc),
        flags=flags,
        segments=regions,
        load_bytes=sum(r["bytes"] for r in regions),
        elf_bytes=len(data),
    )


def events(r: Run, kind: str):
    return [e for e in r.events if e["kind"] == kind]


def common(r: Run):
    q, slots = r.result, r.slots
    require(q["complete"] + q["paused"] == 1 and not q["dropped"], q)
    require(q["ticks"] == len(slots) == len(r.ready), (q, slots))
    counts = Counter(slots)
    roots = [t["root"] for t in r.tasks.values()]
    require(len(set(roots)) == len(roots) and all(root % 4096 == 0 for root in roots), roots)
    for k, t in r.tasks.items():
        require(t["cpu"] == counts[k], (k, t, slots))
        if t["state"] == "done" and not (r.meta["case"] == "service" and k == "A"):
            require(t["value"] == 160 + ord(k) - 65, t)
        require(t["end"] <= len(slots), t)
    for ch, mask in zip(slots, r.ready):
        require((mask == 0) if ch == "-" else (mask & (1 << (ord(ch) - 65))), (ch, mask))
    if r.meta["case"] not in ("service", "pilot"):
        require(not events(r, "fault"), r.events)
    require([e["tick"] for e in r.events] == sorted(e["tick"] for e in r.events), r.events)
    require([e["us"] for e in r.events] == sorted(e["us"] for e in r.events), r.events)
    require(all(e["us"] <= q["us"] and e["tick"] <= q["ticks"] for e in r.events), q)
    require(q["us"] >= 1000 * (len(slots) - counts["-"]) - 1, (q, slots))
    require(sum(t["cpu"] for t in r.tasks.values()) + counts["-"] == len(slots), slots)


def lock_case(r, bg, hold, chain):
    tail = "D" * 3 if chain else ""
    expected_count = Counter(tail + "C" * hold + "A" * 2 + "B" * bg)
    require(Counter(r.slots) == expected_count, (expected_count, r.slots))
    require(r.meta["bg"] == bg and r.meta["lock"] == hold, r.meta)
    waits = [(e["task"], e["data"]) for e in events(r, "wait")]
    require(("A", 2) in waits, waits)
    policy = r.meta["policy"]
    if policy != "rr":
        boosted = policy != "fixed"
        first = "" if boosted else "B" * bg
        prefix = first + tail + "C" * hold
        require(r.slots == prefix + "AA" + ("B" * bg if boosted else ""), (r.meta, r.slots))
        require(r.result["wait"] == len(prefix) and r.result["a_end"] == len(prefix) + 2, r.result)
        if chain:
            require(("C", 3) in waits, waits)
        require(len(events(r, "donate")) == (1 + int(chain) if boosted else 0), r.events)
        require(r.result["wait"] == r.tasks["A"]["wait"], r.result)


def periodic_case(r, render, rounds, custom=None):
    # Independent oracle: add demand at release boundaries and remove the
    # units actually executed. No reuse of the guest's ready list.
    spec = custom or {"A": (2, 5), "B": (render, 8), "C": (2, 10)}
    done = Counter()
    deadlines = Counter()
    observed = []
    for t, k in enumerate(r.slots):
        active = []
        for who, (work, p) in spec.items():
            spawned = min(t // p + 1, 40 * rounds // p)
            if done[who] < spawned * work:
                active.append(who)
        if k == "D" and r.meta["policy"] == "stall":
            require(t + 1 == events(r, "timeout")[0]["tick"], r)
            continue
        require((k in active if active else k == "-"), (t, k, active))
        if not active:
            continue
        if r.meta["policy"] in ("guest", "crash", "stall"):
            failed = events(r, "fallback")
            if failed and t >= failed[0]["tick"]:
                require(k == min(active), ("fallback", t, k, active))
            else:

                def urgency(who):
                    goal, period = spec[who]
                    due = (deadlines[who] + 1) * period
                    need = goal - done[who] % goal
                    return (due - need, due, who)

                require(k == min(active, key=urgency), ("user policy", t, k, active))
        if r.meta["policy"] == "edf":
            require(
                k == min(active, key=lambda key: ((deadlines[key] + 1) * spec[key][1], key)),
                ("edf", t, k, active),
            )
        if r.meta["policy"] in ("fixed", "pi"):
            require(k == min(active), ("priority", t, k, active))
        done[k] += 1
        work, p = spec[k]
        if done[k] % work == 0:
            deadlines[k] += 1
            observed.append((t + 1, k, deadlines[k] * p))
    require(observed == [(e["tick"], e["task"], e["data"]) for e in events(r, "job")], observed)
    for k, (w, p) in spec.items():
        tr = r.tasks[k]
        slips = [max(0, t - due) for t, task, due in observed if task == k]
        require(tr["jobs"] == 40 * rounds // p and tr["budget"] == w and tr["period"] == p, tr)
        require(tr["late"] == sum(x > 0 for x in slips) and max(slips) == tr["worst"], tr)


def pilot_case(r, cut, work):
    periodic_case(r, work, 1)
    policy = r.meta["policy"]
    calls = r.result["calls"]
    bad = policy in ("crash", "stall")
    require(r.result["takeover"] == int(bad), r.result)
    require(calls == len(events(r, "choice")) + int(bad), r.result)
    require(len(events(r, "fault")) == int(policy == "crash"), r.events)
    require(len(events(r, "timeout")) == int(policy == "stall"), r.events)
    if bad:
        require(events(r, "fallback")[0]["tick"] >= cut, r.events)
        require(r.tasks["D"]["state"] == "retired", r.tasks)
        if policy == "stall":
            require(r.slots.count("D") == 1 and r.result["scheduler_us"] >= 1000, r.result)
        else:
            require(
                events(r, "fault")[0]["data"] == 15
                and events(r, "address")[0]["data"] == 0x401FD000,
                r.events,
            )
    if policy == "guest":
        require(calls == sum(t["cpu"] for t in r.tasks.values()) + 3, r.result)


def service_case(r, fault, seed):
    expected = [seed, seed + 1, seed + 2]
    require([e["data"] for e in events(r, "call")] == expected, r.events)
    require([e["data"] for e in events(r, "reply")] == [3 * x + 1 for x in expected], r.events)
    require(r.tasks["A"]["value"] == 9 * seed + 12 and r.result["replies"] == 3, r.tasks)
    require(
        r.result["restarts"] == int(bool(fault)) and len(events(r, "fault")) == int(bool(fault)),
        r.events,
    )
    require(r.slots == "C" * (3 + int(bool(fault))) + "BBBBB", r.slots)
    if fault:
        require(
            events(r, "fault")[0]["data"] == 15 and events(r, "address")[0]["data"] == 0x401FD000,
            r.events,
        )
        require(events(r, "restart")[0]["data"] != events(r, "old_root")[0]["data"], r.events)
        require(events(r, "retry")[0]["data"] == expected[fault - 1], r.events)
        expected.insert(fault, expected[fault - 1])
    require([e["data"] for e in events(r, "receive")] == expected, r.events)


def alternate_programs(*, clock="count", kernel=CORE, desk=DESK, pulse=PULSE):
    transcript = []
    with Board(clock, kernel=kernel, app=desk, prompt=CORE_PROMPT) as vm:
        require("LongCore" in vm.banner and "LongDesk" in vm.banner, vm.banner)
        transcript.append(vm.banner)
        for cmd, expected in [
            ("help", "U-mode shell"),
            ("compare", "Unknown command"),
            ("put 笔记 龙龙", "bytes=6"),
            ("save", "SAVED"),
            ("put 笔记 新的一页", "bytes=12"),
            ("crash", "RECOVER cause=15"),
            ("cat 笔记", "\n新的一页\n"),
            ("load", "RESTORED"),
            ("cat 笔记", "\n龙龙\n"),
            ("fib 20", "6765"),
            ("halt", "HALT"),
        ]:
            answer = vm.command(cmd)
            require(expected in answer, (cmd, answer))
            transcript.append("desk> " + answer)
        require(vm.proc.wait(timeout=3) == 0, "LongDesk exit")
    data = run_pulse(clock=clock, kernel=kernel, app=pulse)
    require("LongCore" in data and "LongDesk" not in data, data)
    require(data.splitlines()[1:] == [*(f"Pulse | tick {n}" for n in range(1, 6)), "HALT"], data)
    transcript.append("\n" + data)
    return "".join(transcript)


def verify(*, sweep=False, clock="count", directory=None):
    start = time.monotonic()
    name = "sweep" if sweep else "checks"
    folder = directory or BUILD / (name if clock == "count" else "wall-" + name)
    folder.mkdir(exist_ok=True, parents=True)
    totals = Counter()
    runs = 0
    commands = 0
    info = {
        "started_utc": datetime.now(timezone.utc).isoformat(),
        "clock": clock,
        "kernel": elf_info(KERNEL, 0x80000000),
        "core": elf_info(CORE, 0x80000000),
        "pulse": elf_info(RELEASE / "pulse", 0x40000000),
        "worker": elf_info(RELEASE / "worker", 0x40000000),
        "desk": elf_info(RELEASE / "desk", 0x40000000),
    }
    evidence = alternate_programs(clock=clock)
    (folder / "core.txt").write_text(evidence, encoding="utf-8")
    info["booted_on_same_core"] = ["desk", "pulse"]
    with Board(clock, app=None) as bare:
        require(
            "app_pages=0" in bare.banner and "no user image" in bare.command("u help"), bare.banner
        )
        require(parse(bare.command("duel 3"))[0].slots == "ABABAB", "no-initrd boot")
    info["also_booted_without_initrd"] = True
    with Board(clock) as vm, (folder / "uart.txt").open("w", encoding="utf-8") as log:
        log.write(vm.banner)
        require("BOOT arch=rv64imac mmu=sv39" in vm.banner, vm.banner)

        def send(cmd):
            nonlocal commands
            commands += 1
            output = vm.command(cmd)
            log.write("lk> " + output)
            if commands % 25 == 0:
                log.flush()
            if commands % 100 == 0:
                print(
                    f"{commands} commands | {runs} runs | {time.monotonic() - start:.1f}s",
                    flush=True,
                )
            return output

        def experiment(cmd, count=1):
            nonlocal runs
            rows = parse(send(cmd))
            require(len(rows) == count, (cmd, len(rows)))
            for r in rows:
                common(r)
                if not r.result["paused"]:
                    totals[r.meta["case"]] += 1
                    runs += 1
            return rows if count != 1 else rows[0]

        base = fields(send("mem").splitlines()[-1])["used"]
        require("timebase=10000000" in vm.banner and "app_pages=0" not in vm.banner, vm.banner)
        require("U-mode shell" in send("u help"), "application image")
        require("No saved" in send("u load"), "new session")
        require("RESTORED" in send("u crash"), "recover before first put")
        require("12200160415121876738" in send("u fib 93"), "user arithmetic")
        require("bytes=12" in send("u put memo 你好龙龙"), "unicode")
        stamp = send("u save").split("command=")[-1].strip()
        send("u put memo new text")
        require("cause=15" in send("u crash"), "service fault")
        require(send("u cat memo").splitlines()[-1] == "new text", "post-fault state")
        require("RESTORED command=" + stamp in send("u load"), "control transfer")
        require(send("u cat memo").splitlines()[-1] == "你好龙龙", "data rollback")
        for i in range(7):
            require("WROTE" in send(f"u put item{i} message-{i}"), "allocate")
        require("(8/8)" in send("u ls") and "No free" in send("u put nine value"), "slots")
        send("u rm item3")
        require("WROTE" in send("u put reuse value"), "slot recycle")
        for i in range(60 if sweep else 2):
            send("u put memo version " + str(i))
            require("cause=15" in send("u crash"), "repeated fault")
            require(send("u cat memo").splitlines()[-1] == "version " + str(i), "committed data")
            require("RESTORED" in send("u load"), "reload")
            require(send("u cat memo").splitlines()[-1] == "你好龙龙", "saved file")
        info["desk_faults"] = 62 if sweep else 4
        send("ureset")
        require(fields(send("mem").splitlines()[-1])["used"] == base, "desk leak")
        require("no checkpoint" in send("replay pi") and "no mark" in send("back"), "empty state")
        for n in [1, 2, 8, 31, 128]:
            r = experiment(f"duel {n}")
            require(r.slots == "AB" * n and all(t["cpu"] == n for t in r.tasks.values()), r.slots)

        checks = (
            list(product((0, 1, 2, 3, 6, 10, 19, 31, 96), (1, 2, 4, 10, 31, 96), (False, True)))
            if sweep
            else [
                (10, 2, False),
                (0, 1, False),
                (6, 2, False),
                (24, 5, False),
                (10, 2, True),
                (0, 4, True),
                (12, 10, True),
                (96, 96, True),
            ]
        )
        for bg, hold, chain in checks:
            cmd = "chain" if chain else "compare"
            rows = experiment(f"{cmd} {bg} {hold} 10", 4)
            require([r.meta["policy"] for r in rows] == ["fixed", "pi", "rr", "edf"], cmd)
            for r in rows:
                lock_case(r, bg, hold, chain)
            for r in rows[1:]:
                require(r.events[0]["kind"] == "restore", r.events)
            if bg == 10 and hold == 2 and not chain:
                info["default_lock"] = {r.meta["policy"]: r.result for r in rows}

        for b in range(1, 9):
            for rounds in (1, 2, 3, 4) if sweep else (1,):
                rows = experiment(f"mix {b} {rounds}", 4)
                for r in rows:
                    periodic_case(r, b, rounds)
                if b == 3 and rounds == 1:
                    info["periodic_late"] = {
                        r.meta["policy"]: sum(t["late"] for t in r.tasks.values()) for r in rows
                    }
                    require(
                        info["periodic_late"]["fixed"] == 2 and info["periodic_late"]["edf"] == 0,
                        info["periodic_late"],
                    )
        custom = [
            (1, 40, 1, 40, 1, 40),
            (1, 4, 1, 4, 1, 4),
            (10, 4, 10, 4, 10, 4),
            (2, 5, 3, 8, 2, 10),
            (2, 7, 3, 11, 5, 17),
            (10, 5, 1, 8, 1, 12),
        ]
        if sweep:
            rng = random.Random(777)
            for _ in range(100):
                custom.append(
                    tuple(
                        value
                        for _ in range(3)
                        for value in (rng.randint(1, 10), rng.randint(4, 40))
                    )
                )
        exact = 0
        for spec in custom:
            rows = experiment("jobs " + " ".join(map(str, spec)), 4)
            by_task = dict(zip("ABC", zip(spec[::2], spec[1::2])))
            for r in rows:
                periodic_case(r, None, 1, custom=by_task)
            fits = all(sum((t // p) * q for q, p in by_task.values()) <= t for t in range(1, 41))
            feasible = all(t["late"] == 0 for t in rows[-1].tasks.values())
            require(feasible == fits, (spec, rows[-1].slots))
            exact += int(feasible)
        info["custom_jobs"] = {
            "sets": len(custom),
            "feasible": exact,
            "failed_deadline": len(custom) - exact,
        }
        pilots = (
            product((0, 1, 3, 6, 15, 24, 32), range(1, 9)) if sweep else [(0, 1), (6, 3), (32, 6)]
        )
        for cut, budget in pilots:
            rows = experiment(f"pilot {cut} {budget}", 4)
            require(
                [r.meta["policy"] for r in rows] == ["fixed", "guest", "crash", "stall"], "pilot"
            )
            for r in rows:
                pilot_case(r, cut, budget)
            if (cut, budget) == (6, 3):
                info["pilot"] = {r.meta["policy"]: r.result for r in rows}
        for i, seed in product(range(4), (0, 7, 99999) if not sweep else range(20)):
            r = experiment(f"service {i} {seed}")
            service_case(r, i, seed)

        for n in (1, 3, 6, 9):
            r = experiment("watch 10 2 10")
            require(r.result["paused"] and not r.slots, r)
            mid = experiment(f"step {n}")
            require(mid.slots == "B" * n and mid.tasks["A"]["owner"] == "C", mid)
            frozen = experiment("mark")
            before = send("regs B")
            require("x31=" in before, before)
            first = experiment("go")
            lock_case(first, 10, 2, False)
            experiment("service 2 100")
            send("u put note kept")
            send("u save")
            send("u crash")
            after = experiment("back")
            require(after.slots == frozen.slots and after.events == frozen.events, after)
            require(after.result["us"] == frozen.result["us"], after)
            restored = send("regs B")
            # satp points to the new root. User PC and all integer registers must agree.
            require(
                before.partition(" satp=")[0] == restored.partition(" satp=")[0]
                and before.splitlines()[2:] == restored.splitlines()[2:],
                (before, restored),
            )
            branch = experiment("go pi")
            require(
                branch.slots == "B" * n + "CCAA" + "B" * (10 - n)
                and branch.result["a_end"] == n + 4,
                branch,
            )
            experiment("back")
            second = experiment("go")
            require(second.slots == first.slots and second.ready == first.ready, second)
            require(parse(send("trace"))[0] == second, "trace did not preserve last run")
            replayed = experiment("replay pi")
            require(replayed.slots == "CCAA" + "B" * 10, replayed)
            require(send("u cat note").splitlines()[-1] == "kept", "cross-workspace isolation")
            require(fields(send("clear").splitlines()[-1])["used"] == base, "frame leak")
        if sweep:
            # Same guest, reallocate and reclaim pages under different execution histories.
            for j in range(128):
                r = experiment(f"run pi {j % 13} {1 + j % 7} 10")
                lock_case(r, j % 13, 1 + j % 7, False)
                service_case(experiment(f"service {j % 4} {j}"), j % 4, j)
                require(fields(send("clear").splitlines()[-1])["used"] == base, "recycling")
        info["memory"] = fields(send("mem").splitlines()[-1])
        require(info["memory"]["used"] == base, info["memory"])
        send("halt")
        require(vm.proc.wait(timeout=3) == 0, "QEMU failed to power off")
    info.update(
        {
            "passed": True,
            "runs": runs,
            "commands": commands,
            "scenarios": dict(totals),
            "duration_s": round(time.monotonic() - start, 2),
        }
    )
    (folder / "result.json").write_text(json.dumps(info, indent=2), encoding="utf-8")
    print(f"PASS {runs} completed runs, {commands} commands, {totals}, {folder}")
    return info
