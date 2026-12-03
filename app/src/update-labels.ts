// 自动更新在顶栏和设置里的文字（和 Peekit 的 view/update-labels.ts 一样）。纯函数，单测不用加载 DOM。
import { percentOf, type UpdateState } from './updater';

export const UPDATE_TEXT = {
  downloadingPlain: '正在下载更新…',
  downloading: (p: number) => `正在下载更新… ${p}%`,
  installing: '正在安装更新…',
  restarting: '正在安装更新，装好后 Lapsit 会自动重新打开',
  failed: (msg: string) => `更新失败：${msg}`,
  retry: '重试',
  toast: (v: string) => `Lapsit ${v} 已发布`,
  now: '更新',
};

const downloading = (s: { got: number; total: number | null }): string => {
  const p = percentOf(s.got, s.total);
  return p === null ? UPDATE_TEXT.downloadingPlain : UPDATE_TEXT.downloading(p);
};

/** 顶栏要不要显示更新按钮（“设置”标签上的蓝点同步）：有新版本、正在下载 / 安装、安装失败可以重试 */
export const showsUpdateRow = (s: UpdateState): boolean =>
  s.kind === 'available' || s.kind === 'downloading' || s.kind === 'installing' || (s.kind === 'failed' && s.stage === 'install');

/** 顶栏更新按钮的文字 */
export function updateRowLabel(s: UpdateState): string {
  switch (s.kind) {
    case 'available':
      return `更新到 ${s.version}`;
    case 'downloading':
      return downloading(s);
    case 'installing':
      return UPDATE_TEXT.installing;
    case 'failed':
      return '更新失败，点击重试';
    default:
      return '';
  }
}

/** 设置里“版本”那一行：状态文字 + 文字按钮（没有按钮时 action 为 null） */
export function aboutUpdateLine(s: UpdateState): { status: string; action: 'check' | 'install' | null; label: string } {
  switch (s.kind) {
    case 'idle':
      return { status: '', action: 'check', label: '检查更新' };
    case 'checking':
      return { status: '正在检查更新…', action: null, label: '' };
    case 'latest':
      return { status: '已是最新版本', action: 'check', label: '检查更新' };
    case 'available':
      return { status: `有新版本 ${s.version}`, action: 'install', label: UPDATE_TEXT.now };
    case 'downloading':
      return { status: downloading(s), action: null, label: '' };
    case 'installing':
      return { status: UPDATE_TEXT.installing, action: null, label: '' };
    case 'failed':
      return s.stage === 'check'
        ? { status: '检查更新失败', action: 'check', label: UPDATE_TEXT.retry }
        : { status: UPDATE_TEXT.failed(s.msg), action: 'install', label: UPDATE_TEXT.retry };
  }
}
