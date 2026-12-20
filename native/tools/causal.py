"""Host-side interventions on saved inputs. No search or presentation logic in the kernel."""

from __future__ import annotations

import math
from collections import Counter
from dataclasses import replace

from native.tools.replay import OPS, check, compare, reproduce, witness

# Enumerate short actor lists exhaustively. Longer experiments still get
# per-slot deletions and adjacent exchanges without factorial growth.
ORDER_LIMIT = 120
NAMES = {
    1: "TIMER",
    2: "EXIT",
    3: "YIELD",
    4: "LOCK",
    5: "WAIT",
    6: "UNLOCK",
    7: "CALL",
    8: "RECV",
    9: "REPLY",
    10: "EMIT",
    11: "FAULT",
    12: "LIMIT",
    13: "OTHER",
    19: "BLK_READ",
    20: "BLK_WRITE",
    21: "BLK_FLUSH",
    22: "CRASH",
}
LABELS = {
    1: "快照时等待",
    2: "等待锁",
    4: "唤醒",
    8: "同步消息",
    16: "锁传递",
    32: "共享字前序写入",
    64: "共同写入",
    128: "同一磁盘队列",
    256: "当前仍在等待",
    512: "对端结束",
}
OUTCOMES = {
    "same": "相同反例",
    "other": "其他结果或故障",
    "absent": "未命中",
    "unavailable": "动作不可执行",
}


def actor_orders(actions):
    """Distinct schedules, preserving the program order of each task's calls."""
    by_task = {}
    for step in actions:
        key, tid = next(iter(step.items()))
        if key not in ("advance", "pick"):
            return None, []
        by_task.setdefault(tid, []).append(step)
    total = math.factorial(len(actions)) // math.prod(
        math.factorial(len(a)) for a in by_task.values()
    )
    if total > ORDER_LIMIT:
        return total, []
    paths = []
    current = []
    used = Counter()

    def visit():
        if len(current) == len(actions):
            paths.append(current.copy())
            return
        for tid, chain in by_task.items():
            if used[tid] < len(chain):
                current.append(chain[used[tid]])
                used[tid] += 1
                visit()
                used[tid] -= 1
                current.pop()

    visit()
    return total, paths


def interventions(case):
    path = case["actions"]
    total, orders = actor_orders(path)
    tests = []
    for i in range(len(path)):
        tests.append(("drop", i + 1, path[:i] + path[i + 1 :]))
    if orders:
        for seq in orders:
            tests.append(("order", 0, seq))
    else:
        for i, (a, b) in enumerate(zip(path, path[1:])):
            op1, t1 = next(iter(a.items()))
            op2, t2 = next(iter(b.items()))
            if op1 in ("pick", "advance") and op2 in ("pick", "advance") and t1 != t2:
                tests.append(("swap", i + 1, path[:i] + [b, a] + path[i + 2 :]))
    for i, act in enumerate(path):
        if "crash" in act:
            step = case["expected"]["steps"][i]
            pending = step["a"] + step["c"]
            check(pending <= 8, "Invalid pending count")
            for mask in range(1 << pending):
                if mask != act["crash"]:
                    tests.append(("subset", mask, path[:i] + [{"crash": mask}] + path[i + 1 :]))
    return total, tests


def classify(case, op, index, path, trial):
    sector_flow(trial)
    goal = case["witness"]
    check(
        trial["initial"] == case["expected"]["initial"],
        "Restored state differs before intervention",
    )
    hit = witness(trial, goal["kind"], goal.get("task"), goal=goal)
    if hit is None:
        hit = witness(trial)
    if not trial["complete"]:
        outcome = "unavailable"
    elif hit == goal:
        outcome = "same"
    elif hit:
        outcome = "other"
    else:
        outcome = "absent"
    result = {
        "test": op,
        "index": index,
        "actions": path,
        "result": outcome,
        "hit": hit,
        "timer_cuts": trial["timer_cuts"],
        "executed": len(trial["steps"]),
    }
    if trial["steps"]:
        result["last"] = trial["steps"][-1]
    return result


