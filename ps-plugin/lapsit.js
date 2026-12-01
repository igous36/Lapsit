// Lapsit 插件的核心逻辑：连录制服务、决定什么时候取图、把画布发过去。
// 不直接碰 Photoshop，PS 相关的部分从 env 传进来（见 index.js），这样能在 Node 里测。

const OPEN = 1;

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
  const status = { connected: false, capturing: false, sent: 0, lastMs: 0, error: "" };

  function report() {
    status.connected = !!ws && ws.readyState === OPEN;
    status.capturing = capturing;
    if (env.onStatus) env.onStatus({ ...status });
  }

  function sendJson(obj) {
    if (ws && ws.readyState === OPEN) ws.send(JSON.stringify(obj));
  }

  function connect() {
    let sock;
    try {
      sock = new env.WebSocket(env.url);
    } catch (e) {
      status.error = `连接失败：${(e && e.message) || e}`;
      report();
      retry();
      return;
    }
    ws = sock;
    sock.binaryType = "arraybuffer";
    sock.onopen = () => {
      retryMs = 2000;
      status.error = "";
      sendJson({ type: "hello", ps_version: env.psVersion, plugin_version: env.pluginVersion });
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
      } else if (m.type === "state") {
        const was = capturing;
        capturing = !!m.capturing;
        // 刚开始录或刚恢复：先取一张，不用等下一笔
        if (capturing && !was) {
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
    status() {
      return { ...status };
    },
  };
}

if (typeof module !== "undefined" && module.exports) {
  module.exports = { createLapsit, pyramidSize };
}
