// 建节点的小工具和图标（线性图标，描边 1.8，和 Peekit 一致）。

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

export function svgIcon(paths: string[], size = 18): SVGSVGElement {
  const NS = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('width', String(size));
  svg.setAttribute('height', String(size));
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '1.8');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  for (const d of paths) {
    const p = document.createElementNS(NS, 'path');
    p.setAttribute('d', d);
    svg.append(p);
  }
  return svg;
}

export const I = {
  pause: ['M9 6v12', 'M15 6v12'],
  play: ['M8 5.5v13l10.5-6.5Z'],
  stop: ['M7 7h10v10H7z'],
  record: ['M12 17a5 5 0 1 0 0-10 5 5 0 0 0 0 10Z'],
  undo: ['M9 14 4 9l5-5', 'M4 9h10.5a5.5 5.5 0 0 1 0 11H11'],
  power: ['M12 3v9', 'M6.3 6.3a8 8 0 1 0 11.4 0'],
  restart: ['M4 4v5h5', 'M5.1 15a7.5 7.5 0 1 0 1.7-7.8L4 9'],
  back: ['M15 18l-6-6 6-6'],
  chevronDown: ['M6 9l6 6 6-6'],
  check: ['M5 12.5l4.5 4.5L19 7.5'],
  trash: ['M4 7h16', 'M10 11v6', 'M14 11v6', 'M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12', 'M9 7V4h6v3'],
  plus: ['M12 5v14', 'M5 12h14'],
  pencil: ['M12 20h9', 'M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z'],
  merge: ['M4 4h6v6H4z', 'M14 14h6v6h-6z', 'M10 7h4a3 3 0 0 1 3 3v4'],
  folder: ['M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z'],
  download: ['M12 4v11', 'M7 10l5 5 5-5', 'M5 20h14'],
  export: ['M12 15V4', 'M7 9l5-5 5 5', 'M5 15v4h14v-4'],
  search: ['M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14Z', 'M20 20l-4-4'],
  close: ['M6 6l12 12', 'M18 6 6 18'],
  more: ['M5 12h.01', 'M12 12h.01', 'M19 12h.01'],
  crop: ['M6 2v14a2 2 0 0 0 2 2h14', 'M18 22V8a2 2 0 0 0-2-2H2'],
  info: ['M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z', 'M12 11v5', 'M12 7.5h.01'],
  film: ['M4 5h16v14H4z', 'M8 5v14', 'M16 5v14', 'M4 9h4', 'M4 15h4', 'M16 9h4', 'M16 15h4'],
  grid: ['M4 4h7v7H4z', 'M13 4h7v7h-7z', 'M4 13h7v7H4z', 'M13 13h7v7h-7z'],
  sliders: ['M4 21v-7', 'M4 10V3', 'M12 21v-9', 'M12 8V3', 'M20 21v-5', 'M20 12V3', 'M1 14h6', 'M9 8h6', 'M17 16h6'],
  layers: ['M12 3 3 8l9 5 9-5Z', 'M3 13l9 5 9-5'],
  pin: ['M12 17v5', 'M9 10.8a2 2 0 0 1-1.1 1.8l-1.8.9A2 2 0 0 0 5 15.2V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.8a2 2 0 0 0-1.1-1.8l-1.8-.9A2 2 0 0 1 15 10.8V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1Z'],
  brush: ['M9.1 11.9 17.1 3.8a2.9 2.9 0 1 1 4 4l-8 8.1', 'M7.1 14.9c-1.7 0-3 1.4-3 3 0 1.3-2.5 1.5-2 2 1.1 1.1 2.5 2 4 2 2.2 0 4-1.8 4-4a3 3 0 0 0-3-3Z'],
  minimize: ['M5 12h14'],
  maximize: ['M7 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2z'],
  restore: [
    'M9 9V6.5A1.5 1.5 0 0 1 10.5 5h7A1.5 1.5 0 0 1 19 6.5v7a1.5 1.5 0 0 1-1.5 1.5H15',
    'M6.5 9h7A1.5 1.5 0 0 1 15 10.5v7a1.5 1.5 0 0 1-1.5 1.5h-7A1.5 1.5 0 0 1 5 17.5v-7A1.5 1.5 0 0 1 6.5 9z',
  ],
};

/** 图标按钮（圆形，悬停白底） */
export function iconButton(icon: string[], label: string, cls = ''): HTMLButtonElement {
  return el('button', { type: 'button', class: `icon-btn ${cls}`.trim(), 'aria-label': label, title: label }, [svgIcon(icon, 18)]);
}

/** 文字按钮。kind：primary（墨色）/ secondary（白底描边）/ ghost / danger（文字，不用红色底） */
export function button(text: string, kind: 'primary' | 'secondary' | 'ghost' | 'danger' = 'secondary', icon?: string[]): HTMLButtonElement {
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
