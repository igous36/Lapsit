// 设置页。录制服务的设置改了马上存；录制服务在待机时自动重启让它生效，在录制时提示稍后重启。

import { api, errText, type Binding, type Config, type ConfigView, type FfmpegInfo, type PluginStatus, type Prefs } from '../api';
import { button, el, I, iconButton, segmented, select, toggle } from '../dom';
import { appName, bytes } from '../format';
import { confirmDialog, toast } from '../overlay';
import { current as recorderNow, subscribe } from '../recorder';
import { setThemeMode, themeMode, type ThemeMode } from '../theme';
import type { View } from '../main';
import { pickCrop } from './crop';
import { autoUpdateTurnedOn, startUpdate, updater } from '../update';
import { aboutUpdateLine } from '../update-labels';

declare const __APP_VERSION__: string;

export class SettingsView implements View {
  readonly root = el('section', { class: 'view view--settings', 'aria-label': '设置' });
  private body = el('div', { class: 'settings' });
  private restartBar = el('div', { class: 'restart-bar', hidden: true });
  private v: ConfigView | null = null;
  private ff: FfmpegInfo | null = null;
  private plugin: PluginStatus | null = null;
  /** 上次安装插件失败的原因（安装脚本写的哪一步、为什么） */
  private pluginError: string | null = null;
  private prefs: Prefs = { ffmpegPath: null, closeToTray: false, autoUpdate: true };
  private autostart = false;
  private usage = 0;
  private unsub: (() => void) | null = null;
  private unsubUpdate: (() => void) | null = null;
  private saveTimer = 0;
  private pendingRestart = false;

  constructor() {
    this.root.append(el('div', { class: 'settings-wrap' }, [el('h1', { class: 'page-title' }, ['设置']), this.restartBar, this.body]));
  }

  show(): void {
    void this.load();
    this.unsubUpdate = updater.subscribe(() => this.renderSection('update'));
    let lastKind = '';
    this.unsub = subscribe((s) => {
      const k = `${s.running}|${s.status?.state.kind}`;
      if (k === lastKind) return;
      lastKind = k;
      this.renderService();
      // 录完了：之前没生效的设置现在重启生效
      if (this.pendingRestart && s.running && s.status?.state.kind === 'idle') void this.restartNow(true);
    });
  }

  hide(): void {
    this.unsub?.();
    this.unsub = null;
    this.unsubUpdate?.();
    this.unsubUpdate = null;
  }

  private async load(): Promise<void> {
    try {
      [this.v, this.prefs, this.autostart] = await Promise.all([api.config(), api.prefs(), api.autostart()]);
    } catch (e) {
      this.body.replaceChildren(el('p', { class: 'notice' }, [`读不到设置：${errText(e)}`]));
      return;
    }
    this.render();
    // 慢一点的放后面
    void api.ffmpegInfo().then((f) => {
      this.ff = f;
      this.renderSection('ffmpeg');
    });
    void api.pluginStatus().then((p) => {
      this.plugin = p;
      this.renderSection('plugin');
    });
    void api.storeUsage().then((u) => {
      this.usage = u;
      this.renderSection('storage');
    });
  }

  private get cfg(): Config {
    return this.v!.config;
  }

  /** 改了录制服务的设置：存盘，按需重启录制服务 */
  private commit(): void {
    clearTimeout(this.saveTimer);
    this.saveTimer = window.setTimeout(async () => {
      try {
        const running = await api.saveConfig(this.cfg);
        if (!running) return;
        const st = recorderNow().status?.state.kind;
        if (st === 'idle') await this.restartNow(true);
        else {
          this.pendingRestart = true;
          this.showRestartBar();
        }
      } catch (e) {
        toast(errText(e));
      }
    }, 300);
  }

  private showRestartBar(): void {
    const now = button('立即重启', 'secondary', I.restart);
    now.addEventListener('click', () => void this.restartNow(false));
    this.restartBar.replaceChildren(el('span', {}, ['设置已保存。正在录制，录完后自动重启录制服务生效；立即重启会结束当前会话。']), now);
    this.restartBar.hidden = false;
  }

