// 主窗口：窄条（像 QQ 的主面板）。从上到下：
//   标题栏   字标、有新版本时的“更新”、置顶、最小化、关闭
//   状态区   当前录的作品（最新一帧缩略图、名字、状态和活跃时长、控制按钮）——相当于 QQ 的头像区
//   搜索     搜作品、排序
//   主体     左边竖向图标栏（作品 / 绘画软件 / 设置），右边是当前页：作品列表或绑定的绘画软件
// 作品详情（回看、导出）和设置各开一个窗口（windows.ts）。

import { api, emitAll, errText, fileSrc, listen, recorderWindows, type ArtworkSummary, type Snapshot, type WindowInfo } from './api';
import { button, el, I, iconButton, svgIcon } from './dom';
import { appName, count, duration, durationWords, relativeDay, sourceName } from './format';
import { confirmDialog, pickDialog, toast } from './overlay';
import { current as recorderNow, isRecording, liveActiveMs, onFrameSaved, subscribe } from './recorder';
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
};

type Page = 'works' | 'apps';
type Sort = 'recent' | 'active' | 'name';

export class Strip {
  readonly root = el('div', { class: 'strip' });

  // 状态区
  private heroThumb = el('button', { type: 'button', class: 'hero__thumb', 'aria-label': '打开当前作品' });
  private heroName = el('div', { class: 'hero__name' });
  private heroState = el('div', { class: 'hero__state' });
  private heroMeta = el('div', { class: 'hero__meta' });
  private heroActions = el('div', { class: 'hero__actions' });
  private heroArtwork: string | null = null;
  private thumbArtwork: string | null = null;

  // 作品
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

  private searchRow: HTMLElement;
  private updateBtn: HTMLButtonElement;
  private lastKey = '';
  private mark = markSvg(LAPSIT, undefined, 'wordmark__mark');
  /** 字标旁的发光圆环：外圈是正在录的画布的颜色，内圈按录制状态变色（status-ring.ts） */
  private ring = new StatusRing();

  constructor(pinned: boolean) {
    // 标题栏：有新版本时出现“更新”小胶囊（点了下载安装，下载时底部有进度线）
    const updateLabel = el('span', { class: 'update-btn__label' });
    this.updateBtn = el('button', { type: 'button', class: 'update-btn', hidden: true }, [el('span', { class: 'update-btn__dot', 'aria-hidden': 'true' }), updateLabel]);
    this.updateBtn.addEventListener('click', () => void startUpdate());
    // 手写字标（wordmark.ts）：打开主窗口时按笔顺写出来，开始录制时再写一遍
    // 标题栏和 Peekit 一样高（字标中线在 y = 32），两个窗口并排时字标对齐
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

    // 状态区
    this.heroThumb.addEventListener('click', () => this.heroArtwork && openArtwork(this.heroArtwork));
    const hero = el('section', { class: 'hero' }, [
      el('div', { class: 'hero__top' }, [this.heroThumb, el('div', { class: 'hero__text' }, [this.heroName, this.heroState, this.heroMeta])]),
      this.heroActions,
    ]);

    // 搜索
    this.search.addEventListener('input', () => this.renderWorks());
    this.sortSel.addEventListener('change', () => this.renderWorks());
    this.searchRow = el('div', { class: 'search' }, [el('label', { class: 'search__box' }, [svgIcon(I.search, 15), this.search]), this.sortSel]);

    // 左边图标栏
    const rail = el('nav', { class: 'rail', 'aria-label': '页面' });
    const railBtn = (id: Page | 'settings', icon: string[], label: string) => {
      const b = el('button', { type: 'button', class: 'rail__btn', 'aria-label': label, title: label }, [svgIcon(icon, 20)]);
      this.railBtns.set(id, b);
      return b;
    };
    const worksBtn = railBtn('works', I.grid, '作品');
    const appsBtn = railBtn('apps', I.brush, '绘画软件');
    const setBtn = railBtn('settings', I.sliders, '设置');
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
    window.setInterval(() => this.tick(), 1000);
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
    this.searchRow.hidden = p !== 'works';
    if (p === 'apps') void this.apps.load();
  }

