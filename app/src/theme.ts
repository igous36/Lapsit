// 外观：浅色 / 深色 / 跟随系统，默认跟随系统。和 Peekit、Artikit 同一套做法（src/theme.ts），存在 localStorage。
// 生效方式：<html data-theme="dark">，styles.css 里的深色变量挂在这个选择器上。
// 几个窗口共用同一个 localStorage：一个窗口里换了，其他窗口收到 storage 事件跟着换。
// 换深浅时整个界面交叉淡入淡出（View Transitions，和 Peekit 一样）；减少动态效果时直接换。

export type ThemePref = 'light' | 'dark' | 'system';
export type Theme = 'light' | 'dark';

const KEY = 'lapsit.theme';
const listeners: ((t: Theme) => void)[] = [];
const query = typeof window !== 'undefined' ? window.matchMedia('(prefers-color-scheme: dark)') : null;
const reducedMotion = typeof window !== 'undefined' ? window.matchMedia('(prefers-reduced-motion: reduce)') : null;

let pref: ThemePref = readPref();
let applied: Theme | null = null;

function readPref(): ThemePref {
  try {
    const v = localStorage.getItem(KEY);
    if (v === 'light' || v === 'dark' || v === 'system') return v;
  } catch {
    /* 存储不可用：用默认值 */
  }
  return 'system';
}

/** 偏好 + 系统当前的深浅 → 实际用哪套 */
export function resolveTheme(p: ThemePref, systemDark: boolean): Theme {
  if (p === 'system') return systemDark ? 'dark' : 'light';
  return p;
}

export function themePref(): ThemePref {
  return pref;
}

export function theme(): Theme {
  return resolveTheme(pref, !!query?.matches);
}

export function setThemePref(p: ThemePref): void {
  pref = p;
  try {
    localStorage.setItem(KEY, p);
  } catch {
    /* 存不下就只在这次生效 */
  }
  apply(true);
}

/** 深浅变了（含启动时第一次） */
export function onThemeChange(fn: (t: Theme) => void): void {
  listeners.push(fn);
  if (applied) fn(applied);
}

const prefListeners: ((p: ThemePref) => void)[] = [];
/** 偏好变了（别的窗口里换的也算）：设置页的拨动开关跟着动 */
export function onThemePrefChange(fn: (p: ThemePref) => void): () => void {
  prefListeners.push(fn);
  return () => prefListeners.splice(prefListeners.indexOf(fn), 1);
}

/** 启动时调用一次（在建界面之前，避免先画一帧浅色） */
export function initTheme(): void {
  query?.addEventListener('change', () => {
    if (pref === 'system') apply(true);
  });
  window.addEventListener('storage', (e) => {
    if (e.key !== KEY) return;
    pref = readPref();
    prefListeners.forEach((f) => f(pref));
    apply(true);
  });
  apply(false);
}

function apply(animate: boolean): void {
  const t = theme();
  const root = document.documentElement;
  const commit = () => {
    root.dataset.theme = t;
    // 让滚动条、输入框这些系统控件也跟着深浅
    root.style.colorScheme = t;
  };
  const doc = document as Document & { startViewTransition?: (cb: () => void) => { finished: Promise<void> } };
  if (animate && root.dataset.theme !== t && doc.startViewTransition && !reducedMotion?.matches) {
    doc.startViewTransition(commit);
  } else {
    commit();
  }
  if (t === applied) return;
  applied = t;
  for (const fn of listeners) fn(t);
}
