// 浏览器里调界面用的假后端（npm run dev 后直接用浏览器打开）。桌面版不会加载这个文件。
// 地址参数：?state=recording|paused|idle|off 录制状态，?ffmpeg=0 没有 ffmpeg，?empty 没有作品，
// ?update 有新版本（?update=fail 下载失败），?plugin=fail 插件安装失败。
// 画面是用 canvas 现画的：每张作品一条“越画越完整”的插画。

import type { ArtworkDetail, ArtworkSummary, Config, DocRef, ExportRequest, FrameRow, Request, SessionRow, Snapshot, Status } from './api';
import type { UpdateHandle } from './updater';

const q = new URLSearchParams(location.search);
const mockPrefs: { exportDir: string | null; [k: string]: unknown } = { ffmpegPath: null, closeToTray: false, autoUpdate: true, exportDir: null, pluginPromptDismissed: null, kritaPromptDismissed: null, alwaysOnTop: false, darkHint: false };
const stateParam = q.get('state') ?? 'recording';
const empty = q.has('empty');
const HOUR = 3_600_000;
const now = Date.now();

interface MockArt {
  id: string;
  name: string;
  app: string;
  hue: number;
  frames: number;
  sessions: number;
  activeMs: number;
  lastMs: number;
  w: number;
  h: number;
  canvas: boolean;
}

const arts: MockArt[] = empty
  ? []
  : [
      { id: 'a1', name: '雨后的站台.psd', app: 'Photoshop.exe', hue: 205, frames: 1240, sessions: 6, activeMs: 9.3 * HOUR, lastMs: now - 60_000, w: 3000, h: 2000, canvas: true },
      { id: 'a2', name: '猫与灯笼.psd', app: 'Photoshop.exe', hue: 28, frames: 612, sessions: 3, activeMs: 4.1 * HOUR, lastMs: now - 26 * HOUR, w: 2000, h: 2800, canvas: true },
      { id: 'a3', name: '角色设定 · 阿岚.clip', app: 'CLIPStudioPaint.exe', hue: 330, frames: 388, sessions: 2, activeMs: 2.6 * HOUR, lastMs: now - 4 * 24 * HOUR, w: 2480, h: 3508, canvas: false },
      { id: 'a4', name: '森林速写.sai2', app: 'sai2.exe', hue: 120, frames: 156, sessions: 1, activeMs: 0.9 * HOUR, lastMs: now - 9 * 24 * HOUR, w: 2400, h: 1600, canvas: false },
      { id: 'a5', name: '未标题-1', app: 'Photoshop.exe', hue: 265, frames: 48, sessions: 1, activeMs: 0.3 * HOUR, lastMs: now - 12 * 24 * HOUR, w: 1920, h: 1080, canvas: true },
    ];

// ───────────── 画面 ─────────────

const cache = new Map<string, string>();

