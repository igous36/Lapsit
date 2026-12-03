// 作品页：作品网格；点进去是单张作品（回看、会话、导出）。

import { api, errText, fileSrc, type ArtworkSummary } from '../api';
import { el, I, svgIcon } from '../dom';
import { appName, bytes, count, durationWords, relativeDay } from '../format';
import { toast } from '../overlay';
import { isRecording, subscribe } from '../recorder';
import type { View } from '../main';
import { DetailView } from './detail';

type Sort = 'recent' | 'name' | 'active';

export class LibraryView implements View {
  readonly root = el('section', { class: 'view view--library', 'aria-label': '作品' });
  private grid = el('div', { class: 'art-grid' });
  private empty = el('div', { class: 'empty empty--page' });
  private countLabel = el('span', { class: 'toolbar__count' });
  private search = el('input', { class: 'input input--search', type: 'search', placeholder: '搜索作品', 'aria-label': '搜索作品' });
  private list: ArtworkSummary[] = [];
  private sort: Sort = 'recent';
  private detail: DetailView;
  private listPane: HTMLElement;
  private unsub: (() => void) | null = null;
  private pendingOpen: string | null = null;

  constructor() {
    const sortSel = el('select', { class: 'select', 'aria-label': '排序' }, [
      el('option', { value: 'recent' }, ['最近录制']),
      el('option', { value: 'active' }, ['活跃时长']),
      el('option', { value: 'name' }, ['名称']),
    ]);
    sortSel.addEventListener('change', () => {
      this.sort = sortSel.value as Sort;
      this.renderGrid();
    });
    this.search.addEventListener('input', () => this.renderGrid());
    const searchWrap = el('label', { class: 'search' }, [svgIcon(I.search, 16), this.search]);
    const toolbar = el('div', { class: 'toolbar' }, [el('h1', {}, ['作品']), this.countLabel, el('div', { class: 'toolbar__spacer' }), searchWrap, sortSel]);
    this.listPane = el('div', { class: 'library-list' }, [toolbar, this.grid, this.empty]);
    this.detail = new DetailView(
      () => this.closeDetail(),
      () => void this.reload(),
      () => this.list,
    );
    this.detail.root.hidden = true;
    this.root.append(this.listPane, this.detail.root);
  }

  show(): void {
    void this.reload();
    // 录制状态变了（开始、结束），卡片上的“录制中”跟着变
    let lastKey = '';
    this.unsub = subscribe((s) => {
      const key = `${s.running}|${s.status?.state.kind}|${s.status?.artwork?.id}`;
      if (key !== lastKey) {
        lastKey = key;
        this.renderGrid();
      }
    });
  }

  hide(): void {
    this.unsub?.();
    this.unsub = null;
    this.detail.hide();
  }

  /** 打开某张作品（录制页、Artikit 跳过来） */
  open(id: string): void {
    if (this.list.some((a) => a.id === id)) this.openDetail(id);
    else this.pendingOpen = id;
  }

  async reload(): Promise<void> {
    try {
      this.list = await api.library();
    } catch (e) {
      toast(errText(e));
      this.list = [];
    }
    this.renderGrid();
    if (this.pendingOpen) {
      const id = this.pendingOpen;
      this.pendingOpen = null;
      if (this.list.some((a) => a.id === id)) this.openDetail(id);
    }
  }

  private openDetail(id: string): void {
    this.listPane.hidden = true;
    this.detail.root.hidden = false;
    void this.detail.load(id);
  }

  private closeDetail(): void {
    this.detail.hide();
    this.detail.root.hidden = true;
    this.listPane.hidden = false;
    void this.reload();
  }

  private renderGrid(): void {
    const q = this.search.value.trim().toLowerCase();
    let items = this.list.filter((a) => !q || a.name.toLowerCase().includes(q) || appName(a.app).toLowerCase().includes(q));
    items = [...items].sort((a, b) =>
      this.sort === 'name' ? a.name.localeCompare(b.name, 'zh-CN') : this.sort === 'active' ? b.activeMs - a.activeMs : b.lastMs - a.lastMs,
    );
    const total = this.list.reduce((n, a) => n + a.bytes, 0);
    this.countLabel.textContent = this.list.length ? `${this.list.length} 张 · ${bytes(total)}` : '';
    this.grid.replaceChildren(...items.map((a) => this.card(a)));
    this.grid.hidden = items.length === 0;
    this.empty.hidden = items.length > 0;
    this.empty.replaceChildren(
      svgIcon(this.list.length ? I.search : I.layers, 28),
      el('p', { class: 'empty__title' }, [this.list.length ? '没有匹配的作品' : '还没有作品']),
      el('p', { class: 'empty__text' }, [
        this.list.length ? '换个关键词试试。' : '打开绑定的绘画软件开始画画，录下的作品会出现在这里。同一张画跨天、多次打开会接成一条时间线。',
      ]),
    );
  }

  private card(a: ArtworkSummary): HTMLElement {
    const live = isRecording(a.id);
    const thumb = el('div', { class: 'art-card__thumb' }, [
      a.cover ? el('img', { src: fileSrc(a.cover), alt: '', loading: 'lazy', decoding: 'async' }) : null,
      live ? el('span', { class: 'badge badge--live art-card__live' }, ['录制中']) : null,
    ]);
    const card = el('button', { type: 'button', class: 'art-card', 'aria-label': a.name }, [
      thumb,
      el('div', { class: 'art-card__body' }, [
        el('div', { class: 'art-card__name' }, [a.name]),
        el('div', { class: 'art-card__meta' }, [`${appName(a.app)} · ${relativeDay(a.lastMs)}`]),
        el('div', { class: 'art-card__stats mono' }, [
          el('span', {}, [durationWords(a.activeMs)]),
          el('span', {}, [`${count(a.frames)} 帧`]),
          el('span', {}, [bytes(a.bytes)]),
        ]),
      ]),
    ]);
    card.addEventListener('click', () => this.openDetail(a.id));
    return card;
  }
}
