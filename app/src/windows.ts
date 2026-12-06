// 窗口：主窗口是窄条（状态 + 作品列表），作品详情、设置、画布区域框选各开一个窗口（src-tauri/src/windows.rs）。
// 每个窗口加载同一个 index.html，按窗口的 label 决定显示什么；浏览器里调界面时看地址里的 ?view=。

import { api, inTauri } from './api';
import { el, I, iconButton, svgIcon } from './dom';

export type WindowKind =
  | { kind: 'main' }
  | { kind: 'settings' }
  | { kind: 'artwork'; id: string }
  | { kind: 'crop'; process: string };

function tauriLabel(): string | null {
  const w = window as unknown as { __TAURI_INTERNALS__?: { metadata?: { currentWindow?: { label?: string } } } };
  return w.__TAURI_INTERNALS__?.metadata?.currentWindow?.label ?? null;
}

function unhex(s: string): string {
  const bytes = new Uint8Array((s.match(/../g) ?? []).map((h) => parseInt(h, 16)));
  return new TextDecoder().decode(bytes);
}

export function windowKind(): WindowKind {
  const label = inTauri ? tauriLabel() : null;
  if (label) {
    if (label === 'settings') return { kind: 'settings' };
    if (label.startsWith('art-')) return { kind: 'artwork', id: label.slice(4) };
    if (label.startsWith('crop-')) return { kind: 'crop', process: unhex(label.slice(5)) };
    return { kind: 'main' };
  }
  const q = new URLSearchParams(location.search);
  const v = q.get('view');
  if (v === 'settings') return { kind: 'settings' };
  if (v === 'artwork' && q.get('id')) return { kind: 'artwork', id: q.get('id')! };
  if (v === 'crop' && q.get('id')) return { kind: 'crop', process: q.get('id')! };
  return { kind: 'main' };
}

/** 这个窗口的 label（发事件时标出是谁发的，自己收到就跳过） */
export function selfLabel(): string {
  const k = windowKind();
  return k.kind === 'artwork' ? `art-${k.id}` : k.kind === 'crop' ? `crop-${k.process}` : k.kind;
}

const SECTION_KEY = 'lapsit.settingsSection';

export function openArtwork(id: string): void {
  void api.openWindow('artwork', id).catch(() => {});
}

/** 打开设置窗口；section：滚到哪个分区（新开的窗口从 localStorage 读，开着的窗口收到 settings-section 事件） */
let settingsOpening = 0;

export function openSettings(section?: string): void {
  // 窗口还在建的时候再点：不重复发请求（要滚到某个分区的照发，开着的窗口会收到事件）
  const now = Date.now();
  if (!section && now - settingsOpening < 1500) return;
  settingsOpening = now;
  try {
    if (section) localStorage.setItem(SECTION_KEY, section);
  } catch {
    /* 存不了就不滚 */
  }
  void api.openWindow('settings', undefined, section).catch(() => {});
}

export function openCrop(process: string): void {
  void api.openWindow('crop', process).catch(() => {});
}

/** 设置窗口启动时：要滚到的分区（读一次就清掉） */
export function takeSettingsSection(): string | null {
  try {
    const v = localStorage.getItem(SECTION_KEY);
    localStorage.removeItem(SECTION_KEY);
    return v;
  } catch {
    return null;
  }
}

/**
 * 无边框窗口的标题栏：左边标题，右边窗口按钮。整条可以拖动窗口。
 * opts.pin：主窗口的置顶按钮；opts.maximize：详情、设置窗口能最大化（主窗口窄条不能）
 */
export function winbar(title: Node | string, opts: { pin?: { on: boolean; set: (on: boolean) => void }; maximize?: boolean; extra?: HTMLElement[] } = {}): HTMLElement {
  const buttons: HTMLElement[] = [...(opts.extra ?? [])];
  if (opts.pin) {
    const pin = iconButton(I.pin, '窗口置顶', 'win-btn win-btn--pin');
    const sync = (on: boolean) => {
      pin.classList.toggle('on', on);
      pin.setAttribute('aria-pressed', String(on));
      pin.title = on ? '取消置顶' : '窗口置顶';
    };
    let on = opts.pin.on;
    sync(on);
    pin.addEventListener('click', () => {
      on = !on;
      sync(on);
      opts.pin!.set(on);
    });
    buttons.push(pin);
  }
  const min = iconButton(I.minimize, '最小化', 'win-btn');
  const max = opts.maximize ? iconButton(I.maximize, '最大化', 'win-btn') : null;
  const close = iconButton(I.close, '关闭', 'win-btn win-btn--close');
  buttons.push(min, ...(max ? [max] : []), close);
  const controls = el('div', { class: 'window-controls' }, buttons);
  if (inTauri) {
    void import('@tauri-apps/api/window').then(({ getCurrentWindow }) => {
      const w = getCurrentWindow();
      min.addEventListener('click', () => void w.minimize());
      close.addEventListener('click', () => void w.close());
      if (max) {
        max.addEventListener('click', () => void w.toggleMaximize());
        const sync = async () => {
          const m = await w.isMaximized();
          max.replaceChildren(svgIcon(m ? I.restore : I.maximize, 16));
          max.setAttribute('aria-label', m ? '还原' : '最大化');
          max.title = m ? '还原' : '最大化';
        };
        void sync();
        void w.onResized(() => void sync());
      }
    });
  } else {
    close.addEventListener('click', () => window.close());
  }
  const titleEl = el('div', { class: 'winbar__title', 'data-tauri-drag-region': true }, [title]);
  return el('header', { class: 'winbar', 'data-tauri-drag-region': true }, [titleEl, controls]);
}

/** 关掉当前窗口（详情窗口里删了作品、框选完画布区域） */
export function closeSelf(): void {
  if (!inTauri) return window.close();
  void import('@tauri-apps/api/window').then(({ getCurrentWindow }) => void getCurrentWindow().close());
}
