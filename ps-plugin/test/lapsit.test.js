// lapsit.js 的逻辑测试：假的 WebSocket、假的时钟、假的 Photoshop。运行：node --test ps-plugin/test
const test = require("node:test");
const assert = require("node:assert");
const { createLapsit, pyramidSize } = require("../lapsit.js");

function harness() {
  const clock = { t: 1000, timers: [] };
  const sockets = [];
  class FakeWs {
    constructor(url) {
      this.url = url;
      this.readyState = 0;
      this.sent = [];
      sockets.push(this);
    }
    send(d) {
      this.sent.push(d);
    }
    open() {
      this.readyState = 1;
      this.onopen();
    }
    msg(obj) {
      this.onmessage({ data: JSON.stringify(obj) });
    }
    drop() {
      this.readyState = 3;
      this.onclose();
    }
    // 连不上（录制服务没在运行）
    fail() {
      this.readyState = 3;
      this.onerror();
      this.onclose();
    }
    json() {
      return this.sent.filter((d) => typeof d === "string").map((d) => JSON.parse(d));
    }
    binaries() {
      return this.sent.filter((d) => d instanceof ArrayBuffer);
    }
  }
  const doc = { id: 7, title: "sky.psd", width: 4000, height: 2000, historyId: 1 };
  const grabs = [];
  const launches = [];
  const remembered = [];
  let launchResult = "";
  let failNext = 0;
  const env = {
    WebSocket: FakeWs,
    url: "ws://127.0.0.1:47810",
    now: () => clock.t,
    setTimeout: (f, ms) => clock.timers.push({ at: clock.t + ms, f, every: 0 }),
    setInterval: (f, ms) => clock.timers.push({ at: clock.t + ms, f, every: ms }),
    activeDoc: () => ({ ...doc }),
    grabPixels: async (d, maxEdge) => {
      grabs.push({ historyId: d.historyId, maxEdge });
      if (failNext > 0) {
        failNext -= 1;
        throw new Error("modal");
      }
      return { width: 2, height: 1, components: 3, data: new Uint8Array([1, 2, 3, 4, 5, 6]) };
    },
    psVersion: "27.0.0",
    pluginVersion: "0.1.0",
    launchRecorder: async () => {
      launches.push(clock.t);
      return launchResult;
    },
    rememberRecorderPath: (p) => remembered.push(p),
  };
  // 往前拨时钟，到点的定时器依次执行，并等异步的取图跑完
  async function advance(ms) {
    const end = clock.t + ms;
    for (;;) {
      clock.timers.sort((a, b) => a.at - b.at);
      const next = clock.timers[0];
      if (!next || next.at > end) break;
      clock.timers.shift();
      clock.t = next.at;
      if (next.every) clock.timers.push({ ...next, at: next.at + next.every });
      await next.f();
      for (let i = 0; i < 5; i++) await new Promise((r) => setImmediate(r));
    }
    clock.t = end;
  }
  return {
    env,
    clock,
    sockets,
    doc,
    grabs,
    advance,
    launches,
    remembered,
    failNext: (n) => (failNext = n),
    launchResult: (r) => (launchResult = r),
  };
}

test("连上后打招呼，不在录时不取图", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  const ws = h.sockets[0];
  ws.open();
  assert.deepStrictEqual(ws.json()[0], { type: "hello", ps_version: "27.0.0", plugin_version: "0.1.0" });
  ws.msg({ type: "state", capturing: false });
  h.doc.historyId = 2;
  l.onEdit();
  await h.advance(5000);
  assert.strictEqual(h.grabs.length, 0);
});

test("开始录先取一张，之后每笔最多每 2 秒一张，停笔后的最后一笔不丢", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  const ws = h.sockets[0];
  ws.open();
  ws.msg({ type: "config", min_interval_ms: 2000, max_edge: 1024 });
  ws.msg({ type: "state", capturing: true });
  await h.advance(400);
  assert.strictEqual(h.grabs.length, 1, "开录后先取一张");
  assert.strictEqual(h.grabs[0].maxEdge, 1024);
  const frames = ws.json().filter((m) => m.type === "frame");
  assert.deepStrictEqual(frames[0], { type: "frame", width: 2, height: 1, components: 3, doc_id: 7, doc_title: "sky.psd" });
  assert.strictEqual(ws.binaries().length, 1);

  // 连续画 3 秒，每 100ms 一笔
  for (let i = 0; i < 30; i++) {
    h.doc.historyId += 1;
    l.onEdit();
    await h.advance(100);
  }
  const during = h.grabs.length;
  assert.ok(during >= 2 && during <= 3, `画的时候取了 ${during} 次`);
  // 停笔：最后一笔要在间隔到了以后补上
  await h.advance(3000);
  assert.strictEqual(h.grabs[h.grabs.length - 1].historyId, h.doc.historyId);
  const total = h.grabs.length;
  await h.advance(5000);
  assert.strictEqual(h.grabs.length, total, "没有新变化就不再取");
});

