// Auto-update wiring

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

export function autoUpdateTurnedOn(): void {
  void updater.check();
}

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
    markAnnounced(s.version);
    toast(UPDATE_TEXT.toast(s.version), { label: UPDATE_TEXT.now, run: install }, 8000);
  } else if (s.kind === 'installing') {
    toast(UPDATE_TEXT.restarting, undefined, STICKY);
  } else if (s.kind === 'failed' && s.stage === 'install') {
    toast(UPDATE_TEXT.failed(s.msg), { label: UPDATE_TEXT.retry, run: install }, 8000);
  }
}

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
