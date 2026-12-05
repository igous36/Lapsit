// 标题旁圆环外圈的颜色（纯函数）：从正在录的画布缩略图里挑 3 个主题色，算法照搬 Peekit（src/engine/palette.ts）。
//
// 做法：把缩略图缩到 24×24，按每个通道 4 位量化分桶计数；分数 = 像素数 × (0.35 + 饱和度)，
// 鲜明一点的颜色优先、但大面积的底色也有机会；按分数从高到低挑，和已经挑中的颜色要有足够区别。
// 挑不够（画面颜色很单一）就用主色转一转色相补齐。泛光强度跟着颜色亮度（glowFor）。

/** 两种颜色至少差这么多（RGB 欧氏距离，0–441）才算“不同” */
export const MIN_COLOR_DIST = 56;

/** 没有画布可取色时的外圈：中性灰（和 Peekit 圆环的初始色一样） */
export const NEUTRAL_RING = ['#A5A5A0', '#C4C4BF', '#85857F'] as const;

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));
const hex2 = (v: number) => Math.round(clamp(v, 0, 255)).toString(16).padStart(2, '0');
const toHex = (r: number, g: number, b: number) => `#${hex2(r)}${hex2(g)}${hex2(b)}`.toUpperCase();

function rgbOf(hex: string): [number, number, number] {
  const n = /^#[0-9a-f]{6}$/i.test(hex) ? hex : '#808080';
  return [parseInt(n.slice(1, 3), 16), parseInt(n.slice(3, 5), 16), parseInt(n.slice(5, 7), 16)];
}

const dist = (a: readonly number[], b: readonly number[]) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);

interface Hsl {
  h: number;
  s: number;
  l: number;
}

function hexToHsl(hex: string): Hsl {
  const [r, g, b] = rgbOf(hex).map((v) => v / 255);
  const max = Math.max(r, g, b), min = Math.min(r, g, b);
  const l = (max + min) / 2;
  const d = max - min;
  let h = 0, s = 0;
  if (d > 1e-9) {
    s = d / (1 - Math.abs(2 * l - 1));
    if (max === r) h = ((g - b) / d) % 6;
    else if (max === g) h = (b - r) / d + 2;
    else h = (r - g) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  return { h, s: s * 100, l: l * 100 };
}

function hslToHex({ h, s, l }: Hsl): string {
  const S = clamp(s, 0, 100) / 100, L = clamp(l, 0, 100) / 100;
  const H = ((h % 360) + 360) % 360;
  const c = (1 - Math.abs(2 * L - 1)) * S;
  const x = c * (1 - Math.abs(((H / 60) % 2) - 1));
  const m = L - c / 2;
  const [r, g, b] = H < 60 ? [c, x, 0] : H < 120 ? [x, c, 0] : H < 180 ? [0, c, x] : H < 240 ? [0, x, c] : H < 300 ? [x, 0, c] : [c, 0, x];
  return toHex((r + m) * 255, (g + m) * 255, (b + m) * 255);
}

/** 从 RGBA 像素里挑 k 个主题色（#RRGGBB）；透明像素不算 */
export function pickPalette(px: Uint8ClampedArray | readonly number[], k = 3): string[] {
  const bins = new Map<number, { n: number; r: number; g: number; b: number }>();
  for (let i = 0; i + 3 < px.length; i += 4) {
    if (px[i + 3] < 128) continue;
    const r = px[i], g = px[i + 1], b = px[i + 2];
    const key = ((r >> 4) << 8) | ((g >> 4) << 4) | (b >> 4);
    const bin = bins.get(key);
    if (bin) {
      bin.n++;
      bin.r += r;
      bin.g += g;
      bin.b += b;
    } else {
      bins.set(key, { n: 1, r, g, b });
    }
  }
  const scored = [...bins.values()].map((x) => {
    const c: [number, number, number] = [x.r / x.n, x.g / x.n, x.b / x.n];
    const sat = (Math.max(...c) - Math.min(...c)) / 255;
    return { c, score: x.n * (0.35 + sat) };
  });
  scored.sort((a, b) => b.score - a.score);
  const picked: [number, number, number][] = [];
  for (const s of scored) {
    if (picked.every((p) => dist(p, s.c) >= MIN_COLOR_DIST)) picked.push(s.c);
    if (picked.length >= k) break;
  }
  if (!picked.length) return derivePalette('#808080', k);
  const out = picked.map((c) => toHex(c[0], c[1], c[2]));
  return out.length >= k ? out : [...out, ...derivePalette(out[0], k).slice(1, 1 + k - out.length)];
}

/** 只有一个主色时：色相往两边各转一点、明暗错开，凑成 k 个（灰色就只变明暗） */
export function derivePalette(hex: string, k = 3): string[] {
  const base = hexToHsl(hex);
  const out = [hslToHex(base)];
  const steps = [
    { dh: 28, dl: 10 },
    { dh: -28, dl: -8 },
    { dh: 56, dl: 4 },
  ];
  for (let i = 0; out.length < k; i++) {
    const s = steps[i % steps.length];
    out.push(hslToHex({ h: base.h + (base.s > 4 ? s.dh : 0), s: base.s, l: clamp(base.l + s.dl, 8, 92) }));
  }
  return out;
}

/** 相对亮度（0–1，sRGB 线性化后按人眼权重） */
export function luminance(hex: string): number {
  const lin = (v: number) => {
    const c = v / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  const [r, g, b] = rgbOf(hex);
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** 泛光强度范围（同 Peekit 圆环停着时）：颜色越亮泛光越强 */
export const GLOW: readonly [number, number] = [0.3, 0.5];

export function glowFor(colors: readonly string[]): number {
  const [lo, hi] = GLOW;
  if (!colors.length) return (lo + hi) / 2;
  const l = colors.reduce((s, c) => s + luminance(c), 0) / colors.length;
  return lo + (hi - lo) * Math.sqrt(clamp(l, 0, 1));
}

/** 取色节流：两次分析至少隔这么久（ms）。录制时每存一帧都会来一次，没必要每次都算 */
export const SAMPLE_EVERY_MS = 10_000;

/** 这一次能不能分析：窗口看得见、且在最前（获得焦点或置顶），离上次分析够久 */
export function shouldSample(o: { visible: boolean; focused: boolean; pinned: boolean; now: number; last: number }): boolean {
  return o.visible && (o.focused || o.pinned) && o.now - o.last >= SAMPLE_EVERY_MS;
}
