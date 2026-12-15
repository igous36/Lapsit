// Glowing status ring

import { fileSrc } from './api';
import { el } from './dom';
import { glowFor, NEUTRAL_RING, pickPalette, shouldSample } from './ring-palette';

export type RingState = 'off' | 'idle' | 'recording' | 'paused';

const SIZE = 24;

async function sample(url: string): Promise<Uint8ClampedArray> {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const bmp = await createImageBitmap(await res.blob(), { resizeWidth: SIZE, resizeHeight: SIZE, resizeQuality: 'low' });
  try {
    const canvas = new OffscreenCanvas(SIZE, SIZE);
    const g = canvas.getContext('2d');
    if (!g) throw new Error('no 2d context');
    g.drawImage(bmp, 0, 0);
    return g.getImageData(0, 0, SIZE, SIZE).data;
  } finally {
    bmp.close();
  }
}

export class StatusRing {
  readonly root: HTMLElement;
  private pinned = false;
  private lastSample = -Infinity;
  private pending: string | null = null;
  private analyzed: string | null = null;
  private busy = false;
  private retryTimer = 0;
  private tip = el('div', { class: 'ring-tip', role: 'tooltip', id: 'ring-tip', hidden: true });

  constructor() {
    const orbit = el('span', { class: 'sr-orbit' }, [el('span', { class: 'sr-bloom' }), el('span', { class: 'sr-flow' })]);
    this.root = el('span', { class: 'status-ring', role: 'img', tabindex: 0, 'aria-describedby': 'ring-tip' }, [
      orbit,
      el('span', { class: 'sr-disc' }, [el('span', { class: 'sr-core' })]),
    ]);
    document.body.append(this.tip);
    const show = () => this.showTip(true);
    const hide = () => this.showTip(false);
    this.root.addEventListener('mouseenter', show);
    this.root.addEventListener('mouseleave', hide);
    this.root.addEventListener('focus', show);
    this.root.addEventListener('blur', hide);
    this.setColors([...NEUTRAL_RING]);
    this.setState('off', '录制服务未运行');
    const retry = () => this.flush();
    window.addEventListener('focus', retry);
    document.addEventListener('visibilitychange', retry);
  }

  setState(state: RingState, label: string): void {
    this.root.dataset.state = state;
    this.root.setAttribute('aria-label', label);
  }

  setInfo(lines: readonly string[]): void {
    const key = lines.join('\n');
    if (this.tip.dataset.key === key) return;
    this.tip.dataset.key = key;
    this.tip.replaceChildren(...lines.map((t, i) => el('div', { class: i ? 'ring-tip__sub' : 'ring-tip__main' }, [t])));
    if (!this.tip.hidden) this.placeTip();
  }

  private showTip(on: boolean): void {
    this.tip.hidden = !on;
    this.root.classList.toggle('is-hover', on);
    if (on) this.placeTip();
  }

  private placeTip(): void {
    const r = this.root.getBoundingClientRect();
    const w = this.tip.offsetWidth;
    const left = Math.max(8, Math.min(window.innerWidth - w - 8, r.left + r.width / 2 - w / 2));
    this.tip.style.left = `${Math.round(left)}px`;
    this.tip.style.top = `${Math.round(r.bottom + 8)}px`;
  }

  setPinned(on: boolean): void {
    this.pinned = on;
    this.flush();
  }

  setSource(path: string | null): void {
    if (!path) {
      this.pending = null;
      this.analyzed = null;
      this.setColors([...NEUTRAL_RING]);
      return;
    }
    if (path === this.analyzed) return;
    this.pending = path;
    this.flush();
  }

  private flush(): void {
    if (!this.pending || this.busy) return;
    const now = performance.now();
    const ok = shouldSample({ visible: document.visibilityState === 'visible', focused: document.hasFocus(), pinned: this.pinned, now, last: this.lastSample });
    if (!ok) {
      if (document.visibilityState === 'visible' && (document.hasFocus() || this.pinned)) {
        window.clearTimeout(this.retryTimer);
        this.retryTimer = window.setTimeout(() => this.flush(), Math.max(0, this.lastSample + 10_000 - now) + 50);
      }
      return;
    }
    const path = this.pending;
    this.pending = null;
    this.lastSample = now;
    this.busy = true;
    sample(fileSrc(path))
      .then((px) => {
        this.analyzed = path;
        this.setColors(pickPalette(px, 3));
      })
      .catch(() => {
      })
      .finally(() => {
        this.busy = false;
        if (this.pending) this.flush();
      });
  }

  private setColors(colors: readonly string[]): void {
    for (let i = 0; i < 3; i++) this.root.style.setProperty(`--sr-c${i + 1}`, colors[i % colors.length]);
    this.root.style.setProperty('--sr-glow', glowFor(colors).toFixed(3));
  }
}
