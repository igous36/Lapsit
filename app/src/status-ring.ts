// 标题旁的发光圆环（2026-12-05）：从 Peekit 左上角的计数圆环（Peekit 仓库 src/view/counter.ts）移植。
//
//   ╭ 外圈 ╮  正在录的画布的主题色（ring-palette.ts），磨砂模糊 + 泛光，录制中慢慢转着流动；
//   │ (●) │  没在录时：最近一件作品封面的颜色，停着不转；没有作品时是中性灰
//   ╰─────╯  内圈：一直是完整的圆，只按录制状态换颜色（未运行 / 待机 / 录制中 / 已暂停）；录制中红色闪烁
//
// 悬停（或键盘聚焦）圆环：下方弹出提示，录制中是正在录的文件名和已录帧数，其余时候是状态
//
// 性能：取色只在窗口看得见、且在最前（获得焦点或置顶）时做，最多 10 秒一次（shouldSample）；
// 窗口不在最前时记下最新的缩略图，回到前台再补算。外圈的流动是 CSS 动画（只转 transform），没在录就停。
import { fileSrc } from './api';
import { el } from './dom';
import { glowFor, NEUTRAL_RING, pickPalette, shouldSample } from './ring-palette';

export type RingState = 'off' | 'idle' | 'recording' | 'paused';

const SIZE = 24;

/** 缩略图缩到 24×24 的像素 */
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
  /** 等着分析的缩略图（窗口不在最前、或还在节流时先记下） */
  private pending: string | null = null;
  /** 已经分析过的缩略图：同一张不重复算 */
  private analyzed: string | null = null;
  private busy = false;
  private retryTimer = 0;
  /** 悬停提示：挂在 body 上（标题栏裁切内容），位置按圆环算 */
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

  /** 内圈颜色跟着录制状态；外圈只有录制中在转 */
  setState(state: RingState, label: string): void {
    this.root.dataset.state = state;
    this.root.setAttribute('aria-label', label);
  }

  /** 悬停提示的内容：第一行粗一点（文件名或状态），其余是说明（帧数） */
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

  /** 提示放在圆环正下方，左边不超出窗口 */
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

  /** 新的画布缩略图（录制中存帧时、或换了作品时）；没有图时回到中性灰 */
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
      // 只差节流：到点再试一次（不在最前就等 focus / visibilitychange）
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
        /* 读不了这张图：保持现在的颜色 */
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