  /** 打开主窗口时：字标按笔顺写出来 */
  writeWordmark(): void {
    writeMark(this.mark, LAPSIT);
  }

  // ───────────── 状态区 ─────────────

  private onSnapshot(snap: Snapshot): void {
    const s = snap.status;
    const kind = s?.state.kind ?? 'off';
    this.root.dataset.state = snap.running ? kind : 'off';
    const active = !!s && kind !== 'idle';

    // 正在录：缩略图换成当前作品；没在录：最近一张作品
    const artwork = active ? (s?.artwork?.id ?? null) : (this.list[0]?.id ?? null);
    this.heroArtwork = artwork;
    if (active && s?.artwork && this.thumbArtwork !== s.artwork.id) void this.loadLiveThumb(s.artwork.id);
    if (!active) this.setThumb(this.list[0]?.cover ?? null, this.list[0]?.id ?? null);

    if (!snap.running) {
      // 未运行时只留标题和“启动录制服务”按钮（状态在标题旁的圆环上）
      this.heroName.textContent = '未在录制';
      this.setState('off', '', '');
      this.heroMeta.textContent = '';
      this.ring.setState('off', '录制服务未运行');
    } else if (!active) {
      this.heroName.textContent = '未在录制';
      this.setState('idle', '待机', '');
      this.ring.setState('idle', '待机');
      this.heroMeta.textContent = '在已绑定的软件中打开文档后自动开始录制';
    } else {
      const paused = s!.state.kind === 'paused' ? PAUSE_TEXT[(s!.state as { reason: string }).reason] ?? '已暂停' : null;
      this.heroName.textContent = s!.artwork?.name ?? '录制中';
      this.setState(paused ? 'paused' : 'recording', paused ?? '录制中', duration(liveActiveMs(s)));
      this.ring.setState(paused ? 'paused' : 'recording', paused ?? '录制中');
      this.heroMeta.textContent = [appName(s!.app), sourceName(s!.source), `${count(s!.frames)} 帧`].filter(Boolean).join(' · ');
    }
    this.heroActions.replaceChildren(...this.actions(snap));

    // 开始、结束录制：列表里的“录制中”跟着变；录完一段刷新列表
    const key = `${snap.running}|${kind}|${s?.artwork?.id}`;
    if (key !== this.lastKey) {
      const wasActive = this.lastKey.split('|')[1] === 'recording' || this.lastKey.split('|')[1] === 'paused';
      // 开始录一张作品（不算暂停后继续）：字标重写一遍，像延时摄影里的一笔一笔
      if (this.lastKey && !wasActive && kind === 'recording') writeMark(this.mark, LAPSIT, 0);
      this.lastKey = key;
      if (wasActive && !active) void this.reload();
      else this.renderWorks();
    }
  }

  private setState(kind: string, label: string, time: string): void {
    this.heroState.dataset.kind = kind;
    this.heroState.hidden = !label;
    if (!label) return void this.heroState.replaceChildren();
    this.heroState.replaceChildren(
      el('span', { class: 'hero__dot', 'aria-hidden': 'true' }),
      el('span', {}, [label]),
      time ? el('span', { class: 'hero__time mono' }, [time]) : '',
    );
  }

