import { formatBytes, formatDateTime } from '../core/format';
import {
  filterPartitions,
  PARTITION_KIND_LABELS,
  PARTITION_STAGE_LABELS,
  partitionEntryKey,
  partitionPrimaryAction,
  pruneSelection,
  selectionState,
  toggleAllVisible,
  validateProjectName,
} from '../core/state';
import type { PartitionDetails, PartitionEntry, ProjectSummary, UnpackSourceKind } from '../core/types';
import {
  badge,
  button,
  cardHead,
  checkbox,
  emptyState,
  field,
  selectControl,
  setInputValue,
  switchRow,
  tableShell,
  textInput,
  withBusy,
  type BadgeTone,
} from '../ui/controls';
import { confirmDialog, formDialog, formError } from '../ui/dialog';
import { copyText, h, setChildren, setText } from '../ui/dom';
import { icon } from '../ui/icons';
import type { View, ViewContext } from './context';
import { openPackDialog } from './packDialog';

const FORMAT_TONE: Record<string, BadgeTone> = {
  erofs: 'accent',
  ext4: 'accent',
  f2fs: 'accent',
  sparse: 'info',
  super: 'info',
  payload: 'info',
  dat: 'warning',
  br: 'warning',
  zstd: 'warning',
  unknown: 'neutral',
};

const UNPACK_SOURCES: readonly { value: UnpackSourceKind; label: string }[] = [
  { value: 'auto', label: '自动识别' },
  { value: 'payload', label: 'payload.bin' },
  { value: 'super', label: 'super.img' },
  { value: 'update_app', label: 'UPDATE.APP' },
];

const STAGE_TONE: Record<string, BadgeTone> = {
  source: 'warning',
  images: 'neutral',
  unpacked: 'accent',
  output: 'info',
  work: 'neutral',
};

