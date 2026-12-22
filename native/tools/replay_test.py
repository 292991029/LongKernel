"""End-to-end CPU reboots of the actual counterexamples, including negative controls."""

from __future__ import annotations

import argparse
import copy
import json
import tempfile
import zipfile
from pathlib import Path

import kernel as k
from native.tools.causal import analyze_case, render
from native.tools.replay import (
    Machine,
    check,
    compare,
    open_archive,
    record,
    reproduce,
    result_document,
)
from native.tools.rescue import rescue_case, verify_trigger

SCENARIOS = (
    "counterexample",
    "interleave",
    "crash",
    "io-error",
    "observer",
    "initialization",
    "priorities",
)
ARTIFACTS = [name + suffix for name in SCENARIOS for suffix in (".lkr", ".md", ".json")] + [
    "recovery.json",
    "graph.json",
    "graph.md",
    "branches.json",
    "branches.md",
    "merges.json",
    "merges.md",
    "slices.json",
    "slices.md",
    "derivations.json",
    "derivations.md",
    "histories.json",
    "histories.md",
    "context.json",
    "context.md",
    "inference.json",
    "inference.md",
    "learning.json",
    "learning.md",
    "recovery.md",
]


def rejects(fn, marker):
    try:
        fn()
    except ValueError as exc:
        check(marker in str(exc), str(exc))
        return
    raise RuntimeError("Missing expected rejection: " + marker)


