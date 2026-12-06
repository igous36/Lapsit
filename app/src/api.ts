// 和后端（src-tauri）通信。桌面版走 Tauri 的 invoke / 事件；
// 在浏览器里调界面时（npm run dev）换成 mock.ts 里的假数据，方便看布局和截图。
import { convertFileSrc, invoke as tauriInvoke, isTauri } from '@tauri-apps/api/core';
import { emit as tauriEmit, listen as tauriListen } from '@tauri-apps/api/event';
import type { UpdateHandle } from './updater';

// ───────────── 类型（和 Rust 端的结构对应） ─────────────

export type PauseReason = 'manual' | 'blocked_app' | 'unfocused' | 'no_input' | 'other_document';

/** 一张画布：文档名，PS 插件连着时带文档 ID */
export interface DocRef {
  name: string;
  id?: number | null;
}
export type RecState = { kind: 'idle' } | { kind: 'recording' } | { kind: 'paused'; reason: PauseReason };

export interface Status {
  state: RecState;
  app: string | null;
  artwork: { id: string; name: string } | null;
  session_id: string | null;
  source?: string | null;
  session_started_ms?: number | null;
  frames: number;
  active_ms: number;
  /** 录制范围：只录这些画布；空的表示不限（每张画各录进自己的作品） */
  scope?: DocRef[];
  store_dir: string;
  version: string;
}

export interface Snapshot {
  running: boolean;
  status: Status | null;
}

export type Request =
  | { cmd: 'status' }
  | { cmd: 'start'; binding: string | null; window?: number | null; documents?: DocRef[] | null }
  | { cmd: 'windows'; process?: string | null }
  | { cmd: 'stop' }
  | { cmd: 'pause' }
  | { cmd: 'resume' }
  | { cmd: 'drop_recent'; minutes: number }
  | { cmd: 'shutdown' };

/** 已绑定软件现在开着的一个窗口（多开文档窗口时让用户选录哪一个） */
export interface WindowInfo {
  handle: number;
  process: string;
  title: string;
  /** 从标题认出的文档名；认不出（软件主页、面板等）是 null */
  document: string | null;
  foreground: boolean;
  /** PS 插件给的文档 ID（插件连着时每个打开的文档一条） */
  doc_id?: number | null;
}

export interface ArtworkSummary {
  id: string;
  name: string;
  app: string;
  createdMs: number;
  lastMs: number;
  sessions: number;
  frames: number;
  activeMs: number;
  bytes: number;
  cover: string | null;
  width: number;
  height: number;
  hasCanvas: boolean;
  hasWindow: boolean;
}

export interface Interval {
  start_ms: number;
  end_ms: number;
}

export interface SessionRow {
  id: string;
  artwork_id: string;
  source: string;
  started_ms: number;
  ended_ms: number | null;
  closed: boolean;
  recovered: boolean;
  frames: number;
  active_ms: number;
  intervals: Interval[];
  dir: string;
  canvas: boolean;
}

/** 一帧：s 会话下标、q 帧号、t 时间、a 累计活跃时长、w/h 尺寸、j 视图跳动 */
export interface FrameRow {
  s: number;
  q: number;
  t: number;
  a: number;
  w: number;
  h: number;
  j?: boolean;
}

export interface ArtworkDetail {
  summary: ArtworkSummary;
  sessions: SessionRow[];
  frames: FrameRow[];
  sep: string;
}

export type Aspect = 'Original' | '16:9' | '9:16' | '1:1' | '4:5';
export type Fill = 'blur' | { color: string };

/** 和 lapsit-core 的 ExportOptions 一致（snake_case） */
export interface ExportOptions {
  target_secs: number | null;
  speed: number;
  fps: number;
  hold_start_secs: number;
  hold_end_secs: number;
  skip_view_jumps: boolean;
  aspect: Aspect;
  long_edge: number | null;
  fill: Fill;
  early_density: number;
  range: [number, number] | null;
  prefer_canvas: boolean;
}

export type Format = 'mp4' | 'gif';

export interface ExportRequest {
  artworkId: string;
  format: Format;
  options: ExportOptions;
  encoder: 'auto' | 'software';
}

export interface Estimate {
  total: number;
  used: number;
  width: number;
  height: number;
  secs: number;
}

export interface RelRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Binding {
  name: string;
  process: string;
  crop: RelRect | null;
  auto_start: boolean;
}

