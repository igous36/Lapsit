// 设置窗口。录制服务的设置改了马上存；录制服务在待机时自动重启让它生效，在录制时提示稍后重启（config.ts）。
// 绑定的绘画软件在主窗口的“绘画软件”页，这里不重复。

import { api, errText, type Config, type ConfigView, type ExportDir, type FfmpegInfo, type KritaPace, type KritaPluginStatus, type PluginStatus, type Prefs } from '../api';
import { button, el, I, segmented, select, svgIcon, toggle } from '../dom';
import { appName, bytes } from '../format';
import { confirmDialog, toast } from '../overlay';
import { current as recorderNow, subscribe } from '../recorder';
import { onThemePrefChange, setThemePref, themePref } from '../theme';
import { ThemeSwitch } from '../theme-switch';
import { onConfigChanged, onPendingRestart, restartRecorder, saveConfig } from '../config';
import type { View } from '../main';
import { autoUpdateTurnedOn, startUpdate, updater } from '../update';
import { aboutUpdateLine } from '../update-labels';
import { installKritaPlugin, installPlugin, kritaPluginError, onPluginChange, pluginError } from '../plugin';

declare const __APP_VERSION__: string;

type TabId = 'record' | 'storage' | 'plugins' | 'export' | 'general';

/** 标签页：每页一句说明，下面是若干分区 */
const TABS: { id: TabId; label: string; desc: string; sections: [string, string][] }[] = [
  {
    id: 'record',
    label: '录制',
    desc: '录制服务为独立后台进程，负责画面捕获与帧存储。关闭 Lapsit 不影响录制。',
    sections: [
      ['service', '录制服务'],
      ['pause', '自动暂停'],
    ],
  },
  { id: 'storage', label: '存储', desc: '帧仓库位置、存帧间隔与画质。', sections: [['storage', '帧仓库与画质']] },
  {
    id: 'plugins',
    label: '插件',
    desc: '插件直接读取画布合成图像，不含界面元素，不受视图缩放、平移与旋转影响。',
    sections: [
      ['plugin', 'Photoshop'],
      ['krita', 'Krita'],
    ],
  },
  { id: 'export', label: '导出', desc: '导出视频的默认位置与编码组件。', sections: [['ffmpeg', '导出位置与编码']] },
  {
    id: 'general',
    label: '常规',
    desc: '外观、窗口行为与版本更新。',
    sections: [
      ['general', '外观与窗口'],
      ['update', '更新'],
    ],
  },
];

export class SettingsView implements View {
  readonly root = el('section', { class: 'view view--settings', 'aria-label': '设置' });
  private body = el('div', { class: 'settings' });
  private restartBar = el('div', { class: 'restart-bar', hidden: true });
  private v: ConfigView | null = null;
  private ff: FfmpegInfo | null = null;
  private plugin: PluginStatus | null = null;
  private krita: KritaPluginStatus | null = null;
  private exportDir: ExportDir | null = null;
  private prefs: Prefs = { ffmpegPath: null, closeToTray: false, autoUpdate: true, exportDir: null, pluginPromptDismissed: null, kritaPromptDismissed: null, alwaysOnTop: false, darkHint: false };
  private unsubPlugin: (() => void) | null = null;
  private autostart = false;
  private usage = 0;
  private unsub: (() => void) | null = null;
  private unsubUpdate: (() => void) | null = null;
  private saveTimer = 0;
  private pendingSection: string | null = null;
  private unsubTheme: (() => void) | null = null;

  constructor() {
    this.root.append(el('div', { class: 'settings-wrap' }, [this.restartBar, this.body]));
  }

  show(): void {
    void this.load();
    this.unsubUpdate = updater.subscribe(() => this.renderSection('update'));
    // 启动时的提示里装好了插件：刷新状态
    this.unsubPlugin = onPluginChange(() => void this.refreshPlugin());
    let lastKind = '';
    this.unsub = subscribe((s) => {
      const k = `${s.running}|${s.status?.state.kind}`;
      if (k === lastKind) return;
      lastKind = k;
      this.renderService();
    });
    onPendingRestart((p) => (p ? this.showRestartBar() : (this.restartBar.hidden = true)));
    // 主窗口里改了绑定的软件、框选了画布区域：重新读，免得拿旧的设置覆盖回去
    void onConfigChanged(() => {
      void api.config().then((v) => {
        this.v = v;
        this.render();
      });
    });
  }

