// 自动更新的接线：把 updater.ts 的状态机接到 Tauri 的更新插件、录制服务和界面提示上。
// 顶栏按钮和设置里的那一行各自订阅 updater（下载进度在顶栏按钮上）；提示条在这里统一弹。

import { api, checkForUpdate, inTauri } from './api';
import { confirmDialog, toast } from './overlay';
import { current as recorderNow } from './recorder';
import { UPDATE_TEXT } from './update-labels';
import {
  AUTO_CHECK_DELAY, AUTO_CHECK_EVERY, Updater, announcedVersion, markAnnounced, percentOf, shouldAnnounce, type UpdateState,
} from './updater';

export const updater = new Updater({
  check: checkForUpdate,
  beforeInstall: () => api.updatePrepare(),
  installFailed: () => api.updateAbort(),
  restart: () => api.restartApp(),
});

/** 用户点了“更新”：正在录制时先确认（装更新要让录制服务退出，这段会话会正常结束，装完自动重新拉起） */
export async function startUpdate(): Promise<void> {
  if (updater.busy) return;
  const k = recorderNow().status?.state.kind;
  if (k === 'recording' || k === 'paused') {
    const ok = await confirmDialog({
      title: '安装更新',
      message: '当前正在录制。安装更新时录制服务将退出，当前会话正常结束，安装完成后录制服务自动重启。',
      ok: '更新',
    });
    if (!ok) return;
  }
  await updater.install();
}

/** 设置里打开了自动检查：马上查一次 */
export function autoUpdateTurnedOn(): void {
  void updater.check();
}

/** 启动时调用：发版自测，或者 5 秒后开始自动检查（之后每 12 小时）；状态变化弹提示条 */
export function initUpdates(): void {
  updater.subscribe(onUpdate);
  if (!inTauri && !import.meta.env.DEV) return;
  const auto = async () => {
    const prefs = await api.prefs().catch(() => null);
    if (prefs?.autoUpdate ?? true) await updater.check();
  };
  void api
    .updateProbe()
    .catch(() => '')
    .then((mode) => {
      if (mode) void runProbe(mode);
      else window.setTimeout(() => void auto(), AUTO_CHECK_DELAY);
    });
  window.setInterval(() => void auto(), AUTO_CHECK_EVERY);
}

const STICKY = 10 * 60 * 1000;

function onUpdate(s: UpdateState): void {
  const install = () => void startUpdate();
  if (shouldAnnounce(s, announcedVersion()) && s.kind === 'available') {
    // 每个版本只弹一次；之后顶栏的更新按钮和“设置”上的蓝点一直在
    markAnnounced(s.version);
    toast(UPDATE_TEXT.toast(s.version), { label: UPDATE_TEXT.now, run: install }, 8000);
  } else if (s.kind === 'installing') {
    toast(UPDATE_TEXT.restarting, undefined, STICKY);
  } else if (s.kind === 'failed' && s.stage === 'install') {
    toast(UPDATE_TEXT.failed(s.msg), { label: UPDATE_TEXT.retry, run: install }, 8000);
  }
}

/**
 * 更新自测（环境变量 LAPSIT_UPDATE_PROBE）：check 只检查；download 再下载、验签（不安装）；install 下载后直接安装。
 * 每一步打到终端，前缀“[更新自测]”。用法见 ARCHITECTURE.md 的“自动更新和发版”。
 */
async function runProbe(mode: string): Promise<void> {
  const log = (m: string) => void api.logInfo(`[更新自测] ${m}`).catch(() => {});
  log(`模式 ${mode}`);
  const off = updater.subscribe((s) => {
    if (s.kind === 'downloading') {
      const p = percentOf(s.got, s.total);
      if (p === null || p % 25 === 0) log(`下载中 ${s.got} / ${s.total ?? '?'} 字节`);
    } else {
      log(JSON.stringify(s));
    }
  });
  await updater.check(true);
  if (updater.state.kind === 'available' && mode !== 'check') {
    await updater.install(mode !== 'install');
    if (updater.state.kind === 'available') log('下载完成，签名校验通过（没有安装）');
  }
  log('结束');
  off();
}
