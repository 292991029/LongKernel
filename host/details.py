"""Chinese views of the selected guest record."""

from PySide6.QtCore import Qt, QTimer
from PySide6.QtGui import QColor
from PySide6.QtWidgets import (
    QAbstractItemView,
    QButtonGroup,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QLineEdit,
    QPlainTextEdit,
    QPushButton,
    QStackedWidget,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
    QWidget,
)

from .palette import CORAL, GOLD, MINT, MUTED, NAMES, POLICIES, STATES, TASK_COLORS, TEXT, font
from .protocol import Run


def event_text(e):
    who, data, k = e["task"], e["data"], e["kind"]
    peer = chr(65 + data) if 0 <= data < 6 else "—"
    if k == "job":
        slip = e["tick"] - data
        label = f"超期 {slip} 片" if slip > 0 else "按时完成"
        return "作业交付", f"期限为第 {data} 片，{label}", CORAL if slip > 0 else MINT
    if k in POLICIES:
        return "切换策略", f"从这里开始使用{POLICIES[k]}", MINT
    return {
        "choice": (
            "用户态决策",
            f"D 选择 {who}，" + (f"期限为第 {data} 片" if data else "回到退出指令"),
            MUTED,
        ),
        "timeout": ("定时器抢占", f"调度器未返回，暂停于 0x{data:08x}", CORAL),
        "fallback": ("内核接管", "后续任务由内核按固定优先级调度", MINT),
        "fork": ("建立检查点", "保存寄存器、私有页和调度状态", MINT),
        "restore": ("恢复检查点", "从同一起点运行另一种调度策略", MINT),
        "exit": ("任务退出", f"返回值 {data}", MUTED),
        "wait": ("等待资源", f"{who} 等待 {peer} 释放资源", GOLD),
        "lock": ("获得资源", f"锁 {data} 归 {who} 持有", TEXT),
        "donate": ("传递优先权", f"{who} 暂时继承 {peer} 的调度顺序", MINT),
        "unlock": ("释放资源", f"{who} 释放锁 {data}", TEXT),
        "wake": ("唤醒任务", f"{peer} 将资源交给 {who}", MINT),
        "call": ("发出请求", f"客户端提交 {data}，等待服务 C 回复", TEXT),
        "receive": ("接收请求", f"服务 C 开始处理 {data}", TEXT),
        "reply": ("请求完成", f"服务 C 返回 {data}", MINT),
        "fault": ("写入缺页" if data == 15 else "用户态异常", f"RISC-V 异常号 {data}", CORAL),
        "pc": ("故障指令", f"程序计数器 0x{data:08x}", CORAL),
        "address": ("异常地址", f"访问了未映射的 0x{data:08x}", CORAL),
        "old_root": ("旧地址空间", f"原页表根地址 0x{data:08x}", MUTED),
        "restart": ("重启服务", f"新页表根地址 0x{data:08x}", MINT),
        "retry": ("重送请求", f"把未完成的 {data} 交给新服务", GOLD),
        "stalled": ("停止", "没有可运行的任务", CORAL),
    }.get(k, (k, str(data), TEXT))


