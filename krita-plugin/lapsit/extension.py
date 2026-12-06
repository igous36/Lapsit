"""把 Krita 的接口接到 core.Lapsit 上，再把状态显示在“Lapsit 延时录制”面板里。"""

import json
import os
import subprocess
import sys
import time

from krita import DockWidget, Extension, Krita

# 跟 Krita 用同一套 Qt 绑定：Krita 5 是 PyQt5，Krita 6 是 PyQt6（导入 krita 模块时已经加载了）
_QT6 = "PyQt6.QtCore" in sys.modules and "PyQt5.QtCore" not in sys.modules

if _QT6:
    from PyQt6.QtCore import QEvent, QObject, QTimer, Qt
    from PyQt6.QtGui import QImage
    from PyQt6.QtWidgets import QApplication, QLabel, QPushButton, QVBoxLayout, QWidget

    _Ev = QEvent.Type
    _RGBA = QImage.Format.Format_RGBA8888
    _KEEP = Qt.AspectRatioMode.IgnoreAspectRatio
    _SMOOTH = Qt.TransformationMode.SmoothTransformation
else:
    from PyQt5.QtCore import QEvent, QObject, QTimer, Qt
    from PyQt5.QtGui import QImage
    from PyQt5.QtWidgets import QApplication, QLabel, QPushButton, QVBoxLayout, QWidget

    _Ev = QEvent
    _RGBA = QImage.Format_RGBA8888
    _KEEP = Qt.IgnoreAspectRatio
    _SMOOTH = Qt.SmoothTransformation

from .core import Lapsit, fit_size
from .ws import WsClient

PLUGIN_VERSION = "0.1.1"
PORT = 47811
SETTINGS_GROUP = "lapsit"

# 松开鼠标、抬笔、松开按键：落笔、撤销、菜单命令、图层面板里的操作都会有一个
_RELEASE_EVENTS = frozenset((int(_Ev.MouseButtonRelease), int(_Ev.TabletRelease), int(_Ev.KeyRelease)))
_PRESS_EVENTS = frozenset((int(_Ev.MouseButtonPress), int(_Ev.TabletPress)))
_POINTER_RELEASE = frozenset((int(_Ev.MouseButtonRelease), int(_Ev.TabletRelease)))
# 按下后这么久还没收到松开（事件丢了），就当已经松开
_STUCK_MS = 30000

# 进程里只有一个 Lapsit，面板通过它显示状态
_instance = {"lapsit": None, "status": {}, "listeners": []}


def _now():
    return int(time.monotonic() * 1000)


# ---- 文档 ----

_unsaved_names = {}


def _doc_id(doc):
    """文档 ID：根节点的 UUID，文档开着期间不变。取前 13 位十六进制（52 位），JSON 里不会丢精度。"""
    try:
        u = doc.rootNode().uniqueId().toString().strip("{}").replace("-", "")
        return int(u[:13], 16)
    except Exception:
        return None


def _doc_title(doc, doc_id):
    """文件名（和窗口标题里的一样）；没保存过的画用“未保存画布 N”，同一张画编号不变。"""
    path = doc.fileName()
    if path:
        return os.path.basename(path)
    if doc_id not in _unsaved_names:
        _unsaved_names[doc_id] = f"未保存画布 {len(_unsaved_names) + 1}"
    return _unsaved_names[doc_id]


def _describe(doc):
    if doc is None:
        return None
    i = _doc_id(doc)
    return {"id": i, "title": _doc_title(doc, i)}


def active_doc():
    return _describe(Krita.instance().activeDocument())


def list_docs():
    docs = [_describe(d) for d in Krita.instance().documents()]
    a = active_doc()
    return {"active": a["id"] if a else None, "docs": docs}


def snapshot():
    """当前文档的合成图（所有可见图层合起来，不含界面）。在主线程里调，只做从 Krita 取图这一步。"""
    doc = Krita.instance().activeDocument()
    if doc is None:
        raise RuntimeError("没有打开的文档")
    img = doc.projection(0, 0, doc.width(), doc.height())
    if img is None or img.isNull():
        raise RuntimeError("未能读取画布")
    return img


def encode(img, max_edge):
    """在后台线程里：平滑缩到长边不超过 max_edge，转成 sRGB 8 位 RGBA 字节。"""
    tw, th = fit_size(img.width(), img.height(), max_edge)
    if (img.width(), img.height()) != (tw, th):
        img = img.scaled(tw, th, _KEEP, _SMOOTH)
    img = img.convertToFormat(_RGBA)
    ptr = img.constBits()
    ptr.setsize(img.sizeInBytes())
    data = bytes(ptr)
    stride = img.bytesPerLine()
    if stride != tw * 4:
        data = b"".join(data[y * stride : y * stride + tw * 4] for y in range(th))
    return tw, th, 4, data


def grab(max_edge):
    return encode(snapshot(), max_edge)


# ---- 录制服务的位置 ----