export function createProjectsView(ctx: ViewContext): View {
  const { app } = ctx;
  const store = app.store;
  let query = '';
  let selected = new Set<string>();
  let unpackSource: UnpackSourceKind = 'auto';

  /* ------------------------------------------------------------- Rail */
  const projectCount = badge('0', 'neutral');
  projectCount.classList.add('tabular-nums');
  const projectList = h('div', { class: 'ck-project-list', attrs: { role: 'list', 'aria-label': '项目列表' } });
  const createBtn = button({ icon: 'plus', label: '新建', size: 'sm', variant: 'primary', onClick: () => void createProject() });
  const importBtn = button({ icon: 'import', label: '导入 ROM / 镜像', block: true, onClick: () => void app.pickAndImport() });
  const rail = h(
    'aside',
    { class: 'cv-card-quiet ck-rail', attrs: { 'aria-label': '项目' } },
    h('div', { class: 'ck-rail-head' }, h('h2', { class: 'cv-card-title', text: '项目' }), projectCount, h('span', { class: 'ck-spacer' }), createBtn),
    projectList,
    h(
      'div',
      { class: 'ck-rail-foot' },
      importBtn,
      h('p', { class: 'ck-rail-hint' }, icon('upload', { size: 13 }), h('span', { text: '也可将固件包直接拖放到窗口任意位置' })),
    ),
  );

  /* ------------------------------------------------------------- Main */
  const search = textInput({
    type: 'search',
    placeholder: '搜索分区、文件或格式',
    ariaLabel: '搜索分区',
    onInput: (v) => {
      query = v;
      renderTable();
    },
  });
  const refreshBtn = button({ icon: 'refresh', size: 'sm', title: '刷新分区列表', onClick: () => void withBusy(refreshBtn, () => app.refreshWorkspace()) });
  const mainHead = cardHead({
    icon: 'database',
    title: '分区与镜像',
    sub: '选择分区后可批量解包、打包或修补元数据',
    trailing: [h('div', { class: 'cv-search ck-search' }, icon('search', { size: 14 }), search), refreshBtn],
  });
  const subLine = mainHead.querySelector('.cv-card-sub');

  const headCheck = checkbox({ label: '全选可见分区', onChange: () => toggleAll() });
  const table = tableShell({
    caption: '分区与镜像列表',
    className: 'ck-parts-table',
    columns: [
      { label: headCheck, className: 'col-check' },
      { label: '名称' },
      { label: '格式' },
      { label: '类型' },
      { label: '大小', className: 'col-num' },
      { label: '元数据' },
      { label: '位置' },
      { label: '操作', className: 'col-actions' },
    ],
  });

  const selectedLabel = h('span', { class: 'ck-actionbar-count tabular-nums' });
  const sourceSelect = selectControl<UnpackSourceKind>({
    ariaLabel: '解包来源',
    options: UNPACK_SOURCES,
    value: unpackSource,
    onChange: (v) => (unpackSource = v),
    className: 'ck-source-select',
  });
  const unpackDeleteCheck = checkbox({
    label: '解包后删除源镜像或容器',
    checked: false,
    onChange: () => undefined,
  });
  const unpackDeleteWrap = h(
    'label',
    { class: 'ck-inline-check', attrs: { title: '解包成功后自动删除源容器（如 payload.bin / super.img）以节省空间' } },
    unpackDeleteCheck,
    h('span', { text: '解包后删源' }),
  );
  const unpackBtn = button({ icon: 'unpack', label: '解包所选', variant: 'primary', size: 'sm', onClick: () => void unpackSelected() });
  const packBtn = button({ icon: 'pack', label: '打包所选', size: 'sm', onClick: () => void packSelected() });
  const patchBtn = button({ icon: 'wand', label: '修补元数据', size: 'sm', onClick: () => void patchSelected() });
  const deleteBtn = button({ icon: 'trash', label: '删除', size: 'sm', variant: 'danger', onClick: () => void deleteSelected() });
  const actionbar = h(
    'div',
    { class: 'ck-actionbar' },
    selectedLabel,
    h('span', { class: 'ck-spacer' }),
    h('div', { class: 'ck-actionbar-group' }, sourceSelect.el, unpackDeleteWrap, unpackBtn),
    packBtn,
    patchBtn,
    deleteBtn,
  );

  const tableHost = h('div', { class: 'ck-table-host' });
  const main = h('section', { class: 'cv-card ck-parts-card', attrs: { 'aria-label': '分区与镜像' } }, mainHead, tableHost, actionbar);

  const root = h('div', { class: 'ck-projects' }, rail, main);

  /* ------------------------------------------------------- Projects */
  async function createProject(): Promise<void> {
    if (store.get().backend !== 'online') {
      app.toast('后端未连接，无法创建项目', 'warning');
      return;
    }
    const input = textInput({ placeholder: '例如 songyuan-os4-20261219', ariaLabel: '项目名称' });
    input.setAttribute('autofocus', '');
    const error = formError();
    const name = await formDialog<string>({
      title: '新建项目',
      description: '每个项目拥有独立的工作目录与输出目录',
      icon: 'plus',
      body: [field('项目名称', input, { hint: '支持中英文、数字、短横线与下划线' }), error.el],
      submitText: '创建',
      collect: () => {
        const msg = validateProjectName(input.value, store.get().projects.map((p) => p.name));
        if (msg) {
          error.show(msg);
          input.setAttribute('aria-invalid', 'true');
          input.focus();
          return null;
        }
        return input.value.trim();
      },
    });
    if (!name) return;
    try {
      const res = await app.api.createProject(name);
      app.log('info', `已创建项目“${res.project.name}”`);
      app.toast(`已创建项目“${res.project.name}”`, 'success');
      await app.refreshProjects();
      await app.selectProject(res.project.name);
    } catch (err) {
      app.reportError('创建项目失败', err);
    }
  }

  async function renameProject(p: ProjectSummary): Promise<void> {
    const input = textInput({ value: p.name, ariaLabel: '新的项目名称' });
    input.setAttribute('autofocus', '');
    const error = formError();
    const others = store.get().projects.map((x) => x.name).filter((n) => n !== p.name);
    const newName = await formDialog<string>({
      title: '重命名项目',
      description: `当前名称：${p.name}`,
      icon: 'edit',
      body: [field('新名称', input), error.el],
      submitText: '重命名',
      collect: () => {
        const msg = validateProjectName(input.value, others);
        if (msg) {
          error.show(msg);
          input.focus();
          return null;
        }
        return input.value.trim();
      },
    });
    if (!newName || newName === p.name) return;
    try {
      await app.api.renameProject(p.name, newName);
      app.toast(`已重命名为“${newName}”`, 'success');
      app.log('info', `项目“${p.name}”已重命名为“${newName}”`);
      await app.refreshProjects();
      await app.refreshWorkspace();
    } catch (err) {
      app.reportError('重命名项目失败', err);
    }
  }

  async function deleteProject(p: ProjectSummary): Promise<void> {
    const ok = await confirmDialog({
      title: `删除项目“${p.name}”`,
      message: '将永久删除该项目的工作目录与全部输出产物，此操作无法撤销。',
      details: [p.path, p.outputPath].filter(Boolean),
      confirmText: '永久删除',
    });
    if (!ok) return;
    try {
      await app.api.deleteProject(p.name);
      app.toast(`已删除项目“${p.name}”`, 'success');
      app.log('warn', `已删除项目“${p.name}”`);
      await app.refreshProjects();
      await app.refreshWorkspace();
    } catch (err) {
      app.reportError('删除项目失败', err);
    }
  }

  function renderRail(): void {
    const { projects, activeProject, backend } = store.get();
    setText(projectCount, String(projects.length));
    createBtn.disabled = backend !== 'online';
    if (projects.length === 0) {
      setChildren(
        projectList,
        emptyState({
          icon: 'projects',
          title: backend === 'offline' ? '后端未连接' : '还没有项目',
          description: backend === 'offline' ? '连接恢复后将自动加载项目列表' : '新建一个项目来存放 ROM 解包与打包产物',
        }),
      );
      return;
    }
    setChildren(
      projectList,
      projects.map((p) => {
        const active = p.name === activeProject;
        return h(
          'div',
          { class: ['ck-project-item', active && 'is-active'], attrs: { role: 'listitem' } },
          h(
            'button',
            {
              class: 'ck-project-main',
              attrs: { type: 'button', 'aria-current': active ? 'true' : undefined, title: p.path },
              on: { click: () => void app.selectProject(p.name) },
            },
            h('span', { class: 'ck-project-name', text: p.name }),
            h(
              'span',
              { class: 'ck-project-meta tabular-nums' },
              h('span', { text: `${p.partitionCount} 分区` }),
              h('span', { text: `${p.unpackedCount} 已解包` }),
              h('span', { text: formatBytes(p.totalBytes) }),
            ),
            h('span', { class: 'ck-project-time tabular-nums', text: formatDateTime(p.modifiedAt) }),
          ),
          h(
            'div',
            { class: 'ck-project-actions' },
            button({
              icon: 'copy',
              size: 'sm',
              variant: 'ghost',
              title: `复制 ${p.name} 路径`,
              onClick: () => void copyText(p.path).then((ok) => app.toast(ok ? '项目路径已复制' : '复制失败', ok ? 'success' : 'warning')),
            }),
            button({ icon: 'edit', size: 'sm', variant: 'ghost', title: `重命名 ${p.name}`, onClick: () => void renameProject(p) }),
            button({ icon: 'trash', size: 'sm', variant: 'ghost', title: `删除 ${p.name}`, onClick: () => void deleteProject(p) }),
          ),
        );
      }),
    );
  }

  /* ------------------------------------------------------ Partitions */
  function visible(): PartitionEntry[] {
    return filterPartitions(store.get().partitions, query);
  }

  function selectedEntries(): PartitionEntry[] {
    return store.get().partitions.filter((p) => selected.has(partitionEntryKey(p)));
  }

  function toggleAll(): void {
    selected = toggleAllVisible(visible().map(partitionEntryKey), selected);
    renderTable();
  }

  function toggleOne(key: string, on: boolean): void {
    if (on) selected.add(key);
    else selected.delete(key);
    syncSelectionUi();
  }

  function syncSelectionUi(): void {
    const vis = visible();
    const state = selectionState(vis.map(partitionEntryKey), selected);
    headCheck.checked = state === 'all';
    headCheck.indeterminate = state === 'some';
    headCheck.disabled = vis.length === 0;
    for (const tr of table.tbody.querySelectorAll<HTMLTableRowElement>('tr[data-key]')) {
      const on = selected.has(tr.dataset.key ?? '');
      tr.classList.toggle('is-selected', on);
      const cb = tr.querySelector<HTMLInputElement>('input.cv-check');
      if (cb) cb.checked = on;
    }
    const sel = selectedEntries();
    const canUnpack = sel.filter((p) => partitionPrimaryAction(p) === 'unpack').length;
    const canPack = sel.filter((p) => partitionPrimaryAction(p) === 'pack').length;
    setText(selectedLabel, sel.length ? `已选 ${sel.length} 项（可解包 ${canUnpack}，可打包 ${canPack}）` : '未选择分区');
    unpackBtn.disabled = canUnpack === 0;
    packBtn.disabled = canPack === 0;
    patchBtn.disabled = canPack === 0;
    deleteBtn.disabled = sel.length === 0;
  }

  function metaBadges(p: PartitionEntry): HTMLElement {
    const make = (on: boolean, text: string): HTMLElement => {
      const b = badge(text, on ? 'success' : 'neutral', { mono: true, title: on ? `${text} 已就绪` : `缺少 ${text}` });
      if (!on) b.classList.add('cv-badge-off');
      return b;
    };
    return h('div', { class: 'cv-badges' }, make(p.hasFsConfig, 'fs_config'), make(p.hasFileContexts, 'file_contexts'));
  }

  function row(p: PartitionEntry): HTMLTableRowElement {
    const key = partitionEntryKey(p);
    const label = p.fileName || p.name;
    const action = partitionPrimaryAction(p);
    const cb = checkbox({ label: `选择 ${label}${p.inOutput ? '（输出）' : ''}`, checked: selected.has(key), onChange: (v) => toggleOne(key, v) });
    const tr = h(
      'tr',
      { data: { key, name: p.name }, class: selected.has(key) ? 'is-selected' : undefined },
      h('td', { class: 'col-check' }, cb),
      h(
        'th',
        { attrs: { scope: 'row' } },
        h('div', { class: 'cv-cell-main' }, h('span', { class: 'cv-cell-title', text: p.name }), h('span', { class: 'cv-cell-sub cv-mono', text: p.fileName, attrs: { title: p.path } })),
      ),
      h('td', null, badge(p.format, FORMAT_TONE[p.format] ?? 'neutral', { mono: true })),
      h('td', { class: 'cv-muted', text: PARTITION_KIND_LABELS[p.kind] ?? p.kind }),
      h('td', { class: 'col-num tabular-nums', text: formatBytes(p.sizeBytes) }),
      h('td', null, p.kind === 'directory' ? metaBadges(p) : h('span', { class: 'cv-muted', text: '--' })),
      h(
        'td',
        null,
        badge(
          (p.stage && PARTITION_STAGE_LABELS[p.stage]) || (p.inOutput ? '输出' : '工作区'),
          (p.stage && STAGE_TONE[p.stage]) || (p.inOutput ? 'info' : 'neutral'),
        ),
      ),
      h(
        'td',
        { class: 'col-actions' },
        h(
          'div',
          { class: 'cv-row-actions' },
          button({ icon: 'info', size: 'sm', variant: 'ghost', title: `查看 ${label} 详情`, onClick: () => void inspect(p) }),
          action === 'unpack'
            ? button({ icon: 'unpack', size: 'sm', variant: 'ghost', title: `解包 ${label}`, onClick: () => void unpack([key]) })
            : null,
          action === 'pack'
            ? button({ icon: 'pack', size: 'sm', variant: 'ghost', title: `打包 ${p.name}`, onClick: () => void openPackDialog(ctx, [p.name]) })
            : null,
          button({ icon: 'trash', size: 'sm', variant: 'ghost', title: `删除 ${label}`, onClick: () => void deletePartitions([p]) }),
        ),
      ),
    );
    tr.addEventListener('click', (ev) => {
      if (ev.target instanceof Element && ev.target.closest('button, input, a')) return;
      toggleOne(key, !selected.has(key));
    });
    return tr;
  }

  function renderTable(): void {
    const { activeProject, partitions, workspaceLoading, backend } = store.get();
    if (subLine) {
      setText(subLine, activeProject ? `项目“${activeProject}”，共 ${partitions.length} 个条目` : '选择分区后可批量解包、打包或修补元数据');
    }
    search.disabled = !activeProject;
    if (!activeProject) {
      setChildren(
        tableHost,
        emptyState({
          icon: 'projects',
          title: backend === 'offline' ? '后端未连接' : '请选择或新建项目',
          description: '项目创建后，导入的固件与分区镜像会显示在这里。',
          action: backend === 'online' ? button({ icon: 'plus', label: '新建项目', variant: 'primary', onClick: () => void createProject() }) : null,
        }),
      );
      actionbar.hidden = true;
      return;
    }
    actionbar.hidden = false;
    if (partitions.length === 0) {
      setChildren(
        tableHost,
        emptyState({
          icon: 'import',
          title: workspaceLoading ? '正在读取分区' : '项目中还没有分区',
          description: '导入 ROM 卡刷包、payload.bin、super.img 或单个分区镜像。',
          action: workspaceLoading ? null : button({ icon: 'import', label: '导入 ROM / 镜像', variant: 'primary', onClick: () => void app.pickAndImport() }),
        }),
      );
      syncSelectionUi();
      return;
    }
    const vis = visible();
    table.tbody.replaceChildren(
      ...(vis.length
        ? vis.map(row)
        : [h('tr', { class: 'cv-table-empty' }, h('td', { attrs: { colspan: 8 } }, emptyState({ icon: 'search', title: '没有匹配的分区' })))]),
    );
    if (!table.wrapper.isConnected) setChildren(tableHost, table.wrapper);
    syncSelectionUi();
  }

  /* ----------------------------------------------------------- Actions */
  async function unpack(names: string[]): Promise<void> {
    const project = app.requireProject();
    if (!project || names.length === 0) return;
    await app.submitJob(names.length === 1 ? `解包 ${names[0]}` : `解包 ${names.length} 个镜像`, () =>
      app.api.unpack(project, {
        partitions: names,
        sourceKind: unpackSource,
        deleteSource: unpackDeleteCheck.checked || undefined,
      }),
    );
  }

  async function unpackSelected(): Promise<void> {
    await unpack(selectedEntries().filter((p) => partitionPrimaryAction(p) === 'unpack').map(partitionEntryKey));
  }

  async function packSelected(): Promise<void> {
    await openPackDialog(ctx, selectedEntries().filter((p) => partitionPrimaryAction(p) === 'pack').map((p) => p.name));
  }

  async function patchSelected(): Promise<void> {
    const project = app.requireProject();
    const names = selectedEntries().filter((p) => p.kind === 'directory').map((p) => p.name);
    if (!project || names.length === 0) return;
    const fs = switchRow({ label: '修补 fs_config', description: '补全新增文件的属主、权限与能力', checked: true });
    const fc = switchRow({
      label: '修补 file_contexts',
      description: '补全新增文件的 SELinux 上下文',
      checked: store.get().settings?.selinuxPatch ?? true,
    });
    const error = formError();
    const res = await formDialog<{ fs: boolean; fc: boolean }>({
      title: '修补分区元数据',
      description: `共 ${names.length} 个已解包目录`,
      icon: 'wand',
      body: [h('div', { class: 'cv-chip-list' }, names.map((n) => badge(n, 'accent', { mono: true }))), fs.root, fc.root, error.el],
      submitText: '开始修补',
      collect: () => {
        if (!fs.get() && !fc.get()) {
          error.show('请至少选择一项需要修补的元数据');
          return null;
        }
        return { fs: fs.get(), fc: fc.get() };
      },
    });
    if (!res) return;
    await app.submitJob(`修补 ${names.length} 个分区元数据`, () =>
      app.api.patchMetadata(project, { partitions: names, patchFsConfig: res.fs, patchFileContexts: res.fc }),
    );
  }

  async function deletePartitions(entries: PartitionEntry[]): Promise<void> {
    const project = app.requireProject();
    if (!project || entries.length === 0) return;
    const singleLabel = entries[0]?.fileName || entries[0]?.name;
    const ok = await confirmDialog({
      title: entries.length === 1 ? `删除“${singleLabel}”` : `删除 ${entries.length} 个分区条目`,
      message: '将从项目中永久删除以下镜像或已解包目录，此操作无法撤销。',
      details: entries.map((p) => partitionEntryKey(p)),
      confirmText: '永久删除',
    });
    if (!ok) return;
    let removed = 0;
    for (const p of entries) {
      const fileName = p.fileName || p.name;
      try {
        await app.api.deletePartition(project, fileName, { exact: true, inOutput: p.inOutput, stage: p.stage });
        removed += 1;
        selected.delete(partitionEntryKey(p));
      } catch (err) {
        app.reportError(`删除 ${fileName} 失败`, err);
      }
    }
    if (removed > 0) {
      app.toast(`已删除 ${removed} 个分区条目`, 'success');
      app.log('warn', `已从项目“${project}”删除 ${removed} 个分区条目`);
    }
    await app.refreshWorkspace();
  }

  async function deleteSelected(): Promise<void> {
    await deletePartitions(selectedEntries());
  }

  async function inspect(p: PartitionEntry): Promise<void> {
    const project = app.requireProject();
    if (!project) return;
    const fileName = p.fileName || p.name;
    let details: PartitionDetails;
    try {
      details = await app.api.partitionDetails(project, fileName, { exact: true, inOutput: p.inOutput, stage: p.stage });
    } catch (err) {
      app.reportError(`读取 ${fileName} 详情失败`, err);
      return;
    }
    const copyPathBtn = button({
      icon: 'copy',
      label: '复制路径',
      size: 'sm',
      variant: 'ghost',
      onClick: () => void copyText(p.path).then((ok) => app.toast(ok ? '路径已复制' : '复制失败', ok ? 'success' : 'warning')),
    });
    const summary = h(
      'div',
      { class: 'cv-kv-grid' },
      h('div', { class: 'cv-kv' }, h('span', { class: 'cv-kv-k', text: '格式' }), h('span', { class: 'cv-kv-v cv-mono', text: details.format })),
      h('div', { class: 'cv-kv' }, h('span', { class: 'cv-kv-k', text: '大小' }), h('span', { class: 'cv-kv-v tabular-nums', text: `${formatBytes(details.sizeBytes)}（${details.sizeBytes} B）` })),
      h(
        'div',
        { class: 'cv-kv is-wide' },
        h('span', { class: 'cv-kv-k', text: '路径' }),
        h('div', { class: 'ck-path-row' }, h('span', { class: 'cv-kv-v cv-mono', text: p.path }), copyPathBtn),
      ),
    );
    const sections = (details.sections ?? []).map((sec) =>
      h(
        'section',
        { class: 'cv-dialog-section' },
        h('h2', { class: 'cv-dialog-section-title', text: sec.title }),
        h(
          'dl',
          { class: 'ck-detail-list' },
          sec.rows.map((r) => [h('dt', { text: r.key }), h('dd', { class: 'cv-mono', text: r.value })]),
        ),
      ),
    );
    await formDialog<boolean>({
      title: `${details.name} 详情`,
      description: p.fileName,
      icon: 'info',
      size: 'lg',
      lightDismiss: true,
      body: [summary, ...sections],
    });
  }

  /* ---------------------------------------------------------- Bindings */
  store.select((s) => s.projects, renderRail);
  store.select((s) => s.activeProject, () => {
    renderRail();
    selected = new Set();
    query = '';
    setInputValue(search, '');
    renderTable();
  });
  store.select((s) => s.backend, () => {
    renderRail();
    renderTable();
  });
  store.select((s) => s.partitions, (parts) => {
    selected = pruneSelection(selected, parts.map(partitionEntryKey));
    renderTable();
  });
  store.select((s) => s.workspaceLoading, renderTable);
  renderRail();
  renderTable();

  return { root };
}
