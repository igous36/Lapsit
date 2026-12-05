// 对话框（确认、输入、从列表里选）和底部提示条。

import { button, el, I, svgIcon } from './dom';

function modal(title: string, body: (Node | string)[], actions: HTMLElement[], wide = false): { close: () => void; root: HTMLElement } {
  const card = el('div', { class: `dialog ${wide ? 'dialog--wide' : ''}`, role: 'dialog', 'aria-modal': 'true', 'aria-label': title }, [
    el('h2', { class: 'dialog__title' }, [title]),
    el('div', { class: 'dialog__body' }, body),
    el('div', { class: 'dialog__actions' }, actions),
  ]);
  const scrim = el('div', { class: 'scrim' }, [card]);
  document.body.append(scrim);
  requestAnimationFrame(() => scrim.classList.add('in'));
  const prevFocus = document.activeElement as HTMLElement | null;
  const close = () => {
    scrim.remove();
    prevFocus?.focus?.();
  };
  return { close, root: scrim };
}

export function confirmDialog(opts: { title: string; message: string; ok: string; cancel?: string; danger?: boolean }): Promise<boolean> {
  return new Promise((resolve) => {
    const cancel = button(opts.cancel ?? '取消', 'secondary');
    const ok = button(opts.ok, opts.danger ? 'danger' : 'primary');
    const m = modal(opts.title, [el('p', {}, [opts.message])], [cancel, ok]);
    const done = (v: boolean) => {
      m.close();
      resolve(v);
    };
    cancel.addEventListener('click', () => done(false));
    ok.addEventListener('click', () => done(true));
    m.root.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') done(false);
    });
    ok.focus();
  });
}

export function promptDialog(opts: { title: string; label: string; value: string; ok: string; maxLength?: number }): Promise<string | null> {
  return new Promise((resolve) => {
    const input = el('input', { class: 'input', value: opts.value, maxlength: opts.maxLength ?? 120, 'aria-label': opts.label });
    const cancel = button('取消', 'secondary');
    const ok = button(opts.ok, 'primary');
    const m = modal(opts.title, [el('label', { class: 'field-label' }, [opts.label]), input], [cancel, ok]);
    const done = (v: string | null) => {
      m.close();
      resolve(v);
    };
    cancel.addEventListener('click', () => done(null));
    ok.addEventListener('click', () => done(input.value));
    input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') done(input.value);
      if (e.key === 'Escape') done(null);
    });
    input.focus();
    input.select();
  });
}

export function pickDialog<T>(opts: {
  title: string;
  message: string;
  items: { value: T; label: string; sub?: string; thumb?: string | null }[];
  ok: string;
}): Promise<T | null> {
  return new Promise((resolve) => {
    let chosen: T | null = null;
    const ok = button(opts.ok, 'primary');
    ok.disabled = true;
    const list = el('div', { class: 'pick-list', role: 'listbox' });
    for (const it of opts.items) {
      const row = el('button', { type: 'button', class: 'pick-row', role: 'option', 'aria-selected': 'false' }, [
        it.thumb ? el('img', { src: it.thumb, alt: '' }) : el('span', { class: 'pick-row__ph' }),
        el('span', { class: 'pick-row__text' }, [el('span', { class: 'pick-row__label' }, [it.label]), it.sub ? el('span', { class: 'pick-row__sub' }, [it.sub]) : null]),
      ]);
      row.addEventListener('click', () => {
        chosen = it.value;
        list.querySelectorAll('.pick-row').forEach((r) => r.setAttribute('aria-selected', String(r === row)));
        ok.disabled = false;
      });
      list.append(row);
    }
    const cancel = button('取消', 'secondary');
    const m = modal(opts.title, [el('p', {}, [opts.message]), list], [cancel, ok], true);
    const done = (v: T | null) => {
      m.close();
      resolve(v);
    };
    cancel.addEventListener('click', () => done(null));
    ok.addEventListener('click', () => done(chosen));
    m.root.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') done(null);
    });
  });
}

/** 多选列表对话框：返回选中的值（按列表顺序），取消返回 null。至少选一项才能确定 */
export function pickManyDialog<T>(opts: {
  title: string;
  message: string;
  items: { value: T; label: string; sub?: string }[];
  selected: T[];
  ok: string;
}): Promise<T[] | null> {
  return new Promise((resolve) => {
    const chosen = new Set<T>(opts.selected);
    const ok = button(opts.ok, 'primary');
    const list = el('div', { class: 'pick-list', role: 'listbox', 'aria-multiselectable': 'true' });
    const sync = () => {
      ok.disabled = chosen.size === 0;
    };
    for (const it of opts.items) {
      const row = el('button', { type: 'button', class: 'pick-row pick-row--check', role: 'option', 'aria-selected': String(chosen.has(it.value)) }, [
        el('span', { class: 'pick-row__check', 'aria-hidden': 'true' }, [svgIcon(I.check, 14)]),
        el('span', { class: 'pick-row__text' }, [el('span', { class: 'pick-row__label' }, [it.label]), it.sub ? el('span', { class: 'pick-row__sub' }, [it.sub]) : null]),
      ]);
      row.addEventListener('click', () => {
        if (chosen.has(it.value)) chosen.delete(it.value);
        else chosen.add(it.value);
        row.setAttribute('aria-selected', String(chosen.has(it.value)));
        sync();
      });
      list.append(row);
    }
    sync();
    const cancel = button('取消', 'secondary');
    const m = modal(opts.title, [el('p', {}, [opts.message]), list], [cancel, ok], true);
    const done = (v: T[] | null) => {
      m.close();
      resolve(v);
    };
    cancel.addEventListener('click', () => done(null));
    ok.addEventListener('click', () => done(opts.items.map((it) => it.value).filter((v) => chosen.has(v))));
    m.root.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') done(null);
    });
  });
}

/** 自由内容的对话框（画布区域框选用） */
export function customDialog(title: string, body: (Node | string)[], actions: HTMLElement[], wide = true): { close: () => void; root: HTMLElement } {
  return modal(title, body, actions, wide);
}

let toastTimer = 0;
/** 底部提示条：几秒后自己消失。可以带一个操作按钮 */
export function toast(message: string, action?: { label: string; run: () => void }, ms = 4000): void {
  document.querySelector('.toast')?.remove();
  const t = el('div', { class: 'toast', role: 'status' }, [el('span', {}, [message])]);
  if (action) {
    const b = el('button', { type: 'button', class: 'toast__action' }, [action.label]);
    b.addEventListener('click', () => {
      t.remove();
      action.run();
    });
    t.append(b);
  }
  document.body.append(t);
  requestAnimationFrame(() => t.classList.add('in'));
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => t.remove(), action ? ms + 4000 : ms);
}
