// Photoshop、Krita 插件的安装：设置页的按钮和启动时的提示共用。

import { api, errText } from './api';
import { confirmDialog, toast } from './overlay';

let lastError: string | null = null;
const listeners = new Set<() => void>();

/** 上次安装失败的原因（安装脚本写的哪一步、为什么）；成功或取消后清空 */
export function pluginError(): string | null {
  return lastError;
}

/** 安装结果变了（设置页据此刷新插件状态） */
export function onPluginChange(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

/** 以管理员身份安装或更新插件（会弹 UAC）。成功返回 true */
export async function installPlugin(): Promise<boolean> {
  let ok = false;
  try {
    await api.installPlugin();
    lastError = null;
    ok = true;
    toast('插件已安装。重启 Photoshop 后，可在“增效工具 → Lapsit”中打开。');
  } catch (e) {
    const msg = errText(e);
    // 用户在 UAC 里点了“否”不算失败，不留提示
    lastError = msg.startsWith('已取消') ? null : msg;
    toast(msg, undefined, 8000);
  }
  for (const f of listeners) f();
  return ok;
}

/**
 * 启动时：本机装了插件支持的 Photoshop，插件却没装或版本旧了，弹窗让用户选择是否安装。
 * 选“暂不安装”记下当前插件版本，同一版本不再提示（设置页仍可安装）。
 */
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

/** 上次安装 Krita 插件失败的原因；成功后清空 */
export function kritaPluginError(): string | null {
  return kritaError;
}

/** 安装或更新 Krita 插件（复制到 Krita 的插件目录并在 Krita 设置中启用，不需要管理员权限）。成功返回 true */
export async function installKritaPlugin(): Promise<boolean> {
  let ok = false;
  try {
    await api.installKritaPlugin();
    kritaError = null;
    ok = true;
    toast('Krita 插件已安装并启用。重启 Krita 后生效，状态可在“设置 → 面板 → Lapsit 延时录制”中查看。');
  } catch (e) {
    kritaError = errText(e);
    toast(kritaError, undefined, 8000);
  }
  for (const f of listeners) f();
  return ok;
}

/**
 * 启动时：本机有 Krita，Krita 插件却没装或版本旧了，弹窗让用户选择是否安装。
 * 选“暂不安装”记下当前插件版本，同一版本不再提示（设置页仍可安装）。
 */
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
