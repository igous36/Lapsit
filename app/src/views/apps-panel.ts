// Painting apps panel

import { api, errText, type Binding, type ConfigView } from '../api';
import { button, el, I, iconButton, toggle } from '../dom';
import { toast } from '../overlay';
import { onConfigChanged, saveConfig } from '../config';
import { openCrop } from '../windows';

const iconCache = new Map<string, Promise<string | null>>();

function appIcon(process: string): Promise<string | null> {
  const key = process.toLowerCase();
  let p = iconCache.get(key);
  if (!p) {
    p = api.appIcon(process).catch(() => null);
    iconCache.set(key, p);
    void p.then((url) => url || iconCache.delete(key));
  }
  return p;
}

function iconBox(b: Binding): HTMLElement {
  const box = el('div', { class: 'app-row__icon', 'aria-hidden': 'true' }, [b.name.slice(0, 1).toUpperCase()]);
  void appIcon(b.process).then((url) => {
    if (!url) return;
    box.classList.add('has-image');
    box.replaceChildren(el('img', { src: url, alt: '', draggable: 'false' }));
  });
  return box;
}

const BUILTIN = ['photoshop.exe', 'sai2.exe', 'clipstudiopaint.exe', 'krita.exe'];

export class AppsPanel {
  readonly root = el('div', { class: 'panel panel--apps' });
  private list = el('div', { class: 'app-list' });
  private v: ConfigView | null = null;
  private saveTimer = 0;
  private present = new Set<string>();
  private showMissing = false;

  constructor() {
    const name = el('input', { class: 'input', placeholder: '软件名称（例：Krita）', 'aria-label': '软件名称' });
    const proc = el('input', { class: 'input mono', placeholder: '进程名（例：krita.exe）', 'aria-label': '进程名' });
    const add = button('添加', 'secondary', I.plus);
    const submit = () => {
      if (!this.v) return;
      const b: Binding = { name: name.value.trim(), process: proc.value.trim(), crop: null, auto_start: true };
      if (!b.name || !b.process) return toast('请填写软件名称和进程名');
      if (!/\.exe$/i.test(b.process)) b.process += '.exe';
      if (this.v.config.bindings.some((x) => x.process.toLowerCase() === b.process.toLowerCase())) return toast(`${b.process} 已绑定`);
      this.v.config.bindings.push(b);
      name.value = '';
      proc.value = '';
      this.commit(true);
      this.render();
    };
    add.addEventListener('click', submit);
    proc.addEventListener('keydown', (e) => e.key === 'Enter' && submit());
    const form = el('div', { class: 'app-add' }, [
      el('div', { class: 'panel__label' }, ['添加软件']),
      name,
      el('div', { class: 'app-add__row' }, [proc, add]),
      el('p', { class: 'panel__hint' }, ['进程名见任务管理器“详细信息”页。同一软件同时打开多个文档时，可在主窗口选择要录制的画布。']),
    ]);
    this.root.append(
      el('div', { class: 'panel__head' }, [el('h2', {}, ['绘画软件']), el('span', { class: 'panel__sub' }, ['打开文档时自动开始录制'])]),
      this.list,
      form,
    );
    void onConfigChanged(() => void this.load());
  }

  async load(): Promise<void> {
    try {
      this.v = await api.config();
      await this.detect();
    } catch (e) {
      this.list.replaceChildren(el('p', { class: 'panel__hint' }, [`无法读取设置：${errText(e)}`]));
      return;
    }
    this.render();
  }

  private async detect(): Promise<void> {
    const builtins = (this.v?.config.bindings ?? []).map((b) => b.process).filter((p) => BUILTIN.includes(p.toLowerCase()));
    const [installed, library] = await Promise.all([
      api.appsInstalled(builtins).catch(() => builtins.map(() => true)),
      api.library().catch(() => []),
    ]);
    this.present = new Set(builtins.filter((_, i) => installed[i]).map((p) => p.toLowerCase()));
    for (const a of library) this.present.add(a.app.toLowerCase());
  }

  private visible(b: Binding): boolean {
    const p = b.process.toLowerCase();
    return this.showMissing || !BUILTIN.includes(p) || this.present.has(p);
  }

  private commit(now = false): void {
    clearTimeout(this.saveTimer);
    const run = () => this.v && void saveConfig(this.v.config);
    if (now) run();
    else this.saveTimer = window.setTimeout(run, 300);
  }

  private render(): void {
    const bindings = this.v?.config.bindings ?? [];
    const hidden = bindings.filter((b) => BUILTIN.includes(b.process.toLowerCase()) && !this.present.has(b.process.toLowerCase()));
    this.list.replaceChildren(
      ...bindings.flatMap((b, i) => {
        if (!this.visible(b)) return [];
        const missing = hidden.includes(b);
        const crop = el('button', { type: 'button', class: 'link link--quiet', title: '画布区域' }, [b.crop ? '自定义区域' : '整个窗口']);
        crop.addEventListener('click', () => openCrop(b.process));
        const del = iconButton(I.trash, `移除 ${b.name}`, 'icon-btn--small app-row__del');
        del.addEventListener('click', () => {
          bindings.splice(i, 1);
          this.commit(true);
          this.render();
        });
        const auto = toggle(b.auto_start, (v) => {
          b.auto_start = v;
          this.commit();
        }, `${b.name} 自动开始录制`);
        return [
          el('div', { class: `app-row${missing ? ' app-row--missing' : ''}` }, [
            iconBox(b),
            el('div', { class: 'app-row__text' }, [
              el('div', { class: 'app-row__name' }, [b.name]),
              el('div', { class: 'app-row__sub' }, [
                el('span', { class: 'mono' }, [b.process]),
                el('span', { class: 'app-row__sep' }, ['·']),
                missing ? el('span', {}, ['未检测到']) : crop,
              ]),
            ]),
            del,
            auto,
          ]),
        ];
      }),
    );
    if (bindings.length === hidden.length && !this.showMissing) this.list.append(el('p', { class: 'panel__hint' }, ['未检测到支持的绘画软件。']));
    if (bindings.length === 0) this.list.replaceChildren(el('p', { class: 'panel__hint' }, ['尚未绑定绘画软件。']));
    if (hidden.length) {
      const more = el('button', { type: 'button', class: 'link link--quiet app-list__more' }, [
        this.showMissing ? '隐藏未检测到的软件' : `显示未检测到的软件（${hidden.length}）`,
      ]);
      more.addEventListener('click', () => {
        this.showMissing = !this.showMissing;
        this.render();
      });
      this.list.append(more);
    }
  }
}
