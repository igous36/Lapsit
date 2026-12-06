// 单张作品：回看（拖动、播放）、会话列表、导出、重命名、合并、删除。

import { api, errText, fileSrc, framePath, type ArtworkDetail, type ArtworkSummary, type FrameRow } from '../api';
import { button, el, I, iconButton, svgIcon } from '../dom';
import { appName, bytes, count, dateTime, duration, durationWords, relativeDay, sourceName } from '../format';
import { confirmDialog, pickDialog, promptDialog, toast } from '../overlay';
import { current as recorderNow, isRecording } from '../recorder';
import { ExportSheet } from './export-sheet';
import { openArtwork } from '../windows';

export class DetailView {
  readonly root = el('section', { class: 'detail' });
  private title = el('h1', { class: 'detail__title' });
  private meta = el('div', { class: 'detail__meta' });
  private img = el('img', { class: 'viewer__img', alt: '' });
  private range = el('input', { type: 'range', class: 'scrubber', min: '0', max: '0', value: '0', 'aria-label': '回看' });
  private ticks = el('div', { class: 'scrubber__ticks', 'aria-hidden': 'true' });
  private playBtn = iconButton(I.play, '播放');
  private frameLabel = el('span', { class: 'viewer__label mono' });
  private timeLabel = el('span', { class: 'viewer__time' });
  private sourceSwitch = el('div', { class: 'viewer__source' });
  private sessions = el('div', { class: 'sessions' });
  private sessionsHead = el('div', { class: 'section-head' });
  private sheet: ExportSheet;

  private d: ArtworkDetail | null = null;
  /** 当前显示的帧（可能只含画布帧） */
  private frames: FrameRow[] = [];
  private canvasOnly = true;
  private playing = 0;
  private fullTimer = 0;
  private loadSeq = 0;

  constructor(
    private back: () => void,
    private changed: () => void,
    private allArtworks: () => ArtworkSummary[],
    /** 在单独的作品窗口里：不要返回按钮（关窗口就是返回） */
    private standalone = false,
  ) {
    const backBtn = iconButton(I.back, '返回作品');
    backBtn.addEventListener('click', () => this.back());
    backBtn.hidden = this.standalone;
    const exportBtn = button('导出视频', 'primary', I.export);
    exportBtn.addEventListener('click', () => this.d && void this.sheet.open(this.d));
    const renameBtn = iconButton(I.pencil, '重命名');
    renameBtn.addEventListener('click', () => void this.rename());
    const mergeBtn = iconButton(I.merge, '合并到其他作品');
    mergeBtn.addEventListener('click', () => void this.merge());
    const folderBtn = iconButton(I.folder, '在资源管理器中显示');
    folderBtn.addEventListener('click', () => {
      if (this.d?.sessions[0]) void api.reveal(this.d.sessions[0].dir).catch((e) => toast(errText(e)));
    });
    const deleteBtn = iconButton(I.trash, '删除作品');
    deleteBtn.addEventListener('click', () => void this.remove());

    const head = el('div', { class: 'detail__head' }, [
      backBtn,
      el('div', { class: 'detail__titles' }, [this.title, this.meta]),
      el('div', { class: 'detail__actions' }, [renameBtn, mergeBtn, folderBtn, deleteBtn, exportBtn]),
    ]);

    this.range.addEventListener('input', () => {
      this.stop();
      this.showFrame(Number(this.range.value), false);
    });
    this.range.addEventListener('keydown', (e) => {
      if (e.key === ' ') {
        e.preventDefault();
        this.togglePlay();
      }
    });
    this.playBtn.addEventListener('click', () => this.togglePlay());

    const viewer = el('div', { class: 'card viewer' }, [
      el('div', { class: 'viewer__stage' }, [this.img]),
      el('div', { class: 'viewer__bar' }, [
        this.playBtn,
        el('div', { class: 'scrubber-wrap' }, [this.ticks, this.range]),
        this.frameLabel,
      ]),
      el('div', { class: 'viewer__foot' }, [this.timeLabel, this.sourceSwitch]),
    ]);
    const side = el('aside', { class: 'card side' }, [this.sessionsHead, this.sessions]);
    this.sheet = new ExportSheet();
    this.root.append(head, el('div', { class: 'detail__body' }, [viewer, side]), this.sheet.root);
  }

  hide(): void {
    this.stop();
    this.sheet.close();
  }