  private async restartNow(quiet: boolean): Promise<void> {
    this.pendingRestart = false;
    this.restartBar.hidden = true;
    try {
      await api.restart();
      if (!quiet) toast('录制服务已重启');
    } catch (e) {
      toast(errText(e));
    }
  }

  private sections = new Map<string, HTMLElement>();

  private section(id: string, title: string, desc?: string): HTMLElement {
    const body = el('div', { class: 'section__body' });
    const sec = el('section', { class: 'card section', id: `s-${id}` }, [
      el('div', { class: 'section__head' }, [el('h2', {}, [title]), desc ? el('p', { class: 'section__desc' }, [desc]) : null]),
      body,
    ]);
    this.sections.set(id, body);
    return sec;
  }

  private row(label: string, control: Node | null, hint?: string): HTMLElement {
    return el('div', { class: 'set-row' }, [
      el('div', { class: 'set-row__text' }, [el('div', { class: 'set-row__label' }, [label]), hint ? el('div', { class: 'set-row__hint' }, [hint]) : null]),
      control ? el('div', { class: 'set-row__control' }, [control]) : null,
    ]);
  }

  private render(): void {
    this.body.replaceChildren(
      this.section('service', '录制服务', '独立的后台进程，负责捕获和存帧。关掉 Lapsit 窗口不影响录制。'),
      this.section('apps', '绘画软件', '打开这些软件里的文档时自动开始录制。'),
      this.section('pause', '自动暂停', '只录真正在画的时间，暂停的时段不计入活跃时长。'),
      this.section('storage', '帧仓库与画质'),
      this.section('plugin', 'Photoshop 插件', '直接读取画布合成图：只录画布，不带界面，缩放、平移不影响画面。'),
      this.section('ffmpeg', 'ffmpeg', '导出视频时使用，平时不运行。'),
      this.section('update', '更新'),
      this.section('general', '外观与其他'),
    );
    for (const id of this.sections.keys()) this.renderSection(id);
  }

  private renderSection(id: string): void {
    const body = this.sections.get(id);
    if (!body || !this.v) return;
    switch (id) {
      case 'service':
        return this.renderService();
      case 'apps':
        return body.replaceChildren(...this.appsRows());
      case 'pause':
        return body.replaceChildren(...this.pauseRows());
      case 'storage':
        return body.replaceChildren(...this.storageRows());
      case 'plugin':
        return body.replaceChildren(...this.pluginRows());
      case 'ffmpeg':
        return body.replaceChildren(...this.ffmpegRows());
      case 'update':
        return body.replaceChildren(...this.updateRows());
      case 'general':
        return body.replaceChildren(...this.generalRows());
    }
  }

  private renderService(): void {
    const body = this.sections.get('service');
    if (!body || !this.v) return;
    const snap = recorderNow();
    const st = snap.status;
    const stateText = !snap.running ? '未运行' : st?.state.kind === 'idle' ? `待机 · v${st.version}` : `录制中 · v${st?.version}`;
    const actions = el('div', { class: 'inline' });
    if (snap.running) {
      const restart = button('重启', 'secondary', I.restart);
      restart.addEventListener('click', async () => {
        if (st?.state.kind !== 'idle') {
          const ok = await confirmDialog({ title: '重启录制服务', message: '正在录制，重启会结束当前会话，随后自动接着录。', ok: '重启' });
          if (!ok) return;
        }
        void this.restartNow(false);
      });
      actions.append(restart);
    } else {
      const start = button('启动', 'primary', I.power);
      start.addEventListener('click', () => void api.launch().catch((e) => toast(errText(e))));
      actions.append(start);
    }
    const exitOpts = [
      { value: 120, label: '2 分钟后退出' },
      { value: 600, label: '10 分钟后退出' },
      { value: 0, label: '保持运行' },
    ];
    const exitSel = select(exitOpts, this.cfg.exit_after_idle_secs, (v) => {
      this.cfg.exit_after_idle_secs = v;
      this.commit();
    }, '绘画软件都关闭后');
    exitSel.disabled = this.autostart;
    body.replaceChildren(
      this.row('状态', actions, stateText),
      this.row(
        '开机时启动',
        toggle(this.autostart, async (on) => {
          try {
            await api.setAutostart(on);
            this.autostart = on;
            this.v = await api.config();
            this.renderService();
            if (recorderNow().running && recorderNow().status?.state.kind === 'idle') await this.restartNow(true);
          } catch (e) {
            toast(errText(e));
            this.renderService();
          }
        }, '开机时启动录制服务'),
        '录制 SAI、Clip Studio Paint 等没有插件的软件时需要：开启后录制服务常驻后台（约 10 MB 内存，暂停时几乎不占 CPU）。只用 Photoshop 插件时不必开启。',
      ),
      this.row('绘画软件都关闭后', exitSel, this.autostart ? '开机启动时保持运行。' : undefined),
    );
  }

