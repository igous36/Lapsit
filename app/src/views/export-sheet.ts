// 导出面板：从右侧滑出。选项改了就重新预估（用多少帧、尺寸、片长），导出时显示进度，可以取消。

import { api, errText, listen, type ArtworkDetail, type Aspect, type ExportOptions, type ExportRequest, type FfmpegInfo, type Format } from '../api';
import { button, el, I, iconButton, segmented, toggle } from '../dom';
import { bytes, count, dateTime, seconds } from '../format';
import { toast } from '../overlay';

interface Saved {
  format: Format;
  mode: 'target' | 'speed';
  target: number;
  speed: number;
  aspect: Aspect;
  longEdge: number | null;
  fps: number;
  holdStart: number;
  holdEnd: number;
  fill: 'blur' | 'color';
  color: string;
  skipJumps: boolean;
  earlyDense: boolean;
  software: boolean;
}

const DEFAULTS: Saved = {
  format: 'mp4',
  mode: 'target',
  target: 30,
  speed: 60,
  aspect: 'Original',
  longEdge: 1080,
  fps: 30,
  holdStart: 0,
  holdEnd: 3,
  fill: 'blur',
  color: '#ffffff',
  skipJumps: true,
  earlyDense: false,
  software: false,
};
const KEY = 'lapsit.export';

function loadSaved(): Saved {
  try {
    return { ...DEFAULTS, ...(JSON.parse(localStorage.getItem(KEY) ?? '{}') as Partial<Saved>) };
  } catch {
    return { ...DEFAULTS };
  }
}

function numberInput(value: number, min: number, max: number, step: number, onChange: (v: number) => void, label: string, suffix: string): HTMLElement {
  const input = el('input', { class: 'input input--num mono', type: 'number', min, max, step, value, 'aria-label': label });
  input.addEventListener('change', () => {
    const v = Math.min(max, Math.max(min, Number(input.value) || min));
    input.value = String(v);
    onChange(v);
  });
  return el('span', { class: 'num' }, [input, el('span', { class: 'num__suffix' }, [suffix])]);
}

export class ExportSheet {
  readonly root = el('div', { class: 'sheet', role: 'dialog', 'aria-label': '导出视频', hidden: true });
  private body = el('div', { class: 'sheet__body' });
  private foot = el('div', { class: 'sheet__foot' });
  private estimateLine = el('div', { class: 'estimate mono' });
  private d: ArtworkDetail | null = null;
  private s: Saved = loadSaved();
  private out = '';
  private rangeIdx: [number, number] = [0, 0];
  private ff: FfmpegInfo | null = null;
  private busy = false;
  private estimateTimer = 0;
  private unlisten: (() => void)[] = [];