  async load(id: string): Promise<void> {
    const seq = ++this.loadSeq;
    this.stop();
    this.sheet.close();
    this.title.textContent = '';
    this.meta.textContent = '';
    this.img.removeAttribute('src');
    try {
      const d = await api.detail(id);
      if (seq !== this.loadSeq) return;
      this.d = d;
      this.canvasOnly = d.summary.hasCanvas;
      this.render();
    } catch (e) {
      toast(errText(e));
      this.back();
    }
  }

  private render(): void {
    const d = this.d!;
    const s = d.summary;
    this.title.textContent = s.name;
    this.meta.replaceChildren(
      `${appName(s.app)} · 最后录制 ${relativeDay(s.lastMs)} · 活跃 ${durationWords(s.activeMs)} · ${count(s.frames)} 帧 · ${bytes(s.bytes)}`,
    );
    if (isRecording(s.id)) this.meta.append(el('span', { class: 'badge badge--live' }, ['录制中']));

    // 来源切换：既有画布帧又有窗口帧时才显示
    this.sourceSwitch.replaceChildren();
    if (s.hasCanvas && s.hasWindow) {
      const cb = el('input', { type: 'checkbox' });
      cb.checked = !this.canvasOnly;
      cb.addEventListener('change', () => {
        this.canvasOnly = !cb.checked;
        this.applyFrames();
      });
      this.sourceSwitch.append(el('label', { class: 'check' }, [cb, '显示窗口录制帧']));
    }
    this.applyFrames();
    this.renderSessions();
  }

  private applyFrames(): void {
    const d = this.d!;
    this.frames = this.canvasOnly && d.summary.hasCanvas ? d.frames.filter((f) => d.sessions[f.s].canvas) : d.frames;
    const n = this.frames.length;
    this.range.max = String(Math.max(0, n - 1));
    this.range.disabled = n < 2;
    this.playBtn.disabled = n < 2;
    // 会话分界线
    this.ticks.replaceChildren();
    for (let i = 1; i < n; i++) {
      if (this.frames[i].s !== this.frames[i - 1].s) {
        this.ticks.append(el('span', { style: `left:${(i / Math.max(1, n - 1)) * 100}%` }));
      }
    }
    this.showFrame(n - 1, true);
  }

  private showFrame(i: number, full: boolean): void {
    const d = this.d;
    const f = this.frames[i];
    if (!d || !f) {
      this.img.removeAttribute('src');
      this.frameLabel.textContent = '0 / 0';
      this.timeLabel.textContent = '无帧';
      return;
    }
    this.range.value = String(i);
    this.range.style.setProperty('--p', `${(i / Math.max(1, this.frames.length - 1)) * 100}%`);
    // 拖动、播放时用小图，停下 150ms 后换原图
    if (f.w > 0 && f.h > 0) this.img.style.setProperty('--ar', String(f.w / f.h));
    this.img.src = fileSrc(framePath(d, f, full ? 'frames' : 'thumbs'));
    clearTimeout(this.fullTimer);
    if (!full) this.fullTimer = window.setTimeout(() => !this.playing && (this.img.src = fileSrc(framePath(d, f, 'frames'))), 150);
    this.frameLabel.textContent = `${count(i + 1)} / ${count(this.frames.length)}`;
    this.timeLabel.textContent = `活跃 ${duration(f.a)} · ${dateTime(f.t)} · ${f.w}×${f.h}${f.j ? ' · 视图跳变' : ''}`;
  }

  private togglePlay(): void {
    if (this.playing) return this.stop();
    const n = this.frames.length;
    if (n < 2) return;
    let i = Number(this.range.value);
    if (i >= n - 1) i = 0;
    // 预览最长约 20 秒，每秒 15 帧
    const step = Math.max(1, Math.ceil(n / 300));
    this.playBtn.replaceChildren(svgIcon(I.pause, 18));
    this.playBtn.setAttribute('aria-label', '暂停');
    this.playing = window.setInterval(() => {
      i = Math.min(n - 1, i + step);
      this.showFrame(i, false);
      if (i >= n - 1) this.stop();
    }, 1000 / 15);
  }

  private stop(): void {
    if (!this.playing) return;
    clearInterval(this.playing);
    this.playing = 0;
    this.playBtn.replaceChildren(svgIcon(I.play, 18));
    this.playBtn.setAttribute('aria-label', '播放');
    const i = Number(this.range.value);
    if (this.d && this.frames[i]) this.img.src = fileSrc(framePath(this.d, this.frames[i], 'frames'));
  }

