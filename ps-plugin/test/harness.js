// 用 Node 自带的 WebSocket 扮演 PS 里的插件，连真的录制服务（crates/lapsit-recorder/tests/plugin_js.rs 里起的）。
// 用法：node harness.js <端口>
const { createLapsit } = require("../lapsit.js");

const port = process.argv[2];
const doc = { id: 1, title: "sea.psd", width: 120, height: 80, historyId: 0 };

// 透明底上画几道不透明的竖线，RGBA
function canvas(strokes, w, h) {
  const px = new Uint8Array(w * h * 4);
  for (let s = 0; s < strokes; s++) {
    for (let y = 0; y < h; y++) {
      for (let x = s * 5; x < Math.min(w, s * 5 + 3); x++) {
        px.set([30, 60, 200, 255], (y * w + x) * 4);
      }
    }
  }
  return px;
}

const lapsit = createLapsit({
  WebSocket,
  url: `ws://127.0.0.1:${port}`,
  now: () => Date.now(),
  setTimeout,
  setInterval,
  activeDoc: () => ({ ...doc }),
  grabPixels: async (d, maxEdge) => {
    const s = Math.min(1, maxEdge / Math.max(d.width, d.height));
    const w = Math.round(d.width * s);
    const h = Math.round(d.height * s);
    return { width: w, height: h, components: 4, data: canvas(d.historyId, w, h) };
  },
  psVersion: "test",
  pluginVersion: "0.1.0",
  onStatus: (s) => console.log(JSON.stringify(s)),
});
lapsit.start();

// 等连上并开始录以后，每 150ms 画一笔，共 20 笔
let n = 0;
const strokes = setInterval(() => {
  if (!lapsit.status().capturing) return;
  doc.historyId += 1;
  lapsit.onEdit();
  if (++n >= 20) clearInterval(strokes);
}, 150);
setTimeout(() => process.exit(0), 20000);
