"""Use previously unseen combinations of learned per-edge conditions on fresh VMs."""

from __future__ import annotations

import json
import tempfile
from pathlib import Path

import kernel as k
from native.tools import conditions as protocol
from native.tools import rules
from native.tools.graph_test import collect
from native.tools.replay import check, fingerprint


def run(kernel, app, logs, path, clock, layout, stage, harts):
    doc = protocol.profile(path, kernel)
    before = doc["entries"]
    if before:
        shift = layout % 3
        doc["entries"] = before = before[shift:] + before[:shift]
    trace = logs / f"context-{clock}-{layout}-{stage}.log"
    output = k.boot(
        app,
        kernel=kernel,
        harts=harts,
        clock=clock,
        trace=trace,
        payload=protocol.trailer(doc),
        timeout=60,
    )
    check("SWITCH PASS" in output and "FAIL" not in output, "Context controller failed")
    with trace.open(encoding="utf-8", errors="replace") as f:
        traps = [s.strip() for s in f if "desc=illegal_instruction" in s]
    after = protocol.exported(output)
    (summary,) = collect(output, "LKCONTEXT")
    trials = collect(output, "LKRUN")
    check(
        len(after) == 3 and len(collect(output, "LKLEARN")) == (0 if stage else 3),
        "Expected same three edges",
    )
    check(len(trials) == summary["attempts"] == summary["winner"], "Unexpected winner")
    check(
        sum(len(e["conditions"]) for e in after)
        == summary["conditions"]
        == (3 if stage == 0 else 5),
        "Wrong condition count",
    )
    if before:
        check(
            rules.read_rows([{k: e[k] for k in rules.KEYS} for e in before])
            == rules.read_rows([{k: e[k] for k in rules.KEYS} for e in after]),
            "Rule changes across layouts",
        )
    flags = (0, 2, 3, 1, 1)[harts]
    check(summary["flags"] == flags, "Unexpected inputs")
    optional = 0
    for i, edge in enumerate(after):
        writer = (int(edge["address"], 16) - rules.SHARED) // 8
        reader = (writer + 1) % 3
        matched = 0
        for rule in edge["conditions"]:
            target, gate = rule["when"]
            check(
                target == dict(address=edge["address"], width=8, value="0x0"), "Not the early load"
            )
            check(
                int(gate["address"], 16) == rules.SHARED + 4095 + reader and gate["width"] == 1,
                "Wrong gate",
            )
            v = int(gate["value"], 16)
            check(
                v in (0, 1) and rule["order"] == ("optional" if v else "required"),
                "Bad disposition",
            )
            if v == (flags >> reader) & 1:
                matched += 1
                optional |= v << i
        check(matched == 1, "No unique applicable condition")
    check(optional == summary["skipped"], "Selected wrong graph")
    if stage < 2:
        check(
            summary["route"] == 0
            and summary["status"] == 7
            and summary["free"] == optional
            and summary["need"] == 7 ^ optional,
            "Missing cold evidence",
        )
        check(
            [a["type"] for a in trials] == [4, 4, 4, 5, 5, 6]
            and sum(a["proved"] for a in trials) == 2,
            "Failed experiments",
        )
        check((len(traps) >= 4 if not stage else len(traps) == 4), "QEMU cold fault count")
    else:
        check(
            summary["route"] == 1
            and summary["status"] == 1
            and summary["optional"] == optional
            and summary["required"] == 7 ^ optional,
            "No direct selection",
        )
        check(
            not traps and before == after and [a["type"] for a in trials] == [3],
            "Warm execution changed evidence or faulted",
        )
    doc["entries"] = after
    protocol.write_profile(path, doc)
    return dict(
        clock=clock,
        harts=harts,
        summary=summary,
        trials=trials,
        before=before,
        after=after,
        traps=traps,
    )


def render(groups):
    lines = [
        "# 现场条件与依赖图实测",
        "",
        "A、B、C 的三个数据槽在选图时全为 0。每个任务还会读取自己的一字节就绪标志。先让 A 和 B 分别就绪，轮换学习次序。第三次让 A、B 首次同时就绪。第四次回到只让 A 就绪。每次都启动新的 QEMU，并改变任务编号、优先级和无关数据。",
        "",
        "| 时钟 | 四次核数 | 就绪标志 | 每次尝试数 | 条件数 | 第三次生效的约束 | 后两次异常数 |",
        "|---|---|---|---|---|---|---:|",
    ]
    for group in groups:

        def fmt(items):
            return " → ".join(map(str, items))

        flags = {1: "A", 2: "B", 3: "A+B"}
        rows = [b["summary"] for b in group]
        lines.append(
            f"| {group[0]['clock']} | {fmt(r['harts'] for r in rows)} | {fmt(flags[r['flags']] for r in rows)} | {fmt(r['attempts'] for r in rows)} | {fmt(r['conditions'] for r in rows)} | B → C | {sum(len(b['traps']) for b in group[2:])} |"
        )
    lines.extend(
        [
            "",
            "前两次各有三个候选、两次单一读值对照、一次确认。三条规则一直共存。第三次按各条规则的独立条件组合成首次出现的图，放开 C → A、A → B。第四次再次启用 A → B。实验按组重排规则以排除固定表序的影响。",
            "",
            "表中异常统计取自 QEMU 的非法指令陷入。只在给定的受控程序和验收条件下验证。另见[原始记录](context.json)、[外部接口](../../../native/sdk/CONTEXT.md)和[独立例程](../../../native/probes/switch.rs)。",
            "",
        ]
    )
    return "\n".join(lines)


def verify_context(kernel, images, logs):
    groups = []
    app = images["switch"]
    with tempfile.TemporaryDirectory(dir=logs) as root:
        for clock in ("count", "wall"):
            for layout, cpus in enumerate(((4, 1, 2, 3), (1, 3, 2, 4), (3, 1, 2, 4))):
                path = Path(root) / f"{clock}-{layout}.json"
                group = [
                    run(kernel, app, logs, path, clock, layout, s, h) for s, h in enumerate(cpus)
                ]
                flags = [b["summary"]["flags"] for b in group]
                check(
                    set(flags[:2]) == {1, 2} and flags[2:] == [3, 1], "Missing unseen composition"
                )
                groups.append(group)
    check(
        {g[2]["summary"]["required"] for g in groups} == {1, 2, 4},
        "Insufficient table permutations",
    )
    summary = dict(
        boots=4 * len(groups),
        groups=len(groups),
        discoveries=2 * len(groups),
        hits=2 * len(groups),
        novel=len(groups),
    )
    doc = dict(
        format="LongKernel/context-test/1",
        kernel_sha256=fingerprint(kernel.read_bytes()),
        program_sha256=fingerprint(app.read_bytes()),
        summary=summary,
        groups=groups,
    )
    (logs / "context.json").write_text(json.dumps(doc, indent=2) + "\n", encoding="utf8")
    (logs / "context.md").write_text(render(groups), encoding="utf8")
    print("PASS conditional graphs", summary, flush=True)
    return summary