def _recorder_path():
    """录制服务每次连上都会告诉插件自己在哪；第一次还没连上过时，用 Lapsit 安装插件时写的 recorder.json。"""
    saved = Krita.instance().readSetting(SETTINGS_GROUP, "recorder_path", "")
    if saved and os.path.isfile(saved):
        return saved
    try:
        with open(os.path.join(os.path.dirname(__file__), "recorder.json"), encoding="utf-8") as f:
            p = json.load(f).get("path")
        if p and os.path.isfile(p):
            return p
    except (OSError, ValueError):
        pass
    return None


def remember_recorder_path(path):
    Krita.instance().writeSetting(SETTINGS_GROUP, "recorder_path", path)


def launch_recorder():
    if os.name != "nt":
        return "仅支持 Windows"
    path = _recorder_path()
    if not path:
        return "录制服务位置未知，请先打开一次 Lapsit"
    flags = 0x00000008 | 0x00000200  # DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP：Krita 关了它照常运行
    subprocess.Popen([path], creationflags=flags, close_fds=True, cwd=os.path.dirname(path))
    return ""


def _connect(port, on_message):
    return WsClient("127.0.0.1", port, on_message, timeout=1.0)


def _on_status(s):
    _instance["status"] = s
    for f in list(_instance["listeners"]):
        try:
            f(s)
        except RuntimeError:  # 面板已经关掉
            _instance["listeners"].remove(f)


class _InputFilter(QObject):
    """整个 Krita 里的按下、松开鼠标，落笔、抬笔，松开按键。只看事件类型，不拦截。"""

    def __init__(self, lapsit):
        super().__init__()
        self.lapsit = lapsit
        self.down_since = None

    def eventFilter(self, obj, event):
        t = int(event.type())
        if t in _PRESS_EVENTS:
            self.down_since = _now()
        elif t in _RELEASE_EVENTS:
            if t in _POINTER_RELEASE:
                self.down_since = None
            self.lapsit.on_input()
        return False

    def pointer_down(self):
        if self.down_since is None:
            return False
        if _now() - self.down_since > _STUCK_MS:
            self.down_since = None
            return False
        return True


class LapsitExtension(Extension):
    def __init__(self, parent):
        super().__init__(parent)
        self.lapsit = None

    def setup(self):
        app = Krita.instance()
        self.lapsit = Lapsit(
            {
                "connect": _connect,
                "port": PORT,
                "now": _now,
                "active_doc": active_doc,
                "list_docs": list_docs,
                "snapshot": snapshot,
                "encode": encode,
                "pointer_down": lambda: self.filter.pointer_down(),
                "app_version": app.version(),
                "plugin_version": PLUGIN_VERSION,
                "launch_recorder": launch_recorder,
                "remember_recorder_path": remember_recorder_path,
                "on_status": _on_status,
            }
        )
        _instance["lapsit"] = self.lapsit
        self.filter = _InputFilter(self.lapsit)
        QApplication.instance().installEventFilter(self.filter)
        self.timer = QTimer()
        self.timer.timeout.connect(self._tick)
        self.timer.start(100)
        self.docs_timer = QTimer()
        self.docs_timer.timeout.connect(self.lapsit.poll_docs)
        self.docs_timer.start(1000)
        app.notifier().setActive(True)
        app.notifier().applicationClosing.connect(self.lapsit.shutdown)

    def _tick(self):
        try:
            self.lapsit.tick()
        except Exception as e:  # 插件出错不能影响 Krita
            self.lapsit.status["error"] = f"内部错误：{e}"

    def createActions(self, window):
        pass


class LapsitDocker(DockWidget):
    """“设置 → 面板 → Lapsit 延时录制”：连接和录制状态，未连接时可手动启动录制服务。"""

    def __init__(self):
        super().__init__()
        self.setWindowTitle("Lapsit 延时录制")
        w = QWidget(self)
        layout = QVBoxLayout(w)
        self.conn = QLabel()
        self.state = QLabel()
        self.stats = QLabel()
        self.error = QLabel()
        for label in (self.conn, self.state, self.stats, self.error):
            label.setWordWrap(True)
            layout.addWidget(label)
        self.button = QPushButton("启动录制服务")
        self.button.clicked.connect(self._launch)
        layout.addWidget(self.button)
        layout.addStretch(1)
        self.setWidget(w)
        _instance["listeners"].append(self.render)
        self.render(_instance["status"])

    def _launch(self):
        if _instance["lapsit"]:
            _instance["lapsit"].launch_recorder()

    def render(self, s):
        connected = s.get("connected")
        self.conn.setText("已连接录制服务" if connected else ("正在启动录制服务…" if s.get("launching") else "未连接录制服务"))
        if not connected:
            state = "未连接时由 Lapsit 使用窗口捕获录制。"
        elif not s.get("capturing"):
            state = "待机（未录制或已暂停）"
        elif s.get("other_doc"):
            state = "录制中 · 当前画布不在录制范围内"
        else:
            state = "录制中"
        self.state.setText(state)
        self.stats.setText(f"已发送 {s['sent']} 帧 · 上次读取耗时 {s['last_ms']} ms" if s.get("sent") else "")
        self.error.setText(s.get("error") or "")
        self.button.setVisible(not connected and not s.get("launching"))

    def canvasChanged(self, canvas):
        pass
