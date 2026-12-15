// Tests for the ring palette

import { describe, expect, it } from 'vitest';
import { derivePalette, glowFor, pickPalette, SAMPLE_EVERY_MS, shouldSample } from './ring-palette';

const px = (colors: [number, number, number][], each = 50) => colors.flatMap((c) => Array.from({ length: each }, () => [...c, 255])).flat();

describe('圆环外圈取色', () => {
  it('从画面里挑出 3 个不同的颜色', () => {
    const out = pickPalette(px([[200, 40, 40], [40, 160, 60], [40, 60, 200]]));
    expect(out).toHaveLength(3);
    expect(new Set(out).size).toBe(3);
  });

  it('颜色单一时用主色派生补齐', () => {
    const out = pickPalette(px([[120, 80, 200]], 200));
    expect(out).toHaveLength(3);
    expect(out[0]).toBe('#7850C8');
  });

  it('透明像素不算；全透明时退回灰色派生', () => {
    expect(pickPalette([0, 0, 0, 0, 255, 0, 0, 0])).toEqual(derivePalette('#808080'));
  });

  it('越亮泛光越强，限制在范围内', () => {
    expect(glowFor(['#FFFFFF'])).toBeCloseTo(0.5);
    expect(glowFor(['#000000'])).toBeCloseTo(0.3);
  });
});

describe('取色时机', () => {
  const base = { visible: true, focused: true, pinned: false, now: 100_000, last: 0 };
  it('窗口在最前（焦点或置顶）且看得见才分析', () => {
    expect(shouldSample(base)).toBe(true);
    expect(shouldSample({ ...base, focused: false })).toBe(false);
    expect(shouldSample({ ...base, focused: false, pinned: true })).toBe(true);
    expect(shouldSample({ ...base, visible: false })).toBe(false);
  });
  it('节流', () => {
    expect(shouldSample({ ...base, last: base.now - SAMPLE_EVERY_MS + 1 })).toBe(false);
  });
});
