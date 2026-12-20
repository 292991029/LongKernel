"""Run a recorded dispatch sequence under GUARD or the opt-in ADAPT protocol."""

from __future__ import annotations

import json
from dataclasses import replace

import kernel as k
from native.tools import hints
from native.tools.replay import check, fields, fingerprint, open_archive, reproduce, wire

TRIGGERS = {"race": 9, "cycle": 11, "fault": 6}
STOPS = {
    2: "STEPS",
    3: "BUDGET",
    4: "FINISHED",
    5: "BLOCKED",
    6: "FAULT",
    9: "RACE",
    10: "MISMATCH",
    11: "DEADLOCK",
    12: "UNAVAILABLE",
}


def parse(output):
    summary, attempts, tasks = {}, [], []
    for line in output.splitlines():
        if not line.startswith(("LKDECISION ", "LKTRY ", "LKPATH ", "LKFINAL ")):
            continue
        tag, *parts = line.split()
        row = fields(parts)
        if tag == "LKDECISION":
            summary = row
        elif tag == "LKTRY":
            check(row["index"] == len(attempts) + 1, "Trial number differs")
            attempts.append({**row, "reason": STOPS[row["stop"]], "trace": []})
        elif tag == "LKPATH":
            attempts[-1]["trace"].append(row)
        else:
            tasks.append(row)
    check(
        "GUARD DRIVER PASS" in output
        and summary
        and len(attempts) == summary["attempts"]
        and all(len(p["trace"]) == p["steps"] for p in attempts)
        and sum(p["steps"] for p in attempts) == summary["steps"],
        "Incomplete GUARD result",
    )
    return summary, attempts, tasks


def verify_trigger(case, primary):
    """Never call a different failure (or an already clean run) a recovery."""
    goal = case["witness"]
    name = case["name"]
    expected = case["expected"]["steps"]
    check(primary["stop"] == TRIGGERS[goal["kind"]], f"{name}: different stop on installed kernel")
    # GUARD can stop on a race during a time slice before ADVANCE's final call.
    path = [r for r in primary["trace"] if r["event"] != 1 or r["conflict"]]
    check(len(path) == len(expected), f"{name}: failure happened at a different action")
    for row, step in zip(path, expected, strict=True):
        where = f"{name}: different trigger path at step {step['step']}"
        check((row["image"], row["task"]) == (step["image"], step["task"]), where)
        if step["conflict"]:
            check(
                row["conflict"] == step["ip"]
                and all(row[k] == step[k] for k in ("addr", "page", "write", "peers")),
                where,
            )
            if row["event"] == 1:
                continue
        else:
            check(not row["conflict"], where)
        check(all(row[k] == step[k] for k in ("event", "object", "peer")), where)
        check(row["ip"] == step.get("tail_ip", step["ip"]), where)
        if row["event"] == 11:
            check(row["fault"] == step["fault"], where)
    if goal["kind"] == "cycle":
        # Check who is waiting for whom, even if a third task is still ready.
        last = {row["task"]: row for row in path}
        for tid, peer, resource, image, pc in goal["members"]:
            step = last[tid]
            check((step["image"], step["ip"]) == (image, pc), f"{name}: different cycle site")
            if resource < 128:
                check(
                    (step["event"], step["object"], step["peer"]) == (5, resource - 1, peer),
                    f"{name}: different waiting lock",
                )
            else:
                check(step["event"] == 7 and step["peer"] == peer, f"{name}: different RPC peer")


