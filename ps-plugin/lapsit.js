// Lapsit 插件的核心逻辑：连录制服务（连不上就把它拉起来）、决定什么时候取图、把画布发过去。
// 不直接碰 Photoshop，PS 相关的部分从 env 传进来（见 index.js），这样能在 Node 里测。

const OPEN = 1;

/**
 * 标题里的文档名：PS 窗口标题是 `sea.psd @ 33% (RGB/8) *`，`document.title` 只有 `sea.psd`。
 * 去掉缩放、图层信息和未保存的星号，只留认作品用的那部分。
 */
function documentName(s) {
  if (!s) return "";
  let t = String(s).trim().replace(/^\*+|\*+$/g, "").trim();
  const at = t.indexOf(" @ ");
  if (at >= 0) t = t.slice(0, at);
  return t.trim().toLowerCase();
}

/** 是不是正在录的那张画。没指定文档（老版本录制服务）时不限制。 */
function sameDoc(expected, title) {
  const a = documentName(expected);
  const b = documentName(title);
  return !a || !b || a === b;
}

/**
 * 读画布时请求的尺寸：不超过 maxEdge 的最大一层 PS 缩略层级（每层长宽各减半，向上取整）。
 * 正好是一层时 PS 直接给缓存好的平滑缩略图；随便给个尺寸它会从相邻层再缩放，笔画边缘出锯齿。
 * 返回 null 表示原尺寸就不超过 maxEdge，不用缩。
 */
function pyramidSize(width, height, maxEdge) {
  if (!(maxEdge > 0) || !(width > 0) || !(height > 0)) return null;
  let d = 1;
  while (Math.max(width, height) / d > maxEdge) d *= 2;
  if (d === 1) return null;
  return { width: Math.ceil(width / d), height: Math.ceil(height / d) };
}

/**
 * @param {object} env
 * @param {Function} env.WebSocket  WebSocket 构造函数
 * @param {string} env.url          录制服务地址
 * @param {() => number} env.now
 * @param {Function} env.setTimeout
 * @param {Function} env.setInterval
 * @param {() => ({id:number,title:string,width:number,height:number,historyId:any}|null)} env.activeDoc
 * @param {(doc:object, maxEdge:number) => Promise<{width:number,height:number,components:number,data:Uint8Array}>} env.grabPixels
 * @param {string} env.psVersion
 * @param {string} env.pluginVersion
 * @param {(status:object) => void} [env.onStatus]
 * @param {() => Promise<string>} [env.launchRecorder]  启动录制服务；成功返回 ""，否则返回原因
 * @param {(path:string) => any} [env.rememberRecorderPath]  记下录制服务 exe 的位置，下次用它启动
 * @param {() => ({active:number|null, docs:{id:number,title:string}[]})} [env.listDocs]  PS 里打开的文档，报给录制服务供用户选录哪几张
 */
