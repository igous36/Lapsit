// Lapsit Photoshop plugin core logic

const OPEN = 1;

function documentName(s) {
  if (!s) return "";
  let t = String(s).trim().replace(/^\*+|\*+$/g, "").trim();
  const at = t.indexOf(" @ ");
  if (at >= 0) t = t.slice(0, at);
  return t.trim().toLowerCase();
}

function sameDoc(expected, title) {
  const a = documentName(expected);
  const b = documentName(title);
  return !a || !b || a === b;
}

function pyramidSize(width, height, maxEdge) {
  if (!(maxEdge > 0) || !(width > 0) || !(height > 0)) return null;
  let d = 1;
  while (Math.max(width, height) / d > maxEdge) d *= 2;
  if (d === 1) return null;
  return { width: Math.ceil(width / d), height: Math.ceil(height / d) };
}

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
  let launchPending = false;
  let launchBlocked = false;
  let expectedDoc = null;
  let expectedId = null;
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
    if (ws) return;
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
    onEdit() {
      markDirty();
    },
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