  private appsRows(): HTMLElement[] {
    const rows = this.cfg.bindings.map((b, i) => {
      const crop = el('button', { type: 'button', class: 'chip' }, [b.crop ? '自定义区域' : '整个窗口']);
      crop.addEventListener('click', async () => {
        const r = await pickCrop(b);
        if (r === undefined) return;
        b.crop = r;
        this.commit();
        this.renderSection('apps');
      });
      const del = iconButton(I.trash, `移除 ${b.name}`, 'icon-btn--small');
      del.addEventListener('click', () => {
        this.cfg.bindings.splice(i, 1);
        this.commit();
        this.renderSection('apps');
      });
      return el('div', { class: 'binding' }, [
        el('div', { class: 'binding__text' }, [el('div', { class: 'binding__name' }, [b.name]), el('div', { class: 'binding__proc mono' }, [b.process])]),
        el('label', { class: 'binding__auto' }, [
          toggle(b.auto_start, (v) => {
            b.auto_start = v;
            this.commit();
          }, `${b.name} 自动开始录制`),
          '自动录制',
        ]),
        el('div', { class: 'binding__crop' }, [el('span', { class: 'muted' }, ['画布区域']), crop]),
        del,
      ]);
    });
    const name = el('input', { class: 'input', placeholder: '名称，如 Procreate Dreams', 'aria-label': '软件名称' });
    const proc = el('input', { class: 'input mono', placeholder: '进程名，如 Artstudio.exe', 'aria-label': '进程名' });
    const add = button('添加', 'secondary', I.plus);
    add.addEventListener('click', () => {
      const b: Binding = { name: name.value.trim(), process: proc.value.trim(), crop: null, auto_start: true };
      if (!b.name || !b.process) return toast('请填写名称和进程名');
      if (!/\.exe$/i.test(b.process)) b.process += '.exe';
      if (this.cfg.bindings.some((x) => x.process.toLowerCase() === b.process.toLowerCase())) return toast(`${b.process} 已经绑定`);
      this.cfg.bindings.push(b);
      this.commit();
      this.renderSection('apps');
    });
    return [
      ...rows,
      el('div', { class: 'binding binding--add' }, [name, proc, add]),
      el('p', { class: 'set-row__hint' }, ['进程名可在任务管理器的“详细信息”页查看。窗口录制会录下整个窗口；框选画布区域后只录画布部分。']),
    ];
  }