def sector_flow(run):
    """Follow logical versions, independently checking the driver's disk observations."""
    pending = []
    overlay, device = {}, {}
    log = []
    for s in run["steps"]:
        n, op, ev, obj = s["step"], s["op"], s["event"], s["object"]
        if ev == 20:  # BLK_WRITE
            pending.append({"lba": obj, "writer": s["task"], "write": n})
        elif ev == 19:  # BLK_READ uses the newest queued version before the overlay.
            item = next((p for p in reversed(pending) if p["lba"] == obj), None)
            if item:
                source = "pending"
            elif obj in overlay:
                item, source = overlay[obj], "overlay"
            elif obj in device:
                item, source = device[obj], "device"
            else:
                item, source = {"lba": obj}, "initial"
            log.append({"step": n, "op": "read", "reader": s["task"], "source": source, **item})
        elif ev in (21, 22):
            crash = ev == 22
            mask = s["arg"] if crash else (1 << len(pending)) - 1
            if crash:
                check(
                    mask < (1 << len(pending))
                    and mask.bit_count() == s["a"]
                    and s["a"] + s["c"] == len(pending),
                    f"Step {n}: inconsistent crash subset",
                )
            else:
                check(obj == len(pending), f"Step {n}: inconsistent flush count")
            for i, item in enumerate(pending):
                kept = bool(mask & (1 << i))
                if kept:
                    overlay[item["lba"]] = {**item, "merged": n}
                log.append(
                    {
                        "step": n,
                        "op": "crash" if crash else "flush",
                        "slot": i,
                        "kept": kept,
                        **item,
                    }
                )
            pending.clear()
            if crash:
                check(s["b"] == sum(1 << lba for lba in overlay), f"Step {n}: wrong crash overlay")
        elif op == OPS["commit"] and not s["status"]:
            check(s["d"] == len(overlay), f"Step {n}: inconsistent commit count")
            for lba, item in sorted(overlay.items()):
                device[lba] = {**item, "committed": n}
                log.append({"step": n, "op": "commit", **item})
            overlay.clear()
        if "queue" in s:
            check(
                s["pending"] == len(pending)
                and s["queue"] == sum(p["lba"] << (4 * i) for i, p in enumerate(pending))
                and s["overlay"] == sum(1 << lba for lba in overlay),
                f"Step {n}: observed disk queue or overlay differs from event history",
            )
    return log


def render_sectors(log):
    if not log:
        return []
    rows = [
        "### 扇区数据从哪里来",
        "",
        "| 步 | 操作 | 扇区 | 数据来源与去向 |",
        "|---:|---|---:|---|",
    ]
    for change in log:
        kind = change["op"]
        origin = (
            f"第 {change['write']} 步任务 {change['writer']} 的写入"
            if "write" in change
            else "启动时的基础数据"
        )
        if kind == "read":
            label = f"任务 {change['reader']} 读取"
            if change["source"] == "pending":
                origin += "，仍在队列中"
            if "merged" in change:
                origin += f"，第 {change['merged']} 步进入分支"
            if "committed" in change:
                origin += f"，第 {change['committed']} 步提交"
        elif kind == "commit":
            label = "提交到设备"
        else:
            label = "刷新" if kind == "flush" else "掉电"
            label += f"（队列位置 {change['slot']}）"
            origin += "进入分支" if change["kept"] else "丢失"
        rows.append(f"| {change['step']} | {label} | {change['lba']} | {origin} |")
    rows.extend(
        ["", "按每步块设备事件还原版本顺序，并与控制器观察到的待写队列和已刷新扇区掩码核对。", ""]
    )
    return rows


def order_conditions(results):
    """Find cross-task event orders separating the two complete sets.

    Occurrences are numbered within a task and thus keep their identity as
    other tasks move. Blocked prefixes cannot serve as negative observations.
    """

    def positions(actions):
        counts, at = Counter(), {}
        for i, action in enumerate(actions):
            tid = next(iter(action.values()))
            counts[tid] += 1
            at[tid, counts[tid]] = i
        return at

    matches, misses = [], []
    for t in results:
        if t["test"] == "order" and t["result"] != "unavailable":
            dest = matches if t["result"] == "same" else misses
            dest.append(positions(t["actions"]))
    if not matches or not misses:
        return []
    found = []
    for a in sorted(matches[0]):
        for b in sorted(matches[0]):
            if (
                a[0] != b[0]
                and all(p[a] < p[b] for p in matches)
                and all(p[a] > p[b] for p in misses)
            ):
                found.append({"before": list(a), "after": list(b)})
    return found


