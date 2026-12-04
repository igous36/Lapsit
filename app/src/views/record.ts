// 录制页：现在录到哪了、最新一帧、控制按钮；下面是最近的作品。

import { api, errText, fileSrc, type ArtworkSummary, type Snapshot } from '../api';
import { button, el, I, svgIcon } from '../dom';
import { appName, count, dateTime, duration, durationWords, relativeDay, sourceName } from '../format';
import { confirmDialog, toast } from '../overlay';
import { liveActiveMs, onFrameSaved, subscribe } from '../recorder';
import type { View } from '../main';

const PAUSE_TEXT: Record<string, { label: string; detail: string }> = {
  manual: { label: '手动暂停', detail: '点击“继续”恢复录制。' },
  no_input: { label: '无输入', detail: '超过设定时长无键盘、鼠标或数位板输入，已自动暂停。恢复输入后自动继续。' },
  unfocused: { label: '窗口不在前台', detail: '绘画软件位于后台时暂停录制，切回前台后自动继续。' },
  blocked_app: { label: '隐私暂停', detail: '隐私应用（如密码管理器）位于前台，已自动暂停。' },
};

export class RecordView implements View {
  readonly root = el('section', { class: 'view view--record', 'aria-label': '录制' });
  private unsub: (() => void)[] = [];
  private timer = 0;

  private preview = el('img', { class: 'live__img', alt: '最新一帧' });
  private previewEmpty = el('div', { class: 'live__empty' });
  private liveBadges = el('div', { class: 'live__badges' });

  private stateLabel = el('div', { class: 'state__label' });
  private stateDetail = el('p', { class: 'state__detail' });
  private artName = el('div', { class: 'state__art' });
  private stats = el('dl', { class: 'stats' });
  private controls = el('div', { class: 'controls' });
  private service = el('div', { class: 'service' });
  private recent = el('div', { class: 'recent__grid' });
  private recentWrap: HTMLElement;
  private lastSnap: Snapshot | null = null;
  private previewArtwork: string | null = null;

  constructor(private openArtwork: (id: string) => void) {
    const live = el('div', { class: 'card live' }, [this.preview, this.previewEmpty, this.liveBadges]);
    const side = el('div', { class: 'card state' }, [
      el('div', { class: 'state__head' }, [this.stateLabel, this.artName]),
      this.stateDetail,
      this.stats,
      this.controls,
    ]);
    const allLink = el('button', { type: 'button', class: 'link' }, ['全部作品']);
    allLink.addEventListener('click', () => this.openArtwork(''));
    this.recentWrap = el('div', { class: 'recent' }, [el('div', { class: 'section-head' }, [el('h2', {}, ['最近作品']), allLink]), this.recent]);
    this.root.append(el('div', { class: 'record-grid' }, [live, side]), this.service, this.recentWrap);
  }

  show(): void {
    this.unsub.push(subscribe((s) => this.render(s)));
    this.unsub.push(
      onFrameSaved((thumb, artworkId) => {
        this.previewArtwork = artworkId;
        this.setPreview(thumb);
      }),
    );
    this.timer = window.setInterval(() => this.tick(), 1000);
    void this.loadRecent();
  }

  hide(): void {
    this.unsub.forEach((f) => f());
    this.unsub = [];
    clearInterval(this.timer);
  }

  /** 预览用原图（缩略图只有 256px，放大会糊） */
  private setPreview(thumb: string | null): void {
    if (thumb) {
      const full = thumb.replace(/([\\/])thumbs([\\/])(\d+\.jpg)$/, '$1frames$2$3');
      this.preview.src = fileSrc(full);
      this.preview.hidden = false;
      this.previewEmpty.hidden = true;
    } else {
      this.preview.hidden = true;
      this.previewEmpty.hidden = false;
    }
  }

