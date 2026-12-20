"""Offscreen Qt integration checks. The GUI has a real QEMU child throughout."""

import json
import time

from PySide6.QtCore import QPoint, Qt
from PySide6.QtTest import QTest

from .board import BUILD
from .desktop import Window, application


def check_ui():
    app = application(True)
    out = BUILD / "ui"
    w = Window(capture_directory=out / "exports")
    out.mkdir(exist_ok=True, parents=True)

    def idle(connected=True):
        end = time.monotonic() + 15
        while w.busy and time.monotonic() < end:
            QTest.qWait(12)
        app.processEvents()
        assert not w.busy and w.online == connected, w.foot.text()

    def click(btn, connected=True):
        assert btn.isEnabled() and btn.isVisible(), btn.text()
        QTest.mouseClick(btn, Qt.MouseButton.LeftButton)
        idle(connected)

    def shot(name):
        QTest.qWait(45)
        assert w.grab().save(str(out / (name + ".png")))

    def command(cmd):
        w.details.input.setText(cmd)
        click(w.details.submit, cmd != "halt")

    try:
        w.resize(1190, 820)
        w.show()
        idle()
        assert len(w.timeline.records) == 4
        shot("lock")
        first = w.timeline.records[0]
        assert first.slots == "BBBBBBBBBBCCAA"
        click(w.scan)
        assert w.sweep.latest == 5 and w.when.value() == 5
        assert w.sweep.branches[6].result["a_us"] > 10000
        shot("rescue")
        w.when.setValue(6)
        assert w.timeline.records[w.timeline.index].meta["switch_after"] == 6
        click(w.export_button)
        assert len(json.loads(w.last_export.read_text(encoding="utf-8"))["scan"]["branches"]) == 11
        click(w.execute)
        assert not w.scan_controls.isVisible()
        left, width, top, h = w.timeline.geometry_for_rows()
        point = QPoint(left + int(width * 0.12), top + h + 12)
        QTest.mouseMove(w.timeline, point)
        QTest.mouseClick(w.timeline, Qt.MouseButton.LeftButton, pos=point)
        assert w.timeline.index == 1 and "003" not in w.details.summary.text()
        click(w.details.tabs.button(1))
        assert w.details.tasks.rowCount() == 3
        assert w.details.tasks.item(0, 3).text() == "2"
        click(w.details.tabs.button(2))
        assert w.details.registers.item(0, 1).text() != w.details.registers.item(1, 1).text()
        w.sliders["lock"][0].setValue(19)
        click(w.execute)
        assert w.timeline.records[0].slots.count("B") == 19
        click(w.navigation.button(1))
        assert "D" in w.timeline.records[0].slots
        w.resize(925, 635)
        shot("chain-small")
        w.resize(1190, 820)
        click(w.navigation.button(2))
        click(w.details.tabs.button(1))
        assert w.details.tasks.item(2, 5).text() == "2"
        shot("periodic")
        for ctrl, value in zip(w.sliders["mix"], [6, 5, 5, 8, 7, 10]):
            ctrl.setValue(value)
        click(w.execute)
        assert len(w.timeline.records[-1].slots) == 101
        assert "至少缺" in w.detail.text()
        shot("overload")
        click(w.navigation.button(3))
        assert w.timeline.records[0].result["restarts"] == 0
        assert w.timeline.records[1].result["restarts"] == 1
        assert w.timeline.records[1].tasks["A"]["value"] == 75
        shot("service")
        click(w.navigation.button(4))
        assert w.timeline.records[0].slots == "AB" * 8
        click(w.navigation.button(5))
        assert w.paused and not w.has_mark
        click(w.step)
        assert w.timeline.records[-1].slots == "BBB"
        click(w.mark)
        assert w.has_mark
        click(w.go)
        assert not w.paused and w.timeline.records[-1].result["a_end"] == 14
        click(w.back)
        assert w.paused and w.timeline.records[-1].slots == "BBB"
        w.policies.setCurrentIndex(1)
        click(w.go)
        assert len(w.timeline.records) == 2 and w.timeline.records[-1].slots == "BBBCCAA" + "B" * 7
        shot("branch")
        click(w.export_button)
        assert (
            json.loads(w.last_export.read_text(encoding="utf-8"))["runs"][1]["result"]["a_end"] == 7
        )
        click(w.navigation.button(6))
        desk = w.desk
        desk.names.setEditText("笔记")
        desk.text.setText("你好龙龙")
        click(desk.write)
        click(desk.save)
        desk.text.setText("第二次写入")
        click(desk.write)
        desk.text.setText("尚未写入")
        click(desk.crash)
        assert desk.text.text() == "第二次写入" and "RECOVER cause=15" in desk.output.toPlainText()
        click(desk.load)
        assert desk.text.text() == "你好龙龙" and desk.capacity.text() == "1 / 8"
        shot("desk")
        click(desk.remove)
        assert desk.capacity.text() == "0 / 8"
        click(w.navigation.button(7))
        assert [r.result["takeover"] for r in w.timeline.records] == [0, 0, 1, 1]
        assert w.timeline.records[-1].slots[6] == "D"
        shot("pilot")
        click(w.navigation.button(5))
        before = w.link.isRunning()
        click(w.details.tabs.button(3))
        command("regs B")
        assert "x31=" in w.details.output.toPlainText()
        command("u put memo " + "超" * 80)
        assert "191" in w.foot.text() and w.paused
        command("regs B")
        assert "x31=" in w.details.output.toPlainText()
        command("clear")
        assert w.memory["used"] == 1 and not w.has_mark
        command("halt")
        assert not w.online
        click(w.restart)
        assert w.online and w.paused and before
        print("Desktop checks passed", out)
    finally:
        w.close()
        app.processEvents()
        assert not w.link.isRunning()


if __name__ == "__main__":
    check_ui()