function paint(a: MockArt, t: number, size: number): string {
  const key = `${a.id}|${t.toFixed(3)}|${size}`;
  const hit = cache.get(key);
  if (hit) return hit;
  const scale = size / Math.max(a.w, a.h);
  const W = Math.round(a.w * scale);
  const H = Math.round(a.h * scale);
  const c = document.createElement('canvas');
  c.width = W;
  c.height = H;
  const g = c.getContext('2d')!;
  g.fillStyle = '#fbfaf6';
  g.fillRect(0, 0, W, H);
  let seed = a.hue * 9301;
  const rnd = () => ((seed = (seed * 9301 + 49297) % 233280) / 233280);
  // 1. 草稿线
  g.strokeStyle = 'rgba(40,40,60,0.55)';
  g.lineWidth = Math.max(1, W / 300);
  const sketch = Math.min(1, t / 0.25);
  for (let i = 0; i < 40 * sketch; i++) {
    g.beginPath();
    const x = rnd() * W;
    const y = rnd() * H;
    g.moveTo(x, y);
    g.quadraticCurveTo(x + (rnd() - 0.5) * W * 0.4, y + (rnd() - 0.5) * H * 0.3, x + (rnd() - 0.5) * W * 0.5, y + (rnd() - 0.5) * H * 0.5);
    g.stroke();
  }
  // 2. 大色块
  const blocks = Math.max(0, Math.min(1, (t - 0.2) / 0.35));
  if (blocks > 0) {
    const sky = g.createLinearGradient(0, 0, 0, H);
    sky.addColorStop(0, `hsla(${a.hue},45%,72%,${blocks})`);
    sky.addColorStop(1, `hsla(${a.hue + 30},40%,88%,${blocks})`);
    g.fillStyle = sky;
    g.fillRect(0, 0, W, H * 0.62);
    g.fillStyle = `hsla(${a.hue + 160},25%,40%,${blocks})`;
    g.fillRect(0, H * 0.62, W, H * 0.38);
    g.fillStyle = `hsla(${a.hue},30%,30%,${blocks})`;
    g.beginPath();
    g.ellipse(W * 0.5, H * 0.55, W * 0.16, H * 0.22, 0, 0, Math.PI * 2);
    g.fill();
  }
  // 3. 细节和光
  const detail = Math.max(0, Math.min(1, (t - 0.5) / 0.5));
  for (let i = 0; i < 160 * detail; i++) {
    g.fillStyle = `hsla(${a.hue + rnd() * 60},60%,${50 + rnd() * 40}%,${0.5 + rnd() * 0.5})`;
    g.beginPath();
    g.arc(rnd() * W, rnd() * H * 0.62, (rnd() * W) / 90 + 1, 0, Math.PI * 2);
    g.fill();
  }
  if (detail > 0.6) {
    g.fillStyle = `rgba(255,240,200,${(detail - 0.6) * 1.2})`;
    g.beginPath();
    g.arc(W * 0.78, H * 0.18, W * 0.06, 0, Math.PI * 2);
    g.fill();
  }
  const url = c.toDataURL('image/jpeg', 0.85);
  cache.set(key, url);
  return url;
}

/** 路径格式：mock/<作品>/<会话>/<thumbs|frames>/<帧号>.jpg */
function src(path: string): string {
  const m = path.match(/mock\/(\w+)\/s(\d+)\/(thumbs|frames)\/(\d+)\.jpg$/);
  if (!m) return '';
  const a = arts.find((x) => x.id === m[1]);
  if (!a) return '';
  const t = Number(m[4]) / a.frames;
  return paint(a, Math.min(1, t), m[3] === 'thumbs' ? 256 : 1200);
}

function framePathOf(a: MockArt, i: number, kind = 'thumbs'): string {
  const per = Math.ceil(a.frames / a.sessions);
  return `mock/${a.id}/s${Math.floor(i / per)}/${kind}/${String(i + 1).padStart(6, '0')}.jpg`;
}

function summary(a: MockArt): ArtworkSummary {
  return {
    id: a.id,
    name: a.name,
    app: a.app,
    createdMs: a.lastMs - 10 * 24 * HOUR,
    lastMs: a.lastMs,
    sessions: a.sessions,
    frames: a.frames,
    activeMs: a.activeMs,
    bytes: a.frames * 610_000,
    cover: framePathOf(a, a.frames - 1),
    width: a.w,
    height: a.h,
    hasCanvas: a.canvas,
    hasWindow: !a.canvas || a.id === 'a1',
  };
}

function detail(id: string): ArtworkDetail {
  const a = arts.find((x) => x.id === id)!;
  const per = Math.ceil(a.frames / a.sessions);
  const sessions: SessionRow[] = [];
  const start0 = a.lastMs - a.sessions * 26 * HOUR;
  for (let s = 0; s < a.sessions; s++) {
    const started = start0 + s * 26 * HOUR;
    sessions.push({
      id: `s${s}`,
      artwork_id: a.id,
      source: a.canvas && !(a.id === 'a1' && s === 0) ? 'ps-plugin' : 'window',
      started_ms: started,
      ended_ms: started + (a.activeMs / a.sessions) * 1.3,
      closed: !(a.id === 'a1' && s === a.sessions - 1 && stateParam !== 'idle'),
      recovered: a.id === 'a1' && s === 2,
      frames: Math.min(per, a.frames - s * per),
      active_ms: a.activeMs / a.sessions,
      intervals: [],
      dir: `mock/${a.id}/s${s}`,
      canvas: a.canvas && !(a.id === 'a1' && s === 0),
    });
  }
  const frames: FrameRow[] = [];
  for (let i = 0; i < a.frames; i++) {
    const s = Math.floor(i / per);
    frames.push({ s, q: i + 1, t: sessions[s].started_ms + ((i % per) / per) * (a.activeMs / a.sessions) * 1.3, a: (i / a.frames) * a.activeMs, w: a.w / 2, h: a.h / 2, j: i % 97 === 5 });
  }
  return { summary: summary(a), sessions, frames, sep: '/' };
}