function createLapsit(env) {
  let ws = null;
  let capturing = false;
  let config = { min_interval_ms: 2000, max_edge: 3072 };
  let retryMs = 2000;
  let lastGrab = -Infinity;
  let timer = null;
  let busy = false;
  let dirty = false;
  let retriesLeft = 2;
  let lastKey = null;
  // 连不上时自动拉起录制服务：拉起后在连上之前不再拉；启动失败或用户拒绝后不再自动拉，等面板上手动点
  let launchPending = false;
  let launchBlocked = false;
  // 录制服务正在录的文档（`state` 消息里的 doc_title / doc_id）：只取这张画，切到别的画布时不发帧。
  // 有 ID 时按 ID 认（同名文件、另存为都不会认错），老版本录制服务只给名字
  let expectedDoc = null;
  let expectedId = null;
  // 上一次报给录制服务的文档列表，变了才再报
  let docsKey = null;
  const status = { connected: false, capturing: false, sent: 0, lastMs: 0, error: "", launching: false, otherDoc: false };

  function report() {
    status.connected = !!ws && ws.readyState === OPEN;
    status.capturing = capturing;
    status.launching = launchPending;
    if (env.onStatus) env.onStatus({ ...status });
  }

  async function launch() {
    launchPending = true;
    report();
    let err;
    try {
      err = await env.launchRecorder();
    } catch (e) {
      err = (e && e.message) || String(e);
    }
    if (err) {
      launchPending = false;
      launchBlocked = true;
      status.error = `启动录制服务失败：${err}`;
    } else {
      status.error = "";
      retryMs = 2000;
      env.setTimeout(connect, 800);
    }
    report();
  }

  function connectFailed() {
    if (env.launchRecorder && !launchPending && !launchBlocked) launch();
  }

  function sendJson(obj) {
    if (ws && ws.readyState === OPEN) ws.send(JSON.stringify(obj));
  }

  function connect() {
    if (ws) return; // 正在连或已经连上（重试和启动后的连接可能撞在一起）
    let sock;
    try {
      sock = new env.WebSocket(env.url);
    } catch (e) {
      status.error = `连接失败：${(e && e.message) || e}`;
      report();
      retry();
      connectFailed();
      return;
    }
    ws = sock;
    let opened = false;
    sock.binaryType = "arraybuffer";
    sock.onopen = () => {
      opened = true;
      retryMs = 2000;
      launchPending = false;
      launchBlocked = false;
      status.error = "";
      sendJson({ type: "hello", ps_version: env.psVersion, plugin_version: env.pluginVersion });
      docsKey = null;
      reportDocs();
      report();
    };
    sock.onmessage = (ev) => {
      let m;
      try {
        m = JSON.parse(ev.data);
      } catch (e) {
        return;
      }
      if (m.type === "config") {
        config = { ...config, ...m };
        if (m.recorder_path && env.rememberRecorderPath) {
          Promise.resolve()
            .then(() => env.rememberRecorderPath(m.recorder_path))
            .catch(() => {});
        }
      } else if (m.type === "state") {
        const was = capturing;
        capturing = !!m.capturing;
        expectedDoc = m.doc_title || null;
        expectedId = typeof m.doc_id === "number" ? m.doc_id : null;
        if (!capturing) status.otherDoc = false;
        // 刚开始录、刚恢复，或者服务换了要录的文档（用户选了另一个窗口）：先取一张，不用等下一笔
        if (capturing && (!was || matchesActiveDoc())) {
          lastKey = null;
          markDirty();
        }
      }
      report();
    };
    sock.onclose = () => {
      if (ws !== sock) return;
      ws = null;
      capturing = false;
      report();
      retry();
      // 没连上过：录制服务多半没在运行（PS 刚启动，或者它崩了）
      if (!opened) connectFailed();
    };
    sock.onerror = () => {};
  }

  function retry() {
    env.setTimeout(connect, retryMs);
    retryMs = Math.min(retryMs * 2, 15000);
  }

  function keyOf(doc) {
    return doc ? `${doc.id}:${doc.historyId}` : null;
  }

  /** 是不是录制服务要的那张画。 */
  function isExpected(doc) {
    if (expectedId !== null && doc.id !== undefined && doc.id !== null) return doc.id === expectedId;
    return sameDoc(expectedDoc, doc.title);
  }

  function matchesActiveDoc() {
    try {
      const doc = env.activeDoc();
      return !!doc && isExpected(doc);
    } catch (e) {
      return false;
    }
  }

  // 打开的文档有变化（开、关、切换、另存为改名）就报给录制服务，界面上据此让用户选录哪几张
  function reportDocs() {
    if (!env.listDocs || !ws || ws.readyState !== OPEN) return;
    let list;
    try {
      list = env.listDocs();
    } catch (e) {
      return;
    }
    if (!list) return;
    const key = JSON.stringify(list);
    if (key === docsKey) return;
    docsKey = key;
    sendJson({ type: "documents", active: list.active, docs: list.docs });
  }

  function markDirty() {
    if (!capturing) return;
    dirty = true;
    retriesLeft = 2;
    schedule();
  }

  // 至少隔 min_interval_ms 取一次；每次至少等 300ms，让一笔画完、连续的操作合成一次
  function schedule() {
    if (timer) return;
    const wait = Math.max(300, lastGrab + config.min_interval_ms - env.now());
    timer = env.setTimeout(async () => {
      timer = null;
      if (!dirty || !capturing) return;
      if (busy) {
        schedule();
        return;
      }
      dirty = false;
      await grab();
      if (dirty) schedule();
    }, wait);
  }

  async function grab() {
    const doc = env.activeDoc();
    if (!doc || !ws || ws.readyState !== OPEN) return;
    lastKey = keyOf(doc);
    // 多开文档窗口时 `activeDocument` 会跟着用户切画布：不是正在录的那张就不发，
    // 否则别的画布的帧会混进同一张作品里
    if (!isExpected(doc)) {
      status.otherDoc = true;
      report();
      return;
    }
    status.otherDoc = false;
    busy = true;
    const t0 = env.now();
    try {
      const img = await env.grabPixels(doc, config.max_edge);
      if (!ws || ws.readyState !== OPEN || !capturing) return;
      sendJson({ type: "frame", width: img.width, height: img.height, components: img.components, doc_id: doc.id, doc_title: doc.title });
      const d = img.data;
      const buf = d.byteOffset === 0 && d.byteLength === d.buffer.byteLength ? d.buffer : d.slice().buffer;
      ws.send(buf);
      status.sent += 1;
      status.lastMs = env.now() - t0;
      status.error = "";
    } catch (e) {
      // 比如 PS 正弹着对话框：过一会儿再试，最多两次，之后等下一笔
      status.error = `读取画布失败：${(e && e.message) || e}`;
      if (retriesLeft > 0) {
        retriesLeft -= 1;
        dirty = true;
      }
    } finally {
      lastGrab = env.now();
      busy = false;
      report();
    }
  }

  // 兜底：有的操作不发历史通知，每秒看一眼当前文档和历史记录变没变
  function poll() {
    reportDocs();
    if (!capturing) return;
    let doc = null;
    try {
      doc = env.activeDoc();
    } catch (e) {
      return;
    }
    const k = keyOf(doc);
    if (k !== lastKey) {
      lastKey = k;
      if (doc) markDirty();
    }
  }

  return {
    start() {
      connect();
      env.setInterval(poll, 1000);
      report();
    },
    /** PS 的历史记录变了（画了一笔、撤销等）。 */
    onEdit() {
      markDirty();
    },
    /** 面板上手动点“启动录制服务”。 */
    launchRecorder() {
      if (!env.launchRecorder || launchPending || (ws && ws.readyState === OPEN)) return;
      launchBlocked = false;
      launch();
    },
    status() {
      return { ...status };
    },
  };
}

if (typeof module !== "undefined" && module.exports) {
  module.exports = { createLapsit, pyramidSize };
}
