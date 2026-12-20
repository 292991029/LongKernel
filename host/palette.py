"""Shared presentation constants for the desktop monitor."""

from PySide6.QtGui import QColor, QFont

BG = "#0d131b"
PANEL = "#141d28"
WELL = "#0f1721"
BORDER = "#283647"
TEXT = "#edf3fa"
MUTED = "#a3b2c6"
DIM = "#8294aa"
MINT = "#66e3be"
CORAL = "#ff967a"
GOLD = "#efc678"
INK = "#0e1c29"
BLUE = "#85b6ff"
LILAC = "#c5a1ff"
TASK_COLORS = {"A": MINT, "B": BLUE, "C": GOLD, "D": LILAC, "-": "#283849"}
POLICIES = {"fixed": "固定优先级", "pi": "优先级继承", "rr": "轮转", "edf": "最早截止优先"}
NAMES = {
    "lock": {"A": "音频", "B": "后台", "C": "持锁服务"},
    "chain": {"A": "音频", "B": "后台", "C": "持锁服务", "D": "上游服务"},
    "service": {"A": "客户端", "B": "后台", "C": "计算服务"},
    "duel": {"A": "计算甲", "B": "计算乙"},
    "mix": {"A": "音频", "B": "画面", "C": "采集"},
    "pilot": {"A": "音频", "B": "画面", "C": "采集", "D": "调度器"},
}
STATES = {
    "done": "完成",
    "ready": "就绪",
    "wait": "等待",
    "sleep": "休眠",
    "receive": "等消息",
    "gated": "未启动",
    "off": "空闲",
    "advising": "提供策略",
    "retired": "已接管",
}
SCENES = [
    ("lock", "优先级反转", "高优先级的 A 等 C 释放缓冲区，后台任务 B 也要用 CPU。"),
    (
        "chain",
        "两层资源等待",
        "A 在等 C，C 还需要 D 手里的资源。观察调度器能否找出真正阻塞 A 的任务。",
    ),
    (
        "mix",
        "周期任务",
        "每份作业要在下个周期前拿到预算。三项任务同时启动，统计前 40 片内到期的所有作业。",
    ),
    (
        "service",
        "故障与重启",
        "服务 C 收到请求后触发写入缺页。内核重建服务，并将未完成的请求重新交给它。",
    ),
    ("duel", "双任务抢占", "两个用户任务只管计算。每次定时器中断后，内核收回 CPU，再选择下一项。"),
    (
        "watch",
        "单步与回退",
        "在时间片边界暂停、存档。回退到同一处换一种策略，看看后面的执行顺序如何变化。",
    ),
    (
        "desk",
        "内存工作台",
        "命令进程 A 向文件服务 B 发送消息。试着存档、改写文字，再触发缺页或回退到存档。",
    ),
    (
        "pilot",
        "调度器失效",
        "D 是运行在用户态的调度器。让它缺页或停止响应，观察内核何时接管，以及哪些任务受到影响。",
    ),
]


def font(size, *, bold=False, mono=False):
    f = QFont("Consolas" if mono else "Microsoft YaHei UI")
    f.setPixelSize(size)
    if bold:
        f.setWeight(QFont.Weight.Bold if mono else QFont.Weight.DemiBold)
    return f


def blend(top, bottom, fraction):
    a, b = QColor(top), QColor(bottom)
    return QColor(
        *[round(fraction * x + (1 - fraction) * y) for x, y in zip(a.getRgb()[:3], b.getRgb()[:3])]
    )