// ───────────── 录制状态 ─────────────

// 录制范围（主窗口“录制范围”里选的画布）；?scope 预先选好两张
let mockScope: DocRef[] = q.has('scope') ? [{ name: 'sky.psd', id: 1 }, { name: '角色 - 草稿.psd', id: 3 }] : [];

function status(): Snapshot {
  if (stateParam === 'off') return { running: false, status: null };
  const a = arts[0];
  const base: Status = {
    state: { kind: 'idle' },
    app: null,
    artwork: null,
    session_id: null,
    source: null,
    session_started_ms: null,
    frames: 0,
    active_ms: 0,
    store_dir: 'D:\\Artikit\\Lapsit\\store',
    version: '0.1.0',
  };
  if (stateParam === 'idle' || !a) return { running: true, status: base };
  return {
    running: true,
    status: {
      ...base,
      state:
        stateParam === 'paused'
          ? { kind: 'paused', reason: q.get('reason') === 'other' ? 'other_document' : 'no_input' }
          : { kind: 'recording' },
      app: a.app,
      artwork: { id: a.id, name: a.name },
      session_id: `s${a.sessions - 1}`,
      source: 'ps-plugin',
      session_started_ms: now - 47 * 60_000,
      frames: 214,
      active_ms: 38 * 60_000 + 12_000,
      scope: mockScope,
    },
  };
}

const config: Config = {
  store_dir: 'D:\\Artikit\\Lapsit\\store',
  bindings: [
    { name: 'Photoshop', process: 'Photoshop.exe', crop: null, auto_start: true },
    { name: 'PaintTool SAI 2', process: 'sai2.exe', crop: null, auto_start: true },
    { name: 'Clip Studio Paint', process: 'CLIPStudioPaint.exe', crop: { x: 0.12, y: 0.08, width: 0.7, height: 0.84 }, auto_start: true },
    { name: 'Krita', process: 'krita.exe', crop: null, auto_start: false },
  ],
  gate: { min_interval_ms: 2000 },
  activity: { idle_timeout_ms: 120_000, pause_when_unfocused: true },
  blocked_apps: ['1Password.exe', 'KeePass.exe', 'KeePassXC.exe', 'Bitwarden.exe'],
  jpeg_quality: 90,
  max_edge: 3840,
  capture_interval_ms: 250,
  plugin: { enabled: true, port: 47810, max_edge: 3072, krita_port: 47811, krita_pace: 'balanced' },
  exit_after_idle_secs: 120,
};

type Handler = (payload: unknown) => void;
const listeners = new Map<string, Set<Handler>>();
function emit(event: string, payload: unknown): void {
  listeners.get(event)?.forEach((h) => h(payload));
}

let exportTimer = 0;

