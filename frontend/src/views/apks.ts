import { formatBytes, formatCount } from '../core/format';
import {
  APK_CATEGORY_LABELS,
  APK_PARTITIONS,
  countBy,
  filterApks,
  parseDebloatList,
  pruneSelection,
  selectionState,
  serializeDebloatList,
  toggleAllVisible,
  type ApkCategoryFilter,
} from '../core/state';
import type { ApkEntry } from '../core/types';
import { badge, button, cardHead, checkbox, emptyState, segmented, switchRow, tableShell, textInput, withBusy } from '../ui/controls';
import { confirmDialog } from '../ui/dialog';
import { downloadText, h, setChildren, setText } from '../ui/dom';
import { icon } from '../ui/icons';
import type { View, ViewContext } from './context';

export function createApksView(ctx: ViewContext): View {
  const { app } = ctx;
  const store = app.store;

  let apks: ApkEntry[] = [];
  let backupCount = 0;
  let loadedKey: string | null = null;
  let inFlightKey: string | null = null;
  let loadSeq = 0;
  let loading = false;
  let loadError: string | null = null;
  let partition = 'all';
  let category: ApkCategoryFilter = 'all';
  let query = '';
  let selected = new Set<string>();
  let visibleNow = false;

  /* Toolbar */
  const pills = h('div', { class: 'cv-pills', attrs: { role: 'group', 'aria-label': '按分区筛选' } });
  const categorySeg = segmented<ApkCategoryFilter>({
    label: '应用类别',
    value: category,
    options: [
      { value: 'all', label: '全部' },
      { value: 'priv-app', label: 'priv-app' },
      { value: 'app', label: 'app' },
      { value: 'overlay', label: 'overlay' },
    ],
    onChange: (v) => {
      category = v;
      renderTable();
    },
  });
  const search = textInput({
    type: 'search',
    placeholder: '搜索应用名称或包名',
    ariaLabel: '搜索应用',
    onInput: (v) => {
      query = v;
      renderTable();
    },
  });

  const fileInput = h('input', { attrs: { type: 'file', accept: '.json,.txt,application/json,text/plain', hidden: true } });
  fileInput.addEventListener('change', () => void importList());
  const importBtn = button({ icon: 'import', label: '导入清单', size: 'sm', onClick: () => fileInput.click() });

  const exportPop = h('div', { class: 'cv-popover ck-export-pop', attrs: { id: 'ck-apk-export-pop', popover: 'auto', 'aria-label': '导出精简清单' } });
  const exportBtn = h(
    'button',
    { class: 'cv-btn cv-btn-secondary cv-btn-sm', attrs: { type: 'button', popovertarget: 'ck-apk-export-pop' } },
    icon('export', { size: 15 }),
    h('span', { class: 'cv-btn-label', text: '导出清单' }),
    icon('chevronDown', { size: 13 }),
  );
  const exportItem = (format: 'json' | 'txt', title: string, sub: string): HTMLElement =>
    h(
      'button',
      {
        class: 'cv-menu-item',
        attrs: { type: 'button' },
        on: {
          click: () => {
            exportPop.hidePopover();
            exportList(format);
          },
        },
      },
      icon('file', { size: 15 }),
      h('span', { class: 'cv-menu-item-main' }, h('span', { class: 'cv-menu-item-title', text: title }), h('span', { class: 'cv-menu-item-sub', text: sub })),
    );
  exportPop.append(
    h('div', { class: 'cv-pop-label', text: '导出所选应用的包名' }),
    h('div', { class: 'cv-menu' }, exportItem('json', 'JSON 清单', 'cervine-kitchen.debloat/1'), exportItem('txt', '纯文本清单', '每行一个包名')),
  );
  document.body.append(exportPop);

  const backupBadge = h('span', { class: 'cv-pill-count tabular-nums', text: '0' });
  const restoreBtn = h(
    'button',
    { class: 'cv-btn cv-btn-secondary cv-btn-sm', attrs: { type: 'button' }, on: { click: () => void withBusy(restoreBtn, restoreAll) } },
    icon('restore', { size: 15 }),
    h('span', { class: 'cv-btn-label', text: '恢复备份' }),
    backupBadge,
  );
  const removeBtn = button({ icon: 'trash', label: '移除所选', size: 'sm', variant: 'danger', onClick: () => void removeSelected() });
  const reloadBtn = button({ icon: 'refresh', size: 'sm', title: '重新扫描应用', onClick: () => void withBusy(reloadBtn, () => load(true)) });

  const selectedLabel = h('span', { class: 'ck-actionbar-count tabular-nums' });
  const toolbar = h(
    'div',
    { class: 'ck-apk-toolbar' },
    h('div', { class: 'ck-apk-filters' }, categorySeg.root, h('div', { class: 'cv-search ck-search' }, icon('search', { size: 14 }), search)),
    h('div', { class: 'ck-apk-actions' }, importBtn, fileInput, exportBtn, restoreBtn, removeBtn),
  );

  const headCheck = checkbox({ label: '全选可见应用', onChange: () => toggleAll() });
  const table = tableShell({
    caption: '预装应用列表',
    className: 'ck-apk-table',
    columns: [
      { label: headCheck, className: 'col-check' },
      { label: '图标', className: 'col-icon' },
      { label: '应用名称' },
      { label: '包名' },
      { label: '版本' },
      { label: 'SDK' },
      { label: '分区' },
      { label: '大小', className: 'col-num' },
    ],
  });
  const tableHost = h('div', { class: 'ck-table-host' });
  const card = h(
    'section',
    { class: 'cv-card ck-apk-card', attrs: { 'aria-label': '应用管理' } },
    cardHead({ icon: 'apks', title: '预装应用', sub: '扫描已解包分区中的 APK，支持带备份的批量精简', trailing: [selectedLabel, reloadBtn] }),
    pills,
    toolbar,
    tableHost,
  );
  const root = h('div', { class: 'ck-apks' }, card);

  /* Data */
  async function load(force = false): Promise<void> {
    const targetProject = store.get().activeProject;
    const key = targetProject ? `${targetProject}#${store.get().workspaceRevision}` : null;
    if (!targetProject || store.get().backend !== 'online') {
      loadSeq += 1;
      apks = [];
      backupCount = 0;
      selected = new Set();
      loadedKey = null;
      inFlightKey = null;
      loading = false;
      loadError = null;
      render();
      return;
    }
    if (!force && (key === loadedKey || (loading && key === inFlightKey))) return;
    const seq = ++loadSeq;
    inFlightKey = key;
    loading = true;
    loadError = null;
    render();
    try {
      const res = await app.api.apks(targetProject);
      if (seq !== loadSeq || store.get().activeProject !== targetProject) return;
      apks = res.apks ?? [];
      backupCount = res.backupCount ?? 0;
      loadedKey = key;
      selected = pruneSelection(selected, apks.map((a) => a.relPath));
    } catch (err) {
      if (seq !== loadSeq || store.get().activeProject !== targetProject) return;
      loadError = err instanceof Error ? err.message : String(err);
      apks = [];
      backupCount = 0;
    } finally {
      if (seq === loadSeq) {
        loading = false;
        inFlightKey = null;
        render();
      }
    }
  }

  function visible(): ApkEntry[] {
    return filterApks(apks, { partition, category, query });
  }

  function toggleAll(): void {
    selected = toggleAllVisible(visible().map((a) => a.relPath), selected);
    renderTable();
  }

  function toggleOne(key: string, on: boolean): void {
    if (on) selected.add(key);
    else selected.delete(key);
    syncSelection();
  }

  function syncSelection(): void {
    const vis = visible();
    const state = selectionState(vis.map((a) => a.relPath), selected);
    headCheck.checked = state === 'all';
    headCheck.indeterminate = state === 'some';
    headCheck.disabled = vis.length === 0;
    for (const tr of table.tbody.querySelectorAll<HTMLTableRowElement>('tr[data-key]')) {
      const on = selected.has(tr.dataset.key ?? '');
      tr.classList.toggle('is-selected', on);
      const cb = tr.querySelector<HTMLInputElement>('input.cv-check');
      if (cb) cb.checked = on;
    }
    const totalBytes = apks.filter((a) => selected.has(a.relPath)).reduce((s, a) => s + a.sizeBytes, 0);
    setText(selectedLabel, selected.size ? `已选 ${selected.size} 个，${formatBytes(totalBytes)}` : `共 ${formatCount(apks.length)} 个应用`);
    removeBtn.disabled = selected.size === 0;
    exportBtn.disabled = selected.size === 0;
    setText(backupBadge, String(backupCount));
    restoreBtn.disabled = backupCount === 0;
  }

  function renderPills(): void {
    const counts = countBy(apks, (a) => a.partition);
    const make = (id: string, label: string, n: number): HTMLElement =>
      h(
        'button',
        {
          class: ['cv-pill', n === 0 && id !== 'all' && 'is-dim'],
          attrs: { type: 'button', 'aria-pressed': String(partition === id) },
          on: {
            click: () => {
              partition = id;
              renderPills();
              renderTable();
            },
          },
        },
        h('span', { text: label }),
        h('span', { class: 'cv-pill-count', text: String(n) }),
      );
    setChildren(pills, make('all', '全部分区', apks.length), APK_PARTITIONS.map((p) => make(p, p, counts[p] ?? 0)));
  }

  function appIcon(a: ApkEntry): HTMLElement {
    if (a.iconDataUrl && /^data:image\/(png|webp|jpeg|gif|svg\+xml);base64,/i.test(a.iconDataUrl)) {
      return h('img', { class: 'ck-apk-icon', attrs: { src: a.iconDataUrl, alt: '', width: 28, height: 28, loading: 'lazy', decoding: 'async' } });
    }
    return h('span', { class: 'ck-apk-icon is-placeholder' }, icon('app', { size: 16 }));
  }

  function row(a: ApkEntry): HTMLTableRowElement {
    const cb = checkbox({ label: `选择 ${a.label || a.packageName}`, checked: selected.has(a.relPath), onChange: (v) => toggleOne(a.relPath, v) });
    const tr = h(
      'tr',
      { data: { key: a.relPath }, class: selected.has(a.relPath) ? 'is-selected' : undefined },
      h('td', { class: 'col-check' }, cb),
      h('td', { class: 'col-icon' }, appIcon(a)),
      h(
        'th',
        { attrs: { scope: 'row' } },
        h(
          'div',
          { class: 'cv-cell-main' },
          h('span', { class: 'cv-cell-title', text: a.label || a.packageName }),
          h('span', { class: 'cv-cell-sub' }, `${APK_CATEGORY_LABELS[a.category] ?? a.category}，`, h('span', { class: 'cv-mono', text: a.relPath, attrs: { title: a.relPath } })),
        ),
      ),
      h('td', { class: 'cv-mono ck-pkg', text: a.packageName, attrs: { title: a.packageName } }),
      h('td', null, h('div', { class: 'cv-cell-main' }, h('span', { text: a.versionName || '--' }), h('span', { class: 'cv-cell-sub tabular-nums', text: String(a.versionCode) }))),
      h('td', { class: 'tabular-nums cv-muted', text: `${a.minSdk} / ${a.targetSdk}` }),
      h('td', null, badge(a.partition, 'neutral', { mono: true })),
      h('td', { class: 'col-num tabular-nums', text: formatBytes(a.sizeBytes) }),
    );
    tr.addEventListener('click', (ev) => {
      if (ev.target instanceof Element && ev.target.closest('button, input, a')) return;
      toggleOne(a.relPath, !selected.has(a.relPath));
    });
    return tr;
  }

  function renderTable(): void {
    const project = store.get().activeProject;
    const disabled = !project || loading || !!loadError;
    search.disabled = disabled;
    categorySeg.setDisabled(disabled);
    importBtn.disabled = disabled || apks.length === 0;
    if (!project) {
      setChildren(
        tableHost,
        emptyState({
          icon: 'apks',
          title: store.get().backend === 'offline' ? '后端未连接' : '请先选择项目',
          description: '应用管理会扫描当前项目中已解包的 system、product、vendor 等分区。',
        }),
      );
      syncSelection();
      return;
    }
    if (loading) {
      setChildren(tableHost, emptyState({ icon: 'refresh', title: '正在扫描应用', description: '解析 APK 清单与图标，大型分区可能需要数秒。' }));
      syncSelection();
      return;
    }
    if (loadError) {
      setChildren(
        tableHost,
        emptyState({
          icon: 'alert',
          title: '扫描应用失败',
          description: loadError,
          action: button({ label: '重试', icon: 'refresh', onClick: () => void load(true) }),
        }),
      );
      syncSelection();
      return;
    }
    if (apks.length === 0) {
      setChildren(
        tableHost,
        emptyState({
          icon: 'apks',
          title: '未发现应用',
          description: '请先在“项目与分区”中解包 system、product、system_ext 等分区。',
          action: button({ label: '前往项目与分区', icon: 'projects', onClick: () => ctx.switchTab('projects') }),
        }),
      );
      syncSelection();
      return;
    }
    const vis = visible();
    table.tbody.replaceChildren(
      ...(vis.length
        ? vis.map(row)
        : [h('tr', { class: 'cv-table-empty' }, h('td', { attrs: { colspan: 8 } }, emptyState({ icon: 'search', title: '没有匹配的应用' })))]),
    );
    if (!table.wrapper.isConnected) setChildren(tableHost, table.wrapper);
    syncSelection();
  }

  function render(): void {
    renderPills();
    renderTable();
  }

  /* Actions */
  async function removeSelected(): Promise<void> {
    const project = app.requireProject();
    const targets = apks.filter((a) => selected.has(a.relPath));
    if (!project || targets.length === 0) return;
    const seqAtStart = loadSeq;
    const backup = switchRow({ label: '移除前备份', description: '备份到项目目录，可随时通过“恢复备份”还原', checked: true });
    const ok = await confirmDialog({
      title: `移除 ${targets.length} 个应用`,
      message: '将从已解包分区中删除以下应用目录，重新打包后生效。',
      details: targets.map((a) => `${a.packageName}（${a.partition}）`),
      extra: backup.root,
      confirmText: '移除',
    });
    if (!ok) return;
    if (store.get().activeProject !== project || loadSeq !== seqAtStart) return;
    try {
      const res = await app.api.removeApks(project, { relPaths: targets.map((a) => a.relPath), backup: backup.get() });
      if (store.get().activeProject !== project) return;
      backupCount = res.backupCount;
      selected.clear();
      app.toast(`已移除 ${res.removed} 个应用`, 'success');
      app.log('warn', `已移除 ${res.removed} 个应用${backup.get() ? '（已备份）' : '（未备份）'}`);
      await load(true);
    } catch (err) {
      app.reportError('移除应用失败', err);
    }
  }

  async function restoreAll(): Promise<void> {
    const project = app.requireProject();
    if (!project || backupCount === 0) return;
    const seqAtStart = loadSeq;
    const ok = await confirmDialog({
      title: '恢复已备份的应用',
      message: `将把 ${backupCount} 个已备份应用恢复到原始分区位置。`,
      confirmText: '全部恢复',
      tone: 'primary',
    });
    if (!ok) return;
    if (store.get().activeProject !== project || loadSeq !== seqAtStart) return;
    try {
      const res = await app.api.restoreApks(project, {});
      if (store.get().activeProject !== project) return;
      backupCount = res.backupCount;
      app.toast(`已恢复 ${res.restored} 个应用`, 'success');
      app.log('info', `已恢复 ${res.restored} 个应用`);
      await load(true);
    } catch (err) {
      app.reportError('恢复应用失败', err);
    }
  }

  function exportList(format: 'json' | 'txt'): void {
    const pkgs = [...new Set(apks.filter((a) => selected.has(a.relPath)).map((a) => a.packageName))];
    if (pkgs.length === 0) {
      app.toast('请先选择需要导出的应用', 'warning');
      return;
    }
    const project = store.get().activeProject;
    const content = serializeDebloatList(pkgs, format, { project });
    const name = `${project ?? 'cervine'}-debloat.${format}`;
    downloadText(name, content, format === 'json' ? 'application/json' : 'text/plain');
    app.toast(`已导出 ${pkgs.length} 个包名到 ${name}`, 'success');
  }

  async function importList(): Promise<void> {
    const file = fileInput.files?.[0];
    fileInput.value = '';
    if (!file) return;
    let text = '';
    try {
      text = await file.text();
    } catch (err) {
      app.reportError('读取清单失败', err);
      return;
    }
    const pkgs = parseDebloatList(text);
    if (pkgs.length === 0) {
      app.toast('清单中没有可识别的包名', 'warning');
      return;
    }
    const wanted = new Set(pkgs);
    const matched = apks.filter((a) => wanted.has(a.packageName));
    for (const a of matched) selected.add(a.relPath);
    const matchedPkgs = new Set(matched.map((a) => a.packageName));
    partition = 'all';
    category = 'all';
    categorySeg.set('all');
    render();
    app.toast(`已按清单选中 ${matched.length} 个应用，${pkgs.length - matchedPkgs.size} 个包名未匹配`, matched.length ? 'success' : 'warning');
  }

  /* Bindings: load lazily when the tab is visible */
  const refreshIfVisible = (): void => {
    if (visibleNow) void load();
    else render();
  };
  store.select((s) => s.activeProject, () => {
    loadSeq += 1;
    apks = [];
    backupCount = 0;
    selected = new Set();
    loadedKey = null;
    inFlightKey = null;
    loading = false;
    loadError = null;
    refreshIfVisible();
  });
  store.select((s) => s.workspaceRevision, refreshIfVisible);
  store.select((s) => s.backend, refreshIfVisible);
  store.select(
    (s) => s.tab,
    (tab) => {
      visibleNow = tab === 'apks';
      if (visibleNow) void load();
    },
    true,
  );
  render();

  return {
    root,
    onShow: () => void load(),
  };
}
