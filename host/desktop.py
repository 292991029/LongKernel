"""LongKernel's desktop instrument. All experiment data comes over the guest UART."""

from __future__ import annotations

import dataclasses
import json
import os
import queue
import sys
from datetime import datetime
from pathlib import Path

from PySide6.QtCore import QSize, Qt, QThread, QTimer, Signal
from PySide6.QtGui import QFontDatabase
from PySide6.QtWidgets import (
    QApplication,
    QButtonGroup,
    QComboBox,
    QFrame,
    QGridLayout,
    QHBoxLayout,
    QLabel,
    QMainWindow,
    QPushButton,
    QScrollArea,
    QSlider,
    QSpinBox,
    QStackedWidget,
    QVBoxLayout,
    QWidget,
)

from .board import BUILD, Board, check_line
from .desk_panel import DeskPanel
from .details import Details, explain
from .explore import explore
from .palette import NAMES, POLICIES, SCENES, STYLE, TASK_COLORS
from .protocol import fields, parse
from .timeline import Timeline, app_icon


def label(text="", name=""):
    w = QLabel(text)
    w.setObjectName(name)
    return w


def button(text, action=None, kind=""):
    w = QPushButton(text)
    w.setObjectName(kind)
    w.setCursor(Qt.CursorShape.PointingHandCursor)
    if action:
        w.clicked.connect(action)
    return w


def pane(name="panel", margins=(18, 14, 18, 12), gap=9):
    frame = QFrame()
    frame.setObjectName(name)
    layout = QVBoxLayout(frame)
    layout.setContentsMargins(*margins)
    layout.setSpacing(gap)
    return frame, layout


def scroll(widget):
    box = QScrollArea()
    box.setFrameShape(QFrame.Shape.NoFrame)
    box.setWidgetResizable(True)
    box.setWidget(widget)
    return box


class Link(QThread):
    reply = Signal(object)
    failed = Signal(str)
    scanned = Signal(object)
    progress = Signal(int, int)

    def progress_step(self, completed, total):
        if self.isInterruptionRequested():
            raise InterruptedError("Window closed")
        self.progress.emit(completed, total)

    def __init__(self, clock):
        super().__init__()
        self.queue = queue.Queue()
        self.clock = clock

    def request(self, cmd, origin):
        self.queue.put((cmd, origin))

    def run(self):
        vm = None
        try:
            while True:
                commands, origin = self.queue.get()
                if origin == "stop":
                    break
                if origin == "scan":
                    try:
                        result = explore(*commands, clock=self.clock, progress=self.progress_step)
                        self.scanned.emit(result)
                    except (OSError, RuntimeError, ValueError) as ex:
                        self.scanned.emit(str(ex))
                    continue
                try:
                    output = ""
                    if vm is None or origin == "boot":
                        if vm is not None:
                            vm.close()
                        vm = Board(self.clock).__enter__()
                        output += vm.banner
                    answers = []
                    for cmd in commands:
                        answer = vm.command(cmd)
                        answers.append(answer)
                        output += "lk> " + answer
                    if commands and commands[-1] == "halt":
                        vm.close()
                        vm = None
                        memory = {}
                    else:
                        raw = vm.command("mem")
                        memory = fields(raw.splitlines()[-1])
                    self.reply.emit((origin, commands, output, memory, answers))
                except (OSError, RuntimeError, ValueError) as ex:
                    if vm:
                        vm.close()
                    vm = None
                    self.failed.emit(str(ex))
        finally:
            if vm:
                vm.close()


class Slider(QWidget):
    def __init__(self, title, lo, hi, value, unit):
        super().__init__()
        self.unit = unit
        box = QVBoxLayout(self)
        box.setContentsMargins(0, 0, 0, 0)
        box.setSpacing(1)
        bar = QHBoxLayout()
        bar.addWidget(label(title))
        bar.addStretch()
        self.value = label("", "number")
        bar.addWidget(self.value)
        box.addLayout(bar)
        self.scale = QSlider(Qt.Orientation.Horizontal)
        self.scale.setAccessibleName(title)
        self.scale.setRange(lo, hi)
        self.scale.setValue(value)
        self.scale.setMinimumHeight(23)
        box.addWidget(self.scale)
        self.scale.valueChanged.connect(self.refresh)
        self.refresh(value)

    def refresh(self, n):
        self.value.setText(f"{n} {self.unit}")


