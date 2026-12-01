// UXP 入口：把 Photoshop 的接口接到 lapsit.js 上，再把状态显示在面板里。

const { app, core, action, imaging } = require("photoshop");
const uxp = require("uxp");
const { createLapsit } = require("./lapsit.js");

const PLUGIN_VERSION = "0.1.0";
const SERVICE_URL = "ws://127.0.0.1:47810";

function activeDoc() {
  let d;
  try {
    d = app.activeDocument;
  } catch (e) {
    return null;
  }
  if (!d) return null;
  let historyId = null;
  try {
    historyId = d.activeHistoryState ? d.activeHistoryState.id : null;
  } catch (e) {
    historyId = null;
  }
  return { id: d.id, title: d.title, width: d.width, height: d.height, historyId };
}

// 取整张画布的合成图（不含界面），长边缩到 maxEdge，转成 sRGB 8 位
async function grabPixels(doc, maxEdge) {
  let out = null;
  await core.executeAsModal(
    async () => {
      const opts = { documentID: doc.id, componentSize: 8, colorSpace: "RGB", colorProfile: "sRGB IEC61966-2.1" };
      const scale = Math.min(1, maxEdge / Math.max(doc.width, doc.height));
      if (scale < 1) {
        opts.targetSize = { width: Math.max(1, Math.round(doc.width * scale)), height: Math.max(1, Math.round(doc.height * scale)) };
      }
      const res = await imaging.getPixels(opts);
      const img = res.imageData;
      try {
        const data = await img.getData({ chunky: true });
        out = { width: img.width, height: img.height, components: img.components, data };
      } finally {
        img.dispose();
      }
    },
    { commandName: "Lapsit 读取画布" }
  );
  if (!out) throw new Error("没有取到画布");
  return out;
}

function render(s) {
  const set = (id, text, cls) => {
    const el = document.getElementById(id);
    if (!el) return;
    el.textContent = text;
    if (cls !== undefined) el.className = cls;
  };
  set("conn", s.connected ? "已连接录制服务" : "未连接录制服务", s.connected ? "ok" : "muted");
  set("state", !s.connected ? "录制服务未运行时，不读取画布。" : s.capturing ? "录制中" : "待机（未录制或已暂停）", s.capturing ? "rec" : "muted");
  set("stats", s.sent > 0 ? `已发送 ${s.sent} 帧，上一次读取耗时 ${s.lastMs} ms` : "");
  set("error", s.error ? `上一次读取失败：${s.error}` : "");
}

const lapsit = createLapsit({
  WebSocket,
  url: SERVICE_URL,
  now: () => Date.now(),
  setTimeout: (f, ms) => setTimeout(f, ms),
  setInterval: (f, ms) => setInterval(f, ms),
  activeDoc,
  grabPixels,
  psVersion: (uxp.host && uxp.host.version) || "",
  pluginVersion: PLUGIN_VERSION,
  onStatus: render,
});

try {
  action.addNotificationListener(["historyStateChanged"], () => lapsit.onEdit());
} catch (e) {
  // 通知收不到也没关系，lapsit.js 每秒还会看一次历史记录
}

try {
  uxp.entrypoints.setup({ panels: { status: { show() { render(lapsit.status()); } } } });
} catch (e) {
  // 面板接口在旧版本上可能不同，不影响后台读取
}

lapsit.start();
