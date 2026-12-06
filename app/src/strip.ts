// 主窗口：窄条（像 QQ 的主面板）。从上到下：
//   标题栏   字标、有新版本时的“更新”、置顶、最小化、关闭
//   状态区   当前录的作品（最新一帧缩略图、名字、状态和活跃时长、控制按钮）——相当于 QQ 的头像区
//   搜索     搜作品、排序
//   主体     左边竖向图标栏（作品 / 绘画软件 / 设置），右边是当前页：作品列表或绑定的绘画软件
// 作品详情（回看、导出）和设置各开一个窗口（windows.ts）。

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

/** 录制按钮的图标：左右两半各一条路径，播放时拼成三角，暂停时是两竖；形状写在 CSS（.hero__rec[data-icon]） */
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

  // 状态区（2026-12-05 改成两个方块）：左边是录制按钮（开始 / 暂停 / 继续，只有图标，图标之间变形过渡），
  // 右边是正在录的画布缩略图（内侧一圈磨砂玻璃）；文件名、帧数放到标题旁圆环的悬停提示里
  private recBtn = el('button', { type: 'button', class: 'hero__rec' });
  private recMode: 'launch' | 'start' | 'pause' | 'resume' = 'launch';
  private heroThumb = el('button', { type: 'button', class: 'hero__thumb', 'aria-label': '打开当前作品' });
  private heroTools = el('div', { class: 'hero__tools' });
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
  private iconWarmed = new Set<string>();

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
    this.recBtn.append(recIcon());
    this.recBtn.addEventListener('click', () => this.onRec());
    const hero = el('section', { class: 'hero' }, [
      this.recBtn,
      el('div', { class: 'hero__shot' }, [this.heroThumb, el('span', { class: 'hero__frost', 'aria-hidden': 'true' }), this.heroTools]),
    ]);

    // 搜索
    this.search.addEventListener('input', () => this.renderWorks());
    this.sortSel.addEventListener('change', () => this.renderWorks());
    this.searchRow = el('div', { class: 'search' }, [el('label', { class: 'search__box' }, [svgIcon(I.search, 15), this.search]), this.sortSel]);

    // 左边图标栏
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
    // 搜索框不直接 hidden：收起有过渡，白卡平滑上移（样式在 .search.is-collapsed）
    this.searchRow.classList.toggle('is-collapsed', p !== 'works');
    this.searchRow.inert = p !== 'works';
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
    // 录着某个软件：顺手把它的图标读一份存下来。SAI2 这种 exe 里没图标的，只有开着时能从窗口上取
    if (active && s?.app && !this.iconWarmed.has(s.app.toLowerCase())) {
      this.iconWarmed.add(s.app.toLowerCase());
      void api.appIcon(s.app).catch(() => null);
    }

    // 正在录：缩略图换成当前作品；没在录：最近一张作品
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
      // 悬停提示：文件名、已录帧数（暂停时加原因）；只录选中的几张画布时再列出录制范围
      const scope = s!.scope ?? [];
      this.ring.setInfo([
        s!.artwork?.name ?? '未命名文档',
        `${count(s!.frames)} 帧${reason ? ` · ${reason}` : ''}`,
        ...(scope.length > 1 ? [`录制范围：${scope.map((d) => d.name).join('、')}`] : []),
      ]);
      this.setRec(paused ? 'resume' : 'pause');
    }
    this.heroTools.replaceChildren(...(active ? this.tools(s!) : []));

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

  /** 录制按钮：图标在播放三角和暂停两竖之间变形（CSS 过渡 path 的 d），没有文字 */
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

  /** 录制中，缩略图上悬停出现的小按钮：停止、录制范围、删除最近的帧 */
  private tools(s: Status): HTMLElement[] {
    const stop = iconButton(I.stop, '停止录制', 'hero__tool');
    stop.addEventListener('click', this.act(() => api.call({ cmd: 'stop' }), '录制已停止，当前文档不会立即重新开始录制'));
    // 多开文档时选录哪几张画布：只录选中的，切到别的画布时暂停
    const scope = iconButton(I.layers, '录制范围', 'hero__tool');
    scope.addEventListener('click', this.act(() => this.chooseScope(s)));
    const undo = iconButton(I.undo, '删除最近录制的帧', 'hero__tool');
    undo.addEventListener('click', () => void this.dropRecent());
    return [stop, scope, undo];
  }

  /** 开始录制：开着多张画布时先让用户选录哪几张；只有一张就直接录（之后新开的画各录进自己的作品） */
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
    const picked = await this.pickDocs(docs, docs.filter((d) => d.foreground), '开始录制');
    if (!picked) return;
    await api.call({ cmd: 'start', binding: null, window: picked[0].handle, documents: picked.map(docRef) });
  }

  /** 录制中改录制范围：同一个软件里的画布，选中的才录，会话不中断 */
  private async chooseScope(s: Status): Promise<void> {
    const app = (s.app ?? '').toLowerCase();
    const docs = (await recorderWindows()).filter((w) => w.document && w.process.toLowerCase() === app);
    if (docs.length === 0) {
      toast('未找到可选择的画布');
      return;
    }
    const scope = s.scope ?? [];
    // 没限定范围时默认全选，表示现在每张画都在录
    const selected = scope.length ? docs.filter((d) => scope.some((x) => sameDoc(x, docRef(d)))) : docs;
    const picked = await this.pickDocs(docs, selected, '确定');
    if (!picked) return;
    await api.call({ cmd: 'start', binding: null, window: null, documents: picked.map(docRef) });
  }

  /** 多选画布。只能同时录同一个软件里的画布，跨软件选了以第一张所在的软件为准 */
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

/** 详情窗口里改了作品（重命名、合并、删除）：通知主窗口刷新列表 */
export function notifyLibraryChanged(): void {
  void emitAll('library-changed', {}).catch(() => {});
}

function docRef(w: WindowInfo): DocRef {
  return w.doc_id != null ? { name: w.document ?? w.title, id: w.doc_id } : { name: w.document ?? w.title };
}

/** 是不是同一张画：两边都有文档 ID 时按 ID，否则按名字（忽略大小写） */
function sameDoc(a: DocRef, b: DocRef): boolean {
  if (a.id != null && b.id != null) return a.id === b.id;
  return a.name.toLowerCase() === b.name.toLowerCase();
}
