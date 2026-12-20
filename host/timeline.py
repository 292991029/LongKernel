"""Render scheduling traces. One colored slot corresponds to one charged quantum."""

from __future__ import annotations

from PySide6.QtCore import QPointF, QRectF, QSize, Qt, Signal
from PySide6.QtGui import QColor, QIcon, QPainter, QPen, QPixmap, QPolygonF
from PySide6.QtWidgets import QWidget

from .palette import (
    CORAL,
    DIM,
    GOLD,
    INK,
    MINT,
    MUTED,
    PANEL,
    POLICIES,
    TASK_COLORS,
    TEXT,
    WELL,
    blend,
    font,
)
from .protocol import Run

CENTER = Qt.AlignmentFlag.AlignCenter
LEFT = Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter
RIGHT = Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter


def app_icon():
    pix = QPixmap(96, 96)
    pix.fill(Qt.GlobalColor.transparent)
    p = QPainter(pix)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(QColor(MINT))
    p.drawRoundedRect(QRectF(1, 1, 94, 94), 23, 23)
    p.setBrush(QColor(INK))
    for points in [
        [(23, 20), (40, 20), (40, 59), (61, 59), (73, 76), (23, 76)],
        [(47, 45), (62, 20), (80, 20), (62, 48), (47, 48)],
        [(57, 51), (72, 51), (81, 64), (66, 64)],
    ]:
        p.drawPolygon(QPolygonF([QPointF(*point) for point in points]))
    p.end()
    return QIcon(pix)


def policy_name(run):
    meta = run.meta
    if "switch_after" in meta:
        k = meta["switch_after"]
        return f"{k} 片后继承" if k else "立即继承"
    if meta["case"] == "pilot" and meta["policy"] in ("guest", "crash", "stall"):
        return {"guest": "用户态调度", "crash": "调度器缺页", "stall": "调度器卡死"}[meta["policy"]]
    if meta["case"] == "service":
        return "服务重启" if run.result["restarts"] else "正常服务"
    if meta["initial"] != meta["policy"]:
        return meta["initial"].upper() + " → " + meta["policy"].upper()
    return POLICIES[meta["policy"]]


def score(run):
    q = run.result
    case = run.meta["case"]
    if q["paused"]:
        return f"{q['ticks']} 片", GOLD
    if case in ("mix", "pilot"):
        missed = sum(t["late"] for t in run.tasks.values())
        return f"{missed} 次", CORAL if missed else MINT
    if case == "duel":
        return f"{q['switches']} 次", TEXT
    if case == "service":
        return f"{q['a_us'] / 1000:.2f} ms", TEXT
    return f"{q['a_us'] / 1000:.2f} ms", MINT if q["a_us"] <= run.meta["due"] * 1000 else CORAL