STYLE = """
QWidget { color:#edf3fa; font-family:"Microsoft YaHei UI"; font-size:13px; }
QWidget#shell, QScrollArea, QScrollArea > QWidget > QWidget {background:#0d131b;}
QFrame#header { background:#111923; border-bottom:1px solid #283647; }
QFrame#sidebar { background:#101821; border-right:1px solid #283647; }
QFrame#panel { background:#141d28; border:1px solid #283647; border-radius:12px; }
QLabel {background:transparent;}
QLabel#brand {font-size:19px; font-weight:600;}
QLabel#title {font-size:23px; font-weight:600;}
QLabel#subtitle {font-size:14px; font-weight:600;}
QLabel#small {font-size:12px; color:#91a5ba;}
QLabel#muted {color:#a3b2c6;}
QLabel#number {font-family:Consolas; font-size:14px; color:#66e3be; font-weight:600;}
QLabel#hardware {font-family:Consolas; font-size:13px;color:#a3b2c6;}
QLabel#status {color:#66e3be;font-size:12px;}
QFrame#rule {background:#283647; border:none;}
QPushButton {color:#dae4f2; background:#1a2736; border:1px solid #324358;
             border-radius:7px;padding:7px 12px;font-weight:500;}
QPushButton:hover {background:#233449;border-color:#536685;}
QPushButton:pressed {background:#131d2a;}
QPushButton:disabled {color:#63748a;border-color:#243140;background:#16202c;}
QPushButton#primary {color:#0e251e;background:#66e3be;border-color:#66e3be;font-weight:600;}
QPushButton#primary:hover {background:#87f3d2;}
QPushButton#primary:disabled {color:#627d78;background:#1b3837;border-color:#28554f;}
QPushButton#nav {font-size:14px;text-align:left;padding:8px 12px;background:transparent;
                 border:none;color:#aebfd3;border-radius:7px;}
QPushButton#nav:hover {background:#1b2938;color:#edf3fa;}
QPushButton#nav:checked {color:#7bf1ce;background:#173833;font-weight:600;}
QPushButton#tab {text-align:center; padding:5px 9px; border-radius:5px; font-size:13px; color:#a3b2c6;
                  border:1px solid transparent;background:transparent;}
QPushButton#tab:hover {background:#213044;}
QPushButton#tab:checked {background:#253548;color:#edf3fa;}
QSlider::groove:horizontal {height:4px;border-radius:2px;background:#2c3d4f;}
QSlider::sub-page:horizontal {background:#5edaba;border-radius:2px;}
QSlider::handle:horizontal {background:#c8f9e9;border:1px solid #73e8c4;width:12px;
                            margin:-5px 0;border-radius:7px;}
QSlider::handle:horizontal:hover {background:#ffffff;}
QComboBox,QSpinBox,QLineEdit {background:#0d1620;border:1px solid #35485e;border-radius:6px;
                               padding:5px 7px;selection-background-color:#295669;color:#ecf3fd;}
QComboBox QAbstractItemView {background:#1a2736;selection-background-color:#26554c;}
QLineEdit,QPlainTextEdit {font-family:Consolas,"Microsoft YaHei UI";font-size:13px;}
QPlainTextEdit {border:none;background:#0f1721;padding:8px;color:#c6d9ed;
                selection-background-color:#245474;border-radius:5px;}
QTableWidget {background:transparent;alternate-background-color:#16212e;border:none;
              gridline-color:#253141;selection-background-color:#26374c;selection-color:#edf3fa;}
QTableWidget::item {padding:0px 4px;}
QHeaderView {background:transparent;}
QHeaderView::section {background:#1a2634;border:0px;padding:5px 4px;color:#a8b9ce;font-size:12px;}
QTableCornerButton::section {border:none;background:#1a2634;}
QToolTip {background:#202f40;border:1px solid #344a64;color:#eef5fa;padding:5px;}
QScrollBar:vertical {width:9px;background:transparent;margin:0px;}
QScrollBar:horizontal {height:9px;background:transparent;margin:0px;}
QScrollBar::handle {background:#364b62;border-radius:4px;min-height:18px;min-width:18px;}
QScrollBar::handle:hover {background:#4c6482;}
QScrollBar::sub-line,QScrollBar::add-line {border:none;width:0;height:0;}
QScrollBar::sub-page,QScrollBar::add-page {background:none;}
"""
