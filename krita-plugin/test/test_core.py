"""core.Lapsit 的节奏和协议，用假时钟、假连接测。运行：python -m unittest discover -s krita-plugin/test"""

import json
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lapsit.core import Lapsit, fit_size  # noqa: E402


class FakeConn:
    def __init__(self):
        self.texts = []
        self.binaries = []
        self.closed = False

    def send_text(self, t):
        self.texts.append(json.loads(t))

    def send_binary(self, b):
        self.binaries.append(b)

    def close(self):
        self.closed = True


class World:
    def __init__(self):
        self.t = 0
        self.up = True
        self.conn = None
        self.on_message = None
        self.doc = {"id": 7, "title": "cat.kra"}
        self.docs = [self.doc]
        self.grabs = 0
        self.launched = 0
        self.launch_result = ""
        self.remembered = None

    def env(self):
        def connect(port, on_message):
            if not self.up:
                raise ConnectionRefusedError("refused")
            self.conn = FakeConn()
            self.on_message = on_message
            return self.conn

        def grab(max_edge):
            self.grabs += 1
            return 2, 1, 4, b"\x01\x02\x03\xff" * 2

        def launch():
            self.launched += 1
            return self.launch_result

        return {
            "connect": connect,
            "port": 47811,
            "now": lambda: self.t,
            "active_doc": lambda: dict(self.doc) if self.doc else None,
            "list_docs": lambda: {"active": self.doc["id"] if self.doc else None, "docs": [dict(d) for d in self.docs]},
            "grab": grab,
            "app_version": "5.2.9",
            "plugin_version": "0.1.0",
            "launch_recorder": launch,
            "remember_recorder_path": lambda p: setattr(self, "remembered", p),
        }

    def send(self, obj):
        self.on_message("text", json.dumps(obj))

    def run(self, lapsit, ms, step=100):
        end = self.t + ms
        while self.t < end:
            self.t += step
            lapsit.tick()

    def frames(self):
        return [m for m in self.conn.texts if m["type"] == "frame"]


def started(world, capturing=True, pace="smooth", env=None, **state):
    lap = Lapsit(env or world.env())
    lap.tick()
    world.send({"type": "config", "min_interval_ms": 2000, "max_edge": 3072, "pace": pace, "recorder_path": "C:\\L\\lapsit-recorder.exe"})
    world.send({"type": "state", "capturing": capturing, **state})
    lap.tick()
    return lap


