// Auto-update labels

import { percentOf, type UpdateState } from './updater';

export const UPDATE_TEXT = {
  downloadingPlain: '正在下载更新…',
  downloading: (p: number) => `正在下载更新… ${p}%`,
  installing: '正在安装更新…',
  restarting: '正在安装更新，完成后 Lapsit 将自动重启',
  failed: (msg: string) => `更新失败：${msg}`,
  retry: '重试',
  toast: (v: string) => `Lapsit ${v} 已发布`,
  now: '更新',
};

const downloading = (s: { got: number; total: number | null }): string => {
  const p = percentOf(s.got, s.total);
  return p === null ? UPDATE_TEXT.downloadingPlain : UPDATE_TEXT.downloading(p);
};

export const showsUpdateRow = (s: UpdateState): boolean =>
  s.kind === 'available' || s.kind === 'downloading' || s.kind === 'installing' || (s.kind === 'failed' && s.stage === 'install');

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
