// Main strip window

import { api, emitAll, errText, fileSrc, listen, recorderWindows, type ArtworkSummary, type DocRef, type Snapshot, type Status, type WindowInfo } from './api';
import { el, I, iconButton, svgIcon, type Icon } from './dom';
import { appName, count, durationWords, relativeDay } from './format';
import { confirmDialog, pickDialog, pickManyDialog, toast } from './overlay';
import { current as recorderNow, isRecording, onFrameSaved, subscribe } from './recorder';
import { startUpdate, updater } from './update';
import { showsUpdateRow, updateRowLabel } from './update-labels';
import { percentOf } from './updater';
import { AppsPanel } from './views/apps-panel';
import { StatusRing } from './status-ring';
import { LAPSIT, markSvg, writeMark } from './wordmark';
import { openArtwork, openSettings, winbar } from './windows';

const PAUSE_TEXT: Record<string, string> = {
  manual: '手动暂停',
  no_input: '无输入暂停',
  unfocused: '软件位于后台',
  blocked_app: '隐私暂停',
  other_document: '画布不在录制范围',
};

const SVG_NS = 'http://www.w3.org/2000/svg';

function recIcon(): SVGSVGElement {
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('class', 'hero__rec-icon');
  for (const side of ['l', 'r']) {
    const p = document.createElementNS(SVG_NS, 'path');
    p.setAttribute('class', `rec-${side}`);
    svg.append(p);
  }
  return svg;
}

type Page = 'works' | 'apps';
type Sort = 'recent' | 'active' | 'name';

export class Strip {
  readonly root = el('div', { class: 'strip' });

  private recBtn = el('button', { type: 'button', class: 'hero__rec' });
  private recMode: 'launch' | 'start' | 'pause' | 'resume' = 'launch';
  private heroThumb = el('button', { type: 'button', class: 'hero__thumb', 'aria-label': '打开当前作品' });
  private heroTools = el('div', { class: 'hero__tools' });
  private heroArtwork: string | null = null;
  private thumbArtwork: string | null = null;

  private search = el('input', { class: 'search__input', type: 'search', placeholder: '搜索作品', 'aria-label': '搜索作品' });
  private sortSel = el('select', { class: 'search__sort', 'aria-label': '排序' }, [
    el('option', { value: 'recent' }, ['最近录制']),
    el('option', { value: 'active' }, ['活跃时长']),
    el('option', { value: 'name' }, ['名称']),
  ]);
  private works = el('div', { class: 'panel panel--works' });
  private rows = el('div', { class: 'work-list', role: 'list' });
  private worksFoot = el('div', { class: 'panel__foot' });
  private list: ArtworkSummary[] = [];

  private apps = new AppsPanel();
  private railBtns = new Map<Page | 'settings', HTMLButtonElement>();
  private iconWarmed = new Set<string>();

  private searchRow: HTMLElement;
  private updateBtn: HTMLButtonElement;
  private lastKey = '';
  private mark = markSvg(LAPSIT, undefined, 'wordmark__mark');
  private ring = new StatusRing();

