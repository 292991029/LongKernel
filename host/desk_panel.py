"""Front end for the raw -initrd app. No host files ever back the guest's text."""

from __future__ import annotations

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QComboBox,
    QFrame,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPlainTextEdit,
    QPushButton,
    QVBoxLayout,
    QWidget,
)


class DeskPanel(QWidget):
    def __init__(self, send):
        super().__init__()
        self.send = send
        body = QVBoxLayout(self)
        body.setContentsMargins(0, 0, 0, 0)
        body.setSpacing(14)

        def panel(grow=0):
            frame = QFrame()
            frame.setObjectName("panel")
            box = QVBoxLayout(frame)
            box.setContentsMargins(17, 14, 17, 16)
            box.setSpacing(11)
            body.addWidget(frame, grow)
            return box

        def caption(text, style="subtitle"):
            item = QLabel(text)
            item.setObjectName(style)
            return item

        def btn(text, cmd, style=""):
            item = QPushButton(text)
            item.setObjectName(style)
            item.clicked.connect(lambda: self.submit(cmd))
            item.setCursor(Qt.CursorShape.PointingHandCursor)
            return item

        box = panel()
        row = QHBoxLayout()
        row.addWidget(caption("内存文件"))
        row.addStretch()
        self.capacity = caption("0 / 8", "number")
        row.addWidget(self.capacity)
        box.addLayout(row)
        row = QHBoxLayout()
        row.addWidget(caption("文件名", "muted"))
        self.names = QComboBox()
        self.names.setEditable(True)
        self.names.setAccessibleName("虚拟机内存文件名")
        self.names.setInsertPolicy(QComboBox.InsertPolicy.NoInsert)
        self.names.setEditText("memo")
        self.names.activated.connect(lambda _index: self.submit("cat"))
        row.addWidget(self.names, 1)
        self.read = btn("读取", "cat")
        self.remove = btn("删除", "rm")
        row.addWidget(self.read)
        row.addWidget(self.remove)
        box.addLayout(row)
        row = QHBoxLayout()
        row.addWidget(caption("内容　", "muted"))
        self.text = QLineEdit("你好龙龙")
        self.text.setPlaceholderText("输入要放入虚拟机的单行文本")
        self.text.returnPressed.connect(lambda: self.submit("put"))
        row.addWidget(self.text, 1)
        self.write = btn("写入内存", "put", "primary")
        row.addWidget(self.write)
        box.addLayout(row)
        row = QHBoxLayout()
        self.save = btn("存档", "save")
        self.load = btn("回退并读取", "load")
        self.crash = btn("触发写入缺页", "crash")
        self.crash.setToolTip("让用户态的文件服务写入未映射页，然后读取当前文件")
        row.addWidget(self.save)
        row.addWidget(self.load)
        row.addStretch()
        row.addWidget(self.crash)
        box.addLayout(row)
        self.result = caption("", "status")
        self.result.setWordWrap(True)
        self.result.setTextFormat(Qt.TextFormat.PlainText)
        box.addWidget(self.result)

        box = panel(1)
        row = QHBoxLayout()
        row.addWidget(caption("用户态终端"))
        row.addStretch()
        row.addWidget(caption("LongDesk   /   串口回传", "small"))
        box.addLayout(row)
        self.output = QPlainTextEdit()
        self.output.setReadOnly(True)
        self.output.setMaximumBlockCount(800)
        self.output.setMinimumHeight(135)
        box.addWidget(self.output, 1)
        row = QHBoxLayout()
        self.input = QLineEdit()
        self.input.setPlaceholderText("输入用户命令，例如 help、info 或 fib 30")
        self.input.returnPressed.connect(lambda: self.submit("raw"))
        self.submit_button = btn("发送", "raw")
        row.addWidget(self.input, 1)
        row.addWidget(self.submit_button)
        box.addLayout(row)

    def reset(self):
        self.output.clear()
        self.names.clear()
        self.names.setEditText("memo")
        self.text.clear()
        self.result.clear()

    def submit(self, cmd):
        name = self.names.currentText().strip()
        if cmd in ("put", "cat", "rm") and (
            not name or len(name.encode()) > 20 or len(name.split()) > 1
        ):
            self.result.setText("文件名请使用不含空格的 1 到 20 字节。")
            return
        if cmd == "raw":
            request = self.input.text().strip()
            if not request:
                return
        elif cmd == "put":
            request = f"put {name} {self.text.text().strip()}"
        elif cmd in ("cat", "rm"):
            request = cmd + " " + name
        else:
            request = cmd
        if len(request.encode("utf-8")) > 189:
            self.result.setText("这一行超出了消息缓冲区，缩短后再发送。")
            return
        if cmd == "raw":
            self.input.clear()
        requests = ["u " + request]
        if (
            cmd in ("crash", "load")
            and name
            and len(name.encode()) <= 20
            and not any(x.isspace() for x in name)
        ):
            requests.append("u cat " + name)
        if request.split()[0] in ("put", "rm", "load", "crash"):
            requests.append("u ls")
        self.send(requests, "desk")

    def receive(self, commands, answers):
        summary = []
        for index, (cmd, answer) in enumerate(zip(commands, answers)):
            prefix = cmd.strip()
            response = answer.removeprefix(prefix + "\n").removesuffix("\n")
            line = prefix.removeprefix("u ")
            op = line.split()[0]
            keys = line.split()
            last = response.split("\n")[-1]
            if op == "ls" and last.endswith("/8)") and "(" in last:
                names = last.rsplit("(", 1)[0].strip().split()
                name = self.names.currentText()
                self.names.clear()
                self.names.addItems(names)
                self.names.setEditText(name or "memo")
                self.capacity.setText(f"{len(names)} / 8")
            if op == "cat":
                if last.startswith("No file named "):
                    self.text.clear()
                    summary.append("当前文件不存在。")
                else:
                    self.text.setText(last)
                    if len(keys) > 1:
                        self.names.setEditText(keys[1])
                    summary.append(f"已读回 {len(last.encode())} 字节。")
            elif op == "put":
                if last.startswith("WROTE "):
                    if len(keys) > 1:
                        self.names.setEditText(keys[1])
                    summary.append("已写入用户态文件服务。")
                else:
                    summary.append(last)
            elif op == "save":
                summary.append("两个用户进程已存档。")
            elif op == "load":
                summary.append(
                    "已恢复存档中的进程和文件。" if "RESTORED" in response else "还没有存档。"
                )
            elif op == "rm":
                summary.append("已从内存删除。" if last.startswith("REMOVED") else last)
            elif op == "crash" and "RECOVER" in response:
                summary.append("文件服务已重启，保留最近一次完成的写入。")
            elif index == 0 and op == "info":
                summary.append("用户程序已就绪。写入一段文字，然后存档。")
            self.output.appendPlainText("desk> " + line + "\n" + response)
        self.result.setText(" ".join(summary) or "用户程序已返回。")