test("没收到历史通知时，每秒看一眼历史记录兜底", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  const ws = h.sockets[0];
  ws.open();
  ws.msg({ type: "state", capturing: true });
  await h.advance(3000);
  const n = h.grabs.length;
  h.doc.historyId = 99;
  await h.advance(3000);
  assert.strictEqual(h.grabs.length, n + 1);
  assert.strictEqual(h.grabs[n].historyId, 99);
});

test("取图失败重试两次，暂停后不再取", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  const ws = h.sockets[0];
  ws.open();
  ws.msg({ type: "state", capturing: true });
  h.failNext(5);
  await h.advance(10000);
  assert.strictEqual(h.grabs.length, 3, "第一次加两次重试");
  assert.match(l.status().error, /modal/);
  ws.msg({ type: "state", capturing: false });
  h.doc.historyId = 50;
  l.onEdit();
  await h.advance(5000);
  assert.strictEqual(h.grabs.length, 3);
});

test("断开后自动重连", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  h.sockets[0].open();
  h.sockets[0].msg({ type: "state", capturing: true });
  h.sockets[0].drop();
  assert.strictEqual(l.status().connected, false);
  assert.strictEqual(l.status().capturing, false);
  await h.advance(2100);
  assert.strictEqual(h.sockets.length, 2);
  h.sockets[1].open();
  assert.strictEqual(l.status().connected, true);
});

test("只取录制服务指定的那张画，切到别的画布不发帧", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  const ws = h.sockets[0];
  ws.open();
  ws.msg({ type: "config", min_interval_ms: 0, max_edge: 3072 });
  ws.msg({ type: "state", capturing: true, doc_title: "sky.psd" });
  await h.advance(400);
  assert.strictEqual(h.grabs.length, 1, "开录先取正在录的那张");
  assert.strictEqual(l.status().otherDoc, false);

  // 同一个 PS 里切到另一张画布：activeDocument 变了，但那张画不归这次录制
  h.doc.id = 9;
  h.doc.title = "moon.psd";
  h.doc.historyId = 1;
  l.onEdit();
  await h.advance(3000);
  assert.strictEqual(h.grabs.length, 1, "别的画布不取图");
  assert.strictEqual(ws.json().filter((m) => m.type === "frame").length, 1);
  assert.strictEqual(l.status().otherDoc, true);

  // 切回正在录的那张：接着取
  h.doc.id = 7;
  h.doc.title = "sky.psd";
  h.doc.historyId = 2;
  await h.advance(1500);
  assert.strictEqual(h.grabs.length, 2);
  assert.strictEqual(l.status().otherDoc, false);
});

test("录制服务换到另一个窗口的画布时，按新文档取一张", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  const ws = h.sockets[0];
  ws.open();
  ws.msg({ type: "config", min_interval_ms: 0, max_edge: 3072 });
  ws.msg({ type: "state", capturing: true, doc_title: "sky.psd" });
  await h.advance(400);
  assert.strictEqual(h.grabs.length, 1);

  // 用户选了另一个窗口：服务把要录的文档换成 moon，PS 里激活的正是 moon
  h.doc.id = 9;
  h.doc.title = "moon.psd";
  h.doc.historyId = 3;
  ws.msg({ type: "state", capturing: true, doc_title: "moon.psd" });
  await h.advance(400);
  assert.strictEqual(h.grabs.length, 2);
  assert.strictEqual(h.grabs[1].historyId, 3);
  assert.strictEqual(l.status().otherDoc, false);
});

test("暂停时不再报告“当前画布不属于所录窗口”", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  const ws = h.sockets[0];
  ws.open();
  ws.msg({ type: "config", min_interval_ms: 0, max_edge: 3072 });
  ws.msg({ type: "state", capturing: true, doc_title: "sky.psd" });
  await h.advance(400);
  h.doc.title = "moon.psd";
  l.onEdit();
  await h.advance(1000);
  assert.strictEqual(l.status().otherDoc, true);
  ws.msg({ type: "state", capturing: false, doc_title: "sky.psd" });
  assert.strictEqual(l.status().otherDoc, false);
  assert.strictEqual(l.status().capturing, false);
});

