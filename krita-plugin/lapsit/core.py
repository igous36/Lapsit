"""Lapsit Krita 插件的核心逻辑：连录制服务（连不上就把它拉起来）、决定什么时候取图、把画布发过去。

不碰 Krita 和 Qt：Krita 的部分从 env 传进来（见 extension.py），这样能在普通 Python 里测（test/test_core.py）。
所有方法都在 Krita 的主线程里调；网络读线程只往队列里放消息，由 tick() 取出来处理。

什么时候取图（录制服务在 config 里给 pace，见 PACES）：
- 用户在 Krita 里松开鼠标、抬笔、松开按键（落笔、撤销、菜单命令、图层面板里的操作都会有）→ 标记“画面可能变了”；
- 两次之间至少隔录制服务给的 min_interval_ms；
- 读画布要占 Krita 主线程（实测约 30ms），正好碰上落笔那一笔会顿一下。所以除了“帧数优先”，笔按着时不读，
  抬笔后等 quiet 毫秒再读；一直在画、标记超过 defer 毫秒时，抬笔有 gap 毫秒的空当就读，免得快速连画时一直等；
- “帧数优先”笔按着也按间隔读，帧最全；
- 滤镜、变换这类点了之后要算一会儿的操作，最后一次输入后 3 秒再读一次；
- 换了当前文档、刚开始录或刚恢复时马上读一张。
画面没变的帧由录制服务的变化门丢掉，这里不比较画面。

主线程上只做必须在主线程做的那一步（env.snapshot：从 Krita 取合成图），缩放、转格式、发送都在后台线程（env.encode），
不占 Krita 的界面线程。同时最多一张在后台处理。
"""

import json
import queue
import threading

SETTLE_MS = 300

# quiet：抬笔后等多久；defer：标记多久以后改成只等 gap；None 表示和取帧间隔一样；down：笔按着也读
PACES = {
    "smooth": {"quiet": 400, "defer": 4000, "gap": 300, "down": False},
    "balanced": {"quiet": 150, "defer": None, "gap": 60, "down": False},
    "frames": {"quiet": 0, "defer": None, "gap": 0, "down": True},
}
DEFAULT_PACE = "balanced"
FOLLOW_UP_MS = 3000
RETRY_START_MS = 2000
RETRY_MAX_MS = 15000


