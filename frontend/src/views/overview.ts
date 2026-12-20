import { formatBytes, formatCount, formatDateTime, orDash } from '../core/format';
import { partitionEntryKey, partitionPrimaryAction, summarizeFormats } from '../core/state';
import type { DeviceProfile } from '../core/types';
import { badge, button, cardHead, emptyState, kvCell } from '../ui/controls';
import { copyText, h, setChildren } from '../ui/dom';
import { icon, type IconName } from '../ui/icons';
import type { View, ViewContext } from './context';
import { openPackDialog } from './packDialog';

const FORMAT_LABELS: Record<string, string> = {
  directory: '已解包目录',
  erofs: 'EROFS',
  ext4: 'EXT4',
  f2fs: 'F2FS',
  sparse: 'Sparse',
  super: 'Super',
  payload: 'Payload',
  boot: 'Boot',
  vendor_boot: 'Vendor Boot',
  dtbo: 'DTBO',
  vbmeta: 'vbmeta',
  dat: 'DAT',
  br: 'Brotli',
  zstd: 'Zstd',
  logo: 'Logo',
  gpt: 'GPT',
  unknown: '未知',
  other: '其他',
};

function deviceCells(d: DeviceProfile): HTMLElement[] {
  const value = (v: string | null): { text: string; muted: boolean } => ({ text: orDash(v), muted: !v || !v.trim() });
  const model = d.marketName && d.model ? `${d.marketName}（${d.model}）` : (d.marketName ?? d.model);
  const android = d.androidVersion ? `Android ${d.androidVersion}${d.sdkVersion ? `（SDK ${d.sdkVersion}）` : ''}` : null;
  const rows: [string, string | null, { wide?: boolean; mono?: boolean }?][] = [
    ['品牌', d.brand ?? d.manufacturer],
    ['型号', model],
    ['设备代号', d.device, { mono: true }],
    ['Android 版本', android],
    ['系统版本', d.osVersion],
    ['安全补丁', d.securityPatch, { mono: true }],
    ['构建日期', d.buildDate],
    ['ABI', d.abi, { mono: true }],
    ['增量版本', d.incremental, { mono: true }],
    ['构建指纹', d.fingerprint, { wide: true, mono: true }],
  ];
  return rows.map(([k, v, opts]) => {
    const val = value(v);
    return kvCell(k, val.text, { ...opts, muted: val.muted });
  });
}

function metric(label: string, value: string, iconName: IconName, title?: string): HTMLElement {
  return h(
    'div',
    { class: 'cv-metric', attrs: { title: title ?? `${label}：${value}` } },
    h('span', { class: 'cv-metric-label' }, icon(iconName, { size: 13 }), label),
    h('span', { class: 'cv-metric-value', text: value }),
  );
}