/** 录制服务的 config.json（只列界面用到的字段，其余原样带回去） */
export interface Config {
  store_dir: string | null;
  bindings: Binding[];
  gate: { min_interval_ms: number; [k: string]: unknown };
  activity: { idle_timeout_ms: number; pause_when_unfocused: boolean };
  blocked_apps: string[];
  jpeg_quality: number;
  max_edge: number;
  capture_interval_ms: number;
  plugin: { enabled: boolean; port: number; max_edge: number; krita_port?: number; krita_pace?: KritaPace };
  exit_after_idle_secs: number;
  [k: string]: unknown;
}

export interface ConfigView {
  config: Config;
  dataDir: string;
  storeDir: string;
  defaultStoreDir: string;
  logPath: string;
}

export interface FfmpegInfo {
  path: string | null;
  source: 'custom' | 'downloaded' | 'system' | null;
  version: string | null;
  encoders: string[];
  canDownload: boolean;
  downloadVersion: string;
  downloadBytes: number;
}

export interface PluginStatus {
  available: boolean;
  installed: 'none' | 'current' | 'outdated';
  version: string | null;
  installedVersion: string | null;
  /** 本机装的、插件支持的 Photoshop，新的在前 */
  photoshop: string[];
}

/** Krita 插件读画布的时机 */
export type KritaPace = 'smooth' | 'balanced' | 'frames';

export interface KritaPluginStatus {
  available: boolean;
  installed: 'none' | 'current' | 'outdated';
  version: string | null;
  installedVersion: string | null;
  /** 已在 Krita 设置中启用 */
  enabled: boolean;
  /** 本机装了（或用过）Krita */
  krita: boolean;
  running: boolean;
}

export interface Prefs {
  ffmpegPath: string | null;
  closeToTray: boolean;
  autoUpdate: boolean;
  /** 导出视频的默认文件夹；null 为“视频\Lapsit” */
  exportDir: string | null;
  /** 启动时提示安装插件，用户选“暂不安装”时的插件版本 */
  pluginPromptDismissed: string | null;
  /** 同上，Krita 插件 */
  kritaPromptDismissed?: string | null;
  /** 主窗口置顶 */
  alwaysOnTop: boolean;
  /** 上次是深色（新窗口的底色） */
  darkHint: boolean;
}

export interface ExportDir {
  path: string;
  custom: boolean;
}

export interface CropPreview {
  path: string;
  width: number;
  height: number;
  artwork: string;
}

// ───────────── 通道：Tauri 或浏览器里的假数据 ─────────────

type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
type Listen = <T>(event: string, cb: (payload: T) => void) => Promise<() => void>;
type CheckUpdate = () => Promise<UpdateHandle | null>;
type Emit = (event: string, payload?: unknown) => Promise<void>;

let invokeImpl: Invoke = (cmd, args) => tauriInvoke(cmd, args);
let listenImpl: Listen = async (event, cb) => tauriListen(event, (e) => cb(e.payload as never));
let emitImpl: Emit = (event, payload) => tauriEmit(event, payload);
let srcImpl: (path: string) => string = (p) => convertFileSrc(p);
let checkImpl: CheckUpdate = async () => {
  if (!isTauri()) throw new Error('仅桌面版支持检查更新');
  const { check } = await import('@tauri-apps/plugin-updater');
  return check({ timeout: 30000 });
};

export const inTauri = isTauri();

/** 浏览器里调界面时装上假数据（main.ts 在开发模式下调用） */
export function useMock(m: { invoke: Invoke; listen: Listen; emit: Emit; src: (p: string) => string; checkUpdate: CheckUpdate }): void {
  invokeImpl = m.invoke;
  listenImpl = m.listen;
  emitImpl = m.emit;
  srcImpl = m.src;
  checkImpl = m.checkUpdate;
}

export const invoke: Invoke = (cmd, args) => invokeImpl(cmd, args);
export const listen: Listen = (event, cb) => listenImpl(event, cb);
/** 发给所有窗口（作品改了、设置改了，其他窗口跟着刷新） */
export const emitAll: Emit = (event, payload) => emitImpl(event, payload);
/** 查有没有新版本（Tauri 更新插件；地址和公钥在 tauri.conf.json），没有返回 null */
export const checkForUpdate: CheckUpdate = () => checkImpl();
/** 本地文件 → 能放进 <img src> 的地址 */
export const fileSrc = (path: string): string => srcImpl(path);

/** 录制服务现在开着的窗口。老版本录制服务不认这个请求，返回空列表。 */
export async function recorderWindows(): Promise<WindowInfo[]> {
  const r = (await api.call({ cmd: 'windows' })) as { type?: string; windows?: WindowInfo[] };
  return r?.windows ?? [];
}