  private pauseRows(): HTMLElement[] {
    const a = this.cfg.activity;
    const idle = select(
      [
        { value: 30_000, label: '30 秒' },
        { value: 60_000, label: '1 分钟' },
        { value: 120_000, label: '2 分钟' },
        { value: 300_000, label: '5 分钟' },
        { value: 600_000, label: '10 分钟' },
      ],
      a.idle_timeout_ms,
      (v) => {
        a.idle_timeout_ms = v;
        this.commit();
      },
      '无输入多久后暂停',
    );
    const chips = el('div', { class: 'chips' });
    const renderChips = () => {
      chips.replaceChildren(
        ...this.cfg.blocked_apps.map((p, i) => {
          const x = el('button', { type: 'button', class: 'chip chip--removable', 'aria-label': `移除 ${p}` }, [appName(p), el('span', { 'aria-hidden': 'true' }, ['×'])]);
          x.addEventListener('click', () => {
            this.cfg.blocked_apps.splice(i, 1);
            this.commit();
            renderChips();
          });
          return x;
        }),
      );
      const input = el('input', { class: 'input input--chip mono', placeholder: '添加进程名', 'aria-label': '添加隐私应用' });
      input.addEventListener('keydown', (e) => {
        if (e.key !== 'Enter' || !input.value.trim()) return;
        let p = input.value.trim();
        if (!/\.exe$/i.test(p)) p += '.exe';
        if (!this.cfg.blocked_apps.some((x) => x.toLowerCase() === p.toLowerCase())) this.cfg.blocked_apps.push(p);
        this.commit();
        renderChips();
        (chips.querySelector('.input--chip') as HTMLInputElement | null)?.focus();
      });
      chips.append(input);
    };
    renderChips();
    return [
      this.row('无输入多久后暂停', idle, '停笔超过这个时间自动暂停，这段等待不计入活跃时长。'),
      this.row(
        '绘画软件不在前台时暂停',
        toggle(a.pause_when_unfocused, (v) => {
          a.pause_when_unfocused = v;
          this.commit();
        }, '绘画软件不在前台时暂停'),
        '切到浏览器查资料、回消息时不录。',
      ),
      this.row('隐私应用', null, '这些应用在前台时一律暂停，不读取画面。'),
      chips,
    ];
  }

  private storageRows(): HTMLElement[] {
    const v = this.v!;
    const change = button('更改位置', 'secondary', I.folder);
    change.addEventListener('click', () => void this.moveStore());
    const open = el('button', { type: 'button', class: 'link' }, ['打开']);
    open.addEventListener('click', () => void api.openLocation('store').catch((e) => toast(errText(e))));
    const interval = select(
      [
        { value: 1000, label: '1 秒' },
        { value: 2000, label: '2 秒' },
        { value: 3000, label: '3 秒' },
        { value: 5000, label: '5 秒' },
        { value: 10000, label: '10 秒' },
      ],
      this.cfg.gate.min_interval_ms,
      (x) => {
        this.cfg.gate.min_interval_ms = x;
        this.commit();
      },
      '最短存帧间隔',
    );
    const quality = segmented(
      [
        { value: 80, label: '标准' },
        { value: 90, label: '高' },
        { value: 95, label: '最高' },
      ],
      this.cfg.jpeg_quality >= 95 ? 95 : this.cfg.jpeg_quality >= 90 ? 90 : 80,
      (x) => {
        this.cfg.jpeg_quality = x;
        this.commit();
      },
      '画质',
    );
    const edge = select(
      [
        { value: 2048, label: '2048 px' },
        { value: 3072, label: '3072 px' },
        { value: 3840, label: '3840 px（4K）' },
      ],
      this.cfg.max_edge,
      (x) => {
        this.cfg.max_edge = x;
        this.commit();
      },
      '存储长边上限',
    );
    return [
      this.row('帧仓库', el('div', { class: 'inline' }, [open, change]), `${v.storeDir} · 已用 ${bytes(this.usage)}`),
      this.row('最短存帧间隔', interval, '画面有变化时，两帧之间至少隔这么久。间隔越短，视频越细，占用越大。'),
      this.row('画质', quality, 'JPEG 质量 80 / 90 / 95。'),
      this.row('存储长边上限', edge, '超过时缩小后保存，决定以后能导出的最大尺寸。'),
    ];
  }

  private async moveStore(): Promise<void> {
    const { open } = await import('@tauri-apps/plugin-dialog');
    const dir = await open({ directory: true, title: '选择帧仓库的新位置' }).catch(() => null);
    if (!dir || typeof dir !== 'string') return;
    const hasData = this.usage > 0;
    const move = hasData
      ? await confirmDialog({
          title: '搬移帧仓库',
          message: `把已有作品（${bytes(this.usage)}）一起搬到 ${dir}？同一个磁盘上会立即完成；跨磁盘需要复制，期间录制服务暂停。`,
          ok: '搬移',
        })
      : false;
    if (hasData && !move) return;
    toast('正在搬移帧仓库…', undefined, 60_000);
    try {
      await api.moveStore(dir, move);
      this.v = await api.config();
      this.usage = await api.storeUsage();
      this.renderSection('storage');
      toast('帧仓库已更改');
    } catch (e) {
      toast(errText(e), undefined, 8000);
    }
  }

