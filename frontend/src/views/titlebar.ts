import type { TabId } from '../core/app';
import { formatBytes, formatPercent } from '../core/format';
import { pickActiveJob } from '../core/state';
import { button } from '../ui/controls';
import { h, isInteractiveTarget, setChildren, setText } from '../ui/dom';
import { brandLogo, icon } from '../ui/icons';
import { createAppearancePopover } from './appearance';
import { TABS, type ViewContext } from './context';

export interface TitlebarHandle {
  root: HTMLElement;
  setActive(id: TabId): void;
}

export type HostPlatform = 'macos' | 'windows' | 'linux';

/** Maps the backend-reported OS name onto the three supported title bar layouts. */
export function normalizePlatform(raw: string | null | undefined): HostPlatform | null {
  const v = (raw ?? '').trim().toLowerCase();
  if (!v) return null;
  if (v === 'macos' || v === 'darwin' || v === 'mac' || v === 'osx') return 'macos';
  if (v.startsWith('win')) return 'windows';
  return 'linux';
}

export function createTitlebar(ctx: ViewContext): TitlebarHandle {
  const { app } = ctx;
  const store = app.store;

  /* Brand */
  const version = h('span', { class: 'ck-brand-version tabular-nums', attrs: { hidden: true } });
  const brand = h('div', { class: 'ck-brand' }, brandLogo(22, 'Cervine Kitchen'), h('span', { class: 'ck-brand-title', text: 'Cervine Kitchen' }), version);

  /* Tabs */
  const tabButtons = new Map<TabId, HTMLButtonElement>();
  const track = h('div', { class: 'ck-tabs-track', attrs: { role: 'tablist', 'aria-label': '主导航' } });
  for (const tab of TABS) {
    const btn = h(
      'button',
      {
        class: 'ck-tab',
        attrs: { type: 'button', role: 'tab', id: `tab-${tab.id}`, 'aria-controls': `panel-${tab.id}`, 'aria-selected': 'false', title: tab.label },
        on: { click: () => ctx.switchTab(tab.id) },
      },
      icon(tab.icon, { size: 15 }),
      h('span', { class: 'ck-tab-label', text: tab.label }),
    );
    tabButtons.set(tab.id, btn);
    track.append(btn);
  }
  track.addEventListener('keydown', (ev) => {
    const ids = TABS.map((t) => t.id);
    const current = ids.indexOf(store.get().tab);
    let next = current;
    if (ev.key === 'ArrowRight') next = (current + 1) % ids.length;
    else if (ev.key === 'ArrowLeft') next = (current - 1 + ids.length) % ids.length;
    else if (ev.key === 'Home') next = 0;
    else if (ev.key === 'End') next = ids.length - 1;
    else return;
    ev.preventDefault();
    const id = ids[next];
    if (id) {
      ctx.switchTab(id);
      tabButtons.get(id)?.focus();
    }
  });
  const nav = h('nav', { class: 'ck-tabs', attrs: { 'aria-label': '工作台分区' } }, track);

  /* Project selector capsule + popover */
  const projectPop = h('div', { class: 'cv-popover ck-project-pop', attrs: { id: 'ck-project-pop', popover: 'auto' } });
  const capsuleDot = h('span', { class: 'ck-status-dot', attrs: { 'aria-hidden': 'true' } });
  const capsuleLabel = h('span', { class: 'ck-capsule-label', text: '未选择项目' });
  const capsule = h(
    'button',
    { class: 'ck-capsule', attrs: { type: 'button', popovertarget: 'ck-project-pop', title: '切换当前项目' } },
    capsuleDot,
    capsuleLabel,
    icon('chevronDown', { size: 13 }),
  );

  function renderProjectPop(): void {
    const { projects, activeProject, backend } = store.get();
    const list = h('div', { class: 'cv-menu', attrs: { role: 'group', 'aria-label': '项目列表' } });
    if (projects.length === 0) {
      list.append(h('p', { class: 'cv-menu-item-sub', text: backend === 'offline' ? '后端未连接' : '暂无项目' }));
    }
    for (const p of projects) {
      const active = p.name === activeProject;
      list.append(
        h(
          'button',
          {
            class: 'cv-menu-item',
            attrs: { type: 'button', 'aria-current': active ? 'true' : undefined },
            on: {
              click: () => {
                projectPop.hidePopover();
                void app.selectProject(p.name);
              },
            },
          },
          icon(active ? 'check' : 'folder', { size: 15 }),
          h(
            'span',
            { class: 'cv-menu-item-main' },
            h('span', { class: 'cv-menu-item-title', text: p.name }),
            h('span', { class: 'cv-menu-item-sub tabular-nums', text: `${p.partitionCount} 个分区，${formatBytes(p.totalBytes)}` }),
          ),
        ),
      );
    }
    const manage = button({
      label: '管理项目',
      icon: 'projects',
      size: 'sm',
      block: true,
      onClick: () => {
        projectPop.hidePopover();
        ctx.switchTab('projects');
      },
    });
    setChildren(projectPop, h('div', { class: 'cv-pop-label', text: '切换项目' }), list, h('hr', { class: 'cv-divider' }), manage);
  }

  /* Job activity indicator */
  const jobLabel = h('span', { class: 'tabular-nums' });
  const jobIndicator = h(
    'button',
    {
      class: 'ck-job-indicator',
      attrs: { type: 'button', hidden: true, title: '查看运行日志' },
      on: { click: () => store.set({ drawerOpen: true }) },
    },
    h('span', { class: 'cv-spinner', attrs: { 'aria-hidden': 'true' } }),
    jobLabel,
  );

  /* Appearance + refresh */
  const appearancePop = createAppearancePopover(ctx.theme);
  const appearanceBtn = h(
    'button',
    { class: 'cv-btn cv-btn-secondary cv-btn-sm', attrs: { type: 'button', popovertarget: appearancePop.id, title: '外观' } },
    icon('palette', { size: 15 }),
    h('span', { class: 'cv-btn-label', text: '外观' }),
  );
  const refreshBtn = button({
    icon: 'refresh',
    size: 'sm',
    title: '刷新工作区',
    onClick: () => {
      refreshBtn.classList.add('is-spinning');
      void app.refreshAll().finally(() => refreshBtn.classList.remove('is-spinning'));
    },
  });

  /* Native window controls (frameless only) */
  const winBtn = (action: 'minimize' | 'maximize' | 'close', label: string, name: 'winMinimize' | 'winMaximize' | 'winClose') =>
    h(
      'button',
      {
        class: ['ck-win-btn', action === 'close' && 'is-close'],
        attrs: { type: 'button', title: label, 'aria-label': label },
        on: { click: () => void app.windowAction(action) },
      },
      icon(name, { size: 14 }),
    );
  const winControls = h(
    'div',
    { class: 'ck-win-controls', attrs: { hidden: true } },
    h('span', { class: 'ck-win-sep', attrs: { 'aria-hidden': 'true' } }),
    winBtn('minimize', '最小化', 'winMinimize'),
    winBtn('maximize', '最大化', 'winMaximize'),
    winBtn('close', '关闭', 'winClose'),
  );

  const right = h('div', { class: 'ck-titlebar-right' }, jobIndicator, capsule, appearanceBtn, refreshBtn, winControls);
  const root = h('header', { class: 'ck-titlebar' }, brand, nav, right);

  /* Popovers live directly under <body> (top layer) so they never inherit the titlebar backdrop-filter. */
  document.body.append(projectPop, appearancePop);

  /* Drag region: empty titlebar area moves the frameless window */
  root.addEventListener('mousedown', (ev) => {
    if (ev.button !== 0 || !store.get().health?.frameless || isInteractiveTarget(ev.target)) return;
    if (ev.detail > 1) return;
    void app.windowAction('drag');
  });
  root.addEventListener('dblclick', (ev) => {
    if (!store.get().health?.frameless || isInteractiveTarget(ev.target)) return;
    void app.windowAction('maximize');
  });

  /* Reactive bindings */
  store.select(
    (s) => s.health,
    (health) => {
      const frameless = !!health?.frameless;
      const platform = normalizePlatform(health?.platform);
      if (platform) document.documentElement.dataset.platform = platform;
      /* macOS draws native traffic lights on the left; Windows-style caption buttons are never shown there. */
      winControls.hidden = !frameless || platform === 'macos';
      root.classList.toggle('is-frameless', frameless);
      version.hidden = !health;
      if (health) setText(version, `v${health.version}`);
    },
    true,
  );

  const syncCapsule = (): void => {
    const { activeProject, backend, socket } = store.get();
    setText(capsuleLabel, backend === 'offline' ? '后端未连接' : (activeProject ?? '未选择项目'));
    const tone = backend === 'offline' ? 'danger' : socket === 'open' ? (activeProject ? 'success' : 'warning') : 'warning';
    capsuleDot.dataset.tone = tone;
    capsule.title = backend === 'offline' ? '后端未连接' : socket === 'open' ? '实时通道已连接，点击切换项目' : '实时通道重连中，点击切换项目';
    renderProjectPop();
  };
  store.select((s) => s.activeProject, syncCapsule);
  store.select((s) => s.projects, syncCapsule);
  store.select((s) => s.backend, syncCapsule);
  store.select((s) => s.socket, syncCapsule);
  syncCapsule();

  store.select(
    (s) => s.jobs,
    (jobs) => {
      const running = jobs.filter((j) => j.status === 'running');
      jobIndicator.hidden = running.length === 0;
      const active = pickActiveJob(jobs);
      const pct = active && active.percent !== null ? ` ${formatPercent(active.percent)}` : '';
      setText(jobLabel, running.length > 1 ? `${running.length} 个任务${pct}` : `处理中${pct}`);
    },
    true,
  );

  return {
    root,
    setActive(id) {
      for (const [tabId, btn] of tabButtons) {
        const active = tabId === id;
        btn.setAttribute('aria-selected', String(active));
        btn.tabIndex = active ? 0 : -1;
      }
    },
  };
}