  constructor(pinned: boolean) {
    const updateLabel = el('span', { class: 'update-btn__label' });
    this.updateBtn = el('button', { type: 'button', class: 'update-btn', hidden: true }, [el('span', { class: 'update-btn__dot', 'aria-hidden': 'true' }), updateLabel]);
    this.updateBtn.addEventListener('click', () => void startUpdate());
    this.ring.setPinned(pinned);
    const bar = winbar(el('span', { class: 'wordmark' }, [this.mark, this.ring.root]), {
      pin: {
        on: pinned,
        set: (on) => {
          this.ring.setPinned(on);
          void api.setAlwaysOnTop(on).catch((e) => toast(errText(e)));
        },
      },
      extra: [this.updateBtn],
    });
    bar.classList.add('winbar--brand');
    updater.subscribe((s) => {
      const has = showsUpdateRow(s);
      this.updateBtn.hidden = !has;
      this.railBtns.get('settings')?.classList.toggle('has-update', has);
      if (!has) return;
      updateLabel.textContent = s.kind === 'available' ? '更新' : updateRowLabel(s);
      this.updateBtn.title = updateRowLabel(s);
      const busy = s.kind === 'downloading' || s.kind === 'installing';
      this.updateBtn.disabled = busy;
      this.updateBtn.classList.toggle('is-busy', busy);
      this.updateBtn.classList.toggle('is-failed', s.kind === 'failed');
      const p = s.kind === 'downloading' ? percentOf(s.got, s.total) : s.kind === 'installing' ? 100 : null;
      this.updateBtn.style.setProperty('--update-p', String((p ?? 0) / 100));
    });

    this.heroThumb.addEventListener('click', () => this.heroArtwork && openArtwork(this.heroArtwork));
    this.recBtn.append(recIcon());
    this.recBtn.addEventListener('click', () => this.onRec());
    const hero = el('section', { class: 'hero' }, [
      this.recBtn,
      el('div', { class: 'hero__shot' }, [this.heroThumb, el('span', { class: 'hero__frost', 'aria-hidden': 'true' }), this.heroTools]),
    ]);

    this.search.addEventListener('input', () => this.renderWorks());
    this.sortSel.addEventListener('change', () => this.renderWorks());
    this.searchRow = el('div', { class: 'search' }, [el('label', { class: 'search__box' }, [svgIcon(I.search, 15), this.search]), this.sortSel]);

    const rail = el('nav', { class: 'rail', 'aria-label': '页面' });
    const railBtn = (id: Page | 'settings', icon: Icon, label: string) => {
      const b = el('button', { type: 'button', class: 'rail__btn', 'aria-label': label, title: label }, [svgIcon(icon, 20)]);
      this.railBtns.set(id, b);
      return b;
    };
    const worksBtn = railBtn('works', I.grid, '作品');
    const appsBtn = railBtn('apps', I.brush, '绘画软件');
    const setBtn = railBtn('settings', I.settings, '设置');
    worksBtn.addEventListener('click', () => this.go('works'));
    appsBtn.addEventListener('click', () => this.go('apps'));
    setBtn.addEventListener('click', () => openSettings());
    rail.append(worksBtn, appsBtn, el('div', { class: 'rail__spacer' }), setBtn);

    this.works.append(this.rows, this.worksFoot);
    const pages = el('div', { class: 'pages' }, [this.works, this.apps.root]);
    this.root.append(bar, hero, this.searchRow, el('div', { class: 'strip__body' }, [rail, pages]));

    subscribe((s) => this.onSnapshot(s));
    onFrameSaved((thumb, artworkId) => {
      if (artworkId === this.heroArtwork) this.setThumb(thumb, artworkId);
    });
    void listen('library-changed', () => void this.reload());
    window.addEventListener('focus', () => void this.reload());
    document.addEventListener('keydown', (e) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      if (e.key === '1') this.go('works');
      if (e.key === '2') this.go('apps');
      if (e.key === ',') openSettings();
      if (e.key === 'f') {
        e.preventDefault();
        this.go('works');
        this.search.focus();
      }
    });
    this.go('works');
    void this.reload();
  }

  private go(p: Page): void {

    for (const [id, b] of this.railBtns) {
      b.classList.toggle('on', id === p);
      if (id !== 'settings') b.setAttribute('aria-current', String(id === p));
    }
    this.works.hidden = p !== 'works';
    this.apps.root.hidden = p !== 'apps';
    this.searchRow.classList.toggle('is-collapsed', p !== 'works');
    this.searchRow.inert = p !== 'works';
    if (p === 'apps') void this.apps.load();
  }

  writeWordmark(): void {
    writeMark(this.mark, LAPSIT);
  }

  private onSnapshot(snap: Snapshot): void {
    const s = snap.status;
    const kind = s?.state.kind ?? 'off';
    this.root.dataset.state = snap.running ? kind : 'off';
    const active = !!s && kind !== 'idle';
    if (active && s?.app && !this.iconWarmed.has(s.app.toLowerCase())) {
      this.iconWarmed.add(s.app.toLowerCase());
      void api.appIcon(s.app).catch(() => null);
    }

    const artwork = active ? (s?.artwork?.id ?? null) : (this.list[0]?.id ?? null);
    this.heroArtwork = artwork;
    if (active && s?.artwork && this.thumbArtwork !== s.artwork.id) void this.loadLiveThumb(s.artwork.id);
    if (!active) this.setThumb(this.list[0]?.cover ?? null, this.list[0]?.id ?? null);

    const paused = s?.state.kind === 'paused';
    if (!snap.running) {
      this.ring.setState('off', '录制服务未运行');
      this.ring.setInfo(['录制服务未运行']);
      this.setRec('launch');
    } else if (!active) {
      this.ring.setState('idle', '待机');
      this.ring.setInfo(['待机']);
      this.setRec('start');
    } else {
      const reason = paused ? PAUSE_TEXT[(s!.state as { reason: string }).reason] ?? '已暂停' : null;
      this.ring.setState(paused ? 'paused' : 'recording', reason ?? '录制中');
      const scope = s!.scope ?? [];
      this.ring.setInfo([
        s!.artwork?.name ?? '未命名文档',
        `${count(s!.frames)} 帧${reason ? ` · ${reason}` : ''}`,
        ...(scope.length > 1 ? [`录制范围：${scope.map((d) => d.name).join('、')}`] : []),
      ]);
      this.setRec(paused ? 'resume' : 'pause');
    }
    this.heroTools.replaceChildren(...(active ? this.tools(s!) : []));

    const key = `${snap.running}|${kind}|${s?.artwork?.id}`;
    if (key !== this.lastKey) {
      const wasActive = this.lastKey.split('|')[1] === 'recording' || this.lastKey.split('|')[1] === 'paused';
      if (this.lastKey && !wasActive && kind === 'recording') writeMark(this.mark, LAPSIT, 0);
      this.lastKey = key;
      if (wasActive && !active) void this.reload();
      else this.renderWorks();
    }
  }

  private setRec(mode: 'launch' | 'start' | 'pause' | 'resume'): void {
    this.recMode = mode;
    const label = { launch: '启动录制服务', start: '开始录制', pause: '暂停', resume: '继续' }[mode];
    this.recBtn.dataset.icon = mode === 'pause' ? 'pause' : 'play';
    this.recBtn.dataset.mode = mode;
    this.recBtn.setAttribute('aria-label', label);
    this.recBtn.title = label;
  }

  private onRec(): void {
    const run = {
      launch: () => api.launch(),
      start: () => this.startPicked(),
      pause: () => api.call({ cmd: 'pause' }),
      resume: () => api.call({ cmd: 'resume' }),
    }[this.recMode];
    this.recBtn.disabled = true;
    run()
      .catch((e) => toast(errText(e)))
      .finally(() => (this.recBtn.disabled = false));
  }

  private async loadLiveThumb(id: string): Promise<void> {
    this.thumbArtwork = id;
    try {
      const d = await api.detail(id);
      const f = d.frames[d.frames.length - 1];
      if (f && this.heroArtwork === id) {
        const seq = String(f.q).padStart(6, '0');
        this.setThumb(`${d.sessions[f.s].dir}${d.sep}thumbs${d.sep}${seq}.jpg`, id);
      }
    } catch {
    }
  }

  private setThumb(path: string | null, artwork: string | null): void {
    this.thumbArtwork = artwork;
    this.heroThumb.disabled = !artwork;
    this.heroThumb.replaceChildren(path ? el('img', { src: fileSrc(path), alt: '' }) : svgIcon(I.layers, 24));
    this.ring.setSource(path);
  }

  private act(fn: () => Promise<unknown>, done?: string): () => void {
    return () => {
      fn()
        .then(() => done && toast(done))
        .catch((e) => toast(errText(e)));
    };
  }

  private tools(s: Status): HTMLElement[] {
    const stop = iconButton(I.stop, '停止录制', 'hero__tool');
    stop.addEventListener('click', this.act(() => api.call({ cmd: 'stop' }), '录制已停止，当前文档不会立即重新开始录制'));
    const scope = iconButton(I.layers, '录制范围', 'hero__tool');
    scope.addEventListener('click', this.act(() => this.chooseScope(s)));
    const undo = iconButton(I.undo, '删除最近录制的帧', 'hero__tool');
    undo.addEventListener('click', () => void this.dropRecent());
    return [stop, scope, undo];
  }

  private async startPicked(): Promise<void> {
    let docs: WindowInfo[] = [];
    try {
      docs = (await recorderWindows()).filter((w) => w.document);
    } catch {
    }
    if (docs.length <= 1) {
      await api.call({ cmd: 'start', binding: null, window: docs[0]?.handle ?? null });
      return;
    }
    const picked = await this.pickDocs(docs, docs.filter((d) => d.foreground), '开始录制');
    if (!picked) return;
    await api.call({ cmd: 'start', binding: null, window: picked[0].handle, documents: picked.map(docRef) });
  }

  private async chooseScope(s: Status): Promise<void> {
    const app = (s.app ?? '').toLowerCase();
    const docs = (await recorderWindows()).filter((w) => w.document && w.process.toLowerCase() === app);
    if (docs.length === 0) {
      toast('未找到可选择的画布');
      return;
    }
    const scope = s.scope ?? [];
    const selected = scope.length ? docs.filter((d) => scope.some((x) => sameDoc(x, docRef(d)))) : docs;
    const picked = await this.pickDocs(docs, selected, '确定');
    if (!picked) return;
    await api.call({ cmd: 'start', binding: null, window: null, documents: picked.map(docRef) });
  }

  private async pickDocs(docs: WindowInfo[], selected: WindowInfo[], ok: string): Promise<WindowInfo[] | null> {
    const picked = await pickManyDialog<WindowInfo>({
      title: '选择要录制的画布',
      message: '只录制选中的画布，切换到其他画布时自动暂停。每张画布分别保存为独立的作品。',
      items: docs.map((w) => ({
        value: w,
        label: w.document ?? w.title,
        sub: `${appName(w.process)}${w.foreground ? ' · 当前画布' : ''}`,
      })),
      selected,
      ok,
    });
    if (!picked?.length) return null;
    const process = picked[0].process.toLowerCase();
    const same = picked.filter((w) => w.process.toLowerCase() === process);
    if (same.length < picked.length) toast(`只能同时录制同一软件中的画布，已仅保留 ${appName(picked[0].process)} 中的画布`);
    return same;
  }

  private async dropRecent(): Promise<void> {
    const m = await pickDialog({
      title: '删除最近录制的帧',
      message: '仅删除当前会话中最近录制的帧，可用于移除误录的隐私内容。',
      items: [1, 5, 10].map((v) => ({ value: v, label: `最近 ${v} 分钟` })),
      ok: '下一步',
    });
    if (!m) return;
    const ok = await confirmDialog({ title: `删除最近 ${m} 分钟的帧`, message: '此操作无法撤销。', ok: '删除', danger: true });
    if (ok) this.act(() => api.call({ cmd: 'drop_recent', minutes: m }), `已删除最近 ${m} 分钟的帧`)();
  }

  async reload(): Promise<void> {
    try {
      this.list = await api.library();
    } catch {
      this.list = [];
    }
    this.renderWorks();
    this.onSnapshot(recorderNow());
  }

  private renderWorks(): void {
    const q = this.search.value.trim().toLowerCase();
    const sort = this.sortSel.value as Sort;
    let items = this.list.filter((a) => !q || a.name.toLowerCase().includes(q) || appName(a.app).toLowerCase().includes(q));
    items = [...items].sort((a, b) =>
      sort === 'name' ? a.name.localeCompare(b.name, 'zh-CN') : sort === 'active' ? b.activeMs - a.activeMs : b.lastMs - a.lastMs,
    );
    this.rows.replaceChildren(...items.map((a) => this.row(a)));
    if (items.length === 0) {
      this.rows.append(
        el('div', { class: 'empty' }, [
          svgIcon(this.list.length ? I.search : I.layers, 26),
          el('p', { class: 'empty__title' }, [this.list.length ? '没有匹配的作品' : '空空如也']),
          el('p', { class: 'empty__text' }, [this.list.length ? '请尝试其他关键词。' : '还没有录制的作品。']),
        ]),
      );
    }
    this.worksFoot.textContent = this.list.length ? `${this.list.length} 件作品` : '';
  }

  private row(a: ArtworkSummary): HTMLElement {
    const live = isRecording(a.id);
    const row = el('button', { type: 'button', class: `work${live ? ' work--live' : ''}`, role: 'listitem', 'aria-label': a.name }, [
      el('div', { class: 'work__thumb' }, [a.cover ? el('img', { src: fileSrc(a.cover), alt: '', loading: 'lazy', decoding: 'async' }) : null]),
      el('div', { class: 'work__text' }, [
        el('div', { class: 'work__top' }, [
          el('span', { class: 'work__name' }, [a.name]),
          el('span', { class: 'work__time' }, [live ? '录制中' : relativeDay(a.lastMs)]),
        ]),
        el('div', { class: 'work__meta' }, [`${appName(a.app)} · ${durationWords(a.activeMs)} · ${count(a.frames)} 帧`]),
      ]),
    ]);
    row.addEventListener('click', () => openArtwork(a.id));
    return row;
  }
}

export function notifyLibraryChanged(): void {
  void emitAll('library-changed', {}).catch(() => {});
}

function docRef(w: WindowInfo): DocRef {
  return w.doc_id != null ? { name: w.document ?? w.title, id: w.doc_id } : { name: w.document ?? w.title };
}

function sameDoc(a: DocRef, b: DocRef): boolean {
  if (a.id != null && b.id != null) return a.id === b.id;
  return a.name.toLowerCase() === b.name.toLowerCase();
}