  private async loadRecent(): Promise<void> {
    let list: ArtworkSummary[] = [];
    try {
      list = await api.library();
    } catch {
      /* 仓库还没建：没有作品 */
    }
    this.recent.replaceChildren(
      ...list.slice(0, 4).map((a) => {
        const card = el('button', { type: 'button', class: 'mini-card' }, [
          el('div', { class: 'mini-card__thumb' }, [a.cover ? el('img', { src: fileSrc(a.cover), alt: '', loading: 'lazy' }) : null]),
          el('div', { class: 'mini-card__name' }, [a.name]),
          el('div', { class: 'mini-card__meta' }, [`${relativeDay(a.lastMs)} · ${durationWords(a.activeMs)}`]),
        ]);
        card.addEventListener('click', () => this.openArtwork(a.id));
        return card;
      }),
    );
    this.recentWrap.hidden = list.length === 0;
    // 没在录时预览区显示最近一张作品的最后一帧
    const s = this.lastSnap?.status;
    if (!s || s.state.kind === 'idle') {
      const a = list[0];
      this.previewArtwork = a?.id ?? null;
      this.setPreview(a?.cover ?? null);
      this.renderEmpty(a ?? null);
    }
  }

  private renderEmpty(last: ArtworkSummary | null): void {
    const running = this.lastSnap?.running;
    this.previewEmpty.replaceChildren(
      el('div', { class: 'empty' }, [
        svgIcon(I.layers, 28),
        el('p', { class: 'empty__title' }, [running ? '等待绘画软件' : '录制服务未运行']),
        el('p', { class: 'empty__text' }, [
          running
            ? '在已绑定的绘画软件中打开文档后自动开始录制，仅保存画面有变化的帧。'
            : '已安装 Photoshop 插件时，录制服务随 Photoshop 启动。其他软件请在设置中开启“开机时启动”。',
        ]),
      ]),
    );
    if (last && this.preview.hidden === false) {
      this.liveBadges.replaceChildren(el('span', { class: 'badge' }, [`上次录制：${last.name}`]));
    }
  }

  private tick(): void {
    const s = this.lastSnap?.status;
    if (s && s.state.kind === 'recording') {
      const dd = this.stats.querySelector('[data-stat="active"]');
      if (dd) dd.textContent = duration(liveActiveMs(s));
    }
  }

  private render(snap: Snapshot): void {
    const prev = this.lastSnap;
    this.lastSnap = snap;
    const s = snap.status;
    const kind = s?.state.kind ?? 'off';
    this.root.dataset.state = snap.running ? kind : 'off';

    // 状态
    if (!snap.running) {
      this.stateLabel.textContent = '录制服务未运行';
      this.artName.textContent = '';
      this.stateDetail.textContent = '录制服务为独立后台进程，关闭 Lapsit 不影响录制。';
    } else if (!s || s.state.kind === 'idle') {
      this.stateLabel.textContent = '待机';
      this.artName.textContent = '';
      this.stateDetail.textContent = '在已绑定的绘画软件中打开文档后自动开始录制。';
    } else {
      const paused = s.state.kind === 'paused' ? PAUSE_TEXT[s.state.reason] : null;
      this.stateLabel.textContent = paused ? `已暂停 · ${paused.label}` : '录制中';
      this.artName.textContent = s.artwork?.name ?? '';
      this.stateDetail.textContent = paused ? paused.detail : `${appName(s.app)} · ${sourceName(s.source)}`;
    }

    // 数据
    const rows: [string, string, string?][] = [];
    if (s && s.state.kind !== 'idle') {
      rows.push(['活跃时长', duration(liveActiveMs(s)), 'active']);
      rows.push(['本次帧数', count(s.frames)]);
      rows.push(['开始时间', s.session_started_ms ? dateTime(s.session_started_ms).slice(11) : '—']);
      rows.push(['来源', sourceName(s.source) || '—']);
    }
    this.stats.replaceChildren(
      ...rows.map(([k, v, key]) => el('div', { class: 'stat' }, [el('dt', {}, [k]), el('dd', { class: 'mono', 'data-stat': key }, [v])])),
    );
    this.stats.hidden = rows.length === 0;

    // 按钮
    this.controls.replaceChildren(...this.controlButtons(snap));

    // 录制服务
    this.service.replaceChildren(...this.serviceRow(snap));

    // 预览：开始录了换成当前作品
    if (s && s.state.kind !== 'idle' && s.artwork && this.previewArtwork !== s.artwork.id) {
      this.previewArtwork = s.artwork.id;
      this.liveBadges.replaceChildren();
      void api
        .detail(s.artwork.id)
        .then((d) => {
          const f = d.frames[d.frames.length - 1];
          if (f && this.previewArtwork === s.artwork?.id) {
            const seq = String(f.q).padStart(6, '0');
            this.setPreview(`${d.sessions[f.s].dir}${d.sep}thumbs${d.sep}${seq}.jpg`);
          }
        })
        .catch(() => {});
    }
    if (s && s.state.kind !== 'idle') {
      this.liveBadges.replaceChildren(
        el('span', { class: `badge ${s.state.kind === 'recording' ? 'badge--live' : ''}` }, [s.state.kind === 'recording' ? '录制中' : '已暂停']),
        ...(s.source ? [el('span', { class: 'badge' }, [sourceName(s.source)])] : []),
      );
    }
    // 录完一段（变回待机）刷新最近作品
    const wasActive = prev?.status && prev.status.state.kind !== 'idle';
    if (wasActive && (!s || s.state.kind === 'idle')) void this.loadRecent();
    if (!s || s.state.kind === 'idle') this.renderEmpty(null);
  }

