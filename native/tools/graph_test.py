"""Graph composition, epistemic controls and persisted retirement on real RV64 boots."""

from __future__ import annotations

import json
import re
import tempfile
from pathlib import Path

import kernel as k
from native.tools import rules
from native.tools.replay import check, fields, fingerprint


def collect(output, tag):
    return [fields(line.split()[1:]) for line in output.splitlines() if line.startswith(tag + " ")]


def run_one(kernel, app, logs, path, clock, first, harts, stage):
    doc = rules.profile(path, kernel)
    before = doc["entries"]
    trace = logs / f"graph-{clock}-{first}-{stage}.log"
    output = k.boot(
        app,
        kernel=kernel,
        harts=harts,
        clock=clock,
        payload=rules.trailer(doc),
        trace=trace,
        timeout=60,
    )
    check("KNOT PASS" in output and "FAIL" not in output, "Graph controller failed")
    after = rules.exported(output)
    (summary,) = collect(output, "LKGRAPH")
    arms = collect(output, "LKARM")
    learned = collect(output, "LKLEARN")
    with trace.open(encoding="utf-8", errors="replace") as f:
        traps = [s.strip() for s in f if "desc=illegal_instruction" in s]
    check(
        len(arms) == summary["attempts"] == summary["winner"] and len(after) == summary["left"],
        "Last real execution must win",
    )
    check(
        summary["status"] == (3, 2, 1)[stage]
        and [a["kind"] for a in arms] == [[4, 4, 4, 6], [4, 4, 4, 5, 5, 6], [3]][stage],
        "Unexpected experiment design",
    )
    check(
        not any(a["index"] == summary["winner"] and a["kind"] in (4, 5) for a in arms),
        "Speculative output escaped",
    )
    if stage == 0:
        check(
            not before
            and len(after) == len(learned) == 3
            and summary["retired"] == 0
            and all(a["stop"] == 4 for a in arms),
            "An ambiguous cycle must survive",
        )
        check(
            len({r["domain"] for r in after}) == 1
            and {r["reader"] for r in after} == {r["writer"] for r in after},
            "Expected a ring",
        )
    elif stage == 1:
        stale = next(i for i, x in enumerate(before) if x["address"] == "0x401e0010")
        check(
            not learned
            and after == [row for i, row in enumerate(before) if i != stale]
            and summary["retired"] == summary["selected"] == 1 << stale,
            "Wrong rule retired",
        )
        good = [a for a in arms[:3] if a["stop"] == 4]
        bad = {a["index"] for a in arms[:3] if a["stop"] == 6}
        check(
            len(good) == 1
            and good[0]["reversed"] == summary["retired"]
            and good[0]["verified"] == 7 ^ summary["retired"],
            "Missing order witnesses",
        )
        check(
            len(bad) == 2
            and {a["from"] for a in arms[3:5]} == bad
            and all(
                (a["old"], a["good"], a["proved"], a["stop"]) == (0, 42, 1, 6) for a in arms[3:5]
            ),
            "Unconfirmed alternative",
        )
        check(
            len(traps) == 4
            and all("hart:0," in row for row in traps)
            and len(set(re.findall(r"epc:(0x[0-9a-f]+)", str(traps)))) == 1,
            "Guest and QEMU fault sites disagree",
        )
    else:
        check(
            not learned
            and before == after
            and len(after) == 2
            and not traps
            and arms[0]["verified"] == 3
            and summary["cycle"] == 0,
            "Changed or unverified graph after reboot",
        )
    doc["entries"] = after
    rules.write_profile(path, doc)
    return dict(
        harts=harts,
        clock=clock,
        stage=stage,
        summary=summary,
        trials=arms,
        learned=learned,
        traps=traps,
        before=before,
        after=after,
    )


def render(groups):
    lines = [
        "# 动态调度依赖图实测",
        "",
        "每组用同一程序启动三次全新的 QEMU。程序通过 INFER 分别学到 A → B、B → C、C → A。每条关系都来自实际的共享读写。初次启动时三处数据都已准备好，放开任何一条都能通过，内核保留分歧。",
        "",
        "第二次只预置 C 写入的槽位。依次放开一条边，只有放开 C → A 能通过。另两次失败各做一次独立读值对照，最后无干预复跑。核对实际提交、轨迹和逻辑状态后，表里剩下 A → B → C。第三次按这条链直接执行。",
        "",
        "| 时钟 | 三次核数 | 被淘汰规则在表中的编号 | 第二次的尝试数 | 对照复现数 | 第三次的尝试数 | 第三次异常数 |",
        "|---|---|---:|---:|---:|---:|---:|",
    ]
    for group in groups:
        a, b, c = group
        lines.append(
            f"| {a['clock']} | {a['harts']} → {b['harts']} → {c['harts']} | {b['summary']['retired'].bit_length()} | {len(b['trials'])} | {sum(x['proved'] for x in b['trials'])} | {len(c['trials'])} | {len(c['traps'])} |"
        )
    lines.extend(
        [
            "",
            "切换布局时改变任务号和优先级。部分组还轮换存储顺序，确认淘汰依据与记录的新旧无关。第二次每组有四次相同指令异常，分别来自两条失败路径和两条读值对照。只有最后一次无干预执行的消息可见。",
            "",
            "另有独立用例覆盖同时处理两个环、对照不支持假设、全部方案失败、步数不足、超过搜索上限和一个读者等待两个写者。见 [串口记录](transcript.txt)、[逐次数据](graph.json) 与 [GRAPH 协议](../../../native/sdk/GRAPH.md)。",
            "",
        ]
    )
    return "\n".join(lines)


def verify_graph(kernel, images, logs):
    app = images["knot"]
    groups = []
    with tempfile.TemporaryDirectory(dir=logs) as tmp:
        for clock in ("count", "wall"):
            for first in (4, 1, 2, 3):
                path = Path(tmp) / f"{clock}-{first}.json"
                third = (first + 1) % 4 + 1
                group = []
                for stage, h in enumerate([first, 5 - first, third]):
                    if stage == 1:
                        doc = rules.profile(path, kernel)
                        entries = doc["entries"]
                        shift = first % 3
                        doc["entries"] = entries[shift:] + entries[:shift]
                        rules.write_profile(path, doc)
                    group.append(run_one(kernel, app, logs, path, clock, first, h, stage))
                groups.append(group)
    check(
        {b["summary"]["retired"] for _, b, _ in groups} == {1, 2, 4},
        "Rule position coverage incomplete",
    )
    check(
        all(a["after"] == groups[0][0]["after"] for a, _, _ in groups),
        "Rule identity depends on the boot",
    )
    brief = dict(
        boots=3 * len(groups),
        groups=len(groups),
        ambiguous=len(groups),
        retired=len(groups),
        controls=2 * len(groups),
        direct=len(groups),
    )
    doc = dict(
        format="LongKernel/graph-test/1",
        kernel_sha256=fingerprint(kernel.read_bytes()),
        program_sha256=fingerprint(app.read_bytes()),
        summary=brief,
        groups=groups,
    )
    (logs / "graph.json").write_text(json.dumps(doc, indent=2) + "\n", encoding="utf8")
    (logs / "graph.md").write_text(render(groups), encoding="utf8")
    print("PASS dynamic dependency graph", brief, flush=True)
    return brief