test("把打开的文档报给录制服务，有变化才再报", async () => {
  const h = harness();
  let list = { active: 7, docs: [{ id: 7, title: "sky.psd" }, { id: 9, title: "moon.psd" }] };
  h.env.listDocs = () => list;
  const l = createLapsit(h.env);
  l.start();
  const ws = h.sockets[0];
  ws.open();
  const docs = () => ws.json().filter((m) => m.type === "documents");
  assert.deepStrictEqual(docs(), [{ type: "documents", ...list }], "连上就报一次");
  await h.advance(3000);
  assert.strictEqual(docs().length, 1, "没变化不重复报");
  list = { active: 9, docs: list.docs };
  await h.advance(1000);
  assert.strictEqual(docs().length, 2);
  assert.strictEqual(docs()[1].active, 9);
});

test("录制服务给了文档 ID 时按 ID 认：同名的另一张画不取", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  const ws = h.sockets[0];
  ws.open();
  ws.msg({ type: "config", min_interval_ms: 0, max_edge: 3072 });
  ws.msg({ type: "state", capturing: true, doc_title: "sky.psd", doc_id: 7 });
  await h.advance(400);
  assert.strictEqual(h.grabs.length, 1);

  // 另一个文件夹里也叫 sky.psd 的画
  h.doc.id = 8;
  h.doc.historyId = 5;
  l.onEdit();
  await h.advance(1500);
  assert.strictEqual(h.grabs.length, 1, "同名不同文档不取");
  assert.strictEqual(l.status().otherDoc, true);

  // 另存为改了名，但还是那张画（ID 不变）
  h.doc.id = 7;
  h.doc.title = "sky final.psd";
  h.doc.historyId = 6;
  await h.advance(1500);
  assert.strictEqual(h.grabs.length, 2);
  assert.strictEqual(l.status().otherDoc, false);
});

test("读画布时取整层缩略图，不让 PS 缩到任意尺寸", () => {
  assert.strictEqual(pyramidSize(2000, 1500, 3072), null);
  assert.strictEqual(pyramidSize(3072, 100, 3072), null);
  assert.deepStrictEqual(pyramidSize(6000, 4000, 3072), { width: 3000, height: 2000 });
  assert.deepStrictEqual(pyramidSize(6001, 4001, 3072), { width: 3001, height: 2001 });
  assert.deepStrictEqual(pyramidSize(4000, 12001, 3072), { width: 1000, height: 3001 });
  assert.deepStrictEqual(pyramidSize(20000, 20000, 2560), { width: 2500, height: 2500 });
  assert.strictEqual(pyramidSize(6000, 4000, 0), null);
});

test("连不上时把录制服务拉起来，连上之前不重复拉", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  h.sockets[0].fail();
  await h.advance(0);
  assert.strictEqual(h.launches.length, 1);
  assert.strictEqual(l.status().launching, true);
  // 录制服务还在启动，重连又失败了：不再拉
  await h.advance(900);
  h.sockets[h.sockets.length - 1].fail();
  await h.advance(5000);
  for (const s of h.sockets) if (s.readyState === 0) s.fail();
  assert.strictEqual(h.launches.length, 1);
  // 连上了
  await h.advance(20000);
  const ws = h.sockets[h.sockets.length - 1];
  ws.open();
  assert.strictEqual(l.status().connected, true);
  assert.strictEqual(l.status().launching, false);
  // 同一时刻只有一个连接
  assert.strictEqual(h.sockets.filter((s) => s.readyState === 0 || s.readyState === 1).length, 1);

  // 之后录制服务崩了：再拉一次
  ws.fail();
  await h.advance(0);
  assert.strictEqual(h.launches.length, 1, "连上过的连接断开不算启动失败");
  await h.advance(2100);
  h.sockets[h.sockets.length - 1].fail();
  await h.advance(0);
  assert.strictEqual(h.launches.length, 2);
});

test("用户拒绝启动后不再自动拉，面板上可以手动再试", async () => {
  const h = harness();
  h.launchResult("用户拒绝");
  const l = createLapsit(h.env);
  l.start();
  h.sockets[0].fail();
  await h.advance(0);
  assert.strictEqual(h.launches.length, 1);
  assert.match(l.status().error, /启动录制服务失败：用户拒绝/);
  assert.strictEqual(l.status().launching, false);
  await h.advance(2100);
  h.sockets[h.sockets.length - 1].fail();
  await h.advance(0);
  assert.strictEqual(h.launches.length, 1);

  h.launchResult("");
  l.launchRecorder();
  await h.advance(0);
  assert.strictEqual(h.launches.length, 2);
  assert.strictEqual(l.status().error, "");
});

test("记下录制服务的位置", async () => {
  const h = harness();
  const l = createLapsit(h.env);
  l.start();
  h.sockets[0].open();
  h.sockets[0].msg({ type: "config", min_interval_ms: 2000, max_edge: 3072, recorder_path: "D:\\code\\lapsit-recorder.exe" });
  await h.advance(0);
  assert.deepStrictEqual(h.remembered, ["D:\\code\\lapsit-recorder.exe"]);
  assert.strictEqual(h.launches.length, 0);
});