  private pluginRows(): HTMLElement[] {
    const p = this.plugin;
    const st = !p ? '检查中' : !p.available ? '安装包中没有插件' : p.installed === 'current' ? `已安装 · v${p.installedVersion}` : p.installed === 'outdated' ? `有新版本 · 已装 v${p.installedVersion}` : '未安装';
    const install = button(p?.installed === 'outdated' ? '更新插件' : p?.installed === 'current' ? '重新安装' : '安装插件', p?.installed === 'current' ? 'secondary' : 'primary', I.download);
    install.disabled = !p?.available;
    install.addEventListener('click', async () => {
      install.disabled = true;
      try {
        await api.installPlugin();
        this.pluginError = null;
        this.plugin = await api.pluginStatus();
        toast('插件已安装，重启 Photoshop 后在“增效工具 → Lapsit”里可以看到');
      } catch (e) {
        const msg = errText(e);
        // 用户在 UAC 里点了“否”不算失败，不留提示
        this.pluginError = msg.startsWith('已取消') ? null : msg;
        toast(msg, undefined, 8000);
      }
      this.renderSection('plugin');
    });
    const actions = el('div', { class: 'inline' }, [install]);
    const maxEdge = select(
      [
        { value: 2048, label: '2048 px' },
        { value: 3072, label: '3072 px' },
        { value: 4096, label: '4096 px' },
      ],
      this.cfg.plugin.max_edge,
      (x) => {
        this.cfg.plugin.max_edge = x;
        this.commit();
      },
      '插件读图长边上限',
    );
    const rows = [
      this.row('插件', actions, `${st}。需要 Photoshop 2023（24.2）或更新，安装时需要管理员权限，装好后重启 Photoshop。插件会在 PS 启动时拉起录制服务。`),
    ];
    if (this.pluginError) {
      // 装不上时给手动安装的路：打开插件文件夹，用管理员 PowerShell 运行里面的 install-sideload.ps1
      const links = el('div', { class: 'inline' });
      for (const [what, label] of [
        ['plugin', '插件文件夹'],
        ['plugin-log', '安装日志'],
      ] as const) {
        const b = el('button', { type: 'button', class: 'link' }, [label]);
        b.addEventListener('click', () => void api.openLocation(what).catch((e) => toast(errText(e))));
        links.append(b);
      }
      rows.push(
        this.row(
          '安装失败',
          links,
          `${this.pluginError}\n也可以手动安装：用管理员身份打开 PowerShell，进入插件文件夹，运行 powershell -NoProfile -ExecutionPolicy Bypass -File .\\install-sideload.ps1 -Recorder ..\\lapsit-recorder.exe`,
        ),
      );
    }
    return [
      ...rows,
      this.row(
        '使用插件读取画布',
        toggle(this.cfg.plugin.enabled, (x) => {
          this.cfg.plugin.enabled = x;
          this.commit();
        }, '使用插件读取画布'),
        '关闭后录 Photoshop 也用窗口录制。',
      ),
      this.row('读图长边上限', maxEdge, '越大越清晰，每次读图占用 Photoshop 的时间越长。'),
    ];
  }