async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const r = (v: unknown) => v as T;
  switch (cmd) {
    case 'recorder_snapshot':
      return r(status());
    case 'library_list':
      return r(arts.map(summary));
    case 'apps_installed':
      // 假装这台电脑没装 SAI2 和 Krita（SAI2 有录过的作品，照样列出）
      return r((args.processes as string[]).map((p) => !['sai2.exe', 'krita.exe'].includes(p.toLowerCase())));
    case 'artwork_detail':
      return r(detail(String(args.id)));
    case 'export_estimate': {
      const req = args.req as ExportRequest;
      const a = arts.find((x) => x.id === req.artworkId)!;
      const secs = req.options.target_secs ?? (a.activeMs / 1000 / req.options.speed + req.options.hold_end_secs);
      const long = req.options.long_edge ?? Math.max(a.w, a.h);
      const [rw, rh] = req.options.aspect.split(':').map(Number);
      const ratio = req.options.aspect === 'Original' ? a.w / a.h : rw / rh;
      const [w, h] = ratio >= 1 ? [long, Math.round(long / ratio / 2) * 2] : [Math.round((long * ratio) / 2) * 2, long];
      return r({ total: a.frames, used: Math.min(a.frames, Math.round(secs * (req.format === 'gif' ? 15 : req.options.fps) * 0.4)), width: w, height: h, secs });
    }
    case 'export_default_path':
      return r(`${mockPrefs.exportDir ?? 'C:\\Users\\Illustrator\\Videos\\Lapsit'}\\${String(args.name).replace(/\.\w+$/, '')}-20261203.${args.format}`);
    case 'export_start': {
      let p = 0;
      exportTimer = window.setInterval(() => {
        p += 0.07;
        emit('export-progress', { progress: Math.min(1, p) });
        if (p >= 1) {
          clearInterval(exportTimer);
          emit('export-done', { path: String(args.out), encoder: 'h264_qsv', bytes: 18_400_000 });
        }
      }, 200);
      return r(undefined);
    }
    case 'export_cancel':
      clearInterval(exportTimer);
      emit('export-failed', { message: 'cancelled', cancelled: true });
      return r(undefined);
    case 'ffmpeg_info':
      return r(
        q.get('ffmpeg') === '0'
          ? { path: null, source: null, version: null, encoders: [], canDownload: true, downloadVersion: '9.0.2', downloadBytes: 114_768_076 }
          : {
              path: 'C:\\Users\\Illustrator\\AppData\\Local\\Artikit\\Lapsit\\ffmpeg\\ffmpeg.exe',
              source: 'downloaded',
              version: '9.0.2-essentials_build-www.gyan.dev',
              encoders: ['h264_nvenc', 'h264_qsv', 'h264_amf', 'libx264', 'gif'],
              canDownload: true,
              downloadVersion: '9.0.2',
              downloadBytes: 114_768_076,
            },
      );
    case 'config_get':
      return r({
        config,
        dataDir: 'C:\\Users\\Illustrator\\AppData\\Local\\Artikit\\Lapsit',
        storeDir: config.store_dir,
        defaultStoreDir: 'C:\\Users\\Illustrator\\AppData\\Local\\Artikit\\Lapsit\\store',
        logPath: 'C:\\Users\\Illustrator\\AppData\\Local\\Artikit\\Lapsit\\recorder.log',
      });
    case 'config_set':
      return r(stateParam !== 'off');
    case 'store_usage':
      return r(arts.reduce((n, a) => n + a.frames * 610_000, 0));
    case 'autostart_get':
      return r(false);
    case 'ps_plugin_status':
      // ?ps=new 没装插件、?ps=old 插件版本旧：启动时会弹安装提示
      return r({
        available: true,
        installed: q.get('ps') === 'new' ? 'none' : q.get('ps') === 'old' ? 'outdated' : 'current',
        version: '0.2.3',
        installedVersion: q.get('ps') === 'new' ? null : q.get('ps') === 'old' ? '0.2.0' : '0.2.1',
        photoshop: ['Adobe Photoshop 2025'],
      });
    case 'krita_plugin_status':
      // ?krita=new 没装插件、?krita=old 插件版本旧：启动时会弹安装提示
      return r({
        available: true,
        installed: q.get('krita') === 'new' ? 'none' : q.get('krita') === 'old' ? 'outdated' : 'current',
        version: '0.1.0',
        installedVersion: q.get('krita') === 'new' ? null : q.get('krita') === 'old' ? '0.0.9' : '0.1.0',
        enabled: q.get('krita') !== 'new',
        krita: true,
        running: q.get('krita') === 'running',
      });
    case 'krita_plugin_install':
      if (q.get('krita') === 'running') throw 'Krita 正在运行，请先关闭 Krita 再安装';
      return r(undefined);
    case 'recorder_call': {
      const req = args.req as Request;
      // 多开文档窗口时，主窗口会让用户选录哪个
      if (req.cmd === 'windows') {
        return r({
          type: 'windows',
          // PS 插件连着：每个打开的文档一条，选项卡模式下同在一个窗口里
          windows: [
            { handle: 1, process: 'Photoshop.exe', title: 'sky.psd', document: 'sky.psd', foreground: true, doc_id: 1 },
            { handle: 1, process: 'Photoshop.exe', title: 'moon.psd', document: 'moon.psd', foreground: false, doc_id: 2 },
            { handle: 1, process: 'Photoshop.exe', title: '角色 - 草稿.psd', document: '角色 - 草稿.psd', foreground: false, doc_id: 3 },
          ],
        });
      }
      if (req.cmd === 'start' && req.documents) mockScope = req.documents;
      return r({ type: 'status', ...status().status });
    }
    case 'prefs_get':
      return r({ ...mockPrefs });
    case 'prefs_set':
      Object.assign(mockPrefs, args.prefs);
      return r(undefined);
    case 'export_dir_get':
      return r({ path: mockPrefs.exportDir ?? 'C:\\Users\\Illustrator\\Videos\\Lapsit', custom: mockPrefs.exportDir !== null });
    case 'binding_preview': {
      const a = arts.find((x) => x.app.toLowerCase() === String(args.process).toLowerCase() && !x.canvas);
      return r(a ? { path: framePathOf(a, a.frames - 1, 'frames'), width: a.w, height: a.h, artwork: a.name } : null);
    }
    case 'open_window': {
      // 浏览器里：新标签页打开对应的界面
      const v = new URLSearchParams({ view: String(args.kind) });
      if (args.arg) v.set('id', String(args.arg));
      if (args.section) localStorage.setItem('lapsit.settingsSection', String(args.section));
      window.open(`?${v}`, '_blank');
      return r(undefined);
    }
    case 'set_always_on_top':
      mockPrefs.alwaysOnTop = Boolean(args.on);
      return r(undefined);
    case 'take_link':
      return r(null);
    case 'ps_plugin_install':
      if (q.get('plugin') === 'fail') {
        await new Promise((ok) => setTimeout(ok, 400));
        throw '插件安装失败：复制插件文件到 C:\\Program Files\\Common Files\\Adobe\\UXP\\Plugins\\External\\com.artikit.lapsit_0.1.0时出错：对路径的访问被拒绝。（第 37 行）';
      }
      return r(undefined);
    case 'artwork_rename':
      return r(String(args.name).trim());
    default:
      return r(undefined);
  }
}

