"""Exercise cold, remembered, and stale orders in independent QEMU processes."""

from __future__ import annotations

import json
import tempfile
from pathlib import Path

import kernel as k
from native.tools import hints
from native.tools.replay import check, fields, open_archive
from native.tools.rescue import rescue_case

SOURCES = ("counterexample", "initialization", "priorities", "interleave", "observer")
PLANS = {
    "cycle": 1,
    "missing-init": 1,
    "early-read": 1,
    "writer-priority": 1,
    "reader-priority": 0x201,
}


def relay_metrics(records):
    result = []
    for record in records:
        if not record["name"].startswith("relay-"):
            continue
        for line in record["output"].splitlines():
            if line.startswith("LKRELAY "):
                result.append(fields(line.split()[1:]))
    check(len(result) == 12, "Missing relay comparison")
    for h in range(1, 5):
        plain, cold, warm = [r for r in result if r["harts"] == h]
        check(
            [r["pass"] for r in (plain, cold, warm)] == [0, 1, 2]
            and all(r["receipts"] == r["rounds"] == 96 for r in (plain, cold, warm))
            and (plain["faults"], cold["faults"], warm["faults"]) == (96, 2, 0)
            and (plain["hits"], cold["hits"], warm["hits"]) == (0, 94, 96)
            and warm["attempts"] == 96,
            "Wrong adaptive sequence",
        )
    return result


def trial(kernel, driver, archive, name, harts, path):
    with open_archive(archive, harts=harts, timeout=60) as (info, vm):
        case = next(c for c in info["cases"] if c["name"] == name)
        table = hints.profile(path, kernel)
        data = rescue_case(vm, case, kernel, driver, profile=table)
        data["archive"] = archive.name
        check(data["boots"] == 1, "ADAPT must boot once, without re-triggering on another VM")
        hints.write_profile(path, table)
        return data


def pair(kernel, driver, logs, folder, first, second):
    path = folder / f"order-{first}.json"
    cold = {}
    for base in SOURCES:
        archive = logs / (base + ".lkr")
        with open_archive(archive) as (info, _):
            names = [c["name"] for c in info["cases"]]
        for name in names:
            data = trial(kernel, driver, archive, name, first, path)
            check(
                data["hint"]["predicted"] == 0 and data["hint"]["learned"] == PLANS.get(name, 0),
                f"Unexpected cold order {name}",
            )
            check(data["decision"] == ("RECOVERED" if name in PLANS else "EXHAUSTED"), name)
            cold[name] = data
    check(
        len(cold) == 8 and len(hints.profile(path, kernel)["entries"]) == len(PLANS),
        "Only successful remedies should persist",
    )
    # Same ELF, faulting instruction, original plan and task numbers.
    # Priority is the only difference and demands a different preference.
    left, right = cold["writer-priority"], cold["reader-priority"]
    check(
        left["witness"] == right["witness"]
        and left["hint"]["original"] == right["hint"]["original"]
        and left["hint"]["key"] != right["hint"]["key"],
        "Aliased scheduling contexts",
    )
    pairs = []
    for name, old in cold.items():
        new = trial(kernel, driver, logs / old["archive"], name, second, path)
        check(
            old["hint"]["key"] == new["hint"]["key"]
            and old["tasks"] == new["tasks"]
            and old["hint"]["digest"] == new["hint"]["digest"],
            f"{name}: warm outcome differs",
        )
        if name in PLANS:
            check(
                new["decision"] == "PREDICTED"
                and new["summary"]["attempts"] == 1
                and new["hint"]["predicted"] == PLANS[name]
                and not any(r["conflict"] or r["event"] == 11 for r in new["paths"][0]["trace"]),
                f"{name}: did not avoid first failure",
            )
        else:
            check(
                new["decision"] == "EXHAUSTED" and not new["hint"]["predicted"],
                f"{name}: an unsuccessful schedule was saved",
            )
        pairs.append({"cold": old, "warm": new})
    return pairs, path


