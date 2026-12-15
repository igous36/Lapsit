// Recorder config editing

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

export function onPendingRestart(fn: (p: boolean) => void): () => void {
  pendingSubs.add(fn);
  fn(pending);
  return () => pendingSubs.delete(fn);
}

function watch(): void {
  if (watching) return;
  watching = true;
  subscribe((s) => {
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

export function onConfigChanged(fn: () => void): Promise<() => void> {
  return listen<{ from: string }>('config-changed', (p) => {
    if (p?.from !== selfLabel()) fn();
  });
}
