// Photoshop and Krita plugin install

import { api, errText } from './api';
import { confirmDialog, toast } from './overlay';

let lastError: string | null = null;
const listeners = new Set<() => void>();

export function pluginError(): string | null {
  return lastError;
}

export function onPluginChange(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

export async function installPlugin(): Promise<boolean> {
  let ok = false;
  try {
    await api.installPlugin();
    lastError = null;
    ok = true;
    toast('插件已安装。重启 Photoshop 后，可在“增效工具 → Lapsit”中打开。');
  } catch (e) {
    const msg = errText(e);
    lastError = msg.startsWith('已取消') ? null : msg;
    toast(msg, undefined, 8000);
  }
  for (const f of listeners) f();
  return ok;
}

export async function offerPluginInstall(): Promise<void> {
  const [st, prefs] = await Promise.all([api.pluginStatus(), api.prefs()]).catch(() => [null, null] as const);
  if (!st || !prefs || !st.available || !st.version || st.photoshop.length === 0 || st.installed === 'current') return;
  if (prefs.pluginPromptDismissed === st.version) return;
  const outdated = st.installed === 'outdated';
  const ok = await confirmDialog({
    title: outdated ? '更新 Photoshop 插件' : '安装 Photoshop 插件',
    message: outdated
      ? `已安装的 Lapsit 插件（v${st.installedVersion}）可更新至 v${st.version}。更新需要管理员权限，重启 Photoshop 后生效。`
      : `检测到 ${st.photoshop[0]}。安装 Lapsit 插件后，可直接读取 Photoshop 画布进行录制，录制服务随 Photoshop 自动启动。安装需要管理员权限，重启 Photoshop 后生效。`,
    ok: outdated ? '更新' : '安装',
    cancel: outdated ? '暂不更新' : '暂不安装',
  });
  if (!ok) {
    await api.setPrefs({ ...prefs, pluginPromptDismissed: st.version }).catch(() => {});
    return;
  }
  await installPlugin();
}

let kritaError: string | null = null;

export function kritaPluginError(): string | null {
  return kritaError;
}

export async function installKritaPlugin(): Promise<boolean> {
  let ok = false;
  try {
    await api.installKritaPlugin();
    kritaError = null;
    ok = true;
    toast('Krita 插件已安装并启用，重启 Krita 后生效。');
  } catch (e) {
    kritaError = errText(e);
    toast(kritaError, undefined, 8000);
  }
  for (const f of listeners) f();
  return ok;
}

export async function offerKritaPluginInstall(): Promise<void> {
  const [st, prefs] = await Promise.all([api.kritaPluginStatus(), api.prefs()]).catch(() => [null, null] as const);
  if (!st || !prefs || !st.available || !st.version || !st.krita || (st.installed === 'current' && st.enabled)) return;
  if (prefs.kritaPromptDismissed === st.version) return;
  const outdated = st.installed === 'outdated';
  const running = st.running ? '安装前需先关闭 Krita。' : '';
  const ok = await confirmDialog({
    title: outdated ? '更新 Krita 插件' : '安装 Krita 插件',
    message: outdated
      ? `已安装的 Lapsit Krita 插件（v${st.installedVersion}）可更新至 v${st.version}。${running}重启 Krita 后生效。`
      : `检测到 Krita。安装 Lapsit 插件后，可直接读取 Krita 画布进行录制，画面不受缩放、旋转与翻转视图影响，录制服务随 Krita 自动启动。${running}无需管理员权限，重启 Krita 后生效。`,
    ok: outdated ? '更新' : '安装',
    cancel: outdated ? '暂不更新' : '暂不安装',
  });
  if (!ok) {
    await api.setPrefs({ ...prefs, kritaPromptDismissed: st.version }).catch(() => {});
    return;
  }
  await installKritaPlugin();
}