  constructor() {
    const close = iconButton(I.close, '关闭');
    close.addEventListener('click', () => this.close());
    this.root.append(el('div', { class: 'sheet__head' }, [el('h2', {}, ['导出视频']), close]), this.body, this.foot);
    this.root.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && !this.busy) this.close();
    });
  }

  async open(d: ArtworkDetail): Promise<void> {
    this.d = d;
    this.rangeIdx = [0, Math.max(0, d.frames.length - 1)];
    this.root.hidden = false;
    requestAnimationFrame(() => this.root.classList.add('in'));
    this.out = await api.defaultExportPath(d.summary.name, this.s.format);
    this.ff = await api.ffmpegInfo().catch(() => null);
    this.renderForm();
    this.renderFoot();
    this.scheduleEstimate();
    if (this.unlisten.length === 0) {
      this.unlisten.push(
        await listen<{ progress: number }>('export-progress', (p) => this.onProgress(p.progress)),
        await listen<{ path: string; encoder: string; bytes: number }>('export-done', (p) => this.onDone(p)),
        await listen<{ message: string; cancelled: boolean }>('export-failed', (p) => this.onFailed(p)),
        await listen<{ stage: string; done: number; total: number }>('ffmpeg-progress', (p) => this.onFfmpegProgress(p)),
      );
    }
  }

  close(): void {
    if (this.busy) return;
    this.root.classList.remove('in');
    this.root.hidden = true;
  }

  private save(): void {
    try {
      localStorage.setItem(KEY, JSON.stringify(this.s));
    } catch {
      /* 记不住上次的选项也不影响导出 */
    }
  }

  private change(patch: Partial<Saved>): void {
    const formatChanged = patch.format && patch.format !== this.s.format;
    Object.assign(this.s, patch);
    this.save();
    if (formatChanged) {
      this.out = this.out.replace(/\.(mp4|gif)$/i, `.${this.s.format}`);
      this.renderForm();
    }
    this.scheduleEstimate();
  }

  private request(): ExportRequest {
    const d = this.d!;
    const s = this.s;
    const [a, b] = this.rangeIdx;
    const full = a === 0 && b === d.frames.length - 1;
    const options: ExportOptions = {
      target_secs: s.mode === 'target' ? s.target : null,
      speed: s.speed,
      fps: s.format === 'gif' ? Math.min(15, s.fps) : s.fps,
      hold_start_secs: s.holdStart,
      hold_end_secs: s.holdEnd,
      skip_view_jumps: s.skipJumps,
      aspect: s.aspect,
      long_edge: s.longEdge,
      fill: s.fill === 'blur' ? 'blur' : { color: s.color },
      early_density: s.earlyDense ? 2.5 : 1,
      range: full || !d.frames.length ? null : [d.frames[a].t, d.frames[b].t],
      prefer_canvas: true,
    };
    return { artworkId: d.summary.id, format: s.format, options, encoder: s.software ? 'software' : 'auto' };
  }

  private scheduleEstimate(): void {
    clearTimeout(this.estimateTimer);
    this.estimateTimer = window.setTimeout(async () => {
      if (!this.d) return;
      try {
        const e = await api.estimate(this.request());
        this.estimateLine.textContent = `${count(e.used)} / ${count(e.total)} 帧 · ${e.width}×${e.height} · ${seconds(e.secs)}`;
        this.estimateLine.classList.remove('estimate--error');
      } catch (err) {
        this.estimateLine.textContent = errText(err);
        this.estimateLine.classList.add('estimate--error');
      }
    }, 120);
  }

  private row(label: string, control: Node, hint?: string): HTMLElement {
    return el('div', { class: 'form-row' }, [
      el('div', { class: 'form-row__label' }, [label, hint ? el('span', { class: 'form-row__hint' }, [hint]) : null]),
      el('div', { class: 'form-row__control' }, [control]),
    ]);
  }

  private renderForm(): void {
    const s = this.s;
    const d = this.d!;
    const gif = s.format === 'gif';

    const lengthCtl = el('div', { class: 'stack' });
    const renderLength = () => {
      lengthCtl.replaceChildren(
        segmented(
          [
            { value: 'target', label: '目标时长' },
            { value: 'speed', label: '倍速' },
          ],
          s.mode,
          (v) => {
            this.change({ mode: v as Saved['mode'] });
            renderLength();
          },
          '时长模式',
        ),
        s.mode === 'target'
          ? el('div', { class: 'inline' }, [
              segmented(
                [15, 30, 60].map((v) => ({ value: v, label: `${v} 秒` })),
                s.target,
                (v) => {
                  this.change({ target: v });
                  renderLength();
                },
                '目标时长',
              ),
              numberInput(s.target, 3, 600, 1, (v) => this.change({ target: v }), '自定义时长', '秒'),
            ])
          : el('div', { class: 'inline' }, [numberInput(s.speed, 2, 2000, 1, (v) => this.change({ speed: v }), '倍速', '×'), el('span', { class: 'muted' }, ['按活跃时长计算'])]),
      );
    };
    renderLength();

    const fillCtl = el('div', { class: 'inline' });
    const renderFill = () => {
      const color = el('input', { type: 'color', class: 'color', value: s.color, 'aria-label': '填充颜色', disabled: s.fill !== 'color' });
      color.addEventListener('input', () => this.change({ color: color.value }));
      fillCtl.replaceChildren(
        segmented(
          [
            { value: 'blur', label: '模糊背景' },
            { value: 'color', label: '纯色' },
          ],
          s.fill,
          (v) => {
            this.change({ fill: v as Saved['fill'] });
            renderFill();
          },
          '留白填充',
        ),
        color,
      );
    };
    renderFill();

    // 时间范围：两个滑块选起止帧
    const n = d.frames.length;
    const startIn = el('input', { type: 'range', class: 'range', min: 0, max: Math.max(0, n - 1), value: this.rangeIdx[0], 'aria-label': '起点' });
    const endIn = el('input', { type: 'range', class: 'range', min: 0, max: Math.max(0, n - 1), value: this.rangeIdx[1], 'aria-label': '终点' });
    const rangeText = el('div', { class: 'range-text mono' });
    const syncRange = () => {
      let a = Number(startIn.value);
      let b = Number(endIn.value);
      if (a > b) [a, b] = [b, a];
      this.rangeIdx = [a, b];
      rangeText.textContent = n ? `${dateTime(d.frames[a].t)} → ${dateTime(d.frames[b].t)}` : '';
      this.scheduleEstimate();
    };
    startIn.addEventListener('input', syncRange);
    endIn.addEventListener('input', syncRange);
    syncRange();

    const outInput = el('input', { class: 'input input--path', value: this.out, 'aria-label': '输出文件', readonly: true });
    const pick = button('更改', 'secondary');
    pick.addEventListener('click', async () => {
      const { save } = await import('@tauri-apps/plugin-dialog');
      const p = await save({ defaultPath: this.out, filters: [{ name: gif ? 'GIF' : 'MP4 视频', extensions: [s.format] }] }).catch(() => null);
      if (p) {
        this.out = p;
        outInput.value = p;
      }
    });

    this.body.replaceChildren(
      this.row(
        '格式',
        segmented(
          [
            { value: 'mp4', label: 'MP4 视频' },
            { value: 'gif', label: 'GIF 动图' },
          ],
          s.format,
          (v) => this.change({ format: v as Format }),
          '格式',
        ),
      ),
      this.row('时长', lengthCtl, '包含首尾停留时间'),
      this.row(
        '画幅',
        segmented(
          (['Original', '16:9', '9:16', '1:1', '4:5'] as Aspect[]).map((v) => ({ value: v, label: v === 'Original' ? '原始' : v })),
          s.aspect,
          (v) => this.change({ aspect: v as Aspect }),
          '画幅',
        ),
      ),
      this.row(
        '长边',
        segmented(
          [
            { value: 0, label: '原始' },
            { value: 2160, label: '2160' },
            { value: 1080, label: '1080' },
            { value: 720, label: '720' },
            { value: 480, label: '480' },
          ],
          s.longEdge ?? 0,
          (v) => this.change({ longEdge: v === 0 ? null : v }),
          '输出长边',
        ),
        gif ? 'GIF 建议 480–720 像素' : undefined,
      ),
      this.row(
        '帧率',
        segmented(
          [24, 30, 60].map((v) => ({ value: v, label: `${v}`, disabled: gif })),
          s.fps,
          (v) => this.change({ fps: v }),
          '帧率',
        ),
        gif ? 'GIF 固定 15 帧/秒' : undefined,
      ),
      this.row(
        '首尾',
        el('div', { class: 'inline' }, [
          el('span', { class: 'muted' }, ['片头成图']),
          numberInput(s.holdStart, 0, 10, 0.5, (v) => this.change({ holdStart: v }), '片头成图秒数', '秒'),
          el('span', { class: 'muted' }, ['片尾停留']),
          numberInput(s.holdEnd, 0, 10, 0.5, (v) => this.change({ holdEnd: v }), '片尾停留秒数', '秒'),
        ]),
      ),
      this.row('留白', fillCtl, '画幅与画面比例不同时'),
      this.row('范围', el('div', { class: 'stack' }, [startIn, endIn, rangeText])),
      this.row(
        '选项',
        el('div', { class: 'stack' }, [
          el('label', { class: 'check-row' }, [toggle(s.skipJumps, (v) => this.change({ skipJumps: v }), '跳过视图跳变帧'), '跳过缩放、平移产生的视图跳变帧']),
          el('label', { class: 'check-row' }, [toggle(s.earlyDense, (v) => this.change({ earlyDense: v }), '起稿阶段更细'), '起稿阶段保留更多帧']),
          gif ? null : el('label', { class: 'check-row' }, [toggle(s.software, (v) => this.change({ software: v }), '仅软件编码'), '仅使用软件编码（不使用 GPU）']),
        ]),
      ),
      this.row('保存到', el('div', { class: 'inline inline--fill' }, [outInput, pick])),
    );
  }

  private renderFoot(): void {
    if (!this.ff?.path) {
      const dl = button(`下载 ffmpeg（约 ${bytes(this.ff?.downloadBytes ?? 115e6)}）`, 'primary', I.download);
      dl.disabled = !this.ff?.canDownload;
      dl.addEventListener('click', () => void this.downloadFfmpeg(dl));
      this.foot.replaceChildren(
        el('p', { class: 'notice' }, ['导出需要 ffmpeg。可在此下载（仅需一次），或在设置中指定已安装的 ffmpeg.exe。']),
        el('div', { class: 'sheet__actions' }, [dl]),
      );
      return;
    }
    const go = button('导出', 'primary', I.export);
    go.addEventListener('click', () => void this.start());
    this.foot.replaceChildren(this.estimateLine, el('div', { class: 'sheet__actions' }, [go]));
  }

  private async downloadFfmpeg(btn: HTMLButtonElement): Promise<void> {
    btn.disabled = true;
    try {
      await api.ffmpegDownload();
      this.ff = await api.ffmpegInfo();
      toast('ffmpeg 已就绪');
      this.renderFoot();
    } catch (e) {
      toast(errText(e));
      btn.disabled = false;
    }
  }

  private onFfmpegProgress(p: { stage: string; done: number; total: number }): void {
    const btn = this.foot.querySelector('.btn--primary span');
    if (!btn) return;
    btn.textContent = p.stage === 'download' ? `下载中 ${Math.round((p.done / Math.max(1, p.total)) * 100)}%` : p.stage === 'verify' ? '校验中' : '解压中';
  }

  private async start(): Promise<void> {
    if (!this.d) return;
    this.busy = true;
    this.root.classList.add('busy');
    const bar = el('div', { class: 'progress' }, [el('div', { class: 'progress__fill' })]);
    const pct = el('span', { class: 'mono' }, ['0%']);
    const cancel = button('取消', 'secondary');
    cancel.addEventListener('click', () => void api.cancelExport());
    this.foot.replaceChildren(el('div', { class: 'progress-row' }, [bar, pct]), el('div', { class: 'sheet__actions' }, [el('span', { class: 'muted' }, ['导出在后台进行，不影响绘制']), cancel]));
    try {
      await api.startExport(this.request(), this.out);
    } catch (e) {
      this.onFailed({ message: errText(e), cancelled: false });
    }
  }

  private onProgress(p: number): void {
    const fill = this.foot.querySelector<HTMLElement>('.progress__fill');
    if (fill) fill.style.width = `${Math.round(p * 100)}%`;
    const pct = this.foot.querySelector('.progress-row .mono');
    if (pct) pct.textContent = `${Math.round(p * 100)}%`;
  }

  private finish(): void {
    this.busy = false;
    this.root.classList.remove('busy');
  }

  private onDone(p: { path: string; encoder: string; bytes: number }): void {
    this.finish();
    const open = button('播放', 'primary', I.play);
    open.addEventListener('click', () => void api.openMedia(p.path).catch((e) => toast(errText(e))));
    const reveal = button('在文件夹中显示', 'secondary', I.folder);
    reveal.addEventListener('click', () => void api.reveal(p.path).catch((e) => toast(errText(e))));
    const again = el('button', { type: 'button', class: 'link' }, ['导出其他版本']);
    again.addEventListener('click', async () => {
      if (this.d) this.out = await api.defaultExportPath(this.d.summary.name, this.s.format);
      this.renderForm();
      this.renderFoot();
      this.scheduleEstimate();
    });
    const enc = p.encoder === 'libx264' ? '软件编码' : p.encoder === 'gif' ? 'GIF' : `硬件编码（${p.encoder}）`;
    this.foot.replaceChildren(
      el('p', { class: 'done' }, [el('strong', {}, ['导出完成']), ` · ${bytes(p.bytes)} · ${enc}`]),
      el('p', { class: 'path', title: p.path }, [p.path]),
      el('div', { class: 'sheet__actions' }, [again, reveal, open]),
    );
  }

  private onFailed(p: { message: string; cancelled: boolean }): void {
    this.finish();
    this.renderFoot();
    this.scheduleEstimate();
    toast(p.cancelled ? '已取消导出' : `导出失败：${p.message}`, undefined, p.cancelled ? 3000 : 8000);
  }
}
