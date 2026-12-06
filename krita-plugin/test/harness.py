"""扮演 Krita 里的插件：真的 core.py + ws.py 连真的录制服务（crates/lapsit-recorder/tests/plugin_krita.rs 里起的）。
用法：python harness.py <端口> [文档名]
"""

import os
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lapsit.core import Lapsit, fit_size  # noqa: E402
from lapsit.ws import WsClient  # noqa: E402

port = int(sys.argv[1])
doc = {"id": 4242, "title": sys.argv[2] if len(sys.argv) > 2 else "cat.kra"}
W, H = 120, 80
strokes = {"n": 0}


def grab(max_edge):
    # 透明底上画几道不透明的竖线
    w, h = fit_size(W, H, max_edge)
    px = bytearray(w * h * 4)
    for s in range(strokes["n"]):
        for y in range(h):
            for x in range(s * 5, min(w, s * 5 + 3)):
                px[(y * w + x) * 4 : (y * w + x) * 4 + 4] = bytes([200, 60, 30, 255])
    return w, h, 4, bytes(px)


lap = Lapsit(
    {
        "connect": lambda p, cb: WsClient("127.0.0.1", p, cb),
        "port": port,
        "now": lambda: int(time.monotonic() * 1000),
        "active_doc": lambda: dict(doc),
        "list_docs": lambda: {"active": doc["id"], "docs": [dict(doc)]},
        # 和 Krita 里一样：主线程只取快照，缩放和发送在后台线程
        "snapshot": lambda: strokes["n"],
        "encode": lambda n, max_edge: grab(max_edge),
        "app_version": "test",
        "plugin_version": "0.1.0",
        "on_status": lambda s: print(s, flush=True),
    }
)

# 连上并开始录以后，每 0.9 秒画一笔（停笔够久插件才读画布），共 20 笔
deadline = time.monotonic() + 20
next_stroke = 0.0
while time.monotonic() < deadline:
    lap.tick()
    lap.poll_docs()
    if lap.capturing and strokes["n"] < 20 and time.monotonic() >= next_stroke:
        strokes["n"] += 1
        lap.on_input()
        next_stroke = time.monotonic() + 0.9
    time.sleep(0.02)