def stale(kernel, driver, logs, path, reference):
    table = hints.profile(path, kernel)
    target = next(r for r in table["entries"] if r["key"] == reference["hint"]["key"])
    target["plan"] = "0x101"  # a legal but ineffective order, starting with the reader
    hints.write_profile(path, table)
    recovery = trial(kernel, driver, logs / "priorities.lkr", "reader-priority", 2, path)
    check(
        recovery["hint"]["rejected"] == 1
        and recovery["hint"]["learned"] == 0x201
        and recovery["paths"][0]["stop"] == 6
        and recovery["paths"][1]["plan"] == reference["hint"]["original"]
        and recovery["summary"]["winner"] > 2,
        "Incorrect misprediction recovery",
    )
    fixed = trial(kernel, driver, logs / "priorities.lkr", "reader-priority", 3, path)
    check(
        fixed["decision"] == "PREDICTED"
        and fixed["hint"]["predicted"] == 0x201
        and fixed["hint"]["digest"] == recovery["hint"]["digest"] == reference["hint"]["digest"],
        "Correction did not survive reboot",
    )
    return [recovery, fixed]


def live_pair(kernel, app, logs, path):
    """One running workload per boot, no archive and no prior failing run."""
    rows = []
    for h in (4, 1):
        table = hints.profile(path, kernel)
        trace = logs / f"live-{h}.log"
        output = k.boot(
            app, kernel=kernel, harts=h, trace=trace, payload=hints.trailer(table), timeout=60
        )
        check("RELAY PASS" in output and "FAIL" not in output, "Live relay failed")
        row = fields(
            next(line for line in output.splitlines() if line.startswith("LKRELAY ")).split()[1:]
        )
        with trace.open(encoding="utf-8", errors="replace") as src:
            traps = [line.strip() for line in src if "desc=illegal_instruction" in line]
        row["illegal_instructions"] = traps
        table["entries"] = hints.exported(output)
        check(
            len(table["entries"]) == 2
            and all(r["plan"] == "0x301" for r in table["entries"])
            and row["receipts"] == 96,
            "Wrong live hints",
        )
        hints.write_profile(path, table)
        rows.append(row)
    warm = rows[1]
    check(
        rows[0]["faults"] == 2
        and sum("hart:0," in t for t in rows[0]["illegal_instructions"]) == 2
        and not warm["illegal_instructions"]
        and warm["hits"] == warm["attempts"] == 96,
        "QEMU traps and scheduled retries disagree",
    )
    return rows