def analyze_case(machine, case):
    start = machine.boots
    baseline, _ = reproduce(machine, case)
    total, tests = interventions(case)

    # Adjacent selections of one task can yield identical deletion trials.
    # Run each distinct path just once, preserving all question labels.
    def key(path):
        return tuple(next(iter(a.items())) for a in path)

    paths = {key(path): path for _, _, path in tests}
    paths[key(case["actions"])] = case["actions"]
    observed = dict(zip(paths, machine.variants(case, paths.values()), strict=True))
    compare(case["name"], baseline, observed[key(case["actions"])])
    results = [classify(case, op, i, path, observed[key(path)]) for op, i, path in tests]
    if machine.fail_write is not None:
        clean = replace(machine, fail_write=None, sectors=bytes(8192), boots=0)
        trial = clean.run(case, [case["actions"]])[0][0]
        results.append(classify(case, "no-fault", 0, case["actions"], trial))
        machine.boots += clean.boots
    counts = Counter(t["result"] for t in results if t["test"] == "order")
    return {
        "name": case["name"],
        "witness": case["witness"],
        "run": baseline,
        "sectors": sector_flow(baseline),
        "harts": machine.harts,
        "boots": machine.boots - start,
        "order_count": total,
        "orders": dict(counts),
        "order_conditions": order_conditions(results),
        "trials": results,
    }


def schedule(path):
    words = []
    for action in path:
        op, arg = next(iter(action.items()))
        words.append(str(arg) if op == "advance" else f"{op}({arg})")
    return " → ".join(words) or "空路径"


def actors(mask, offset=1):
    return "、".join(str(i + offset) for i in range(mask.bit_length()) if (mask >> i) & 1) or "无"


def target(hit):
    if not hit:
        return "—"
    kind = hit["kind"]
    if kind == "race":
        return f"任务 {hit['task']} 在镜像 {hit['image']} 的 {hit['ip']:#x} {'写' if hit['write'] else '读'} {hit['addr']:#x}，对端任务 {actors(hit['peers'])}"
    if kind == "cycle":
        return "等待环，" + "，".join(
            f"任务 {t} 等待 {to} 的锁 {r - 1}" if r < 128 else f"任务 {t} 等待 {to} 的消息"
            for t, to, r, _, _ in hit["members"]
        )
    if kind == "fault":
        detail = "非法指令" if hit["object"] == 2 else f"陷入值 {hit['fault']:#x}"
        return f"任务 {hit['task']} 在镜像 {hit['image']} 的 {hit['ip']:#x} 触发异常 {hit['object']}（{detail}）"
    if kind == "commit-error":
        return f"COMMIT 返回 {hit['code']}"
    return f"任务 {hit['task']} 退出值 {hit['value']}"


def outcome(t):
    row = t.get("last", {})
    if t["result"] == "unavailable":
        return f"第 {t['executed']} 步不可执行，状态 {row.get('status')}"
    if t["result"] == "other":
        return target(t["hit"])
    if t["test"] == "no-fault" and row.get("op") == OPS["take"] and row.get("status") == 0:
        return f"取到批次 {row['d']} 的值 {row['b']}"
    return OUTCOMES[t["result"]]


