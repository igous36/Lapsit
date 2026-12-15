// Theme toggle switch

import type { ThemePref } from './theme';
import { el, I, svgIcon, type Icon } from './dom';

export const THEME_STOPS: readonly ThemePref[] = ['light', 'system', 'dark'];
const NAMES: Record<ThemePref, string> = { light: '浅色', system: '跟随系统', dark: '深色' };
export const STOP_PX = 27;
const DRAG_SLOP = 3;

const GLYPHS: Record<ThemePref, Icon> = { light: I.themeLight, system: I.themeSystem, dark: I.themeDark };

function glyph(kind: ThemePref): SVGSVGElement {
  const svg = svgIcon(GLYPHS[kind], 12);
  svg.classList.add('ts-glyph', `ts-glyph--${kind}`);
  return svg;
}

export function stopAt(x: number): number {
  return Math.min(THEME_STOPS.length - 1, Math.max(0, Math.round(x / STOP_PX)));
}

export class ThemeSwitch {
  readonly root: HTMLElement;
  private knob: HTMLElement;
  private stops: HTMLButtonElement[];
  private pref: ThemePref = 'system';
  private drag: { id: number; x0: number; k0: number; moved: boolean } | null = null;

  constructor(private onChange: (p: ThemePref) => void) {
    this.knob = el('span', { class: 'ts-knob', 'aria-hidden': 'true' }, THEME_STOPS.map((p) => el('span', { class: `ts-face ts-face--${p}` })));
    this.stops = THEME_STOPS.map((p) => {
      const b = el('button', { type: 'button', class: 'ts-stop', role: 'radio', 'data-pref': p, tabindex: -1, 'aria-label': NAMES[p], title: NAMES[p] });
      b.addEventListener('keydown', this.onKey);
      return b;
    });
    const track = el('span', { class: 'ts-track', 'aria-hidden': 'true' }, THEME_STOPS.map(glyph));
    this.root = el('div', { class: 'theme-switch', role: 'radiogroup', 'aria-label': '外观' }, [track, this.knob, ...this.stops]);
    this.root.addEventListener('pointerdown', this.onDown);
    this.root.addEventListener('pointermove', this.onMove);
    this.root.addEventListener('pointerup', this.onUp);
    this.root.addEventListener('pointercancel', this.onCancel);
  }

  set(p: ThemePref): void {
    this.pref = p;
    this.root.dataset.pref = p;
    this.stops.forEach((b, i) => {
      const on = THEME_STOPS[i] === p;
      b.setAttribute('aria-checked', String(on));
      b.tabIndex = on ? 0 : -1;
    });
  }

  private choose(i: number, focus: boolean): void {
    const p = THEME_STOPS[i];
    if (p !== this.pref) {
      this.set(p);
      this.onChange(p);
    }
    if (focus) this.stops[i].focus({ preventScroll: true });
  }

  private onKey = (e: KeyboardEvent): void => {
    const i = THEME_STOPS.indexOf(this.pref);
    let next = -1;
    if (e.key === 'ArrowLeft') next = Math.max(0, i - 1);
    else if (e.key === 'ArrowRight') next = Math.min(THEME_STOPS.length - 1, i + 1);
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = THEME_STOPS.length - 1;
    if (next < 0) return;
    e.preventDefault();
    e.stopPropagation();
    this.choose(next, true);
  };

  private pointerX(e: PointerEvent): number {
    const r = this.root.getBoundingClientRect();
    return e.clientX - r.left - 15;
  }

  private onDown = (e: PointerEvent): void => {
    if (e.button !== 0) return;
    e.preventDefault();
    try {
      this.root.setPointerCapture(e.pointerId);
    } catch {
    }
    this.drag = { id: e.pointerId, x0: e.clientX, k0: THEME_STOPS.indexOf(this.pref) * STOP_PX, moved: false };
  };

  private onMove = (e: PointerEvent): void => {
    const d = this.drag;
    if (!d || e.pointerId !== d.id) return;
    const dx = e.clientX - d.x0;
    if (!d.moved && Math.abs(dx) < DRAG_SLOP) return;
    if (!d.moved) {
      d.moved = true;
      const px = this.pointerX(e) - dx;
      if (Math.abs(px - d.k0) > 12) d.k0 = Math.min(2 * STOP_PX, Math.max(0, px));
      this.root.classList.add('is-dragging');
    }
    const x = Math.min(2 * STOP_PX, Math.max(0, d.k0 + dx));
    this.knob.style.transform = `translateX(${x}px)`;
    this.root.dataset.pref = THEME_STOPS[stopAt(x)];
  };

  private onUp = (e: PointerEvent): void => {
    const d = this.drag;
    if (!d || e.pointerId !== d.id) return;
    this.drag = null;
    this.root.classList.remove('is-dragging');
    this.knob.style.transform = '';
    const i = d.moved ? stopAt(Math.min(2 * STOP_PX, Math.max(0, d.k0 + (e.clientX - d.x0)))) : stopAt(this.pointerX(e));
    this.root.dataset.pref = this.pref;
    this.choose(i, true);
  };

  private onCancel = (): void => {
    this.drag = null;
    this.root.classList.remove('is-dragging');
    this.knob.style.transform = '';
    this.root.dataset.pref = this.pref;
  };
}
