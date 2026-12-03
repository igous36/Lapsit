// 浅色 / 深色 / 跟随系统。存在本机（localStorage），读不到就跟随系统。

export type ThemeMode = 'light' | 'dark' | 'system';
const KEY = 'lapsit.theme';

export function themeMode(): ThemeMode {
  try {
    const v = localStorage.getItem(KEY);
    if (v === 'light' || v === 'dark' || v === 'system') return v;
  } catch {
    /* 读不到就跟随系统 */
  }
  return 'system';
}

const media = window.matchMedia('(prefers-color-scheme: dark)');

export function applyTheme(mode: ThemeMode = themeMode()): void {
  const dark = mode === 'dark' || (mode === 'system' && media.matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
}

export function setThemeMode(mode: ThemeMode): void {
  try {
    localStorage.setItem(KEY, mode);
  } catch {
    /* 存不了也照样切换 */
  }
  applyTheme(mode);
}

media.addEventListener('change', () => applyTheme());
