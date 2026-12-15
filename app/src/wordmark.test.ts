// Tests for the wordmark

import { describe, expect, it } from 'vitest';
import { LAPSIT, markWidth, WORDMARK_HEIGHT } from './wordmark';

describe('手写字标 Lapsit', () => {
  it('宽度按 viewBox 比例算；框和 Peekit 一样高，标题栏里字号一致', () => {
    expect(LAPSIT.viewBox.h).toBe(190);
    expect(markWidth(LAPSIT, LAPSIT.viewBox.h)).toBe(LAPSIT.viewBox.w);
    expect(markWidth(LAPSIT, WORDMARK_HEIGHT)).toBeCloseTo((26 * 486) / 190, 1);
  });

  it('主笔画一笔写完、t 的横另起', () => {
    expect(LAPSIT.strokes).toHaveLength(2);
  });

  it('每笔只有一个 M，只用 M / C', () => {
    for (const { d } of LAPSIT.strokes) {
      expect(d.match(/M/g)).toHaveLength(1);
      expect(d.replace(/[MC]/g, '').trim().split(/\s+/).every((n) => Number.isFinite(Number(n)))).toBe(true);
    }
  });

  it('左右、上方都在框里；只有 p 的降部伸出框底，不超过 9px', () => {
    const v = LAPSIT.viewBox;
    const maxDrop = (9 * v.h) / WORDMARK_HEIGHT;
    for (const { d } of LAPSIT.strokes) {
      const nums = d.replace(/[MC]/g, '').trim().split(/\s+/).map(Number);
      for (let i = 0; i < nums.length; i += 2) {
        expect(nums[i]).toBeGreaterThanOrEqual(v.x + 8);
        expect(nums[i]).toBeLessThanOrEqual(v.x + v.w - 8);
        expect(nums[i + 1]).toBeGreaterThanOrEqual(v.y + 4);
        expect(nums[i + 1]).toBeLessThanOrEqual(v.y + v.h + maxDrop);
      }
    }
  });

  it('i 的点、t 的横在主笔画写完之后', () => {
    const [main, cross] = LAPSIT.strokes;
    const end = main.write[0] + main.write[1];
    expect(LAPSIT.dot!.write[0]).toBeGreaterThanOrEqual(end);
    expect(cross.write[0]).toBeGreaterThan(LAPSIT.dot!.write[0]);
  });
});
