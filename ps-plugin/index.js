// UXP 入口：把 Photoshop 的接口接到 lapsit.js 上，再把状态显示在面板里。

const { app, core, action, imaging } = require("photoshop");
const uxp = require("uxp");
const { createLapsit, pyramidSize } = require("./lapsit.js");

const PLUGIN_VERSION = "0.1.2";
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

// PS 里打开的所有文档和当前激活的那个
function listDocs() {
  let docs = [];
  try {
    docs = Array.from(app.documents || []).map((d) => ({ id: d.id, title: d.title }));
  } catch (e) {
    return null;
  }
  let active = null;
  try {
    active = app.activeDocument ? app.activeDocument.id : null;
  } catch (e) {
    active = null;
  }
  return { active, docs };
}

// 取整张画布的合成图（不含界面），长边不超过 maxEdge，转成 sRGB 8 位
async function grabPixels(doc, maxEdge) {
  let out = null;
  await core.executeAsModal(
    async () => {
      const opts = { documentID: doc.id, componentSize: 8, colorSpace: "RGB", colorProfile: "sRGB IEC61966-2.1" };
      const size = pyramidSize(doc.width, doc.height, maxEdge);
      if (size) opts.targetSize = size;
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
  if (!out) throw new Error("未能读取画布");
  return out;
}

// 录制服务 exe 的位置：录制服务每次连上都会告诉插件，存在插件的数据目录；
// 第一次还没连上过时，用安装脚本写在插件目录里的 recorder.json
const RECORDER_FILE = "recorder.json";

async function readRecorderPath() {
  const fs = uxp.storage.localFileSystem;
  for (const getFolder of [() => fs.getDataFolder(), () => fs.getPluginFolder()]) {
    try {
      const folder = await getFolder();
      const entry = await folder.getEntry(RECORDER_FILE);
      const saved = JSON.parse(await entry.read());
      if (saved && saved.path) return saved.path;
    } catch (e) {
      // 没有这个文件，看下一个
    }
  }
  return null;
}

async function rememberRecorderPath(path) {
  const folder = await uxp.storage.localFileSystem.getDataFolder();
  const file = await folder.createFile(RECORDER_FILE, { overwrite: true });
  await file.write(JSON.stringify({ path }));
}

// PS 第一次会弹系统确认框，用户可以选择记住
async function launchRecorder() {
  const path = await readRecorderPath();
  if (!path) return "录制服务位置未知，请手动运行一次 lapsit-recorder.exe";
  return await uxp.shell.openPath(path, "启动 Lapsit 录制服务以在后台录制延时视频。Photoshop 关闭后录制服务将自动退出。");
}

function render(s) {
  const set = (id, text, cls) => {
    const el = document.getElementById(id);
    if (!el) return;
    el.textContent = text;
    if (cls !== undefined) el.className = cls;
  };
  set("conn", s.connected ? "已连接录制服务" : "未连接录制服务", s.connected ? "ok" : "muted");
  const idle = s.launching ? "正在启动录制服务…" : "未连接时不读取画布。";
  // 多开文档窗口时，用户切到别的画布：那张画不归这次录制，插件不取图
  const stateText = !s.connected
    ? idle
    : !s.capturing
      ? "待机（未录制或已暂停）"
      : s.otherDoc
        ? "录制中 · 当前画布不在录制范围内"
        : "录制中";
  set("state", stateText, s.capturing && !s.otherDoc ? "rec" : "muted");
  const button = document.getElementById("launch");
  if (button) button.style.display = s.connected || s.launching ? "none" : "";
  set("stats", s.sent > 0 ? `已发送 ${s.sent} 帧 · 上次读取耗时 ${s.lastMs} ms` : "");
  set("error", s.error || "");
}

const lapsit = createLapsit({
  WebSocket,
  url: SERVICE_URL,
  now: () => Date.now(),
  setTimeout: (f, ms) => setTimeout(f, ms),
  setInterval: (f, ms) => setInterval(f, ms),
  activeDoc,
  listDocs,
  grabPixels,
  psVersion: (uxp.host && uxp.host.version) || "",
  pluginVersion: PLUGIN_VERSION,
  onStatus: render,
  launchRecorder,
  rememberRecorderPath,
});

try {
  document.getElementById("launch").addEventListener("click", () => lapsit.launchRecorder());
} catch (e) {
  // 面板还没加载时没有按钮
}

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