CONFIG = {
    "lock": [
        ("B 后台计算", 0, 40, 10, "片"),
        ("C 持锁计算", 1, 18, 2, "片"),
        ("A 交付期限", 2, 36, 10, "ms"),
    ],
    "mix": [],
    "service": [("触发异常的请求", 1, 3, 2, ""), ("首个请求值", 0, 100, 7, "")],
    "duel": [("每个任务的计算量", 1, 100, 8, "片")],
    "watch": [("B 后台计算", 1, 40, 10, "片"), ("C 持锁计算", 1, 18, 2, "片")],
    "desk": [],
    "pilot": [("触发故障的时刻", 0, 32, 6, "片"), ("B 每周期预算", 1, 8, 3, "片")],
}
CONFIG["chain"] = CONFIG["lock"]


class Window(QMainWindow):
    def __init__(self, clock="count", *, capture_directory=None):
        super().__init__()
        self.setWindowTitle("龙核实验室  ·  LongKernel")
        self.setWindowIcon(app_icon())
        self.setMinimumSize(865, 540)
        area = QApplication.primaryScreen().availableGeometry()
        self.resize(min(1190, area.width() - 40), min(820, area.height() - 42))
        self.clock = clock
        self.busy = False
        self.online = False
        self.paused = False
        self.has_mark = False
        self.scene = "lock"
        self.explanation = ""
        self.history = []
        self.sweep = None
        self.latest = ""
        self.last_export = None
        self.capture_directory = capture_directory or BUILD / "captures"
        self.memory = {}
        self._build()
        self.link = Link(clock)
        self.link.reply.connect(self.received)
        self.link.progress.connect(self.progress_step)
        self.link.scanned.connect(self.display_scan)
        self.link.failed.connect(self.failed)
        self.link.start()
        self.choose_scene(0, boot=True)

    def _build(self):
        root = QWidget()
        root.setObjectName("shell")
        self.setCentralWidget(root)
        main = QVBoxLayout(root)
        main.setContentsMargins(0, 0, 0, 0)
        main.setSpacing(0)
        header = QFrame()
        header.setObjectName("header")
        bar = QHBoxLayout(header)
        bar.setContentsMargins(22, 12, 22, 12)
        bar.setSpacing(13)
        icon = label()
        icon.setPixmap(self.windowIcon().pixmap(QSize(34, 34)))
        bar.addWidget(icon)
        bar.addWidget(label("龙核实验室", "brand"))
        bar.addSpacing(14)
        bar.addWidget(label("RV64IMAC   /   Sv39   /   1 HART   /   128 MiB", "hardware"))
        bar.addStretch()
        self.status = label("正在启动", "status")
        bar.addWidget(self.status)
        self.export_button = button("导出记录", self.export)
        self.export_button.setToolTip("将当前时间线和事件写入项目下的 build/captures 文件夹")
        bar.addWidget(self.export_button)
        self.restart = button("重启内核", self.reboot)
        self.restart.setToolTip("重启 QEMU，清除内存中的任务与存档")
        bar.addWidget(self.restart)
        main.addWidget(header)
        body = QHBoxLayout()
        body.setContentsMargins(0, 0, 0, 0)
        body.setSpacing(0)
        main.addLayout(body, 1)
        self.nav = self._sidebar()
        body.addWidget(self.nav)
        content = QWidget()
        stack = QVBoxLayout(content)
        stack.setContentsMargins(24, 18, 24, 15)
        stack.setSpacing(13)
        bar = QHBoxLayout()
        self.title = label("", "title")
        bar.addWidget(self.title)
        bar.addStretch()
        self.clock_label = label("模拟时钟   ·   每片目标 1 ms", "small")
        bar.addWidget(self.clock_label)
        stack.addLayout(bar)
        self.sub = label("", "muted")
        self.sub.setWordWrap(True)
        stack.addWidget(self.sub)

        shell, plot = pane()
        row = QHBoxLayout()
        row.addWidget(label("执行时间线", "subtitle"))
        row.addStretch()
        self.legend = label()
        self.legend.setTextFormat(Qt.TextFormat.RichText)
        row.addWidget(self.legend)
        plot.addLayout(row)
        self.timeline = Timeline()
        self.plot_frame = shell
        self.timeline.chosen.connect(self.inspect)
        self.timeline.hovered.connect(self.set_hover)
        plot.addWidget(self.timeline)
        self.detail = label("", "muted")
        self.detail.setWordWrap(True)
        plot.addWidget(self.detail)
        self.scan_controls = QWidget()
        row = QHBoxLayout(self.scan_controls)
        row.setContentsMargins(0, 4, 0, 0)
        self.at = label("", "number")
        row.addWidget(self.at)
        self.when = QSlider(Qt.Orientation.Horizontal)
        self.when.setAccessibleName("已完成多少片后启用优先级继承")
        self.when.valueChanged.connect(self.view_cut)
        row.addWidget(self.when, 1)
        self.last_cut = label("", "status")
        row.addWidget(self.last_cut)
        self.scan_controls.hide()
        plot.addWidget(self.scan_controls)
        stack.addWidget(shell)

        self.controller, self.branch = pane(margins=(14, 10, 14, 10))
        row = QHBoxLayout()
        row.setSpacing(8)
        self.policies = QComboBox()
        self.policies.setAccessibleName("下次调度采用的策略")
        for key, value in POLICIES.items():
            self.policies.addItem(value, key)
        row.addWidget(self.policies, 1)
        self.steps = QSpinBox()
        self.steps.setAccessibleName("前进时间片数")
        self.steps.setRange(1, 96)
        self.steps.setValue(3)
        self.steps.setSuffix(" 片")
        self.steps.setFixedWidth(78)
        row.addWidget(self.steps)
        self.step = button(
            "前进",
            lambda: self.manual(f"step {self.steps.value()} {self.policies.currentData()}"),
            "primary",
        )
        self.go = button("跑完", lambda: self.manual("go " + self.policies.currentData()))
        self.mark = button("存档", lambda: self.manual("mark"))
        self.back = button("回退", lambda: self.manual("back"))
        for btn in [self.step, self.go, self.mark, self.back]:
            row.addWidget(btn)
        self.branch.addLayout(row)
        stack.addWidget(self.controller)
        grid, box = pane(margins=(15, 11, 15, 13))
        self.grid_frame = grid
        self.details = Details(self.serial)
        box.addWidget(self.details)
        stack.addWidget(grid, 1)
        self.desk = DeskPanel(self.send)
        stack.addWidget(self.desk, 1)
        self.foot = label("", "small")
        self.foot.setWordWrap(True)
        stack.addWidget(self.foot)
        body.addWidget(scroll(content), 1)

    def _sidebar(self):
        side, layout = pane("sidebar", (16, 20, 16, 18), 4)
        layout.addWidget(label("实验场景", "small"))
        layout.addSpacing(3)
        self.navigation = QButtonGroup(self)
        for i, (_, title, _) in enumerate(SCENES):
            b = button(f"0{i + 1}     {title}", kind="nav")
            b.setCheckable(True)
            self.navigation.addButton(b, i)
            layout.addWidget(b)
        self.navigation.idClicked.connect(self.choose_scene)
        layout.addSpacing(12)
        divider = QFrame()
        divider.setObjectName("rule")
        divider.setFixedHeight(1)
        layout.addWidget(divider)
        layout.addSpacing(11)
        self.params_title = label("实验参数", "small")
        layout.addWidget(self.params_title)
        self.panels = QStackedWidget()
        self.sliders = {}
        for key, _, _ in SCENES:
            panel, holder = pane("params", (0, 6, 0, 0), 10)
            self.sliders[key] = []
            if key == "mix":
                grid = QGridLayout()
                grid.setHorizontalSpacing(6)
                grid.setVerticalSpacing(7)
                for col, s in enumerate(["任务", "预算", "周期"]):
                    grid.addWidget(label(s, "small"), 0, col)
                for row, (task, values) in enumerate(
                    zip("ABC", [(2, 5), (3, 8), (2, 10)]), start=1
                ):
                    title = label(task + " " + NAMES[key][task])
                    title.setStyleSheet(f"color:{TASK_COLORS[task]};")
                    grid.addWidget(title, row, 0)
                    for col, val in enumerate(values, start=1):
                        ctrl = QSpinBox()
                        ctrl.setRange(*[(1, 10), (4, 40)][col - 1])
                        ctrl.setAccessibleName(task + (" 每次工作预算" if col == 1 else " 周期"))
                        ctrl.setValue(val)
                        ctrl.setMinimumWidth(53)
                        grid.addWidget(ctrl, row, col)
                        self.sliders[key].append(ctrl)
                        ctrl.valueChanged.connect(self.job_change)
                holder.addLayout(grid)
                self.load_line = label("", "number")
                holder.addWidget(self.load_line)
                self.job_change()
            if key == "desk":
                note = label(
                    "这些文件只存在于虚拟机的内存里。切换实验会保留它们，重启内核或退出后清空。",
                    "muted",
                )
                note.setWordWrap(True)
                holder.addWidget(note)
            for args in CONFIG[key]:
                slider = Slider(*args)
                self.sliders[key].append(slider.scale)
                slider.scale.valueChanged.connect(self.dirty)
                holder.addWidget(slider)
            holder.addStretch()
            self.panels.addWidget(panel)
        layout.addWidget(self.panels)
        layout.addSpacing(9)
        self.execute = button("运行对照", self.launch, "primary")
        self.execute.setMinimumHeight(39)
        layout.addWidget(self.execute)
        self.scan = button("找最晚切换点", self.start_scan)
        self.scan.setToolTip("逐片回退，对照何时启用优先级继承还能赶上 A 的期限。保留本机存档。")
        layout.addWidget(self.scan)
        layout.addStretch()
        self.mem = label("", "small")
        self.mem.setWordWrap(True)
        layout.addWidget(self.mem)
        wrapper = scroll(side)
        wrapper.setFixedWidth(234)
        wrapper.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        return wrapper

    def dirty(self, *args):
        self.params_title.setText("实验参数  ·  待运行")

    def job_change(self, *args):
        values = [ctrl.value() for ctrl in self.sliders["mix"]]
        amount = sum(w / p for w, p in zip(values[::2], values[1::2]))
        self.load_line.setText(f"长期单核需求   {amount:.1%}")
        self.dirty()

    def choose_scene(self, index, boot=False):
        key, title, sub = SCENES[index]
        self.scene = key
        self.scan.setVisible(key == "lock")
        self.title.setText(title)
        self.sub.setText(sub)
        self.navigation.button(index).setChecked(True)
        self.panels.setCurrentIndex(index)
        self.controller.setVisible(key == "watch")
        self.plot_frame.setVisible(key != "desk")
        self.grid_frame.setVisible(key != "desk")
        self.desk.setVisible(key == "desk")
        clock_name = "模拟时钟" if self.clock == "count" else "跟随宿主时钟"
        self.clock_label.setText(
            "U 模式   ·   两个独立地址空间"
            if key == "desk"
            else f"{clock_name}   ·   每片目标 1 ms"
        )
        self.execute.setText(
            {
                "watch": "从头单步",
                "duel": "运行抢占实验",
                "service": "运行故障对照",
                "desk": "刷新工作台",
            }.get(key, "运行调度对照")
        )
        self.details.tabs.button(0).setChecked(True)
        self.details.stack.setCurrentIndex(0)
        self.launch(boot=boot)

    def launch(self, checked=False, boot=False):
        self.sweep = None
        self.scan_controls.hide()
        if self.scene == "desk":
            self.params_title.setText("保存范围")
            self.send(["u info", "u ls"], "boot" if boot else "desk")
            return
        vals = [str(w.value()) for w in self.sliders[self.scene]]
        cmds = [
            {"lock": "compare", "mix": "jobs"}.get(self.scene, self.scene) + " " + " ".join(vals)
        ]
        if self.scene == "service":
            cmds.insert(0, "service 0 " + vals[1])
        if self.scene == "watch":
            self.policies.setCurrentIndex(0)
            self.history = []
        self.params_title.setText("实验参数")
        self.send(cmds, "boot" if boot else "scene")

    def reboot(self):
        self.has_mark = False
        self.paused = False
        self.details.output.clear()
        self.desk.reset()
        self.choose_scene(self.navigation.checkedId(), boot=True)

    def manual(self, cmd):
        self.send([cmd], "manual")

    def start_scan(self):
        if self.busy:
            return
        self.lock(True)
        self.params_title.setText("实验参数")
        self.foot.setText("正在另一台虚拟机上逐片回退，尝试不同的切换时刻。")
        self.link.request([w.value() for w in self.sliders["lock"]], "scan")

    def progress_step(self, completed, total):
        self.status.setText(f"回放 {completed + 1} / {total}")

    def display_scan(self, data):
        self.lock(False)
        if isinstance(data, str):
            self.foot.setText("回放中断。" + data[:130])
            return
        self.sweep = data
        last = data.latest
        limit = len(data.branches) - 1
        self.when.blockSignals(True)
        self.when.setRange(0, limit)
        self.when.setValue(last or 0)
        self.when.blockSignals(False)
        self.last_cut.setText(
            "立即切换也会迟到"
            if last is None
            else "全部切换点都按时"
            if last == limit
            else "需在第一片前切换"
            if last == 0
            else f"最晚在第 {last} 片后切换"
        )
        self.scan_controls.show()
        self.view_cut(self.when.value())
        self.foot.setText(
            f"已在独立虚拟机实测 {limit + 1} 个切换点。拖动滑块查看每次结果。串口仍连接原来的虚拟机。"
        )

    def view_cut(self, tick):
        if self.sweep is None:
            return
        self.at.setText(f"已运行 {tick} 片")
        runs, index = self.sweep.near(tick)
        self.timeline.set_runs(runs, index)
        self.inspect(index)

    def serial(self, cmd):
        self.send([cmd], "serial")

    def send(self, commands, origin):
        if self.busy:
            return
        try:
            for line in commands:
                check_line(line)
        except ValueError as exc:
            self.foot.setText(str(exc))
            if origin == "desk":
                self.desk.result.setText(str(exc))
            else:
                self.details.input.setText(commands[0])
            return
        self.lock(True)
        self.link.request(commands, origin)

    def lock(self, busy):
        self.busy = busy
        can = not busy and self.online
        self.nav.setEnabled(can)
        self.when.setEnabled(can)
        self.details.submit.setEnabled(can)
        self.desk.setEnabled(can)
        self.restart.setEnabled(not busy)
        self.export_button.setEnabled(
            not busy and bool(self.timeline.records) and self.scene != "desk"
        )
        self.status.setText(
            "运行中…"
            if busy
            else ("●  已暂停" if self.paused else "●  QEMU 在线")
            if self.online
            else "○  已关闭"
        )
        self.step.setEnabled(can and self.paused)
        self.go.setEnabled(can and self.paused)
        self.mark.setEnabled(can and self.paused)
        self.back.setEnabled(can and self.has_mark)

    def received(self, packet):
        origin, cmds, output, mem, answers = packet
        self.details.output.appendPlainText(output.rstrip())
        self.memory = mem
        self.online = bool(mem)
        if not self.online:
            self.paused = False
            self.has_mark = False
            self.mem.setText("虚拟机已关闭")
            self.foot.setText("点击右上角的重启内核，开始新会话。")
            self.lock(False)
            return
        self.mem.setText(f"页池占用 {mem['used']} 页   ·   峰值 {mem['peak']} 页")
        if self.scene == "desk" or cmds[-1].split()[0] in ("u", "ureset"):
            if self.scene == "desk":
                self.desk.receive(cmds, answers)
                self.foot.setText(
                    "每个文件最多 20 字节名称。文字和文件名合计最多 184 字节，按 UTF-8 计。"
                )
            self.lock(False)
            return
        try:
            runs = parse(output)
        except (ValueError, RuntimeError) as exc:
            self.foot.setText(str(exc))
            self.lock(False)
            return
        if cmds[-1] == "clear":
            self.paused = False
            self.has_mark = False
            self.history = []
            self.desk.reset()
            self.foot.setText("任务与两个检查点均已释放。图中保留上次运行记录。")
        if runs:
            self.sweep = None
            self.scan_controls.hide()
            last = runs[-1]
            self.paused = bool(last.result["paused"])
            self.has_mark = bool(last.result["mark"])
            if origin == "manual":
                if cmds[-1] == "back":
                    self.policies.setCurrentIndex(self.policies.findData(last.meta["policy"]))
                runs = self.history[-3:] + runs
                if not self.paused:
                    self.history = runs[:]
            else:
                self.history = []
            selected = (
                len(runs) - 1 if origin == "manual" or self.scene in ("service", "pilot") else 0
            )
            self.timeline.set_runs(runs, selected)
            self.inspect(selected)
            self.latest = output
            self.foot.setText("点选一行查看记录。悬停在时间片上可查看当时的就绪任务。")
        self.lock(False)

    def inspect(self, index):
        r = self.timeline.records[index]
        legend = []
        for k in sorted({k for row in self.timeline.records for k in row.tasks}):
            caption = NAMES[r.meta["case"]][k]
            legend.append(
                f'<span style="color:{TASK_COLORS[k]};font-weight:600">{k}</span>  {caption}'
            )
        self.legend.setText("  &nbsp;&nbsp; ".join(legend))
        self.explanation = explain(r)
        self.detail.setText(self.explanation)
        self.details.display(r)

    def set_hover(self, text):
        self.detail.setText(text or self.explanation)

    def failed(self, error):
        self.online = False
        self.has_mark = False
        self.paused = False
        self.details.output.appendPlainText(error)
        self.foot.setText("连接中断，可重启内核。" + error[:140])
        self.lock(False)

    def export(self):
        destination = self.capture_directory
        try:
            destination.mkdir(parents=True, exist_ok=True)
            path = destination / (datetime.now().strftime("%Y%m%d-%H%M%S-%f") + ".json")
            data = {
                "clock": self.clock,
                "memory": self.memory,
                "runs": [dataclasses.asdict(r) for r in self.timeline.records],
            }
            if self.sweep:
                data["scan"] = dataclasses.asdict(self.sweep)
                data["scan"]["last_on_time"] = self.sweep.latest
                data["memory_source"] = "primary, scan performed on a separate VM"
            path.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
            self.last_export = path
            self.foot.setText(f"已保存到 {path}")
        except OSError as ex:
            self.foot.setText(str(ex))

    def closeEvent(self, event):
        self.link.requestInterruption()
        self.link.request([], "stop")
        if self.link.wait(12000):
            event.accept()
        else:
            event.ignore()
            QTimer.singleShot(500, self.close)


def application(offscreen=False):
    app = QApplication([sys.argv[0]] + (["-platform", "offscreen"] if offscreen else []))
    if offscreen:
        fonts = Path(os.environ.get("WINDIR", r"C:\Windows")) / "Fonts"
        for f in [
            "msyh.ttc",
            "msyhbd.ttc",
            "consola.ttf",
            "consolab.ttf",
            "segoeui.ttf",
            "seguisb.ttf",
        ]:
            QFontDatabase.addApplicationFont(str(fonts / f))
    app.setStyle("Fusion")
    app.setStyleSheet(STYLE)
    return app


def main(clock="count"):
    app = application()
    window = Window(clock)
    window.show()
    return app.exec()
