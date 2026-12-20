import './styles/tokens.css';
import './styles/base.css';
import './styles/components.css';
import './styles/views.css';

import { Api } from './core/api';
import { AppController, TAB_IDS, type TabId } from './core/app';
import { safeStorage } from './core/state';
import { ThemeController } from './core/theme';
import { button } from './ui/controls';
import { h } from './ui/dom';
import { icon } from './ui/icons';
import { Toaster } from './ui/toast';
import { createApksView } from './views/apks';
import { TABS, type View, type ViewContext } from './views/context';
import { installDropOverlay } from './views/dropOverlay';
import { createOverviewView } from './views/overview';
import { createPackagingView } from './views/packaging';
import { createProjectsView } from './views/projects';
import { createSettingsView } from './views/settings';
import { createTerminalDrawer } from './views/terminal';
import { createTitlebar } from './views/titlebar';
import { createToolsView } from './views/tools';

function tabFromHash(): TabId | null {
  const raw = location.hash.replace(/^#\/?/, '');
  return (TAB_IDS as readonly string[]).includes(raw) ? (raw as TabId) : null;
}

function bootstrap(): void {
  const theme = new ThemeController(document, safeStorage());
  theme.init();

  const toaster = new Toaster();
  const app = new AppController(new Api(''), (message, tone) => toaster.show(message, tone));

  const ctx: ViewContext = {
    app,
    theme,
    switchTab: (id) => app.store.set({ tab: id }),
  };

  /* Ambient backdrop */
  const drift = h(
    'div',
    { class: 'bg-drift', attrs: { 'aria-hidden': 'true' } },
    h('div', { class: 'bg-orb orb-1' }),
    h('div', { class: 'bg-orb orb-2' }),
    h('div', { class: 'bg-orb orb-3' }),
  );

  const titlebar = createTitlebar(ctx);

  /* Offline banner */
  const offline = h(
    'div',
    { class: 'ck-offline', attrs: { role: 'alert', hidden: true } },
    icon('alert', { size: 18 }),
    h(
      'div',
      { class: 'ck-offline-text' },
      h('strong', { text: '后端服务未连接' }),
      h('span', { text: '正在自动重连 127.0.0.1:17880，期间仅本地工具（字节换算、格式探测）可用。' }),
    ),
    button({ icon: 'refresh', label: '立即重试', size: 'sm', onClick: () => void app.refreshAll() }),
  );
  app.store.select((s) => s.backend, (b) => (offline.hidden = b !== 'offline'), true);

  /* Panels */
  const factories: Record<TabId, (c: ViewContext) => View> = {
    overview: createOverviewView,
    projects: createProjectsView,
    packaging: createPackagingView,
    apks: createApksView,
    tools: createToolsView,
    settings: createSettingsView,
  };
  const views = new Map<TabId, View>();
  const panels = new Map<TabId, HTMLElement>();
  const container = h('div', { class: 'ck-container' }, offline);
  for (const tab of TABS) {
    const view = factories[tab.id](ctx);
    views.set(tab.id, view);
    const panel = h(
      'section',
      {
        class: ['ck-panel', `ck-panel-${tab.id}`],
        attrs: { id: `panel-${tab.id}`, role: 'tabpanel', 'aria-labelledby': `tab-${tab.id}`, hidden: true },
      },
      h(
        'header',
        { class: 'ck-panel-head' },
        h('div', null, h('h1', { class: 'ck-panel-title', text: tab.title }), h('p', { class: 'ck-panel-sub', text: tab.sub })),
      ),
      view.root,
    );
    panels.set(tab.id, panel);
    container.append(panel);
  }
  const main = h('main', { class: 'ck-main', attrs: { id: 'ck-main' } }, container);

  const drawer = createTerminalDrawer(ctx);
  const shell = h('div', { class: 'ck-shell' }, titlebar.root, main, drawer);
  const dropOverlay = installDropOverlay(ctx);

  const mount = document.getElementById('app') ?? document.body;
  mount.replaceChildren(drift, shell, dropOverlay, toaster.root);

  /* Router: honour the initial hash before the first sync writes it back */
  const initial = tabFromHash();
  if (initial) ctx.switchTab(initial);
  app.store.select(
    (s) => s.tab,
    (tab) => {
      for (const [id, panel] of panels) panel.hidden = id !== tab;
      titlebar.setActive(tab);
      if (tabFromHash() !== tab) history.replaceState(null, '', `#${tab}`);
      main.scrollTop = 0;
      views.get(tab)?.onShow?.();
      const def = TABS.find((t) => t.id === tab);
      document.title = def ? `${def.label} - Cervine Kitchen` : 'Cervine Kitchen';
    },
    true,
  );
  window.addEventListener('hashchange', () => {
    const next = tabFromHash();
    if (next) ctx.switchTab(next);
  });

  /* Keyboard shortcuts: Ctrl+1..6 switch tabs, F5 refreshes the workspace in the desktop shell */
  window.addEventListener('keydown', (ev) => {
    if ((ev.ctrlKey || ev.metaKey) && !ev.shiftKey && !ev.altKey && /^[1-6]$/.test(ev.key)) {
      const id = TAB_IDS[Number(ev.key) - 1];
      if (id) {
        ev.preventDefault();
        ctx.switchTab(id);
      }
    } else if (ev.key === 'F5' && app.store.get().health?.frameless) {
      ev.preventDefault();
      void app.refreshAll();
    }
  });

  void app.start();
}

bootstrap();