def report(doc):
    lines = [
        "# 调度经验实测",
        "",
        "## 连续处理 96 个请求",
        "",
        "每个核数使用同一份 relay 程序，先关闭学习，再从空表启动学习，最后保留经验、重建任务组。每轮都检查消息值、顺序、批次和页数。",
        "",
        "| 核数 | 运行方式 | 首选失败 | 命中 | 总尝试 | 总派发 | 收到的消息 |",
        "|---|---|---:|---:|---:|---:|---:|",
    ]
    for r in doc["relay"]:
        step = ["普通 GUARD", "空表学习", "已有经验"][r["pass"]]
        lines.append(
            f"| {r['harts']} | {step} | {r['faults']} | {r['hits']} | {r['attempts']} | {r['dispatches']} | {r['receipts']} |"
        )
    lines.extend(
        [
            "",
            "任务入口和循环内的程序位置不同，各需学习一次。每次尝试可以包含多次派发。派发数包含计时中断和并行落选的分支，不能直接折算为耗时。",
            "",
            "## 不带反例文件重新启动",
            "",
            "四核启动时传入空表。首次进入和循环续跑分别学到先派发任务 3 的顺序。控制器导出两条记录，单核从新虚拟机入口开始，直接处理 96 个请求。两次均发布 96 条结果。",
            "",
            f"QEMU 记录的非法指令次数（所有核，包含落选分支）为 {len(doc['live'][0]['illegal_instructions'])} → {len(doc['live'][1]['illegal_instructions'])}。第二次启动没有先跑一次原故障。",
            "",
            "## 换核数重新启动",
            "",
            "每行启动两次全新的 QEMU。第一次从空表逐例学习，第二次从外部文件恢复经验。两次的任务结果与最终逻辑指纹必须相同。每个场景只启动一次受测内核，没有后台重放故障。",
            "",
            "| 反例 | 核数 | 原停止原因 | 学到的计划 | 再启动 | 尝试数 | 派发数 |",
            "|---|---|---|---|---|---:|---:|",
        ]
    )
    for row in doc["pairs"]:
        a, b = row["cold"], row["warm"]
        plan = hex(a["hint"]["learned"]) if a["hint"]["learned"] else "无"
        lines.append(
            f"| {a['name']} | {a['harts']} → {b['harts']} | {a['paths'][0]['reason']} | {plan} | {b['decision']} | {a['summary']['attempts']} → {b['summary']['attempts']} | {a['summary']['steps']} → {b['summary']['steps']} |"
        )
    lines.extend(
        [
            "",
            "[优先级对照](priorities.md) 的两个场景只有优先级不同。0x1 表示恢复固定优先级调度，0x201 表示先让任务 2 执行到下一事件，再按固定优先级派发。PREDICTED 表示首条建议通过，EXHAUSTED 表示没有找到合格顺序，任务组已还原。",
            "",
            "## 记错时的处理",
            "",
            "将 reader-priority 的建议改成 0x101，即先运行消费者。两核启动后建议失败，内核回到入口，再尝试原计划并重新搜索，学到 0x201。三核启动后第一次就通过。最终逻辑指纹与未改动前一致。",
            "",
            "参阅[完整执行记录](learning.json)与[外部接口](../../../native/sdk/ADAPT.md)。",
            "",
        ]
    )
    return "\n".join(lines)


def verify_learning(kernel, images, logs, records):
    driver = images["guarded"]
    doc = {"format": "LongKernel/learning-test/1", "relay": relay_metrics(records), "pairs": []}
    with tempfile.TemporaryDirectory(dir=logs) as folder:
        doc["live"] = live_pair(kernel, images["relay"], logs, Path(folder) / "live.json")
        for a, b in ((4, 1), (1, 4)):
            pairs, path = pair(kernel, driver, logs, Path(folder), a, b)
            doc["pairs"].extend(pairs)
        reference = next(p["cold"] for p in pairs if p["cold"]["name"] == "reader-priority")
        doc["correction"] = stale(kernel, driver, logs, path, reference)
        # A different build, duplicate record or malformed plan must not
        # turn an existing file into a cold start or silently overwrite it.
        original = path.read_bytes()
        for attempt in (
            lambda: hints.profile(path, driver),
            lambda: hints.read_rows([{"key": "0" * 32, "plan": "0x901"}]),
            lambda: hints.read_rows([{"key": "a" * 32, "plan": "0x1"}] * 2),
        ):
            try:
                attempt()
            except ValueError:
                continue
            raise RuntimeError("Invalid profile accepted")
        check(original == path.read_bytes(), "Profile changed on error")
    rows = [boot for p in doc["pairs"] for boot in (p["cold"], p["warm"])] + doc["correction"]
    doc["boots"] = sum(r["boots"] for r in rows) + len(doc["live"])
    (logs / "learning.json").write_text(
        json.dumps(doc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (logs / "learning.md").write_text(report(doc), encoding="utf-8")
    brief = {
        "boots": doc["boots"],
        "pairs": len(doc["pairs"]),
        "warm_hits": sum(p["warm"]["hint"]["hits"] for p in doc["pairs"]),
        "corrected": True,
    }
    print("PASS adaptive scheduling", brief, flush=True)
    return brief
