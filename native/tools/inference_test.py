"""Fresh VMs with permuted IDs, changed priorities, and one shared SDK ABI."""

from __future__ import annotations

import json
import tempfile
from pathlib import Path

import kernel as k
from native.tools import rules
from native.tools.replay import check, fields, fingerprint

# Reader, writer, first dispatch with an active rule. Layouts 1 and 3
# retain a higher-ranked bystander. Layouts 2 and 4 divert the reader.
LAYOUTS = {1: (3, 2, 1), 2: (1, 2, 2), 3: (2, 1, 3), 4: (1, 3, 3)}


def line(output, tag):
    matches = [fields(s.split()[1:]) for s in output.splitlines() if s.startswith(tag + " ")]
    check(len(matches) == 1, f"Missing {tag}")
    return matches[0]


def boot(kernel, app, logs, path, h, clock, training):
    doc = rules.profile(path, kernel)
    trace = logs / f"infer-{clock}-{training}-{h}.log"
    out = k.boot(
        app,
        kernel=kernel,
        harts=h,
        clock=clock,
        payload=rules.trailer(doc),
        trace=trace,
        timeout=60,
    )
    check("PRECEDENCE PASS" in out and "FAIL" not in out, "Inference failed")
    info, edge, stats = (line(out, s) for s in ("LKINFER", "LKEDGE", "LKRULES"))
    entries = rules.exported(out)
    check(
        len(entries) == 1
        and info["layout"] == h
        and (info["reader"], info["writer"]) == LAYOUTS[h][:2],
        "Wrong layout or ambiguous output",
    )
    row = entries[0]
    check(
        edge["address"] == int(row["address"], 16) == 0x401E0018
        and edge["width"] == row["width"] == 4
        and edge["store"] == int(row["store_pc"], 16)
        and edge["load"] == int(row["load_pc"], 16)
        and edge["producer_seq"] < edge["consumer_seq"]
        and edge["new"] == edge["receipt"] == 42,
        "Access proof differs",
    )
    with trace.open(encoding="utf8", errors="replace") as f:
        traps = [s.strip() for s in f if "desc=illegal_instruction" in s]
    if h == training:
        check(
            not doc["entries"]
            and info["status"] == 1
            and info["probe"] == info["attempts"] > info["winner"] > 1
            and info["base"] == 1
            and stats["learned"] == 1
            and edge["old"] == 0
            and sum("hart:0," in t for t in traps) >= 2,
            "Cold run needs both an original and diagnostic failure",
        )
    else:
        check(
            doc["entries"] == entries
            and info["status"] == 2
            and info["attempts"] == info["winner"] == stats["hits"] == 1
            and info["redirects"] >= 2
            and not (
                traps or info["probe"] or info["base"] or stats["rejected"] or stats["learned"]
            )
            and edge["first"] == LAYOUTS[h][2],
            f"Inconsistent transfer {training}->{h}: {info}, {edge}, {stats}, traps={len(traps)}",
        )
    doc["entries"] = entries
    rules.write_profile(path, doc)
    return dict(
        clock=clock,
        training=training,
        harts=h,
        execution=info,
        edge=edge,
        counts=stats,
        traps=traps,
        rule=row,
    )


def render(rows):
    lines = [
        "# 从新旧读值推断调度约束",
        "",
        "同一程序用四种布局启动。每组第一行从空表学习，接下来三次启动只带这条规则。每次都检查消息内容、数量、轨迹与 QEMU 陷入日志。",
        "",
        "任务角色用程序模板、执行阶段、入口和启动参数识别。训练和复用的判据都是读者发出 42。读写位置为共享区偏移 24 的 4 字节，失败时读到 0，成功时读到 42。对照分支只把该次读取的返回值换回 0，必须在相同指令上再次失败。",
        "",
        "| 时钟 | 学习核数 | 本次核数 | 读者 | 写者 | 首先运行 | 改派次数 | 尝试数 | 非法指令数 | 结果 |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---|",
    ]
    for row in rows:
        info = row["execution"]
        decision = "确认并学习" if info["status"] == 1 else "首次通过"
        lines.append(
            f"| {row['clock']} | {row['training']} | {row['harts']} | {info['reader']} | {info['writer']} | {row['edge']['first']} | {info['redirects']} | {info['attempts']} | {len(row['traps'])} | {decision} |"
        )
    lines.extend(
        [
            "",
            "四核学习、单核复用时，写者从 3 变为 2，读者从 1 变为 3。单核上最高优先级的任务 1 与这段数据无关，仍然最先运行。改派只持续到目标写入。尝试数包含冷启动的落选分支和诊断分支。非法指令数统计了所有核。",
            "",
            "八次独立学习后共二十四次异核复用。这个矩阵验证同一组任务在不同布局下的行为，不能推算其他程序的命中率。",
            "",
            "另见 [原始记录](inference.json)、[RPC 反向对照与 C 接口记录](transcript.txt) 和 [规则协议](../../../native/sdk/INFER.md)。",
            "",
        ]
    )
    return "\n".join(lines)


def verify_inference(kernel, images, logs):
    rows = []
    with tempfile.TemporaryDirectory(dir=logs) as tmp:
        for clock in ("count", "wall"):
            for first in LAYOUTS:
                path = Path(tmp) / f"{clock}-{first}.json"
                for h in [first] + [x for x in LAYOUTS if x != first]:
                    rows.append(boot(kernel, images["precedence"], logs, path, h, clock, first))
    check(all(r["rule"] == rows[0]["rule"] for r in rows), "Rule leaked a layout or a clock choice")
    sample = rows[0]["rule"]
    for broken in (
        [sample, sample],
        [dict(sample, width=3)],
        [dict(sample, writer=sample["reader"])],
        [dict(sample, address="0x401e1fff")],
        [dict(sample, plan="0x301")],
    ):
        try:
            rules.read_rows(broken)
        except ValueError:
            continue
        raise RuntimeError("Invalid exported rule accepted")
    brief = dict(
        boots=len(rows),
        learned=sum(r["counts"]["learned"] for r in rows),
        hits=sum(r["counts"]["hits"] for r in rows),
    )
    check(brief == dict(boots=32, learned=8, hits=24), "Unexpected inference matrix")
    result = dict(
        format="LongKernel/inference-test/1",
        kernel_sha256=fingerprint(kernel.read_bytes()),
        program_sha256=fingerprint(images["precedence"].read_bytes()),
        summary=brief,
        rows=rows,
    )
    (logs / "inference.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf8")
    (logs / "inference.md").write_text(render(rows), encoding="utf8")
    print("PASS causal scheduling", brief, flush=True)
    return brief