def rescue_case(machine, case, kernel, driver, *, profile=None):
    name = case["name"]
    actions = case["actions"]
    check(
        case["witness"]["kind"] in TRIGGERS
        and len(actions) <= 14
        and all("advance" in a or "pick" in a for a in actions)
        and all(s["event"] != 1 for s in case["expected"]["steps"]),
        f"{name}: automatic scheduling needs a race, cycle or fault in at most 14 complete dispatch events",
    )
    previous = machine.boots
    payload = wire(case["tasks"], [actions])
    if profile is None:
        reproduce(machine, case)
    else:
        # An adaptive boot must not first run the known-bad order, even
        # on another VM. The entry digest and the real first trial are audited.
        payload += hints.trailer(profile)
    vm = replace(machine, kernel=kernel, driver=driver, boots=0, version=None)
    output = vm.boot(driver, payload=payload)
    summary, paths, tasks = parse(output)
    check(
        summary["digest"] == case["expected"]["initial"]["digest"], f"{name}: initial state differs"
    )
    winner = summary["winner"]
    check(
        summary["status"] == (1 if winner == 1 else 2 if winner else 3)
        and len(tasks) == len(case["tasks"]),
        f"{name}: inconsistent decision",
    )
    extra = {}
    if profile is None:
        verify_trigger(case, paths[0])
    else:
        advice, entries = hints.decision(output, summary, paths)
        if not advice["hits"]:
            verify_trigger(case, paths[advice["rejected"]])
        extra["hint"] = advice
        profile["entries"] = entries
    return {
        **extra,
        "name": name,
        "kernel": vm.version[1],
        "recorded_kernel_sha256": fingerprint(machine.kernel.read_bytes()),
        "tested_kernel_sha256": fingerprint(kernel.read_bytes()),
        "driver_sha256": fingerprint(driver.read_bytes()),
        "abi": vm.version[0],
        "harts": vm.harts,
        "witness": case["witness"],
        "decision": "PREDICTED" if winner == 1 else "RECOVERED" if winner else "EXHAUSTED",
        "summary": summary,
        "paths": paths,
        "tasks": tasks,
        "boots": machine.boots - previous + vm.boots,
    }


def rescue(opt):
    adaptive = opt.action == "adapt"
    label = opt.action.upper()
    check(
        opt.app
        and not any(
            (
                opt.module,
                opt.disk,
                opt.input,
                opt.plan,
                opt.clock,
                opt.fail_write is not None,
                opt.trace,
            )
        ),
        f"Use {opt.action} session.lkr [--harts N] [--case NAME] [--kernel path] [-o result.json]",
    )
    dest = opt.out or opt.app.with_suffix(f".{opt.action}.json")
    check(
        dest.suffix.lower() == ".json" and dest.resolve() != opt.app.resolve(),
        "Write results to a .json file",
    )
    check(not (opt.no_build and (opt.kernel or opt.prebuilt)), "Choose one kernel source")
    bundled = k.DIST / "LongKernel-rv64.elf"
    kernel = opt.kernel or (k.KERNEL if opt.no_build else bundled)
    driver = k.DIST / "probes/guarded.elf"
    check(dest.resolve() != kernel.resolve(), "Cannot overwrite a test kernel")
    with open_archive(opt.app, harts=opt.harts, timeout=opt.timeout) as (info, machine):
        cases = [c for c in info["cases"] if not opt.case or c["name"] == opt.case]
        check(cases, f"No such case: {opt.case}")
        if not opt.prebuilt:
            if not (opt.kernel or opt.no_build) and (not bundled.is_file() or not driver.is_file()):
                k.cargo()
                kernel = k.KERNEL
            if not driver.is_file() or opt.no_build:
                driver = k.build_client(
                    k.PROBES / "guarded.rs", machine.kernel.parent / "guarded.elf"
                )
        profile = None
        if adaptive:
            path = opt.hints or k.BUILD / "schedule-hints.json"
            check(
                path.suffix.lower() == ".json"
                and path.resolve() not in {f.resolve() for f in (dest, kernel, driver, opt.app)},
                "Choose a separate .json file for --hints",
            )
            profile = hints.profile(path, kernel)
        result = {
            "format": "LongKernel/adapt/1" if adaptive else "LongKernel/rescue/1",
            "recorded_release": info["release"],
            "clock": info["clock"],
            "cases": [],
        }
        for case in cases:
            data = rescue_case(machine, case, kernel, driver, profile=profile)
            data["archive"] = opt.app.name
            result["cases"].append(data)
            s = data["summary"]
            field = "first" if adaptive else "trigger"
            print(
                f"{label} {case['name']} {data['decision']} {field}={STOPS[s['trigger']]} "
                f"winner={s['winner']} tried={s['attempts']} steps={s['steps']}"
            )
    dest.parent.mkdir(exist_ok=True, parents=True)
    dest.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if profile is not None:
        hints.write_profile(path, profile)
        print(f"HINTS entries={len(profile['entries'])} file={path}")
    print(f"{label} PASS | cases={len(cases)} file={dest}")
    return result