def verify_recovery(kernel, images, logs):
    """Cross two independent boots per input. Reject any change of trigger site."""
    results = []
    lines = [
        "# 反例自动恢复实测",
        "",
        "每行各启动两次 QEMU。先用存档的内核重现反例，再用当前内核和同一组任务调用一次 GUARD。"
        "首条路径必须重现原故障。表里的结果由内核返回，主机只核对和记录。",
        "",
        "按尝试编号列出每条路径的停止原因。采纳列为尝试编号和执行它的 hart。所有实验都停在 COMMIT 前。",
        "",
        "| 反例 | 核数 | 各次尝试 | 采纳 | 任务组结果 |",
        "|---|---:|---|---|---|",
    ]
    for harts in (1, 4):
        for name in ("counterexample", "initialization", "observer", "interleave"):
            with open_archive(logs / (name + ".lkr"), harts=harts, timeout=60) as (info, vm):
                for case in info["cases"]:
                    data = rescue_case(vm, case, kernel, images["guarded"])
                    data["archive"] = name + ".lkr"
                    paths, tasks = data["paths"], data["tasks"]
                    winner = data["summary"]["winner"]
                    if case["name"] == "cycle":
                        check(
                            winner == 2
                            and paths[0]["ready"] == 4
                            and paths[winner - 1]["hart"] == int(harts > 1)
                            and all(t["state"] == 7 and t["value"] == 0 for t in tasks),
                            "Expected recovery despite independent runnable task",
                        )
                        chosen = f"{winner} (hart {paths[winner - 1]['hart']})"
                        effect = "三个任务均退出，返回 0"
                    elif name == "initialization":
                        check(
                            winner == 2
                            and paths[1]["hart"] == int(harts > 1)
                            and all(t["state"] == 7 and t["value"] == 1 for t in tasks)
                            and [t["outbox"] for t in tasks] == [0, 1]
                            and not any(
                                s["conflict"] or s["event"] == 11 for s in paths[1]["trace"]
                            ),
                            "Expected a fully initialised consumer and no losing output",
                        )
                        chosen = f"{winner} (hart {paths[winner - 1]['hart']})"
                        effect = "均返回 1，消费者有一条待发消息"
                    else:
                        check(
                            winner == 0
                            and data["summary"]["head"] == 0
                            and all(t["state"] == 1 and t["outbox"] == 0 for t in tasks),
                            "Expected full rollback",
                        )
                        allowed = {6, 9} if name == "observer" else {9}
                        check(
                            all(p["stop"] in allowed for p in paths), "Unexpected alternate outcome"
                        )
                        chosen = "无"
                        effect = "恢复起点，任务就绪"
                    reasons = " → ".join(p["reason"] for p in paths)
                    lines.append(f"| {case['name']} | {harts} | {reasons} | {chosen} | {effect} |")
                    results.append(data)
                    if name == "counterexample" and harts == 1:
                        different = copy.deepcopy(paths[0])
                        different["trace"][-1]["image"] += 1
                        rejects(lambda: verify_trigger(case, different), "different trigger path")
    lines.extend(
        [
            "",
            "## 死锁发生前后",
            "",
            "任务 1 和 2 在等对方持有的锁，任务 3 仍就绪。四核运行时，以下数字是每次派发的任务号，省略定时器抢占。",
            "",
        ]
    )
    cycle = next(d for d in results if d["name"] == "cycle" and d["harts"] == 4)
    for i in (1, cycle["summary"]["winner"]):
        attempt = cycle["paths"][i - 1]
        sequence = " → ".join(str(s["task"]) for s in attempt["trace"] if s["event"] != 1)
        lines.append(f"- 第 {i} 条（{attempt['reason']}） {sequence}")
    lines.extend(
        [
            "",
            "## 先初始化，再读值",
            "",
            "[两个独立的工作程序](initialization.md) 分别负责初始化和读取。missing-init 中，消费者拿到锁后发现值为 0，触发非法指令。early-read 中，消费者释放锁后才读值，随后的写入与这次读取发生竞态。两例都由内核自动改为先写入 1。原分支中的消息随回滚丢弃，获选分支只留一条待发布消息。",
            "",
            "未找到合格分支只表示本次有界搜索耗尽。更多细节见 [逐步结果](recovery.json)，包括计划、执行核、派发记录、故障指令和最终任务状态。",
            "",
        ]
    )
    doc = {
        "format": "LongKernel/rescue/1",
        "recorded_release": info["release"],
        "clock": info["clock"],
        "cases": results,
    }
    (logs / "recovery.json").write_text(
        json.dumps(doc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (logs / "recovery.md").write_text("\n".join(lines), encoding="utf-8")
    print(f"PASS recovery | {len(results)} paired runs", flush=True)
    return results


def verify_recordings(kernel, images, logs):
    stats = {"boots": 0, "cases": {}, "harts": {}}
    for name in SCENARIOS:
        archive = logs / (name + ".lkr")
        modules = (
            [images["storage"]]
            if name in ("crash", "io-error")
            else [kernel.parent / "racer.debug.elf"]
        )
        if name == "observer":
            modules.append(kernel.parent / "observer.debug.elf")
        if name in ("initialization", "priorities"):
            modules.append(kernel.parent / "consumer.debug.elf")
        machine = Machine(
            kernel,
            images["replay"],
            modules,
            harts=4 if name == "counterexample" else 1,
            timeout=60,
        )
        if name == "counterexample":
            info = record(archive, machine, discovery=images["checker"], labels=["racer.c"])
            check(len(info["cases"]) == 2, "Incomplete discovery")
            hit = info["cases"][0]["witness"]
            loc = info["locations"][f"{hit['image']}/{hit['ip']:#x}"]
            check(
                loc["file"] == "racer.c" and "sh[0] + 10" in loc["source"], "Wrong conflict source"
            )
        else:
            plan = json.loads((k.PROBES / "plans" / (name + ".json")).read_text(encoding="utf-8"))
            if name == "crash":
                machine.sectors = bytes(8192)
            if name == "io-error":
                machine.fail_write = 1
            info = record(archive, machine, plan=plan)
        stats["boots"] += machine.boots
        with open_archive(archive, harts=1 if name == "counterexample" else 4, timeout=60) as (
            metadata,
            vm,
        ):
            reports = [analyze_case(vm, c) for c in metadata["cases"]]
            stats["boots"] += vm.boots
            (logs / (name + ".md")).write_text(render(metadata, reports), encoding="utf-8")
            (logs / (name + ".json")).write_text(
                json.dumps(
                    result_document("analyze", metadata, vm, reports), indent=2, ensure_ascii=False
                )
                + "\n",
                encoding="utf-8",
            )
            for row in reports:
                stats["cases"][row["name"]] = {
                    "witness": row["witness"],
                    "steps": len(row["run"]["steps"]),
                    "tests": len(row["trials"]),
                    "orders": row["orders"],
                }
        if name == "counterexample":
            race, cycle = reports
            check(
                len(race["run"]["steps"]) == 4 and race["orders"] == {"other": 3, "same": 3},
                "Unexpected race permutations",
            )
            directions = {
                (t["hit"]["task"], t["hit"]["write"], t["hit"]["peers"])
                for t in race["trials"]
                if t["test"] == "order" and t["hit"]
            }
            check(
                directions == {(1, 0, 2), (2, 0, 1)},
                "Expected each task to observe the other's store",
            )
            check(
                race["order_conditions"] == [{"before": [1, 2], "after": [2, 2]}]
                and not cycle["order_conditions"],
                "Wrong dispatch-order comparison",
            )
            check(
                len(cycle["run"]["steps"]) == 6
                and cycle["orders"] == {"same": 18, "unavailable": 2},
                "Unexpected wait cycle permutations",
            )
            check(
                all(t["result"] == "absent" for t in race["trials"] if t["test"] == "drop"),
                "A shorter race survived",
            )
            check([s["affected"] for s in race["run"]["rows"]] == [3, 3, 4], "Wrong causal mask")
            stats["harts"][1] = [sum(row["run"]["timer_cuts"]) for row in reports]
            for h in (2, 3, 4):
                with open_archive(archive, harts=h) as (meta, vm):
                    stats["harts"][h] = [
                        sum(reproduce(vm, c)[0]["timer_cuts"]) for c in meta["cases"]
                    ]
                    stats["boots"] += vm.boots
            # Change a real action. Confirm we detect the first divergence
            # even when an alternate schedule hits the same target later.
            with open_archive(archive, harts=1) as (meta, vm):
                altered = copy.deepcopy(meta["cases"][0])
                old = altered["actions"]
                altered["actions"] = [
                    {"advance": n}
                    for n in ([1, 1, 2, 2] if old[0]["advance"] == 2 else [2, 1, 1, 2])
                ]
                rejects(lambda: reproduce(vm, altered), "step 1.")
                stats["boots"] += vm.boots
            expected = meta["cases"][0]["expected"]
            wrong = copy.deepcopy(expected)
            wrong["steps"][3]["peers"] ^= 2
            rejects(lambda: compare("changed", expected, wrong), "step 4.peers")
            with tempfile.TemporaryDirectory(dir=logs) as tmp:
                drift = Path(tmp) / "changed.lkr"
                with zipfile.ZipFile(archive) as src, zipfile.ZipFile(drift, "w") as dst:
                    for item in src.namelist():
                        blob = src.read(item)
                        dst.writestr(item, blob + b"x" if item == "image-1.elf" else blob)

                def load():
                    with open_archive(drift):
                        pass

                rejects(load, "differs from recording")
        elif name == "interleave":
            noise = reports[0]
            check(
                noise["orders"] == {"same": 15, "other": 15}
                and noise["trials"][0]["result"] == "same",
                "Unexpected effect of the independent actor",
            )
        elif name == "priorities":
            a, b = reports
            check(
                a["witness"] == b["witness"]
                and a["witness"]["kind"] == "fault"
                and a["run"]["initial"]["digest"] != b["run"]["initial"]["digest"],
                "Expected distinct priorities at the same fault site",
            )
        elif name == "initialization":
            fault, read = reports
            check(
                fault["witness"]["kind"] == "fault"
                and fault["witness"]["image"] == 2
                and read["witness"]["kind"] == "race"
                and read["witness"]["write"] == 1
                and read["witness"]["peers"] == 2
                and read["orders"]["absent"] > 0,
                "Missing the alternative initialisation order",
            )
        elif name == "observer":
            pair = reports[0]
            hit = pair["witness"]
            last = pair["run"]["steps"][-1]
            loc = info["locations"][f"2/{hit['ip']:#x}"]
            check(
                hit["kind"] == "fault"
                and last["conflict"]
                and last["event"] == 11
                and last["ip"] != hit["ip"] == last["tail_ip"]
                and loc["file"] == "observer.rs"
                and pair["orders"] == {"same": 1, "other": 2},
                "A race must not hide the subsequent trap or its ELF",
            )
        elif name == "crash":
            broken, ordered = reports
            for r, origins in ((broken, [None, 2]), (ordered, [1, 3])):
                check(
                    [s.get("write") for s in r["sectors"] if s["op"] == "read"] == origins,
                    "Wrong source sector after power loss",
                )
            check(
                broken["witness"]["value"] == 99 and ordered["witness"]["value"] == 0,
                "Missing ordering effect",
            )
            for report, expected in ((broken, [0, 1, 3]), (ordered, [0])):
                variants = [t for t in report["trials"] if t["test"] == "subset"]
                check(
                    [t["index"] for t in variants] == expected
                    and all(t["hit"]["value"] == 0 for t in variants),
                    "Wrong crash subset",
                )
        else:
            failure = reports[0]
            ok = failure["trials"][-1]
            check(
                failure["run"]["steps"][-1]["status"] == -4
                and ok["test"] == "no-fault"
                and ok["last"]["status"] == 0
                and ok["last"]["b"] == 123
                and ok["last"]["d"] == 1,
                "Unexpected commit receipt",
            )
        print(
            f"PASS replay {name} | " + " ".join(f"{r['name']}={len(r['trials'])}" for r in reports),
            flush=True,
        )
    recovery = verify_recovery(kernel, images, logs)
    stats["boots"] += sum(d["boots"] for d in recovery)
    stats["recovery"] = [
        {
            "name": d["name"],
            "harts": d["harts"],
            "decision": d["decision"],
            "winner": d["summary"]["winner"],
        }
        for d in recovery
    ]
    stats["negative_controls"] = ["schedule", "peers", "image", "recovery trigger"]
    return stats


def main():
    """Repeat every packaged case on all supported hart counts, without building."""
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--rounds", type=int, default=1)
    cli.add_argument("--checks", type=Path, default=k.DIST / "checks")
    cli.add_argument("-o", "--out", type=Path, default=k.BUILD / "cross-boot-matrix.json")
    opt = cli.parse_args()
    if opt.rounds < 1 or opt.out.suffix.lower() != ".json":
        cli.error("Use a positive number of rounds and a .json output")
    results = []
    for repeat in range(1, opt.rounds + 1):
        for harts in range(1, 5):
            for name in SCENARIOS:
                path = opt.checks / (name + ".lkr")
                with open_archive(path, harts=harts, timeout=60) as (info, machine):
                    for case in info["cases"]:
                        observed, _ = reproduce(machine, case)
                        results.append(
                            {
                                "round": repeat,
                                "archive": path.name,
                                "case": case["name"],
                                "recorded_harts": info["harts"],
                                "replay_harts": harts,
                                "steps": len(observed["steps"]),
                                "cuts": observed["timer_cuts"],
                                "timers_changed": observed["timer_cuts"]
                                != case["expected"]["timer_cuts"],
                                "witness": case["witness"],
                                "kernel": info["files"]["kernel.elf"],
                            }
                        )
        print(f"Round {repeat}: {len(results)} verified boots", flush=True)
    summary = {
        "passed": len(results),
        "cases": len({(x["archive"], x["case"]) for x in results}),
        "timer_counts_differ": sum(x["timers_changed"] for x in results),
        "results": results,
    }
    opt.out.parent.mkdir(parents=True, exist_ok=True)
    opt.out.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(
        f"REPLAY MATRIX PASS | boots={len(results)} timer_counts_differ={summary['timer_counts_differ']} file={opt.out}"
    )


if __name__ == "__main__":
    main()