  private renderSessions(): void {
    const d = this.d!;
    this.sessionsHead.replaceChildren(el('h2', {}, ['录制记录']), el('span', { class: 'muted' }, [`${d.sessions.length} 次`]));
    const liveSession = recorderNow().status?.session_id;
    const firstIndex = new Map<number, number>();
    this.frames.forEach((f, i) => !firstIndex.has(f.s) && firstIndex.set(f.s, i));
    this.sessions.replaceChildren(
      ...[...d.sessions]
        .map((s, idx) => ({ s, idx }))
        .reverse()
        .map(({ s, idx }) => {
          const live = s.id === liveSession && !s.closed;
          const row = el('div', { class: 'session' }, [
            el('button', { type: 'button', class: 'session__main', disabled: !firstIndex.has(idx) }, [
              el('div', { class: 'session__date' }, [dateTime(s.started_ms)]),
              el('div', { class: 'session__meta' }, [
                `${durationWords(s.active_ms)} · ${count(s.frames)} 帧 · ${sourceName(s.source)}`,
                live ? el('span', { class: 'badge badge--live' }, ['录制中']) : null,
                s.recovered ? el('span', { class: 'badge', title: '会话未正常结束（如断电），已自动修复' }, ['已修复']) : null,
              ]),
            ]),
          ]);
          row.querySelector('.session__main')!.addEventListener('click', () => {
            const i = firstIndex.get(idx);
            if (i !== undefined) {
              this.stop();
              this.showFrame(i, true);
            }
          });
          if (s.closed) {
            const del = iconButton(I.trash, '删除此次录制', 'icon-btn--small');
            del.addEventListener('click', async () => {
              const ok = await confirmDialog({
                title: '删除此次录制',
                message: `将删除 ${dateTime(s.started_ms)} 开始的录制（${count(s.frames)} 帧）。此操作无法撤销。`,
                ok: '删除',
                danger: true,
              });
              if (!ok) return;
              try {
                await api.removeSession(d.summary.id, s.id);
                toast('已删除录制');
                this.changed();
                if (d.sessions.length === 1) this.back();
                else void this.load(d.summary.id);
              } catch (e) {
                toast(errText(e));
              }
            });
            row.append(del);
          }
          return row;
        }),
    );
  }

  private async rename(): Promise<void> {
    const d = this.d;
    if (!d) return;
    const name = await promptDialog({ title: '重命名作品', label: '名称', value: d.summary.name, ok: '保存' });
    if (name === null || name.trim() === d.summary.name) return;
    try {
      d.summary.name = await api.rename(d.summary.id, name);
      this.render();
      this.changed();
    } catch (e) {
      toast(errText(e));
    }
  }

  private async merge(): Promise<void> {
    const d = this.d;
    if (!d) return;
    if (isRecording(d.summary.id)) return toast('该作品正在录制，请先停止录制');
    const others = this.allArtworks().filter((a) => a.id !== d.summary.id);
    if (others.length === 0) return toast('没有可合并的作品');
    const target = await pickDialog({
      title: '合并到其他作品',
      message: `将“${d.summary.name}”的全部录制合并至所选作品，按时间顺序组成一条时间线。适用于未保存的文档保存后被识别为两件作品的情况。此后“${d.summary.name}”的新录制也将归入所选作品。`,
      items: others.map((a) => ({ value: a.id, label: a.name, sub: `${appName(a.app)} · ${relativeDay(a.lastMs)} · ${durationWords(a.activeMs)}`, thumb: a.cover ? fileSrc(a.cover) : null })),
      ok: '合并',
    });
    if (!target) return;
    try {
      await api.merge(d.summary.id, target);
      toast('已合并');
      this.changed();
      // 单独的窗口：换成合并到的那张作品的窗口
      if (this.standalone) {
        openArtwork(target);
        this.back();
      } else void this.load(target);
    } catch (e) {
      toast(errText(e));
    }
  }

  private async remove(): Promise<void> {
    const d = this.d;
    if (!d) return;
    if (isRecording(d.summary.id)) return toast('该作品正在录制，请先停止录制');
    const ok = await confirmDialog({
      title: '删除作品',
      message: `将删除“${d.summary.name}”的全部录制（${count(d.summary.frames)} 帧，${bytes(d.summary.bytes)}）。已导出的视频不受影响。此操作无法撤销。`,
      ok: '删除',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.remove(d.summary.id);
      toast('已删除');
      this.changed();
      this.back();
    } catch (e) {
      toast(errText(e));
    }
  }
}