  private ffmpegRows(): HTMLElement[] {
    const f = this.ff;
    const src = f?.source === 'custom' ? '手动指定' : f?.source === 'downloaded' ? 'Lapsit 下载' : f?.source === 'system' ? '系统' : '';
    const status = !f ? '检查中' : f.path ? `${f.version ?? '未知版本'} · ${src}` : '未找到';
    const actions = el('div', { class: 'inline' });
    if (f && !f.path && f.canDownload) {
      const dl = button(`下载 ffmpeg ${f.downloadVersion}（约 ${bytes(f.downloadBytes)}）`, 'primary', I.download);
      dl.addEventListener('click', async () => {
        dl.disabled = true;
        dl.querySelector('span')!.textContent = '下载中…';
        try {
          await api.ffmpegDownload();
          this.ff = await api.ffmpegInfo();
          toast('ffmpeg 已就绪');
        } catch (e) {
          toast(errText(e), undefined, 8000);
        }
        this.renderSection('ffmpeg');
      });
      actions.append(dl);
    }
    const pick = button('指定 ffmpeg.exe', 'secondary');
    pick.addEventListener('click', async () => {
      const { open } = await import('@tauri-apps/plugin-dialog');
      const p = await open({ filters: [{ name: 'ffmpeg', extensions: ['exe'] }], title: '选择 ffmpeg.exe' }).catch(() => null);
      if (!p || typeof p !== 'string') return;
      try {
        await api.ffmpegSetPath(p);
        this.ff = await api.ffmpegInfo();
        this.renderSection('ffmpeg');
      } catch (e) {
        toast(errText(e));
      }
    });
    actions.append(pick);
    if (f?.source === 'custom') {
      const reset = el('button', { type: 'button', class: 'link' }, ['取消指定']);
      reset.addEventListener('click', async () => {
        await api.ffmpegSetPath('');
        this.ff = await api.ffmpegInfo();
        this.renderSection('ffmpeg');
      });
      actions.append(reset);
    }
    const hw = (f?.encoders ?? []).filter((e) => e !== 'libx264' && e !== 'gif');
    return [
      this.row('ffmpeg', actions, f?.path ? `${status}\n${f.path}` : `${status}。下载的是 gyan.dev 的 essentials 版本（GPL，含 libx264 和显卡编码器），下载后校验 sha256。`),
      f?.path ? this.row('可用编码器', null, `${hw.length ? `显卡：${hw.join('、')}；` : ''}软件：libx264。导出时先试显卡编码，失败自动改用软件编码。`) : el('span'),
    ];
  }

  private generalRows(): HTMLElement[] {
    const theme = segmented<ThemeMode>(
      [
        { value: 'light', label: '浅色' },
        { value: 'dark', label: '深色' },
        { value: 'system', label: '跟随系统' },
      ],
      themeMode(),
      (m) => setThemeMode(m),
      '外观',
    );
    const tray = toggle(this.prefs.closeToTray, async (on) => {
      this.prefs.closeToTray = on;
      await api.setPrefs(this.prefs).catch((e) => toast(errText(e)));
    }, '关闭窗口时缩到托盘');
    const links = el('div', { class: 'inline' });
    for (const [what, label] of [
      ['log', '录制日志'],
      ['data', '数据文件夹'],
    ] as const) {
      const b = el('button', { type: 'button', class: 'link' }, [label]);
      b.addEventListener('click', () => void api.openLocation(what).catch((e) => toast(errText(e))));
      links.append(b);
    }
    return [
      this.row('外观', theme),
      this.row('关闭窗口时缩到托盘', tray, '默认直接退出。录制服务是独立进程，退出 Lapsit 不影响录制。'),
      this.row('文件', links, this.v!.dataDir),
      this.row('关于', null, `GPL-3.0-or-later · github.com/igous36/lapsit。Artikit 已安装时会出现在 Artikit 主页。`),
    ];
  }

  private updateRows(): HTMLElement[] {
    const auto = toggle(this.prefs.autoUpdate, async (on) => {
      this.prefs.autoUpdate = on;
      await api.setPrefs(this.prefs).catch((e) => toast(errText(e)));
      if (on) autoUpdateTurnedOn();
    }, '自动检查更新');
    const line = aboutUpdateLine(updater.state);
    let action: HTMLElement | null = null;
    if (line.action) {
      const kind = line.action;
      action = kind === 'install' ? button(line.label, 'primary', I.download) : button(line.label, 'secondary');
      action.addEventListener('click', () => void (kind === 'install' ? startUpdate() : updater.check(true)));
    }
    return [
      this.row('自动检查更新', auto, '启动时查询有没有新版本，只查询不下载。点了“更新”才下载，安装包经过签名校验。'),
      this.row(`版本 ${__APP_VERSION__}`, action, line.status || '安装更新时录制服务会先退出，装好后自动重新启动。'),
    ];
  }
}