  private tick(): void {
    const s = recorderNow().status;
    if (s?.state.kind === 'recording') {
      const t = this.heroState.querySelector('.hero__time');
      if (t) t.textContent = duration(liveActiveMs(s));
    }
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
      /* 还没有帧：留空 */
    }
  }

  private setThumb(path: string | null, artwork: string | null): void {
    this.thumbArtwork = artwork;
    this.heroThumb.disabled = !artwork;
    this.heroThumb.replaceChildren(path ? el('img', { src: fileSrc(path), alt: '' }) : svgIcon(I.layers, 24));
    // 圆环外圈跟着这张图取色（录制中是实时画布，没在录是最近一件作品）
    this.ring.setSource(path);
  }

  private act(fn: () => Promise<unknown>, done?: string): () => void {
    return () => {
      fn()
        .then(() => done && toast(done))
        .catch((e) => toast(errText(e)));
    };
  }

  private actions(snap: Snapshot): HTMLElement[] {
    const s = snap.status;
    if (!snap.running) {
      const b = button('启动录制服务', 'primary', I.power);
      b.addEventListener('click', this.act(() => api.launch()));
      return [b];
    }
    if (!s || s.state.kind === 'idle') {
      const b = button('开始录制', 'secondary', I.record);
      b.addEventListener('click', this.act(() => this.startPicked()));
      return [b];
    }
    const paused = s.state.kind === 'paused';
    const toggleBtn = button(paused ? '继续' : '暂停', 'primary', paused ? I.play : I.pause);
    toggleBtn.addEventListener('click', this.act(() => api.call({ cmd: paused ? 'resume' : 'pause' })));
    const stop = button('停止', 'secondary', I.stop);
    stop.addEventListener('click', this.act(() => api.call({ cmd: 'stop' }), '录制已停止，当前文档不会立即重新开始录制'));
    // 多开文档窗口时换录另一个窗口（当前会话结束，从新窗口重新开始）
    const other = iconButton(I.restore, '改录其他窗口', 'icon-btn--plain');
    other.addEventListener('click', this.act(() => this.switchWindow()));
    const undo = iconButton(I.undo, '删除最近录制的帧', 'icon-btn--plain');
    undo.addEventListener('click', () => void this.dropRecent());
    return [toggleBtn, stop, other, undo];
  }

  /** 开始录制：同一个软件开着多个文档窗口时，先让用户选录哪一个 */
  private async startPicked(): Promise<void> {
    let docs: WindowInfo[] = [];
    try {
      docs = (await recorderWindows()).filter((w) => w.document);
    } catch {
      /* 录制服务没运行或不认这个请求：让它自己找 */
    }
    if (docs.length <= 1) {
      await api.call({ cmd: 'start', binding: null, window: docs[0]?.handle ?? null });
      return;
    }
    const handle = await this.pickWindow(docs, '开始录制');
    if (handle != null) await api.call({ cmd: 'start', binding: null, window: handle });
  }

  /** 换录另一个窗口：当前会话结束，从新窗口重新开始 */
  private async switchWindow(): Promise<void> {
    const docs = (await recorderWindows()).filter((w) => w.document);
    if (docs.length < 2) {
      toast('只有一个打开的文档窗口');
      return;
    }
    const handle = await this.pickWindow(docs, '改录这个窗口');
    if (handle != null) await api.call({ cmd: 'start', binding: null, window: handle });
  }

  private pickWindow(docs: WindowInfo[], ok: string): Promise<number | null> {
    return pickDialog<number>({
      title: '选择要录制的窗口',
      message: '同时开着多个文档窗口。录制只包含所选窗口里的画布，之后切换到别的画布不会混进来。',
      items: docs.map((w) => ({
        value: w.handle,
        label: w.document ?? w.title,
        sub: `${appName(w.process)}${w.foreground ? ' · 当前窗口' : ''}`,
      })),
      ok,
    });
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

  // ───────────── 作品列表 ─────────────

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
          el('p', { class: 'empty__title' }, [this.list.length ? '没有匹配的作品' : '暂无作品']),
          el('p', { class: 'empty__text' }, [this.list.length ? '请尝试其他关键词。' : '在已绑定的绘画软件中绘制后，录制的作品将显示在此处。']),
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

/** 详情窗口里改了作品（重命名、合并、删除）：通知主窗口刷新列表 */
export function notifyLibraryChanged(): void {
  void emitAll('library-changed', {}).catch(() => {});
}
