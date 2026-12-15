// Tests for theme

import { describe, expect, it } from 'vitest';
import { resolveTheme } from './theme';
import { STOP_PX, THEME_STOPS, stopAt } from './theme-switch';

describe('外观', () => {
  it('跟随系统时按系统的深浅', () => {
    expect(resolveTheme('system', true)).toBe('dark');
    expect(resolveTheme('system', false)).toBe('light');
    expect(resolveTheme('dark', false)).toBe('dark');
    expect(resolveTheme('light', true)).toBe('light');
  });

  it('拖动开关松手吸附到最近的一档', () => {
    expect(THEME_STOPS).toEqual(['light', 'system', 'dark']);
    expect(stopAt(-10)).toBe(0);
    expect(stopAt(STOP_PX * 0.4)).toBe(0);
    expect(stopAt(STOP_PX * 0.6)).toBe(1);
    expect(stopAt(STOP_PX * 1.6)).toBe(2);
    expect(stopAt(999)).toBe(2);
  });
});
