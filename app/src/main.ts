import '@fontsource/inter/400.css';
import '@fontsource/inter/500.css';
import '@fontsource/inter/600.css';
import '@fontsource/jetbrains-mono/400.css';
import './styles.css';

import { api, inTauri, listen, useMock } from './api';
import { el, I, iconButton, svgIcon } from './dom';
import { appName, duration } from './format';
import { current as currentSnap, initRecorder, liveActiveMs, subscribe } from './recorder';
import { applyTheme } from './theme';
import { offerPluginInstall } from './plugin';
import { initUpdates, startUpdate, updater } from './update';
import { showsUpdateRow, updateRowLabel } from './update-labels';
import { percentOf } from './updater';
import { LibraryView } from './views/library';
import { RecordView } from './views/record';
import { SettingsView } from './views/settings';

export interface View {
  readonly root: HTMLElement;
  show(): void;
  hide(): void;
}

type Tab = 'record' | 'library' | 'settings';

async function main(): Promise<void> {
  if (!inTauri && import.meta.env.DEV) {
    // 浏览器里调界面：装上假数据（发布版不打包 mock.ts）
    const mock = await import('./mock');
    useMock(mock.mock);
  }
  window.addEventListener('error', (e) => void api.logError(String(e.message)).catch(() => {}));
  window.addEventListener('unhandledrejection', (e) => void api.logError(String(e.reason)).catch(() => {}));
  applyTheme();
  await initRecorder();

  const app = document.getElementById('app')!;
  const content = el('main', { class: 'content' });

  const views: Record<Tab, View> = {
    record: new RecordView((id) => go('library', id)),
    library: new LibraryView(),
    settings: new SettingsView(),
  };
  for (const v of Object.values(views)) {
    v.root.hidden = true;
    content.append(v.root);
  }

  const tabs: { id: Tab; label: string; icon: string[] }[] = [
    { id: 'record', label: '录制', icon: I.record },
    { id: 'library', label: '作品', icon: I.grid },
    { id: 'settings', label: '设置', icon: I.sliders },
  ];
  const tabBar = el('nav', { class: 'tabs', role: 'tablist', 'aria-label': '页面' });
  const tabBtns = new Map<Tab, HTMLButtonElement>();
  for (const t of tabs) {
    const b = el('button', { type: 'button', role: 'tab', class: 'tab', 'data-tab': t.id }, [svgIcon(t.icon, 16), el('span', {}, [t.label])]);
    b.addEventListener('click', () => go(t.id));
    tabBtns.set(t.id, b);
    tabBar.append(b);
  }

  // 左上角：字标 + 录制状态胶囊（点了回到录制页）
  const pillDot = el('span', { class: 'pill-dot' });
  const pillText = el('span', { class: 'pill-text' });
  const pillTime = el('span', { class: 'pill-time mono' });
  const pill = el('button', { type: 'button', class: 'status-pill', 'aria-label': '录制状态' }, [pillDot, pillText, pillTime]);
  pill.addEventListener('click', () => go('record'));

  const left = el('div', { class: 'topbar__left' }, [el('span', { class: 'wordmark' }, ['Lapsit']), pill]);
  // 右上角：有新版本时出现“更新到 x.y.z”（和 Peekit 菜单顶上那一行一样：点了下载安装，下载时底部有进度线）
  const updateLabel = el('span', { class: 'update-btn__label' });
  const updateBtn = el('button', { type: 'button', class: 'update-btn', hidden: true }, [el('span', { class: 'update-btn__dot', 'aria-hidden': 'true' }), updateLabel]);
  updateBtn.addEventListener('click', () => void startUpdate());
  const right = el('div', { class: 'topbar__right' }, [updateBtn, windowControls()]);
  const topbar = el('header', { class: 'topbar', 'data-tauri-drag-region': true }, [left, tabBar, right]);
  app.append(topbar, content);

  updater.subscribe((s) => {
    const has = showsUpdateRow(s);
    updateBtn.hidden = !has;
    tabBtns.get('settings')?.classList.toggle('has-update', has);
    if (!has) return;
    updateLabel.textContent = updateRowLabel(s);
    const busy = s.kind === 'downloading' || s.kind === 'installing';
    updateBtn.disabled = busy;
    updateBtn.classList.toggle('is-busy', busy);
    updateBtn.classList.toggle('is-failed', s.kind === 'failed');
    const p = s.kind === 'downloading' ? percentOf(s.got, s.total) : s.kind === 'installing' ? 100 : null;
    updateBtn.style.setProperty('--update-p', String((p ?? 0) / 100));
  });
  initUpdates();
  // 装了 Photoshop 却没装插件（首次安装后第一次打开、或插件随更新有了新版本）：提示安装
  window.setTimeout(() => void offerPluginInstall(), 1200);

  let current: Tab | null = null;
  function go(tab: Tab, artworkId?: string): void {
    if (current !== tab) {
      if (current) {
        views[current].hide();
        views[current].root.hidden = true;
      }
      current = tab;
      for (const [id, b] of tabBtns) {
        b.setAttribute('aria-selected', String(id === tab));
        b.classList.toggle('on', id === tab);
      }
      views[tab].root.hidden = false;
      views[tab].show();
    }
    if (artworkId && tab === 'library') (views.library as LibraryView).open(artworkId);
  }

  const updatePill = () => {
    const { running, status } = currentSnap();
    const k = status?.state.kind;
    pill.dataset.state = !running ? 'off' : (k ?? 'idle');
    pillText.textContent = !running
      ? '录制服务未运行'
      : k === 'recording'
        ? status?.artwork?.name ?? '录制中'
        : k === 'paused'
          ? `已暂停 · ${status?.artwork?.name ?? ''}`
          : `待机${status?.app ? ` · ${appName(status.app)}` : ''}`;
    pillTime.textContent = k === 'recording' || k === 'paused' ? duration(liveActiveMs()) : '';
  };
  subscribe(() => updatePill());
  window.setInterval(updatePill, 1000);

  go('record');
  // Artikit 小组件带 --open-artwork 打开时，直接跳到那张作品
  const link = await api.takeLink().catch(() => null);
  if (link) go('library', link.artwork);
  await listen<{ artwork: string }>('open-artwork', (l) => go('library', l.artwork));

  document.addEventListener('keydown', (e) => {
    if (!(e.ctrlKey || e.metaKey)) return;
    if (e.key === '1') go('record');
    if (e.key === '2') go('library');
    if (e.key === ',') go('settings');
  });
}

function windowControls(): HTMLElement {
  const min = iconButton(I.minimize, '最小化', 'win-btn');
  const max = iconButton(I.maximize, '最大化', 'win-btn');
  const close = iconButton(I.close, '关闭', 'win-btn win-btn--close');
  const root = el('div', { class: 'window-controls' }, [min, max, close]);
  if (!inTauri) {
    root.classList.add('window-controls--preview');
    return root;
  }
  void import('@tauri-apps/api/window').then(({ getCurrentWindow }) => {
    const w = getCurrentWindow();
    min.addEventListener('click', () => void w.minimize());
    max.addEventListener('click', () => void w.toggleMaximize());
    close.addEventListener('click', () => void w.close());
    const sync = async () => {
      const m = await w.isMaximized();
      max.replaceChildren(svgIcon(m ? I.restore : I.maximize, 18));
      max.setAttribute('aria-label', m ? '还原' : '最大化');
      max.title = m ? '还原' : '最大化';
    };
    void sync();
    void w.onResized(() => void sync());
  });
  return root;
}

void main();
