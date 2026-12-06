import '@fontsource/inter/400.css';
import '@fontsource/inter/500.css';
import '@fontsource/inter/600.css';
import '@fontsource/jetbrains-mono/400.css';
import './styles.css';

import { api, errText, inTauri, listen, useMock, type ArtworkSummary } from './api';
import { el } from './dom';
import { toast } from './overlay';
import { offerKritaPluginInstall, offerPluginInstall } from './plugin';
import { initRecorder } from './recorder';
import { Strip, notifyLibraryChanged } from './strip';
import { initTheme, onThemeChange } from './theme';
import { initUpdates } from './update';
import { DetailView } from './views/detail';
import { pickCrop } from './views/crop';
import { SettingsView } from './views/settings';
import { saveConfig } from './config';
import { LAPSIT, markSvg } from './wordmark';
import { closeSelf, openArtwork, takeSettingsSection, windowKind, winbar } from './windows';

export interface View {
  readonly root: HTMLElement;
  show(): void;
  hide(): void;
}

async function main(): Promise<void> {
  if (!inTauri && import.meta.env.DEV) {
    // 浏览器里调界面：装上假数据（发布版不打包 mock.ts）
    const mock = await import('./mock');
    useMock(mock.mock);
  }
  window.addEventListener('error', (e) => void api.logError(String(e.message)).catch(() => {}));
  window.addEventListener('unhandledrejection', (e) => void api.logError(String(e.reason)).catch(() => {}));
  initTheme();
  // 新开的窗口、下次启动先用对应的底色，避免先闪一下浅灰
  if (inTauri) onThemeChange((t) => void api.setDarkHint(t === 'dark').catch(() => {}));
  await initRecorder();

  const app = document.getElementById('app')!;
  const kind = windowKind();
  document.documentElement.dataset.window = kind.kind;

  if (kind.kind === 'main') {
    const prefs = await api.prefs().catch(() => null);
    const strip = new Strip(prefs?.alwaysOnTop ?? false);
    app.append(strip.root);
    strip.writeWordmark();
    initUpdates();
    // 装了 Photoshop 却没装插件（首次安装后第一次打开、或插件随更新有了新版本）：提示安装
    // Krita 同理（两个提示依次弹，不叠在一起）
    window.setTimeout(() => void offerPluginInstall().then(() => offerKritaPluginInstall()), 1200);
    // Artikit 小组件带 --open-artwork 打开时，直接开那张作品的窗口
    const link = await api.takeLink().catch(() => null);
    if (link) openArtwork(link.artwork);
    return;
  }

  if (kind.kind === 'settings') {
    const view = new SettingsView();
    app.append(el('div', { class: 'win win--settings' }, [winbar(el('span', { class: 'wordmark' }, [markSvg(LAPSIT, 22, 'wordmark__mark')]), { maximize: true }), el('main', { class: 'win__body' }, [view.root])]));
    view.show();
    const sec = takeSettingsSection();
    if (sec) view.scrollTo(sec);
    await listen<string>('settings-section', (s) => view.scrollTo(s));
    return;
  }

  if (kind.kind === 'artwork') {
    let all: ArtworkSummary[] = [];
    const refreshAll = async () => {
      all = await api.library().catch(() => all);
    };
    await refreshAll();
    const detail = new DetailView(
      () => closeSelf(),
      () => {
        notifyLibraryChanged();
        void refreshAll();
      },
      () => all,
      true,
    );
    app.append(el('div', { class: 'win win--artwork' }, [winbar('作品详情', { maximize: true }), el('main', { class: 'win__body' }, [detail.root])]));
    await detail.load(kind.id);
    await listen('library-changed', () => void refreshAll());
    return;
  }

  // 画布区域框选：框选完存设置、关窗口
  const shell = el('div', { class: 'win win--crop' }, [winbar('画布区域'), el('main', { class: 'win__body' })]);
  app.append(shell);
  try {
    const v = await api.config();
    const b = v.config.bindings.find((x) => x.process.toLowerCase() === kind.process.toLowerCase());
    if (!b) throw new Error(`${kind.process} 未绑定`);
    const r = await pickCrop(b);
    if (r !== undefined) {
      b.crop = r;
      await saveConfig(v.config);
    }
  } catch (e) {
    toast(errText(e));
    await new Promise((ok) => setTimeout(ok, 2500));
  }
  closeSelf();
}

void main();