  hide(): void {
    this.unsub?.();
    this.unsub = null;
    this.unsubUpdate?.();
    this.unsubUpdate = null;
    this.unsubPlugin?.();
    this.unsubPlugin = null;
  }

  private async refreshPlugin(): Promise<void> {
    this.plugin = await api.pluginStatus().catch(() => this.plugin);
    this.renderSection('plugin');
    this.krita = await api.kritaPluginStatus().catch(() => this.krita);
    this.renderSection('krita');
  }

  private async load(): Promise<void> {
    try {
      [this.v, this.prefs, this.autostart] = await Promise.all([api.config(), api.prefs(), api.autostart()]);
    } catch (e) {
      this.body.replaceChildren(el('p', { class: 'notice' }, [`无法读取设置：${errText(e)}`]));
      return;
    }
    this.render();
    // 慢一点的放后面
    void api.ffmpegInfo().then((f) => {
      this.ff = f;
      this.renderSection('ffmpeg');
    });
    void api.exportDir().then((d) => {
      this.exportDir = d;
      this.renderSection('ffmpeg');
    });
    void api.pluginStatus().then((p) => {
      this.plugin = p;
      this.renderSection('plugin');
    });
    void api.kritaPluginStatus().then((k) => {
      this.krita = k;
      this.renderSection('krita');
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
    this.saveTimer = window.setTimeout(() => void saveConfig(this.cfg), 300);
  }

  /** 滚到某个分区（主窗口里点“更新”、插件提示等跳过来） */
  scrollTo(id: string): void {
    if (!this.v) {
      this.pendingSection = id;
      return;
    }
    const tab = TABS.find((t) => t.sections.some(([s]) => s === id));
    if (tab && tab.id !== this.tab) {
      this.tab = tab.id;
      this.render();
    }
    document.getElementById(`s-${id}`)?.scrollIntoView({ block: 'start', behavior: 'smooth' });
  }

  private showRestartBar(): void {
    const now = button('立即重启', 'secondary', I.restart);
    now.addEventListener('click', () => void this.restartNow(false));
    this.restartBar.replaceChildren(el('span', {}, ['设置已保存，将在当前会话结束后重启录制服务生效。立即重启将结束当前会话。']), now);
    this.restartBar.hidden = false;
  }

  private restartNow(quiet: boolean): Promise<void> {
    return restartRecorder(quiet);
  }

  private sections = new Map<string, HTMLElement>();
  private tab: TabId = 'record';
  private tabBtns = new Map<TabId, HTMLButtonElement>();

  /** 一个分区：表头一样的细行（分区名），下面是设置项 */
  private section(id: string, title: string): HTMLElement {
    const body = el('div', { class: 'set-list__body' });
    const sec = el('section', { class: 'set-list', id: `s-${id}` }, [el('div', { class: 'set-list__head' }, [el('h2', {}, [title])]), body]);
    this.sections.set(id, body);
    return sec;
  }

  private row(label: string, control: Node | null, hint?: string): HTMLElement {
    return el('div', { class: 'set-row' }, [
      el('div', { class: 'set-row__text' }, [el('div', { class: 'set-row__label' }, [label]), hint ? el('div', { class: 'set-row__hint' }, [hint]) : null]),
      el('div', { class: 'set-row__control' }, control ? [control] : []),
    ]);
  }

  /** 只读的值：等宽小标签 */
  private value(text: string): HTMLElement {
    return el('span', { class: 'value-chip mono' }, [text]);
  }

  private render(): void {
    this.sections.clear();
    this.tabBtns.clear();
    const tabs = el('div', { class: 'tabs', role: 'tablist', 'aria-label': '设置分类' });
    for (const t of TABS) {
      const b = el('button', { type: 'button', class: 'tab', role: 'tab', 'aria-selected': String(t.id === this.tab) }, [t.label]);
      b.addEventListener('click', () => this.selectTab(t.id));
      this.tabBtns.set(t.id, b);
      tabs.append(b);
    }
    const tab = TABS.find((t) => t.id === this.tab)!;
    this.body.replaceChildren(
      el('header', { class: 'settings__head' }, [el('h1', {}, ['设置']), el('p', {}, [tab.desc])]),
      tabs,
      el('div', { class: 'settings__panel', role: 'tabpanel' }, tab.sections.map(([id, title]) => this.section(id, title))),
    );
    for (const id of this.sections.keys()) this.renderSection(id);
    if (this.pendingSection) {
      const id = this.pendingSection;
      this.pendingSection = null;
      requestAnimationFrame(() => this.scrollTo(id));
    }
  }

  private selectTab(id: TabId): void {
    if (id === this.tab) return;
    this.tab = id;
    this.render();
    this.root.scrollTop = 0;
  }

  private renderSection(id: string): void {
    const body = this.sections.get(id);
    if (!body || !this.v) return;
    switch (id) {
      case 'service':
        return this.renderService();
      case 'pause':
        return body.replaceChildren(...this.pauseRows());
      case 'storage':
        return body.replaceChildren(...this.storageRows());
      case 'plugin':
        return body.replaceChildren(...this.pluginRows());
      case 'krita':
        return body.replaceChildren(...this.kritaRows());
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
          const ok = await confirmDialog({ title: '重启录制服务', message: '重启将结束当前会话，录制服务启动后继续录制。', ok: '重启' });
          if (!ok) return;
        }
        void this.restartNow(false);
      });
      const quit = button('退出', 'secondary', I.power);
      quit.addEventListener('click', async () => {
        const recording = st && st.state.kind !== 'idle';
        const ok = await confirmDialog({
          title: '退出录制服务',
          message: recording
            ? '当前会话将正常结束。录制服务将在下次启动 Photoshop（已安装插件）或手动启动时恢复。'
            : '退出后停止自动录制。录制服务将在下次启动 Photoshop（已安装插件）或手动启动时恢复。',
          ok: '退出',
        });
        if (ok) void api.call({ cmd: 'shutdown' }).catch((e) => toast(errText(e)));
      });
      actions.append(restart, quit);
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
    }, '绘画软件全部关闭后');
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
        '用于录制 SAI、Clip Studio Paint 等无插件的软件。开启后录制服务常驻后台，内存占用约 10 MB。仅使用 Photoshop 插件时无需开启。',
      ),
      this.row('绘画软件全部关闭后', exitSel, this.autostart ? '已开启开机启动，录制服务始终保持运行。' : undefined),
    );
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
      '无输入暂停',
    );
    const chips = el('div', { class: 'chips' });
    const renderChips = () => {
      chips.replaceChildren(
        ...this.cfg.blocked_apps.map((p, i) => {
          const x = el('button', { type: 'button', class: 'chip chip--removable', 'aria-label': `移除 ${p}` }, [appName(p), svgIcon(I.close, 12)]);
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
      this.row('无输入暂停', idle, '超过设定时长无键盘、鼠标或数位板输入时自动暂停。暂停时段不计入活跃时长。'),
      this.row(
        '绘画软件不在前台时暂停',
        toggle(a.pause_when_unfocused, (v) => {
          a.pause_when_unfocused = v;
          this.commit();
        }, '绘画软件不在前台时暂停'),
        '绘画软件失去焦点时暂停录制。',
      ),
      this.row('隐私应用', null, '以下应用位于前台时暂停录制，且不读取画面。'),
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
      this.row('最短存帧间隔', interval, '画面变化时两帧之间的最小间隔。间隔越短，过程越细致，占用空间越大。'),
      this.row('画质', quality, '对应 JPEG 质量 80 / 90 / 95。'),
      this.row('存储长边上限', edge, '超出时等比缩小后保存，同时决定可导出的最大尺寸。'),
    ];
  }

  private async moveStore(): Promise<void> {
    const { open } = await import('@tauri-apps/plugin-dialog');
    const dir = await open({ directory: true, title: '选择帧仓库位置' }).catch(() => null);
    if (!dir || typeof dir !== 'string') return;
    const hasData = this.usage > 0;
    const move = hasData
      ? await confirmDialog({
          title: '迁移帧仓库',
          message: `将已有作品（${bytes(this.usage)}）迁移至 ${dir}。同一磁盘内即时完成；跨磁盘需复制数据，期间录制服务暂停。`,
          ok: '迁移',
        })
      : false;
    if (hasData && !move) return;
    toast('正在迁移帧仓库…', undefined, 60_000);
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
    const st = !p ? '检查中' : !p.available ? '安装包未包含插件' : p.installed === 'current' ? `已安装 · v${p.installedVersion}` : p.installed === 'outdated' ? `可更新 · 当前 v${p.installedVersion}` : '未安装';
    const install = button(p?.installed === 'outdated' ? '更新插件' : p?.installed === 'current' ? '重新安装' : '安装插件', p?.installed === 'current' ? 'secondary' : 'primary', I.download);
    install.disabled = !p?.available;
    install.addEventListener('click', () => {
      install.disabled = true;
      void installPlugin();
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
      this.row('插件', actions, `${st}。要求 Photoshop 2023（24.2）及以上版本。安装需要管理员权限，重启 Photoshop 后生效。插件随 Photoshop 启动录制服务。`),
    ];
    if (p) rows.push(this.row('本机 Photoshop', this.value(p.photoshop.length ? p.photoshop.join('、') : '未检测到')));
    const err = pluginError();
    if (err) {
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
          `${err}\n手动安装：以管理员身份打开 PowerShell，进入插件文件夹后运行 powershell -NoProfile -ExecutionPolicy Bypass -File .\\install-sideload.ps1 -Recorder ..\\lapsit-recorder.exe`,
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
        '关闭后 Photoshop 与 Krita 改用窗口录制。',
      ),
      this.row('读图长边上限', maxEdge, '数值越大画面越清晰，单次读取占用 Photoshop 的时间越长。'),
    ];
  }

  private kritaRows(): HTMLElement[] {
    const k = this.krita;
    const st = !k
      ? '检查中'
      : !k.available
        ? '安装包未包含插件'
        : k.installed === 'outdated'
          ? `可更新 · 当前 v${k.installedVersion}`
          : k.installed === 'current'
            ? k.enabled
              ? `已安装 · v${k.installedVersion}`
              : `已安装 · v${k.installedVersion} · 未在 Krita 中启用`
            : '未安装';
    const ready = k?.installed === 'current' && k.enabled;
    const install = button(k?.installed === 'outdated' ? '更新插件' : ready ? '重新安装' : k?.installed === 'current' ? '启用插件' : '安装插件', ready ? 'secondary' : 'primary', I.download);
    install.disabled = !k?.available;
    install.addEventListener('click', () => {
      install.disabled = true;
      void installKritaPlugin();
    });
    const rows = [
      this.row(
        '插件',
        el('div', { class: 'inline' }, [install]),
        `${st}。要求 Krita 5.0 及以上版本。安装前需关闭 Krita，无需管理员权限，重启 Krita 后生效。插件随 Krita 启动录制服务。`,
      ),
    ];
    if (k) rows.push(this.row('本机 Krita', this.value(k.krita ? (k.running ? '已检测到 · 正在运行' : '已检测到') : '未检测到')));
    const err = kritaPluginError();
    if (err) rows.push(this.row('安装失败', null, err));
    const pace = select<KritaPace>(
      [
        { value: 'smooth', label: '流畅优先' },
        { value: 'balanced', label: '均衡' },
        { value: 'frames', label: '帧数优先' },
      ],
      this.cfg.plugin.krita_pace ?? 'balanced',
      (x) => {
        this.cfg.plugin.krita_pace = x;
        this.commit();
        this.renderSection('krita');
      },
      'Krita 取帧节奏',
    );
    const paceHint: Record<KritaPace, string> = {
      smooth: '停笔 0.4 秒后读取画布，快速连续绘制时帧数较少。',
      balanced: '抬笔后读取画布，连续绘制时按取帧间隔出帧；落笔期间不读取。',
      frames: '落笔期间也按取帧间隔读取画布，帧数最全；每次读取会使 Krita 短暂停顿。',
    };
    rows.push(this.row('取帧节奏', pace, paceHint[this.cfg.plugin.krita_pace ?? 'balanced']));
    // 开关和读图长边上限与 Photoshop 插件共用
    rows.push(this.row('读图设置', null, '“使用插件读取画布”和“读图长边上限”与 Photoshop 插件共用。'));
    return rows;
  }

  private ffmpegRows(): HTMLElement[] {
    const f = this.ff;
    const src = f?.source === 'custom' ? '自定义路径' : f?.source === 'downloaded' ? 'Lapsit 已下载' : f?.source === 'system' ? '系统 PATH' : '';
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
      const reset = el('button', { type: 'button', class: 'link' }, ['恢复默认']);
      reset.addEventListener('click', async () => {
        await api.ffmpegSetPath('');
        this.ff = await api.ffmpegInfo();
        this.renderSection('ffmpeg');
      });
      actions.append(reset);
    }
    const hw = (f?.encoders ?? []).filter((e) => e !== 'libx264' && e !== 'gif');
    return [
      this.exportDirRow(),
      this.row('ffmpeg', actions, f?.path ? `${status}\n${f.path}` : `${status}。下载来源为 gyan.dev essentials 版本（GPL，含 libx264 与硬件编码器），下载后校验 SHA-256。`),
      f?.path ? this.row('可用编码器', null, `${hw.length ? `硬件：${hw.join('、')}；` : ''}软件：libx264。导出时优先使用硬件编码，失败时自动切换至软件编码。`) : el('span'),
    ];
  }

  private exportDirRow(): HTMLElement {
    const d = this.exportDir;
    const actions = el('div', { class: 'inline' });
    const open = el('button', { type: 'button', class: 'link' }, ['打开']);
    open.addEventListener('click', () => void api.openLocation('export').catch((e) => toast(errText(e))));
    const change = button('更改位置', 'secondary', I.folder);
    change.addEventListener('click', async () => {
      const { open: pick } = await import('@tauri-apps/plugin-dialog');
      const dir = await pick({ directory: true, title: '选择默认导出位置', defaultPath: d?.path }).catch(() => null);
      if (!dir || typeof dir !== 'string') return;
      await this.setExportDir(dir);
    });
    actions.append(open, change);
    if (d?.custom) {
      const reset = el('button', { type: 'button', class: 'link' }, ['恢复默认']);
      reset.addEventListener('click', () => void this.setExportDir(null));
      actions.append(reset);
    }
    return this.row('默认导出位置', actions, d ? `${d.path}${d.custom ? '' : '（默认）'}` : '检查中');
  }

  private async setExportDir(dir: string | null): Promise<void> {
    this.prefs.exportDir = dir;
    try {
      await api.setPrefs(this.prefs);
      this.exportDir = await api.exportDir();
    } catch (e) {
      toast(errText(e));
    }
    this.renderSection('ffmpeg');
  }

  private generalRows(): HTMLElement[] {
    // 和 Peekit 同一个拨动开关：浅色 ｜ 跟随系统 ｜ 深色
    const ts = new ThemeSwitch((p) => setThemePref(p));
    ts.set(themePref());
    this.unsubTheme?.();
    this.unsubTheme = onThemePrefChange((p) => ts.set(p));
    const theme = ts.root;
    const tray = toggle(this.prefs.closeToTray, async (on) => {
      this.prefs.closeToTray = on;
      await api.setPrefs(this.prefs).catch((e) => toast(errText(e)));
    }, '关闭窗口时最小化到托盘');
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
      this.row('关闭窗口时最小化到托盘', tray, '默认关闭即退出。录制服务独立运行，不受影响。'),
      this.row('文件', links, this.v!.dataDir),
      this.row('关于', null, `GPL-3.0-or-later · github.com/igous36/Lapsit。安装 Artikit 后显示于 Artikit 主页。`),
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
      this.row('自动检查更新', auto, '启动时检查新版本，不自动下载。安装包经签名校验。'),
      this.row(`版本 ${__APP_VERSION__}`, action, line.status || '安装更新时录制服务暂时退出，完成后自动重启。'),
    ];
  }
}