export function createOverviewView(ctx: ViewContext): View {
  const { app } = ctx;
  const store = app.store;

  const hero = h('section', { class: 'cv-card cv-card-pad ck-hero', attrs: { 'aria-label': '当前工作区' } });
  const device = h('section', { class: 'cv-card-quiet cv-card-pad ck-device-card', attrs: { 'aria-label': '设备档案' } });
  const storage = h('section', { class: 'cv-card-quiet cv-card-pad ck-storage-card', attrs: { 'aria-label': '存储与分区分布' } });

  const root = h('div', { class: 'ck-overview' }, hero, h('div', { class: 'ck-overview-grid' }, device, storage));

  function pathRow(label: string, path: string | null | undefined): HTMLElement {
    const text = path || '--';
    return h(
      'div',
      { class: 'ck-path-row' },
      h('span', { class: 'ck-path-label', text: label }),
      h('span', { class: 'ck-path-value cv-mono', text, attrs: { title: text } }),
      path
        ? button({
            icon: 'copy',
            size: 'sm',
            variant: 'ghost',
            title: `复制${label}`,
            onClick: () => void copyText(path).then((ok) => app.toast(ok ? '路径已复制' : '复制失败', ok ? 'success' : 'warning')),
          })
        : null,
    );
  }

  function quickAction(label: string, sub: string, iconName: IconName, onClick: () => void, opts: { primary?: boolean; disabled?: boolean } = {}): HTMLElement {
    return h(
      'button',
      {
        class: ['ck-quick', opts.primary && 'is-primary'],
        attrs: { type: 'button' },
        props: { disabled: !!opts.disabled },
        on: { click: onClick },
      },
      h('span', { class: 'ck-quick-icon' }, icon(iconName, { size: 18 })),
      h('span', { class: 'ck-quick-text' }, h('span', { class: 'ck-quick-title', text: label }), h('span', { class: 'ck-quick-sub', text: sub })),
    );
  }

  function renderHero(): void {
    const { backend, activeProject, projects, summary, partitions } = store.get();
    const project = projects.find((p) => p.name === activeProject) ?? null;
    if (backend === 'offline') {
      setChildren(
        hero,
        emptyState({
          icon: 'alert',
          title: '无法连接 Cervine Kitchen 后端',
          description: '请确认 ck-desktop 已启动并监听 127.0.0.1:17880，连接恢复后工作台将自动刷新。',
          action: button({ label: '重新连接', icon: 'refresh', variant: 'primary', onClick: () => void app.refreshAll() }),
        }),
      );
      return;
    }
    const images = partitions.filter((p) => partitionPrimaryAction(p) === 'unpack');
    const dirs = partitions.filter((p) => p.kind === 'directory');
    const has = !!activeProject;

    const info = h(
      'div',
      { class: 'ck-hero-info' },
      h('span', { class: 'ck-eyebrow', text: '当前工作区' }),
      h('h2', { class: 'ck-hero-title', text: activeProject ?? '尚未选择项目' }),
      has
        ? h(
            'div',
            { class: 'cv-chip-list' },
            badge(`${project?.partitionCount ?? partitions.length} 个分区`, 'accent'),
            badge(`${project?.unpackedCount ?? dirs.length} 个已解包`, 'neutral'),
            badge(formatBytes(summary?.totalBytes ?? project?.totalBytes ?? 0), 'neutral'),
            project ? badge(`更新于 ${formatDateTime(project.modifiedAt)}`, 'neutral') : null,
          )
        : h('p', { class: 'ck-hero-sub', text: '创建或选择一个项目后，即可导入 ROM、卡刷包或分区镜像开始工作。' }),
      has
        ? h(
            'div',
            { class: 'ck-path-list' },
            pathRow('工作目录', summary?.workPath ?? project?.path),
            summary?.unpackedPath && summary.unpackedPath !== summary.workPath ? pathRow('解包目录', summary.unpackedPath) : null,
            pathRow('输出目录', summary?.outputPath ?? project?.outputPath),
            summary?.distPath && summary.distPath !== summary.outputPath ? pathRow('刷机包目录', summary.distPath) : null,
          )
        : null,
    );

    const actions = h(
      'div',
      { class: 'ck-quick-grid' },
      has
        ? quickAction('导入 ROM / 镜像', '卡刷包、payload、super 或分区镜像', 'import', () => void app.pickAndImport(), { primary: true })
        : quickAction('创建项目', '为新的 ROM 建立独立工作区', 'plus', () => ctx.switchTab('projects'), { primary: true }),
      quickAction('打开工作目录', '在文件管理器中查看', 'folderOpen', () => void app.openPath(summary?.workPath ?? project?.path), { disabled: !has }),
      quickAction(
        summary?.distPath && summary.distPath !== summary.outputPath ? '打开刷机包目录' : '打开输出目录',
        summary?.distPath && summary.distPath !== summary.outputPath ? '查看 dist/ 成品卡刷包' : '查看打包产物',
        'external',
        () => void app.openPath(summary?.distPath ?? summary?.outputPath ?? project?.outputPath),
        { disabled: !has },
      ),
      quickAction(
        '快速解包',
        images.length ? `自动识别并解包 ${images.length} 个镜像` : '暂无可解包的镜像',
        'unpack',
        () => {
          if (!activeProject) return;
          void app.submitJob(`解包 ${images.length} 个镜像`, () =>
            app.api.unpack(activeProject, { partitions: images.map(partitionEntryKey), sourceKind: 'auto' }),
          );
        },
        { disabled: !has || images.length === 0 },
      ),
      quickAction(
        '快速打包',
        dirs.length ? `打包 ${dirs.length} 个已解包目录` : '暂无已解包目录',
        'pack',
        () => void openPackDialog(ctx, dirs.map((p) => p.name)),
        { disabled: !has || dirs.length === 0 },
      ),
      quickAction('项目与分区', '管理项目、分区与元数据', 'projects', () => ctx.switchTab('projects')),
    );

    setChildren(hero, info, actions);
  }

  function renderDevice(): void {
    const { summary, activeProject, workspaceLoading } = store.get();
    const head = cardHead({ icon: 'phone', title: '设备档案', sub: '解析自 build.prop 与分区属性' });
    if (!activeProject || !summary) {
      setChildren(
        device,
        head,
        emptyState({
          icon: 'phone',
          title: workspaceLoading ? '正在读取工作区' : '暂无设备信息',
          description: '导入并解包 system / vendor 等分区后，将自动解析设备属性。',
        }),
      );
      return;
    }
    const d = summary.device;
    const known = Object.values(d).some((v) => typeof v === 'string' && v.trim());
    setChildren(
      device,
      head,
      known
        ? h('div', { class: 'cv-kv-grid' }, deviceCells(d))
        : emptyState({ icon: 'phone', title: '未找到 build.prop', description: '请先解包 system、vendor 或 product 分区。' }),
    );
  }

  function renderStorage(): void {
    const { summary, partitions, activeProject } = store.get();
    const head = cardHead({ icon: 'drive', title: '存储与分区', sub: '工作区占用与镜像格式分布' });
    if (!activeProject) {
      setChildren(storage, head, emptyState({ icon: 'database', title: '暂无工作区数据', description: '创建或选择项目后，将显示工作区占用与镜像格式分布。' }));
      return;
    }
    const unpacked = partitions.filter((p) => p.kind === 'directory').length;
    const outputs = partitions.filter((p) => p.inOutput).length;
    const metrics = h(
      'div',
      { class: 'cv-metric-grid' },
      metric('工作区大小', formatBytes(summary?.totalBytes ?? 0), 'drive'),
      metric('文件数', formatCount(summary?.fileCount ?? 0), 'file'),
      metric('目录数', formatCount(summary?.dirCount ?? 0), 'folder'),
      metric('分区条目', formatCount(partitions.length), 'database'),
      metric('已解包', formatCount(unpacked), 'unpack'),
      metric('输出产物', formatCount(outputs), 'pack'),
    );

    const groups = summarizeFormats(partitions);
    const total = groups.reduce((s, g) => s + g.bytes, 0);
    const bar = h('div', { class: 'ck-breakdown-bar', attrs: { role: 'img', 'aria-label': '分区格式占用比例' } });
    const legend = h('ul', { class: 'ck-legend' });
    groups.forEach((g, i) => {
      const share = total > 0 ? g.bytes / total : 0;
      const label = FORMAT_LABELS[g.format] ?? g.format;
      if (share > 0) {
        bar.append(h('span', { class: ['ck-breakdown-seg', `seg-${i}`], style: { 'flex-grow': String(share) }, attrs: { title: `${label}：${formatBytes(g.bytes)}` } }));
      }
      legend.append(
        h(
          'li',
          { class: 'ck-legend-item' },
          h('span', { class: ['ck-legend-dot', `seg-${i}`] }),
          h('span', { class: 'ck-legend-name', text: label }),
          h('span', { class: 'ck-legend-value tabular-nums', text: `${formatBytes(g.bytes)}，${g.count} 项` }),
        ),
      );
    });

    setChildren(
      storage,
      head,
      metrics,
      groups.length
        ? h('div', { class: 'ck-breakdown' }, h('div', { class: 'cv-pop-label', text: '格式分布' }), bar, legend)
        : emptyState({ icon: 'database', title: '尚无分区', description: '导入 ROM 后此处将显示各格式的占用分布。' }),
    );
  }

  const renderAll = (): void => {
    renderHero();
    renderDevice();
    renderStorage();
  };
  store.select((s) => s.backend, renderAll);
  store.select((s) => s.activeProject, renderAll);
  store.select((s) => s.projects, renderHero);
  store.select((s) => s.workspaceRevision, renderAll);
  store.select((s) => s.workspaceLoading, renderDevice);
  renderAll();

  return { root };
}
