// Tests for formatting

import { describe, expect, it } from 'vitest';
import { appName, bytes, duration, durationWords, relativeDay, seconds } from './format';

describe('format', () => {
  it('duration', () => {
    expect(duration(0)).toBe('0:00');
    expect(duration(65_000)).toBe('1:05');
    expect(duration(3_723_000)).toBe('1:02:03');
  });
  it('durationWords', () => {
    expect(durationWords(30_000)).toBe('30 秒');
    expect(durationWords(45 * 60_000)).toBe('45 分');
    expect(durationWords(135 * 60_000)).toBe('2 小时 15 分');
    expect(durationWords(120 * 60_000)).toBe('2 小时');
  });
  it('seconds', () => {
    expect(seconds(30)).toBe('30 秒');
    expect(seconds(2.5)).toBe('2.5 秒');
    expect(seconds(65)).toBe('1 分 05 秒');
  });
  it('bytes', () => {
    expect(bytes(500)).toBe('500 B');
    expect(bytes(1536)).toBe('1.5 KB');
    expect(bytes(250 * 1024 * 1024)).toBe('250 MB');
  });
  it('relativeDay', () => {
    const now = new Date(2026, 11, 3, 15, 0).getTime();
    expect(relativeDay(new Date(2026, 11, 3, 9, 5).getTime(), now)).toBe('今天 09:05');
    expect(relativeDay(new Date(2026, 11, 2, 23, 59).getTime(), now)).toBe('昨天 23:59');
    expect(relativeDay(new Date(2026, 10, 30).getTime(), now)).toBe('11-30');
    expect(relativeDay(new Date(2025, 10, 30).getTime(), now)).toBe('2025-11-30');
  });
  it('appName', () => {
    expect(appName('Photoshop.exe')).toBe('Photoshop');
    expect(appName('Foo.EXE')).toBe('Foo');
  });
});
