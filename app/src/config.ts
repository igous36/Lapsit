// 改录制服务的设置（config.json）：存盘，按需重启录制服务让它生效。主窗口的绘画软件列表、设置窗口、框选窗口共用。
// 录制服务在待机：马上重启；正在录：先不打断，等这次会话结束（变回待机）再重启。
// 存完通知其他窗口（config-changed），它们重新读设置，免得拿着旧的设置覆盖回去。

import { api, emitAll, errText, listen, type Config } from './api';
import { toast } from './overlay';
import { current as recorderNow, subscribe } from './recorder';
import { selfLabel } from './windows';

let pending = false;
let watching = false;
const pendingSubs = new Set<(p: boolean) => void>();

function setPending(p: boolean): void {
  pending = p;
  pendingSubs.forEach((f) => f(p));
}

/** 有没有等着重启才生效的设置（设置窗口顶上的提示条用） */
export function onPendingRestart(fn: (p: boolean) => void): () => void {
  pendingSubs.add(fn);
  fn(pending);
  return () => pendingSubs.delete(fn);
}

function watch(): void {
  if (watching) return;
  watching = true;
  subscribe((s) => {
    // 录完了：之前没生效的设置现在重启生效
    if (pending && s.running && s.status?.state.kind === 'idle') void restartRecorder(true);
  });
}

export async function restartRecorder(quiet: boolean): Promise<void> {
  setPending(false);
  try {
    await api.restart();
    if (!quiet) toast('录制服务已重启');
  } catch (e) {
    toast(errText(e));
  }
}

/** 存设置。返回 false 表示没存上（已提示） */
export async function saveConfig(cfg: Config): Promise<boolean> {
  try {
    const running = await api.saveConfig(cfg);
    void emitAll('config-changed', { from: selfLabel() }).catch(() => {});
    if (!running) return true;
    const st = recorderNow().status?.state.kind;
    if (st === 'idle') await restartRecorder(true);
    else {
      watch();
      setPending(true);
    }
    return true;
  } catch (e) {
    toast(errText(e));
    return false;
  }
}

/** 别的窗口改了设置：重新读 */
export function onConfigChanged(fn: () => void): Promise<() => void> {
  return listen<{ from: string }>('config-changed', (p) => {
    if (p?.from !== selfLabel()) fn();
  });
}