async function listen<T>(event: string, cb: (payload: T) => void): Promise<() => void> {
  const set = listeners.get(event) ?? new Set();
  set.add(cb as Handler);
  listeners.set(event, set);
  return () => set.delete(cb as Handler);
}

/** ?update 时假装有新版本 0.3.0，下载 2 秒（?update=fail 时下载失败） */
async function checkUpdate(): Promise<UpdateHandle | null> {
  const mode = q.get('update');
  await new Promise((ok) => setTimeout(ok, 600));
  if (mode === null) return null;
  return {
    version: '0.3.0',
    body: '',
    async download(on) {
      const total = 3_200_000;
      on?.({ event: 'Started', data: { contentLength: total } });
      for (let got = 0; got < total; got += 160_000) {
        await new Promise((ok) => setTimeout(ok, 100));
        on?.({ event: 'Progress', data: { chunkLength: 160_000 } });
      }
      if (mode === 'fail') throw new Error('签名校验失败');
      on?.({ event: 'Finished' });
    },
    async install() {
      await new Promise((ok) => setTimeout(ok, 1500));
      throw new Error('浏览器里不能安装');
    },
  };
}

async function emitMock(event: string, payload?: unknown): Promise<void> {
  emit(event, payload);
}

export const mock = { invoke, listen, emit: emitMock, src, checkUpdate };
