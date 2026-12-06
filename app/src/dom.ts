// 建节点的小工具和图标（Lucide，描边 1.8，和 Peekit 一致）。
import {
  Brush, Check, ChevronDown, ChevronLeft, Circle, Combine, Contrast, Copy, Crop, Download, Ellipsis, Film, Folder, Info, Layers2, LayoutGrid,
  Minus, Moon, PenLine, Pause, Pin, Play, Plus, Power, RotateCcw, Search, SlidersVertical, Square, Sun, Trash, Undo2, Upload, X,
  type IconNode,
} from 'lucide';

type Attrs = Record<string, string | number | boolean | undefined | null>;
type Child = Node | string | null | undefined | false;

export function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Attrs = {}, children: Child[] = []): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === undefined || v === null || v === false) continue;
    if (k === 'class') node.className = String(v);
    else node.setAttribute(k, v === true ? '' : String(v));
  }
  for (const c of children) if (c !== null && c !== undefined && c !== false) node.append(c);
  return node;
}

export function on<K extends keyof HTMLElementEventMap>(node: HTMLElement, type: K, fn: (e: HTMLElementEventMap[K]) => void): HTMLElement {
  node.addEventListener(type, fn);
  return node;
}

// 图标（2026-12-06）：全部取自 Lucide（lucide.dev，ISC 协议），按需 import，打包时只留用到的。
// Artikit 家族（Artikit / Peekit / Lapsit）统一规格：24 网格、currentColor 描边 1.8、圆头圆角。
// 手写字标、录制按钮的三角 / 两竖变形动画不是图标库的事，不走这里。
export type Icon = IconNode;
export const ICON_STROKE = 1.8;

export function svgIcon(icon: Icon, size = 18, stroke = ICON_STROKE): SVGSVGElement {
  const NS = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('width', String(size));
  svg.setAttribute('height', String(size));
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', String(stroke));
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  for (const [tag, attrs] of icon) {
    const n = document.createElementNS(NS, tag);
    for (const [k, v] of Object.entries(attrs)) if (v !== undefined) n.setAttribute(k, String(v));
    svg.append(n);
  }
  return svg;
}

export const I = {
  pause: Pause,
  play: Play,
  stop: Square,
  record: Circle,
  undo: Undo2,
  power: Power,
  restart: RotateCcw,
  back: ChevronLeft,
  chevronDown: ChevronDown,
  check: Check,
  trash: Trash,
  plus: Plus,
  pencil: PenLine,
  merge: Combine,
  folder: Folder,
  download: Download,
  export: Upload,
  search: Search,
  close: X,
  more: Ellipsis,
  crop: Crop,
  info: Info,
  film: Film,
  grid: LayoutGrid,
  sliders: SlidersVertical,
  layers: Layers2,
  pin: Pin,
  brush: Brush,
  // 窗口按钮
  minimize: Minus,
  maximize: Square,
  restore: Copy,
  // 颜色模式开关轨道上的三个小图标
  themeLight: Sun,
  themeSystem: Contrast,
  themeDark: Moon,
} satisfies Record<string, Icon>;

/** 图标按钮（圆形，悬停白底） */
export function iconButton(icon: Icon, label: string, cls = ''): HTMLButtonElement {
  return el('button', { type: 'button', class: `icon-btn ${cls}`.trim(), 'aria-label': label, title: label }, [svgIcon(icon, 18)]);
}

/** 文字按钮。kind：primary（墨色）/ secondary（白底描边）/ ghost / danger（文字，不用红色底） */
export function button(text: string, kind: 'primary' | 'secondary' | 'ghost' | 'danger' = 'secondary', icon?: Icon): HTMLButtonElement {
  return el('button', { type: 'button', class: `btn btn--${kind}` }, [icon ? svgIcon(icon, 16) : null, el('span', {}, [text])]);
}

/** 分段选择（胶囊），选中项墨色 */
export function segmented<T extends string | number>(
  options: { value: T; label: string; disabled?: boolean }[],
  value: T,
  onChange: (v: T) => void,
  label?: string,
): HTMLElement & { set: (v: T) => void } {
  const root = el('div', { class: 'seg', role: 'radiogroup', 'aria-label': label }) as unknown as HTMLElement & { set: (v: T) => void };
  const btns = options.map((o) => {
    const b = el('button', { type: 'button', role: 'radio', disabled: o.disabled }, [o.label]);
    b.addEventListener('click', () => {
      root.set(o.value);
      onChange(o.value);
    });
    root.append(b);
    return b;
  });
  root.set = (v: T) => {
    options.forEach((o, i) => {
      btns[i].setAttribute('aria-checked', String(o.value === v));
      btns[i].classList.toggle('on', o.value === v);
    });
  };
  root.set(value);
  return root;
}

/** 开关 */
export function toggle(on: boolean, onChange: (v: boolean) => void, label: string): HTMLButtonElement & { set: (v: boolean) => void } {
  const b = el('button', { type: 'button', role: 'switch', class: 'switch', 'aria-label': label }, [el('span', { class: 'switch__knob' })]) as HTMLButtonElement & {
    set: (v: boolean) => void;
  };
  let cur = on;
  b.set = (v: boolean) => {
    cur = v;
    b.setAttribute('aria-checked', String(v));
  };
  b.set(on);
  b.addEventListener('click', () => {
    b.set(!cur);
    onChange(cur);
  });
  return b;
}

/** 下拉选择（原生 select，样式统一） */
export function select<T extends string | number>(options: { value: T; label: string }[], value: T, onChange: (v: T) => void, label: string): HTMLSelectElement {
  const s = el('select', { class: 'select', 'aria-label': label }, options.map((o) => el('option', { value: String(o.value) }, [o.label])));
  s.value = String(value);
  if (!options.some((o) => o.value === value)) {
    s.append(el('option', { value: String(value) }, [String(value)]));
    s.value = String(value);
  }
  s.addEventListener('change', () => {
    const o = options.find((x) => String(x.value) === s.value);
    onChange((o ? o.value : (s.value as T)) as T);
  });
  return s;
}