  private act(fn: () => Promise<unknown>, done?: string): () => void {
    return () => {
      fn()
        .then(() => done && toast(done))
        .catch((e) => toast(errText(e)));
    };
  }

  private controlButtons(snap: Snapshot): HTMLElement[] {
    const s = snap.status;
    if (!snap.running) {
      const b = button('启动录制服务', 'primary', I.power);
      b.addEventListener('click', this.act(() => api.launch()));
      return [b];
    }
    if (!s || s.state.kind === 'idle') {
      const b = button('开始录制', 'primary', I.record);
      b.addEventListener(
        'click',
        this.act(() => api.call({ cmd: 'start', binding: null })),
      );
      return [b];
    }
    const paused = s.state.kind === 'paused';
    const toggle = button(paused ? '继续' : '暂停', 'primary', paused ? I.play : I.pause);
    toggle.addEventListener('click', this.act(() => api.call({ cmd: paused ? 'resume' : 'pause' })));
    const stop = button('停止', 'secondary', I.stop);
    stop.addEventListener('click', this.act(() => api.call({ cmd: 'stop' }), '录制已停止，当前文档不会立即重新开始录制'));
    const undo = el('div', { class: 'undo' }, [el('span', { class: 'undo__label' }, ['删除最近'])]);
    for (const m of [1, 5, 10]) {
      const b = el('button', { type: 'button', class: 'chip' }, [`${m} 分钟`]);
      b.addEventListener('click', async () => {
        const ok = await confirmDialog({
          title: `删除最近 ${m} 分钟的帧`,
          message: '仅删除当前会话中最近录制的帧，此操作无法撤销。可用于移除误录的隐私内容。',
          ok: '删除',
          danger: true,
        });
        if (ok) this.act(() => api.call({ cmd: 'drop_recent', minutes: m }), `已删除最近 ${m} 分钟的帧`)();
      });
      undo.append(b);
    }
    return [el('div', { class: 'controls__main' }, [toggle, stop]), undo];
  }

  private serviceRow(snap: Snapshot): (Node | string)[] {
    const s = snap.status;
    const dot = el('span', { class: `dot ${snap.running ? 'dot--on' : ''}` });
    const text = snap.running
      ? `录制服务运行中 · v${s?.version ?? ''} · 帧仓库 ${s?.store_dir ?? ''}`
      : '录制服务未运行';
    const out: (Node | string)[] = [dot, el('span', { class: 'service__text', title: text }, [text])];
    if (snap.running) {
      const quit = el('button', { type: 'button', class: 'link' }, ['退出录制服务']);
      quit.addEventListener('click', async () => {
        const recording = s && s.state.kind !== 'idle';
        const ok = await confirmDialog({
          title: '退出录制服务',
          message: recording
            ? '当前会话将正常结束。录制服务将在下次启动 Photoshop（已安装插件）或在此手动启动时恢复。'
            : '退出后停止自动录制。录制服务将在下次启动 Photoshop（已安装插件）或在此手动启动时恢复。',
          ok: '退出',
        });
        if (ok) this.act(() => api.call({ cmd: 'shutdown' }))();
      });
      out.push(quit);
    }
    return out;
  }
}