class CoreTest(unittest.TestCase):
    def test_hello_documents_and_recorder_path(self):
        w = World()
        lap = started(w, capturing=False)
        self.assertEqual(w.conn.texts[0], {"type": "hello", "app_version": "5.2.9", "plugin_version": "0.1.0"})
        self.assertEqual(w.conn.texts[1], {"type": "documents", "active": 7, "docs": [{"id": 7, "title": "cat.kra"}]})
        self.assertEqual(w.remembered, "C:\\L\\lapsit-recorder.exe")
        # 文档列表没变不再报，变了再报
        lap.poll_docs()
        self.assertEqual(len([m for m in w.conn.texts if m["type"] == "documents"]), 1)
        w.docs = [w.doc, {"id": 8, "title": "未保存画布 1"}]
        lap.poll_docs()
        self.assertEqual(w.conn.texts[-1]["docs"][1], {"id": 8, "title": "未保存画布 1"})

    def test_first_frame_on_start_then_throttled(self):
        w = World()
        lap = started(w, doc_title="cat.kra", doc_id=7)
        w.run(lap, 100)
        self.assertEqual(len(w.frames()), 1, "开始录马上取一张")
        f = w.frames()[0]
        self.assertEqual((f["width"], f["height"], f["components"], f["doc_id"], f["doc_title"]), (2, 1, 4, 7, "cat.kra"))
        self.assertEqual(w.conn.binaries[0], b"\x01\x02\x03\xff" * 2)
        # 一直在画、两笔之间只空 200ms：不读（会卡正在画的那一笔）
        for _ in range(15):
            lap.on_input()
            w.run(lap, 200)
        self.assertEqual(len(w.frames()), 1)
        # 停手：最后一笔之后 400ms 内不读（循环里已经过了 200ms），之后读一次，3 秒后再补读一次
        w.run(lap, 100)
        self.assertEqual(len(w.frames()), 1)
        w.run(lap, 200)
        self.assertEqual(len(w.frames()), 2)
        w.run(lap, 3000)
        self.assertEqual(len(w.frames()), 3, "最后一次输入后 3 秒补读一次")
        w.run(lap, 10000)
        self.assertEqual(len(w.frames()), 3, "没有新输入就不再读")

    def test_balanced_fast_drawing_keeps_interval(self):
        w = World()
        lap = started(w, pace="balanced", doc_title="cat.kra", doc_id=7)
        w.run(lap, 3000)
        n = len(w.frames())
        # 快速连画：每笔之间只空 100ms，10 秒里还是大约每 2 秒一帧
        for _ in range(40):
            lap.on_input()
            w.run(lap, 100)
            w.t += 150  # 按着笔画 150ms（这段时间不 tick 也一样，笔按着时不读）
        got = len(w.frames()) - n
        self.assertTrue(4 <= got <= 6, got)
        # 停笔：0.15 秒后就读
        lap.on_input()
        w.t = max(w.t, lap.last_grab + 2000)
        lap.last_input = w.t
        w.run(lap, 100)
        m = len(w.frames())
        w.run(lap, 100)
        self.assertEqual(len(w.frames()), m + 1)

    def test_frames_pace_reads_while_pointer_down(self):
        w = World()
        down = {"v": False}
        env = w.env()
        env["pointer_down"] = lambda: down["v"]
        lap = started(w, pace="frames", env=env, doc_title="cat.kra", doc_id=7)
        w.run(lap, 3000)
        n = len(w.frames())
        # 一笔按着画 10 秒：照样每 2 秒一帧
        down["v"] = True
        w.run(lap, 10000)
        self.assertTrue(4 <= len(w.frames()) - n <= 5, len(w.frames()) - n)
        # 平衡档笔按着不读
        w2 = World()
        env2 = w2.env()
        env2["pointer_down"] = lambda: True
        lap2 = started(w2, pace="balanced", env=env2)
        w2.run(lap2, 10000)
        self.assertEqual(w2.frames(), [])

    def test_long_continuous_drawing_uses_gaps(self):
        w = World()
        lap = started(w, doc_title="cat.kra", doc_id=7)
        w.run(lap, 3000)
        n = len(w.frames())
        # 一直画，每笔之间空 350ms：过了 4 秒才在空当里读，之后照常按间隔
        for _ in range(30):
            lap.on_input()
            w.run(lap, 350)
        got = len(w.frames()) - n
        self.assertTrue(2 <= got <= 7, got)

    def test_never_while_pointer_down(self):
        w = World()
        down = {"v": True}
        env = w.env()
        env["pointer_down"] = lambda: down["v"]
        lap = Lapsit(env)
        lap.tick()
        w.send({"type": "state", "capturing": True})
        w.run(lap, 5000)
        self.assertEqual(w.frames(), [], "笔按着不读，连开始时那张也等松开")
        down["v"] = False
        w.run(lap, 100)
        self.assertEqual(len(w.frames()), 1)

    def test_async_snapshot_and_encode(self):
        w = World()
        env = w.env()
        del env["grab"]
        jobs = []
        env["snapshot"] = lambda: "IMG"
        env["encode"] = lambda snap, edge: (3, 1, 4, snap.encode() * 4)
        env["spawn"] = jobs.append
        lap = Lapsit(env)
        lap.tick()
        w.send({"type": "state", "capturing": True})
        w.run(lap, 100)
        self.assertEqual(len(jobs), 1, "主线程只取快照，其余交给后台")
        self.assertEqual(w.frames(), [])
        w.run(lap, 5000)
        self.assertEqual(len(jobs), 1, "上一张没处理完不取下一张")
        jobs[0]()
        w.run(lap, 100)
        self.assertEqual(len(w.frames()), 1)
        self.assertEqual(w.conn.binaries[0], b"IMGIMGIMGIMG")
        self.assertEqual(lap.status["sent"], 1)

    def test_waits_for_stroke_to_settle(self):
        w = World()
        lap = started(w, doc_title="cat.kra", doc_id=7)
        w.run(lap, 3000)
        n = len(w.frames())
        lap.on_input()
        w.run(lap, 300)
        self.assertEqual(len(w.frames()), n)
        w.run(lap, 200)
        self.assertEqual(len(w.frames()), n + 1)

    def test_no_frames_when_paused_or_other_document(self):
        w = World()
        lap = started(w, capturing=False)
        lap.on_input()
        w.run(lap, 5000)
        self.assertEqual(w.frames(), [])
        w.send({"type": "state", "capturing": True, "doc_title": "dog.kra", "doc_id": 9})
        w.run(lap, 5000)
        self.assertEqual(w.frames(), [])
        self.assertEqual(w.grabs, 0, "别的画布连读都不读")
        self.assertTrue(lap.status["other_doc"])
        # 切到要录的那张：马上取一张
        w.doc = {"id": 9, "title": "dog.kra"}
        w.run(lap, 100)
        self.assertEqual(len(w.frames()), 1)
        self.assertFalse(lap.status["other_doc"])

    def test_matches_by_name_without_id(self):
        w = World()
        lap = started(w, doc_title="Cat.kra *")
        w.run(lap, 200)
        self.assertEqual(len(w.frames()), 1)

    def test_unsaved_title_from_window_accepts_active_doc(self):
        w = World()
        w.doc = {"id": 8, "title": "未保存画布 1"}
        lap = started(w, doc_title="[未保存]")
        w.run(lap, 200)
        self.assertEqual(len(w.frames()), 1)
        # 有文件名的就得对上
        w2 = World()
        lap2 = started(w2, doc_title="dog.kra")
        w2.run(lap2, 2000)
        self.assertEqual(w2.frames(), [])

    def test_launches_recorder_once_and_reconnects(self):
        w = World()
        w.up = False
        lap = Lapsit(w.env())
        lap.tick()
        self.assertEqual(w.launched, 1)
        self.assertTrue(lap.status["launching"])
        w.run(lap, 5000)
        self.assertEqual(w.launched, 1, "拉起后连上之前不再拉")
        w.up = True
        w.run(lap, 16000)
        self.assertTrue(lap.status["connected"])
        # 断开后重连，不再拉起
        w.on_message("closed", None)
        lap.tick()
        self.assertFalse(lap.status["connected"])
        w.run(lap, 3000)
        self.assertTrue(lap.status["connected"])
        self.assertEqual(w.launched, 1)

    def test_launch_failure_stops_auto_launch(self):
        w = World()
        w.up = False
        w.launch_result = "录制服务位置未知"
        lap = Lapsit(w.env())
        w.run(lap, 20000)
        self.assertEqual(w.launched, 1)
        self.assertIn("录制服务位置未知", lap.status["error"])
        lap.launch_recorder()
        self.assertEqual(w.launched, 2, "面板上手动点还能再试")

    def test_grab_error_is_reported(self):
        w = World()
        env = w.env()

        def bad(_):
            raise RuntimeError("没有打开的文档")

        env["grab"] = bad
        lap = Lapsit(env)
        lap.tick()
        w.send({"type": "state", "capturing": True})
        w.run(lap, 300)
        self.assertIn("没有打开的文档", lap.status["error"])
        self.assertEqual(w.frames(), [])

    def test_fit_size(self):
        self.assertEqual(fit_size(6000, 4000, 3072), (3072, 2048))
        self.assertEqual(fit_size(1000, 3000, 3072), (1000, 3000))
        self.assertEqual(fit_size(4000, 3, 3072), (3072, 2))


if __name__ == "__main__":
    unittest.main()