def render(info, reports):
    md = [
        "# 龙核 · 跨启动反例与因果实验",
        "",
        f"Native {info['release']} · ABI {info['abi']} · {info['clock']} 计时 · 记录 {info['harts']} 核 · 复测 {reports[0]['harts']} 核",
        "",
        "每个场景均以独立虚拟机核对原始路径。对照实验从相同初始状态出发，改变外部派发选择。涉及提交和取件的对照会重新启动临时设备，避免沿用已经生效的输出。",
        "",
    ]
    for data in reports:
        name = data["name"]
        run = data["run"]
        seqs = data["trials"]
        md.extend(
            [
                f"## {name}",
                "",
                "**已复现**　" + target(data["witness"]),
                "",
                "| 步 | 操作 | 任务 | 事件 | 指令地址 | 源码或结果 | 计时抢占 |",
                "|---:|---|---:|---|---|---|---:|",
            ]
        )
        for s, cuts in zip(run["steps"], run["timer_cuts"], strict=True):
            op = next(k for k, v in OPS.items() if v == s["op"])

            def location(address):
                symbol = info["locations"].get(f"{s['image']}/{address:#x}", {})
                return f"{symbol['file']}:{symbol['line']}" if symbol.get("file") else "—"

            event = NAMES.get(s["event"], "—")
            ip = s["ip"]
            sites = hex(ip) if ip else "—"
            loc = location(ip)
            if s["conflict"]:
                event = "RACE → " + event
                tail = s.get("tail_ip", 0)
                if tail and tail != ip:
                    sites += f" → {tail:#x}"
                    loc += " → " + location(tail)
            if not ip:
                loc = f"返回 {s['status']}"
                if op == "take" and not s["status"]:
                    loc += f"，批次 {s['d']}，值 {s['b']}"
                if op == "crash":
                    loc += f"，保留 {s['a']}，丢弃 {s['c']}"
            md.append(
                f"| {s['step']} | {op}({s['arg']}) | {s['task'] or '—'} | {event} | {sites} | {loc} | {cuts} |"
            )
        md.extend(["", *render_sectors(data["sectors"]), "### 回滚依赖", ""])
        if run["graph"]:
            if run["edges"]:
                md.extend(
                    [
                        "| 回退任务 | 会带上 | 直接原因 | 涉及资源 | 首次观察步 |",
                        "|---:|---:|---|---|---:|",
                    ]
                )
                for e in run["edges"]:
                    reasons = "、".join(v for bit, v in LABELS.items() if bit & e["reasons"])
                    res = []
                    if e["locks"]:
                        res.append("锁 " + actors(e["locks"], 0))
                    if e["word"]:
                        res.append(hex(e["word"]))
                    if e["reasons"] & 128:
                        res.append(
                            "扇区 " + actors(e["src_lba"], 0) + " → " + actors(e["dst_lba"], 0)
                        )
                    md.append(
                        f"| {e['src']} | {e['dst']} | {reasons} | {'，'.join(res) or '—'} | {e['observed'] or '—'} |"
                    )
                md.append("")
            for r in run["rows"]:
                md.append(f"- 回退任务 {r['task']} 时，需要恢复任务 {actors(r['affected'])}。")
        else:
            md.append("本次提交或模拟掉电后，起始快照的局部依赖已失效。")
        md.extend(
            [
                "",
                "### 改变选择后的结果",
                "",
                "删去某步会取消那一次调度或控制动作。下次选到同一任务时，它会从自己的当前指令继续。",
                "",
                "| 改动 | 新的动作顺序 | 观察结果 |",
                "|---|---|---|",
            ]
        )
        for trial in seqs:
            op, i = trial["test"], trial["index"]
            if op == "order":
                continue
            label = {
                "drop": f"去掉第 {i} 步",
                "swap": f"交换第 {i}、{i + 1} 步",
                "subset": f"掉电掩码 {i:#x}",
                "no-fault": "关闭一次性写错误",
            }[op]
            md.append(f"| {label} | {schedule(trial['actions'])} | {outcome(trial)} |")
        md.append("")
        if data["orders"]:
            counts = data["orders"]
            md.append(
                f"固定每个任务的派发次数及内部顺序，共枚举 **{data['order_count']}** 种排列。其中 {counts.get('same', 0)} 种复现相同反例，{counts.get('other', 0)} 种得到其他结果，{counts.get('absent', 0)} 种未命中，{counts.get('unavailable', 0)} 种无法执行完。"
            )
            if data["order_conditions"]:
                md.extend(
                    [
                        "",
                        "在本次枚举中，所有复现目标的完整路径都有以下先后关系。其他可完整执行的路径顺序都相反。",
                    ]
                )
                for pair in data["order_conditions"]:
                    (a, i), (b, j) = pair["before"], pair["after"]
                    md.append(f"- 任务 {a} 的第 {i} 个动作先于任务 {b} 的第 {j} 个动作。")
            md.extend(["", "| 派发顺序 | 观察结果 |", "|---|---|"])
            for t in seqs:
                if t["test"] == "order":
                    md.append(f"| {schedule(t['actions'])} | {outcome(t)} |")
            md.append("")
        elif data["order_count"]:
            md.extend(
                [
                    f"不同排列共 {data['order_count']} 种，超过 {ORDER_LIMIT} 种的枚举上限。这里只交换相邻的不同任务。",
                    "",
                ]
            )
    md.extend(
        [
            "## 如何解读",
            "",
            "回滚依赖来自 CAUSE 与 AFFECTED，表示恢复一个快照时哪些任务必须一起恢复。同字写入和磁盘队列可能保守地耦合多个任务。改变派发的实验说明给定输入和步数下的结果，不能据此证明某种错误在任意执行中都不可能发生。",
            "",
            "ADVANCE 按程序事件比较，同时保留中间计时抢占的次数。PICK 按单次派发比较。两者都核对每一步的逻辑状态指纹、事件与冲突信息。",
            "",
        ]
    )
    return "\n".join(md)