class Timeline(QWidget):
    chosen = Signal(int)
    hovered = Signal(str)

    def __init__(self):
        super().__init__()
        self.setMouseTracking(True)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.setAccessibleName("内核调度时间线，按上下键切换记录")
        self.records: list[Run] = []
        self.index = -1
        self.hover = None
        self.domain = 1
        self.setMinimumHeight(176)
        self.setMinimumWidth(475)

    def sizeHint(self):
        return QSize(650, 184)

    def set_runs(self, runs, index=0):
        self.records = list(runs)
        self.index = index
        self.hover = None
        self.domain = max([1] + [len(r.slots) for r in runs])
        if runs and runs[-1].meta["case"] in ("lock", "chain"):
            m = runs[-1].meta
            self.domain = max(
                self.domain, m["bg"] + m["lock"] + 2 + (3 if m["case"] == "chain" else 0)
            )
        self.setFixedHeight(56 + max(2, len(runs)) * 36)
        self.update()

    def geometry_for_rows(self):
        left = 112 if self.width() >= 640 else 104
        return left, self.width() - 103 - left, 27, 36

    def row_at(self, point):
        x, w, y, h = self.geometry_for_rows()
        row = int((point.y() - y) // h)
        if row < 0 or row >= len(self.records):
            return None
        cell = int((point.x() - x) * self.domain // w)
        if not 0 <= cell < len(self.records[row].slots):
            cell = None
        return row, cell

    def mouseMoveEvent(self, event):
        self.hover = self.row_at(event.position())
        if self.hover is not None:
            row, n = self.hover
            r = self.records[row]
            if n is not None:
                ready = "、".join(chr(65 + i) for i in range(6) if r.ready[n] & (1 << i)) or "无"
                who = r.slots[n] if r.slots[n] != "-" else "空闲"
                self.hovered.emit(
                    f"{policy_name(r)}   ·   第 {n + 1} 片   ·   执行 {who}   ·   就绪任务 {ready}"
                )
            else:
                self.hovered.emit("")
        else:
            self.hovered.emit("")
        self.setCursor(
            Qt.CursorShape.PointingHandCursor if self.hover else Qt.CursorShape.ArrowCursor
        )
        self.update()

    def leaveEvent(self, _event):
        self.hover = None
        self.hovered.emit("")
        self.update()

    def select(self, row):
        if 0 <= row < len(self.records):
            self.index = row
            self.chosen.emit(row)
            self.update()

    def mousePressEvent(self, event):
        if event.button() == Qt.MouseButton.LeftButton:
            at = self.row_at(event.position())
            if at:
                self.select(at[0])

    def keyPressEvent(self, event):
        if event.key() == Qt.Key.Key_Up:
            self.select(self.index - 1)
        elif event.key() == Qt.Key.Key_Down:
            self.select(self.index + 1)
        else:
            super().keyPressEvent(event)

    def paintEvent(self, _event):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        if not self.records:
            p.setPen(QColor(MUTED))
            p.drawText(self.rect(), CENTER, "等待内核启动")
            return
        left, width, top, h = self.geometry_for_rows()
        step = width / self.domain
        right = left + width
        bottom = top + len(self.records) * h
        last = self.records[-1]
        case = last.meta["case"]
        metric = {
            "mix": "超期次数",
            "pilot": "超期次数",
            "duel": "切换次数",
            "service": "请求总耗时",
        }.get(case, "A 完成时间")
        if last.result["paused"]:
            metric = "进度 / 耗时"

        def label(x, y, w, height, align, value, color=MUTED, f=None):
            p.setFont(f or font(12))
            p.setPen(QColor(color))
            p.drawText(QRectF(x, y, w, height), align, str(value))

        def fill(x, y, w, h, color, radius=0):
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(QColor(color))
            if radius:
                p.drawRoundedRect(QRectF(x, y, w, h), radius, radius)
            else:
                p.drawRect(QRectF(x, y, w, h))

        label(10, 0, left - 10, 22, LEFT, "调度策略" if case != "service" else "运行条件", MUTED)
        label(right + 2, 0, self.width() - right - 10, 22, RIGHT, metric)
        label(left, 0, 105, 22, LEFT, "CPU 时间片", MUTED)
        due = last.meta["due"]
        if due and due <= self.domain:
            x = left + step * due
            caption = f"期限 {due}"
            label(min(max(left + 75, x - 38), right - 76), 0, 76, 22, CENTER, caption, GOLD)
        for i, r in enumerate(self.records):
            y = top + h * i
            selected = i == self.index
            if selected:
                fill(0, y + 1, self.width(), h - 2, blend(MINT, PANEL, 0.085), 6)
                fill(0, y + 8, 3, h - 16, MINT, 1.5)
            elif self.hover and self.hover[0] == i:
                fill(0, y + 1, self.width(), h - 2, "#1a2938", 6)
            label(
                10,
                y,
                left - 12,
                h,
                LEFT,
                policy_name(r),
                MINT if selected else TEXT,
                font(13, bold=selected),
            )
            fill(left, y + 6, width, h - 12, WELL, 4)
            score_text, color = score(r)
            label(
                right + 1,
                y,
                self.width() - right - 9,
                h,
                RIGHT,
                score_text,
                color,
                font(
                    14,
                    bold=True,
                    mono=(case not in ("mix", "pilot", "duel") and not r.result["paused"]),
                ),
            )
            n = 0
            while n < len(r.slots):
                task = r.slots[n]
                run = 1
                if step < 16:
                    while n + run < len(r.slots) and r.slots[n + run] == task:
                        run += 1
                x = left + n * step
                gap = min(2, step * 0.13) if step >= 7 else 0
                w = run * step - gap
                fill(
                    x + gap / 2,
                    y + 7,
                    w,
                    h - 14,
                    TASK_COLORS[task],
                    min(w * 0.13, 3) if step > 8 else 0,
                )
                if w > 14 and task != "-":
                    label(
                        x + gap / 2,
                        y + 6,
                        w,
                        h - 12,
                        CENTER,
                        task,
                        INK,
                        font(13, mono=True, bold=True),
                    )
                n += run
        if due and due <= self.domain:
            x = left + step * due
            pen = QPen(QColor(GOLD), 1.4, Qt.PenStyle.DashLine)
            p.setPen(pen)
            p.drawLine(QPointF(x, top - 2), QPointF(x, bottom + 2))
            p.setBrush(QColor(GOLD))
            p.setPen(Qt.PenStyle.NoPen)
            p.drawPolygon(
                QPolygonF([QPointF(x - 4, top - 3), QPointF(x + 4, top - 3), QPointF(x, top + 2)])
            )
        if self.hover and self.hover[1] is not None:
            row, slot = self.hover
            x = left + slot * step
            fill(x, top, max(step, 1), bottom - top, QColor(225, 242, 255, 18))
            p.setBrush(Qt.BrushStyle.NoBrush)
            p.setPen(QPen(QColor(TEXT), 1.6))
            p.drawRoundedRect(QRectF(x, top + row * h + 5, step, h - 10), 3, 3)
        nmarks = max(2, int(width / 48))
        every = next(
            (
                v
                for v in [1, 2, 4, 5, 8, 10, 16, 20, 25, 32, 40, 50, 64, 100, 128, 256]
                if v * nmarks >= self.domain
            ),
            256,
        )
        markers = [
            j for j in range(0, self.domain, every) if j == 0 or (self.domain - j) * step > 25
        ] + [self.domain]
        for i in markers:
            x = left + i * step
            label(x - 19, bottom + 2, 38, 21, CENTER, i, DIM, font(12, mono=True))