def explain(r: Run):
    s = r.meta["case"]
    q = r.result
    if s == "service":
        return f"服务重启 {q['restarts']} 次，收到 {q['replies']} 个回复，客户端结果为 {r.tasks['A']['value']}。"
    if s == "pilot":
        if not q["calls"]:
            return "对照组由内核按固定优先级调度，未调用用户态调度器。"
        stats = f"用户态决策共调用 {q['calls']} 次，往返耗时 {q['scheduler_us']} µs。"
        if q["takeover"]:
            tick = next(e["tick"] for e in r.events if e["kind"] == "fallback")
            return f"第 {tick} 片后内核接管。" + stats
        return stats + "优先运行剩余宽裕时间最少的任务。"
    if s == "mix":
        late = sum(t["late"] for t in r.tasks.values())
        jobs = sum(t["jobs"] for t in r.tasks.values())
        summary = f"{jobs} 个作业有 {late} 个超期。"
        for end in range(1, 40 * r.meta["rounds"] + 1):
            required = sum((end // t["period"]) * t["budget"] for t in r.tasks.values())
            if required > end:
                return (
                    summary
                    + f"截至第 {end} 片的任务共需 {required} 片，至少缺 {required - end} 片。"
                )
        if late:
            return summary + "这组预算在期限内有足够的时间，可以试试最早截止优先。"
        return summary + "所有任务都在各自的时间片期限内交付。"
    if s == "duel":
        return f"两个任务各使用 {r.tasks['A']['cpu']} 片，同一虚拟地址的独立数值为 {r.tasks['A']['value']} 和 {r.tasks['B']['value']}。"
    if q["paused"]:
        pending = "，".join(
            f"{i} 正在等 {t['owner']}" for i, t in r.tasks.items() if t["state"] == "wait"
        )
        pending = pending + "。" if pending else ""
        if not q["ticks"]:
            return "C 已持锁，A 和 B 刚刚就绪。先前进几片，再试试存档。"
        return f"第 {q['ticks']} 片结束。{pending}当前策略接下来会调度 {q['next']}。"
    diff = q["a_us"] / 1000 - r.meta["due"]
    delta = f"晚了 {diff:.2f} ms" if diff > 0 else f"早了 {-diff:.2f} ms"
    return f"A 等待资源 {q['wait']} 片，交付比设定期限{delta}。共发生 {q['switches']} 次任务切换。"


def table():
    w = QTableWidget()
    w.setShowGrid(False)
    w.setAlternatingRowColors(True)
    w.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
    w.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
    w.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
    w.setHorizontalScrollMode(QAbstractItemView.ScrollMode.ScrollPerPixel)
    w.setVerticalScrollMode(QAbstractItemView.ScrollMode.ScrollPerPixel)
    w.setWordWrap(False)
    w.verticalHeader().hide()
    w.verticalHeader().setDefaultSectionSize(30)
    w.horizontalHeader().setDefaultAlignment(
        Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft
    )
    w.horizontalHeader().setMinimumSectionSize(44)
    w.horizontalHeader().setFixedHeight(28)
    return w


def populate(grid, headers, sizes, rows):
    grid.setUpdatesEnabled(False)
    grid.clear()
    grid.setColumnCount(len(headers))
    grid.setHorizontalHeaderLabels(headers)
    grid.setRowCount(len(rows))
    for col, width in enumerate(sizes):
        mode = QHeaderView.ResizeMode.Fixed if width else QHeaderView.ResizeMode.Stretch
        grid.horizontalHeader().setSectionResizeMode(col, mode)
        if width:
            grid.setColumnWidth(col, width)
    for i, row in enumerate(rows):
        for j, cell in enumerate(row):
            value, color, *mono = cell if isinstance(cell, tuple) else (cell, TEXT)
            item = QTableWidgetItem(str(value))
            item.setToolTip(str(value))
            item.setForeground(QColor(color))
            if mono:
                item.setFont(font(13, mono=True))
            grid.setItem(i, j, item)
    grid.scrollToTop()
    grid.setUpdatesEnabled(True)


class Details(QWidget):
    def __init__(self, send):
        super().__init__()
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(10)
        bar = QHBoxLayout()
        bar.setSpacing(4)
        self.tabs = QButtonGroup(self)
        self.stack = QStackedWidget()
        self.stack.setMinimumHeight(153)
        self.events = table()
        self.tasks = table()
        self.registers = table()
        terminal = QWidget()
        term_layout = QVBoxLayout(terminal)
        term_layout.setContentsMargins(0, 0, 0, 0)
        term_layout.setSpacing(6)
        self.output = QPlainTextEdit()
        self.output.setReadOnly(True)
        self.output.setMaximumBlockCount(2400)
        self.output.setLineWrapMode(QPlainTextEdit.LineWrapMode.NoWrap)
        term_layout.addWidget(self.output, 1)
        line = QHBoxLayout()
        self.input = QLineEdit()
        self.input.setPlaceholderText("输入内核命令，比如 help 或 regs B")
        self.input.setMaxLength(191)
        line.addWidget(self.input)
        self.submit = QPushButton("发送")
        line.addWidget(self.submit)
        term_layout.addLayout(line)

        def submit():
            cmd = self.input.text().strip()
            if cmd and self.submit.isEnabled():
                self.input.clear()
                send(cmd)

        self.input.returnPressed.connect(submit)
        self.submit.clicked.connect(submit)
        for index, (key, widget) in enumerate(
            [
                ("事件记录", self.events),
                ("任务状态", self.tasks),
                ("地址空间", self.registers),
                ("串口", terminal),
            ]
        ):
            btn = QPushButton(key)
            btn.setObjectName("tab")
            btn.setCheckable(True)
            btn.setChecked(index == 0)
            self.tabs.addButton(btn, index)
            bar.addWidget(btn)
            self.stack.addWidget(widget)
        bar.addStretch()
        self.summary = QLabel()
        self.summary.setObjectName("small")
        bar.addWidget(self.summary)
        self.tabs.idClicked.connect(self.stack.setCurrentIndex)
        layout.addLayout(bar)
        layout.addWidget(self.stack, 1)

    def display(self, r: Run):
        self.summary.setText(f"记录 #{r.meta['id']:03}   ·   {len(r.events)} 个事件")
        names = NAMES[r.meta["case"]]
        rows = []
        for e in r.events:
            label, descr, color = event_text(e)
            char = e["task"]
            rows.append(
                [
                    (e["tick"], MUTED, True),
                    (f"{e['us'] / 1000:.3f}", MUTED, True),
                    (char, TASK_COLORS.get(char, TEXT), True),
                    (label, color),
                    descr,
                ]
            )
        populate(
            self.events,
            ["片数", "时间 / ms", "任务", "事件", "详情"],
            [52, 94, 55, 114, None],
            rows,
        )
        if r.result["takeover"]:
            index = next(i for i, e in enumerate(r.events) if e["kind"] == "fallback")

            def show_takeover():
                item = self.events.item(index, 0)
                if item and self.events.item(index, 3).text() == "内核接管":
                    self.events.setCurrentCell(index, 3)
                    self.events.scrollToItem(item, QAbstractItemView.ScrollHint.PositionAtCenter)

            QTimer.singleShot(0, show_takeover)
        if r.meta["case"] in ("mix", "pilot"):
            headers = ["任务", "周期", "预算", "CPU 片", "交付", "超期", "最长延误"]
            widths = [None, 68, 68, 74, 62, 66, 100]

            def row(t):
                if t["state"] in ("advising", "retired"):
                    return ["—", "—", t["cpu"], "—", "—", STATES[t["state"]]]
                return [
                    t["period"],
                    t["budget"],
                    t["cpu"],
                    t["jobs"],
                    (t["late"], CORAL if t["late"] else MINT),
                    f"{t['worst']} 片",
                ]
        else:
            headers = ["任务", "状态", "CPU 片", "等待片", "退出片", "返回值"]
            widths = [None, 96, 80, 80, 80, 90]

            def row(t):
                return [
                    STATES[t["state"]] + (" " + t["owner"] if t["owner"] != "-" else ""),
                    t["cpu"],
                    t["wait"],
                    t["end"] if t["state"] == "done" else "—",
                    t["value"] if t["state"] == "done" else "—",
                ]

        trows = []
        vrows = []
        for k, t in r.tasks.items():
            item = (k + "   " + names[k], TASK_COLORS[k])
            trows.append([item, *row(t)])
            vrows.append([item] + [(f"0x{t[v]:08x}", TEXT, True) for v in ("root", "pc", "sp")])
        populate(self.tasks, headers, widths, trows)
        populate(
            self.registers,
            ["任务", "页表根 · 物理", "指令 PC · 虚拟", "栈指针 SP · 虚拟"],
            [None, 140, 140, 140],
            vrows,
        )