class Lapsit:
    """env 需要：
    connect(port, on_message) -> 连接对象（有 send_text / send_binary / close），连不上抛异常
    now() -> 毫秒
    active_doc() -> {"id": int, "title": str} 或 None
    list_docs() -> {"active": int|None, "docs": [{"id": int, "title": str}]} 或 None
    snapshot() -> 当前文档的合成图（主线程里调，要快）；encode(snapshot, max_edge) -> (width, height, components, bytes)（后台线程里调）
      或者只给 grab(max_edge) -> (width, height, components, bytes)，在主线程里一次做完（测试用）
    可选：pointer_down() -> 鼠标键或数位笔正按着；spawn(f) 在后台线程里跑 f（默认新开线程）
    app_version, plugin_version, port
    可选：launch_recorder() -> "" 成功，否则原因；remember_recorder_path(path)；on_status(dict)
    """

    def __init__(self, env):
        self.env = env
        self.inbox = queue.Queue()
        self.conn = None
        self.capturing = False
        self.config = {"min_interval_ms": 2000, "max_edge": 3072, "pace": DEFAULT_PACE}
        self.expected_title = None
        self.expected_id = None
        self.retry_ms = RETRY_START_MS
        self.next_connect = 0
        self.dirty = False
        self.dirty_since = None
        self.last_input = None
        self.job = False
        self.last_grab = None
        self.follow_up_at = None
        self.last_active = None
        self.docs_key = None
        self.launch_pending = False
        self.launch_blocked = False
        self.connected_once = False
        self.status = {"connected": False, "capturing": False, "sent": 0, "last_ms": 0, "error": "", "launching": False, "other_doc": False}

    # ---- 状态 ----

    def _report(self):
        self.status["connected"] = self.conn is not None
        self.status["capturing"] = self.capturing
        self.status["launching"] = self.launch_pending
        cb = self.env.get("on_status")
        if cb:
            cb(dict(self.status))

    # ---- 连接 ----

    def _connect(self, now):
        if self.conn is not None:
            return
        try:
            conn = self.env["connect"](self.env["port"], self._on_message_threaded)
        except Exception as e:  # 录制服务没在运行
            self.next_connect = now + self.retry_ms
            self.retry_ms = min(self.retry_ms * 2, RETRY_MAX_MS)
            if not self.launch_pending and not self.launch_blocked:
                self.status["error"] = f"未连接录制服务：{e}"
            if not self.launch_pending and not self.launch_blocked and self.env.get("launch_recorder"):
                self._launch(now)
            self._report()
            return
        self.conn = conn
        self.connected_once = True
        self.retry_ms = RETRY_START_MS
        self.launch_pending = False
        self.launch_blocked = False
        self.status["error"] = ""
        self._send_json({"type": "hello", "app_version": self.env.get("app_version", ""), "plugin_version": self.env.get("plugin_version", "")})
        self.docs_key = None
        self._report_docs()
        self._report()

    def _launch(self, now):
        self.launch_pending = True
        try:
            err = self.env["launch_recorder"]()
        except Exception as e:
            err = str(e) or "未知错误"
        if err:
            self.launch_pending = False
            self.launch_blocked = True
            self.status["error"] = f"启动录制服务失败：{err}"
        else:
            self.status["error"] = ""
            self.next_connect = now + 800
        self._report()

    def launch_recorder(self):
        """面板上手动点“启动录制服务”。"""
        if self.conn is not None or self.launch_pending or not self.env.get("launch_recorder"):
            return
        self.launch_blocked = False
        self._launch(self.env["now"]())

    def _on_message_threaded(self, kind, data):
        self.inbox.put((kind, data))

    def _send_json(self, obj):
        if self.conn is None:
            return False
        try:
            self.conn.send_text(json.dumps(obj, ensure_ascii=False))
            return True
        except Exception:
            self._drop()
            return False

    def _drop(self):
        if self.conn is not None:
            try:
                self.conn.close()
            except Exception:
                pass
        self.conn = None
        self.capturing = False
        self.status["other_doc"] = False
        self.next_connect = self.env["now"]() + self.retry_ms
        self._report()

    def _handle(self, kind, data, now):
        if kind == "job":
            self._job_done(data)
            return
        if kind == "closed":
            self._drop()
            return
        if kind != "text":
            return
        try:
            m = json.loads(data)
        except ValueError:
            return
        t = m.get("type")
        if t == "config":
            for k in ("min_interval_ms", "max_edge"):
                if isinstance(m.get(k), int) and m[k] > 0:
                    self.config[k] = m[k]
            if m.get("pace") in PACES:
                self.config["pace"] = m["pace"]
            path = m.get("recorder_path")
            if path and self.env.get("remember_recorder_path"):
                try:
                    self.env["remember_recorder_path"](path)
                except Exception:
                    pass
        elif t == "state":
            was = self.capturing
            self.capturing = bool(m.get("capturing"))
            self.expected_title = m.get("doc_title") or None
            self.expected_id = m.get("doc_id") if isinstance(m.get("doc_id"), int) else None
            if not self.capturing:
                self.status["other_doc"] = False
            # 刚开始录、刚恢复，或者服务换了要录的文档：先取一张，不用等下一笔
            if self.capturing and (not was or self._is_expected(self._active())):
                self._mark(now, immediate=True)
        self._report()

    # ---- 文档 ----

    def _active(self):
        try:
            return self.env["active_doc"]()
        except Exception:
            return None

    def _is_expected(self, doc):
        if not doc:
            return False
        if self.expected_id is not None and doc.get("id") is not None:
            return doc["id"] == self.expected_id
        if not self.expected_title or not _looks_like_file(self.expected_title):
            # 没保存的画：录制服务只从窗口标题知道是“[未保存]”（跟着界面语言），对不上这边的名字。
            # 窗口标题就是当前激活的这张，照取
            return True
        return _name(self.expected_title) == _name(doc.get("title"))

    def _report_docs(self):
        if self.conn is None:
            return
        try:
            docs = self.env["list_docs"]()
        except Exception:
            return
        if docs is None:
            return
        key = json.dumps(docs, sort_keys=True, ensure_ascii=False)
        if key == self.docs_key:
            return
        if self._send_json({"type": "documents", "active": docs.get("active"), "docs": docs.get("docs", [])}):
            self.docs_key = key

    # ---- 取图 ----

    def on_input(self):
        """用户在 Krita 里松开鼠标、抬笔或松开按键。"""
        now = self.env["now"]()
        self.last_input = now
        self._mark(now)

    def _mark(self, now, immediate=False):
        if not self.capturing:
            return
        if immediate:
            # 开始录、换了文档：不用等一笔画完，也不用补读
            self.dirty_since = now - SETTLE_MS
        else:
            # 从这一轮第一次输入算起等 300ms，后面接着画不往后推（一直在画也照样按间隔取）
            if not self.dirty:
                self.dirty_since = now
            self.follow_up_at = now + FOLLOW_UP_MS
        self.dirty = True

    def _pointer_down(self):
        f = self.env.get("pointer_down")
        try:
            return bool(f and f())
        except Exception:
            return False

    def _due(self, now):
        if not self.capturing or self.conn is None or self.job:
            return False
        if self.last_grab is not None and now - self.last_grab < self.config["min_interval_ms"]:
            return False
        pace = PACES.get(self.config.get("pace"), PACES[DEFAULT_PACE])
        if self._pointer_down():
            if not pace["down"]:
                return False
            # 帧数优先：笔按着也读，一笔很长时也按间隔出帧
            self._mark(now)
            self.dirty_since = min(self.dirty_since, now - pace["quiet"])
        since_input = now - self.last_input if self.last_input is not None else None
        quiet = pace["quiet"]
        defer = pace["defer"] if pace["defer"] is not None else self.config["min_interval_ms"]
        if self.dirty:
            if now - self.dirty_since < min(SETTLE_MS, max(quiet, 100)) and not pace["down"]:
                return False
            if since_input is None or since_input >= quiet:
                return True
            # 一直在画：标记够久了，抓住两笔之间的空当
            return now - self.dirty_since >= defer and since_input >= pace["gap"]
        if self.follow_up_at is not None and now >= self.follow_up_at:
            return since_input is None or since_input >= quiet
        return False

    def _grab(self, now):
        self.dirty = False
        if self.follow_up_at is not None and now >= self.follow_up_at:
            self.follow_up_at = None
        doc = self._active()
        if not doc:
            return
        # 录制服务要的不是当前这张（用户切到了别的画布）：不发，免得混进别的作品
        if not self._is_expected(doc):
            if not self.status["other_doc"]:
                self.status["other_doc"] = True
                self._report()
            return
        self.status["other_doc"] = False
        if "snapshot" in self.env:
            self._grab_async(doc)
            return
        t0 = self.env["now"]()
        try:
            width, height, components, data = self.env["grab"](self.config["max_edge"])
        except Exception as e:
            self.status["error"] = f"读取画布失败：{e}"
            self.last_grab = self.env["now"]()
            self._report()
            return
        header = {"type": "frame", "width": width, "height": height, "components": components, "doc_id": doc.get("id"), "doc_title": doc.get("title")}
        if not self._send_json(header):
            return
        try:
            self.conn.send_binary(data)
        except Exception:
            self._drop()
            return
        end = self.env["now"]()
        self.last_grab = end
        self.status["sent"] += 1
        self.status["last_ms"] = end - t0
        self.status["error"] = ""
        self._report()

    def _grab_async(self, doc):
        t0 = self.env["now"]()
        try:
            snap = self.env["snapshot"]()
        except Exception as e:
            self.status["error"] = f"读取画布失败：{e}"
            self.last_grab = self.env["now"]()
            self._report()
            return
        t_main = self.env["now"]() - t0
        conn, max_edge = self.conn, self.config["max_edge"]
        self.job = True
        self.last_grab = self.env["now"]()

        def work():
            try:
                width, height, components, data = self.env["encode"](snap, max_edge)
                header = {"type": "frame", "width": width, "height": height, "components": components, "doc_id": doc.get("id"), "doc_title": doc.get("title")}
                text = json.dumps(header, ensure_ascii=False)
                if hasattr(conn, "send_frame"):
                    conn.send_frame(text, data)
                else:
                    conn.send_text(text)
                    conn.send_binary(data)
                self.inbox.put(("job", (None, t_main)))
            except Exception as e:  # 连接断了，或者转换出错
                self.inbox.put(("job", (str(e) or "未知错误", t_main)))

        spawn = self.env.get("spawn") or (lambda f: threading.Thread(target=f, name="lapsit-encode", daemon=True).start())
        spawn(work)

    def _job_done(self, result):
        err, t_main = result
        self.job = False
        if err:
            self.status["error"] = f"发送画面失败：{err}"
        else:
            self.status["sent"] += 1
            self.status["last_ms"] = t_main
            self.status["error"] = ""
        self._report()

    # ---- 主循环 ----

    def tick(self):
        """Krita 主线程里的定时器每 100ms 调一次。"""
        now = self.env["now"]()
        while True:
            try:
                kind, data = self.inbox.get_nowait()
            except queue.Empty:
                break
            self._handle(kind, data, now)
        if self.conn is None:
            if now >= self.next_connect:
                self._connect(now)
            return
        doc = self._active()
        active = doc.get("id") if doc else None
        if active != self.last_active:
            self.last_active = active
            if doc:
                self._mark(now, immediate=True)
        if self._due(now):
            self._grab(now)

    def poll_docs(self):
        """每秒一次：打开的文档有变化（开、关、切换、另存为改名）就报给录制服务。"""
        self._report_docs()

    def shutdown(self):
        if self.conn is not None:
            try:
                self.conn.close()
            except Exception:
                pass
            self.conn = None


def _looks_like_file(s):
    stem, dot, ext = _name(s).rpartition(".")
    return bool(dot and stem.strip() and 1 <= len(ext) <= 5 and ext.isalnum())


def _name(s):
    return (s or "").strip().strip("*").strip().lower()


def fit_size(width, height, max_edge):
    """长边缩到不超过 max_edge，保持比例。原图不超过时原样返回。"""
    if max_edge <= 0 or max(width, height) <= max_edge:
        return width, height
    s = max_edge / max(width, height)
    return max(1, round(width * s)), max(1, round(height * s))