/** 一帧的缩略图 / 原图路径 */
export function framePath(d: ArtworkDetail, f: FrameRow, kind: 'thumbs' | 'frames'): string {
  const seq = String(f.q).padStart(6, '0');
  return `${d.sessions[f.s].dir}${d.sep}${kind}${d.sep}${seq}.jpg`;
}

// ───────────── 命令 ─────────────

export const api = {
  snapshot: () => invoke<Snapshot>('recorder_snapshot'),
  call: (req: Request) => invoke<unknown>('recorder_call', { req }),
  launch: () => invoke<void>('recorder_launch'),
  restart: () => invoke<void>('recorder_restart'),

  library: () => invoke<ArtworkSummary[]>('library_list'),
  detail: (id: string) => invoke<ArtworkDetail>('artwork_detail', { id }),
  rename: (id: string, name: string) => invoke<string>('artwork_rename', { id, name }),
  remove: (id: string) => invoke<void>('artwork_delete', { id }),
  merge: (src: string, dst: string) => invoke<number>('artwork_merge', { src, dst }),
  removeSession: (artworkId: string, sessionId: string) => invoke<void>('session_delete', { artworkId, sessionId }),
  bindingPreview: (process: string) => invoke<CropPreview | null>('binding_preview', { process }),
  storeUsage: () => invoke<number>('store_usage'),

  estimate: (req: ExportRequest) => invoke<Estimate>('export_estimate', { req }),
  defaultExportPath: (name: string, format: Format) => invoke<string>('export_default_path', { name, format }),
  exportDir: () => invoke<ExportDir>('export_dir_get'),
  startExport: (req: ExportRequest, out: string) => invoke<void>('export_start', { req, out }),
  cancelExport: () => invoke<void>('export_cancel'),

  ffmpegInfo: () => invoke<FfmpegInfo>('ffmpeg_info'),
  ffmpegSetPath: (path: string) => invoke<void>('ffmpeg_set_path', { path }),
  ffmpegDownload: () => invoke<string>('ffmpeg_download'),

  /** 绘画软件的图标（从装着的 exe 里读出来的 PNG data URL），读不到是 null */
  appIcon: (process: string) => invoke<string | null>('app_icon', { process }),
  appsInstalled: (processes: string[]) => invoke<boolean[]>('apps_installed', { processes }),
  config: () => invoke<ConfigView>('config_get'),
  saveConfig: (config: Config) => invoke<boolean>('config_set', { config }),
  moveStore: (newDir: string, moveExisting: boolean) => invoke<void>('store_move', { newDir, moveExisting }),
  autostart: () => invoke<boolean>('autostart_get'),
  setAutostart: (on: boolean) => invoke<void>('autostart_set', { on }),
  pluginStatus: () => invoke<PluginStatus>('ps_plugin_status'),
  installPlugin: () => invoke<void>('ps_plugin_install'),
  kritaPluginStatus: () => invoke<KritaPluginStatus>('krita_plugin_status'),
  installKritaPlugin: () => invoke<void>('krita_plugin_install'),
  openLocation: (what: 'data' | 'store' | 'log' | 'ffmpeg' | 'plugin' | 'plugin-log' | 'export') => invoke<void>('open_location', { what }),
  reveal: (path: string) => invoke<void>('reveal', { path }),
  openMedia: (path: string) => invoke<void>('open_media', { path }),
  prefs: () => invoke<Prefs>('prefs_get'),
  setPrefs: (prefs: Prefs) => invoke<void>('prefs_set', { prefs }),
  openWindow: (kind: 'settings' | 'artwork' | 'crop', arg?: string, section?: string) => invoke<void>('open_window', { kind, arg: arg ?? null, section: section ?? null }),
  setAlwaysOnTop: (on: boolean) => invoke<void>('set_always_on_top', { on }),
  setDarkHint: (dark: boolean) => invoke<void>('set_dark_hint', { dark }),
  takeLink: () => invoke<{ artwork: string } | null>('take_link'),
  logError: (msg: string) => invoke<void>('log_error', { msg }),
  logInfo: (msg: string) => invoke<void>('log_info', { msg }),

  updatePrepare: () => invoke<void>('update_prepare'),
  updateAbort: () => invoke<void>('update_abort'),
  updateProbe: () => invoke<string>('update_probe'),
  restartApp: () => invoke<void>('restart_app'),
};

/** 后端错误是字符串；其他异常取 message */
export function errText(e: unknown): string {
  if (typeof e === 'string') return e;
  if (e instanceof Error) return e.message;
  return String(e);
}
