import { formatBytes, GiB } from '../core/format';
import {
  DYNAMIC_PARTITION_NAMES,
  isSuperCandidate,
  isZipCandidate,
  partitionEntryKey,
  partitionPrimaryAction,
  selectZipPreviewEntries,
  stripSlotSuffix,
  suggestSuperSize,
} from '../core/state';
import type { ConvertDstFormat, ConvertSrcFormat, PartitionEntry, SlotMode } from '../core/types';
import {
  button,
  cardHead,
  checkbox,
  emptyState,
  field,
  kvCell,
  pathControl,
  rangeControl,
  segmented,
  selectControl,
  setInputValue,
  switchRow,
  textInput,
  withBusy,
} from '../ui/controls';
import { confirmDialog } from '../ui/dialog';
import { h, setChildren, setText } from '../ui/dom';
import type { View, ViewContext } from './context';

interface Checklist {
  root: HTMLElement;
  selected: Set<string>;
  render(
    items: readonly PartitionEntry[],
    keyOf: (p: PartitionEntry) => string,
    preset?: (p: PartitionEntry) => boolean,
    labelOf?: (p: PartitionEntry) => string,
    forcePreset?: boolean,
  ): void;
  clear(): void;
  onChange(fn: () => void): void;
  onUserInteract(fn: () => void): void;
}

function createChecklist(label: string, emptyText: string): Checklist {
  const selected = new Set<string>();
  const listeners: (() => void)[] = [];
  const interactListeners: (() => void)[] = [];
  const list = h('div', { class: 'ck-checklist', attrs: { role: 'group', 'aria-label': label } });
  const count = h('span', { class: 'ck-checklist-count tabular-nums' });
  let current: {
    items: readonly PartitionEntry[];
    keyOf: (p: PartitionEntry) => string;
    labelOf: (p: PartitionEntry) => string;
  } = { items: [], keyOf: partitionEntryKey, labelOf: partitionEntryKey };
  const emit = (): void => {
    setText(count, `已选 ${selected.size} / ${current.items.length}`);
    for (const fn of listeners) fn();
  };
  const emitInteract = (): void => {
    for (const fn of interactListeners) fn();
  };
  const allBtn = button({
    label: '全选',
    size: 'sm',
    variant: 'ghost',
    onClick: () => {
      emitInteract();
      for (const p of current.items) selected.add(current.keyOf(p));
      draw();
    },
  });
  const noneBtn = button({
    label: '清空',
    size: 'sm',
    variant: 'ghost',
    onClick: () => {
      emitInteract();
      selected.clear();
      draw();
    },
  });
  const head = h('div', { class: 'ck-checklist-head' }, h('span', { class: 'cv-field-label', text: label }), count, h('span', { class: 'ck-spacer' }), allBtn, noneBtn);
  const root = h('div', { class: 'ck-checklist-wrap' }, head, list);

  function draw(): void {
    const { items, keyOf, labelOf } = current;
    if (items.length === 0) {
      setChildren(list, h('p', { class: 'ck-checklist-empty', text: emptyText }));
    } else {
      setChildren(
        list,
        items.map((p) => {
          const key = keyOf(p);
          const display = labelOf(p);
          const cb = checkbox({
            label: key,
            checked: selected.has(key),
            onChange: (v) => {
              emitInteract();
              if (v) selected.add(key);
              else selected.delete(key);
              item.classList.toggle('is-checked', v);
              emit();
            },
          });
          const item = h(
            'label',
            { class: ['ck-check-item', selected.has(key) && 'is-checked'], data: { key } },
            cb,
            h('span', { class: 'ck-check-name cv-mono', text: display, attrs: { title: p.path || key } }),
            h('span', { class: 'ck-check-size tabular-nums', text: formatBytes(p.sizeBytes) }),
          );
          return item;
        }),
      );
    }
    allBtn.disabled = items.length === 0;
    noneBtn.disabled = selected.size === 0;
    emit();
  }

  return {
    root,
    selected,
    render(items, keyOf, preset, labelOf, forcePreset = false) {
      const keys = new Set(items.map(keyOf));
      const first = current.items.length === 0;
      current = { items, keyOf, labelOf: labelOf ?? keyOf };
      for (const k of [...selected]) if (!keys.has(k)) selected.delete(k);
      if ((first || forcePreset) && preset) {
        if (forcePreset) selected.clear();
        for (const p of items) if (preset(p)) selected.add(keyOf(p));
      }
      draw();
    },
    clear() {
      selected.clear();
      current = { items: [], keyOf: current.keyOf, labelOf: current.labelOf };
    },
    onChange(fn) {
      listeners.push(fn);
    },
    onUserInteract(fn) {
      interactListeners.push(fn);
    },
  };
}

function makeChecklistLabel(items: readonly PartitionEntry[], mode: 'super' | 'convert' | 'zip'): (p: PartitionEntry) => string {
  const stages = new Set(items.map((p) => p.stage ?? (p.inOutput ? 'output' : 'work')));
  const multiStage = stages.size > 1 || items.some((p) => p.inOutput);
  const counts = new Map<string, number>();
  for (const p of items) {
    const base = mode === 'super' ? p.name : p.fileName || p.name;
    counts.set(base, (counts.get(base) ?? 0) + 1);
  }
  return (p) => {
    const base = mode === 'super' ? p.name : p.fileName || p.name;
    if (multiStage || (counts.get(base) ?? 0) > 1) return partitionEntryKey(p);
    return base;
  };
}

export function createPackagingView(ctx: ViewContext): View {
  const { app } = ctx;
  const store = app.store;

  /* ============================================================ Super */
  const superList = createChecklist('逻辑分区', '暂无可打包进 super 的文件系统镜像，请先打包或导入分区镜像');
  let slotMode: SlotMode = 'virtual_ab';
  let groupName = 'qti_dynamic_partitions';
  let autoSize = true;
  const sizeInput = textInput({ type: 'number', mono: true, min: 0, ariaLabel: 'Super 分区大小（字节）' });
  const sizeHint = h('span', { class: 'cv-field-hint tabular-nums' });
  const blockDevice = textInput({ value: 'super', mono: true, ariaLabel: '块设备名称' });
  const autoSwitch = switchRow({
    label: '自动计算大小',
    description: '按所选分区 1 MiB 对齐累加，并预留元数据空间',
    checked: true,
    compact: true,
    onChange: (v) => {
      autoSize = v;
      syncSuperSize();
    },
  });
  const group = segmented<string>({
    label: '动态分区组',
    full: true,
    value: groupName,
    options: [
      { value: 'qti_dynamic_partitions', label: 'qti_dynamic_partitions' },
      { value: 'main', label: 'main' },
    ],
    onChange: (v) => (groupName = v),
  });
  const slot = segmented<SlotMode>({
    label: '槽位模式',
    full: true,
    value: slotMode,
    options: [
      { value: 'a_only', label: '仅 A 槽' },
      { value: 'virtual_ab', label: '虚拟 A/B' },
      { value: 'ab', label: 'A/B 双槽' },
    ],
    onChange: (v) => {
      slotMode = v;
      syncSuperSize();
    },
  });
  const superSparse = switchRow({ label: 'Sparse 输出', description: '生成可直接 fastboot 刷写的稀疏镜像', checked: true, compact: true });
  const superReadonly = switchRow({ label: '只读属性', description: '为逻辑分区写入 readonly 标记', checked: true, compact: true });
  const superDelete = switchRow({ label: '打包后删除源镜像', checked: false, compact: true, tone: 'danger' });
  const superTotal = h('span', { class: 'ck-card-foot-text tabular-nums' });
  const superBtn = button({ icon: 'layers', label: '生成 super.img', variant: 'primary', onClick: () => void withBusy(superBtn, submitSuper) });

  function superSelectedEntries(): PartitionEntry[] {
    return store.get().partitions.filter((p) => isSuperCandidate(p) && superList.selected.has(partitionEntryKey(p)));
  }

  function superSelectedSizes(): number[] {
    return superSelectedEntries().map((p) => p.sizeBytes);
  }

  function syncSuperSize(): void {
    const sizes = superSelectedSizes();
    const total = sizes.reduce((a, b) => a + b, 0);
    sizeInput.readOnly = autoSize;
    if (autoSize) sizeInput.value = String(suggestSuperSize(sizes, slotMode));
    const bytes = Number(sizeInput.value) || 0;
    setText(sizeHint, bytes > 0 ? `${formatBytes(bytes)}，约 ${(bytes / GiB).toFixed(2)} GiB` : '请输入以字节为单位的分区大小');
    setText(superTotal, `已选 ${sizes.length} 个分区，镜像合计 ${formatBytes(total)}`);
    superBtn.disabled = sizes.length === 0;
  }
  sizeInput.addEventListener('input', () => syncSuperSize());
  superList.onChange(syncSuperSize);

  async function submitSuper(): Promise<void> {
    const project = app.requireProject();
    if (!project) return;
    const selectedItems = superSelectedEntries();
    const partitions = selectedItems.map(partitionEntryKey);
    if (partitions.length === 0) return;
    const size = Number(sizeInput.value);
    const sum = selectedItems.reduce((a, p) => a + p.sizeBytes, 0);
    if (!Number.isSafeInteger(size) || size <= 0) {
      app.toast('Super 分区大小必须是正整数（字节）', 'warning');
      sizeInput.focus();
      return;
    }
    if (size < sum) {
      app.toast(`Super 大小不足：所选分区合计 ${formatBytes(sum)}`, 'warning');
      return;
    }
    const name = blockDevice.value.trim() || 'super';
    if (superDelete.get()) {
      const ok = await confirmDialog({
        title: '打包后删除源镜像',
        message: 'super.img 生成成功后将删除以下分区镜像。',
        details: partitions,
        confirmText: '确认并打包',
      });
      if (!ok) return;
    }
    await app.submitJob(`打包 super（${partitions.length} 个分区）`, () =>
      app.api.packSuper(project, {
        partitions,
        groupName,
        blockDeviceName: name,
        superSizeBytes: size,
        slotMode,
        sparse: superSparse.get(),
        readonly: superReadonly.get(),
        deleteSource: superDelete.get(),
      }),
    );
  }

  const superCard = h(
    'section',
    { class: 'cv-card cv-card-pad ck-pack-card ck-super-card', attrs: { 'aria-label': 'Super 动态分区打包' } },
    cardHead({ icon: 'layers', title: 'Super 动态分区打包', sub: '将多个逻辑分区镜像合成为 super.img' }),
    h(
      'div',
      { class: 'ck-super-body' },
      superList.root,
      h(
        'div',
        { class: 'ck-super-form' },
        field('动态分区组', group.root),
        h('div', { class: 'cv-form-grid' }, field('块设备名称', blockDevice), field('槽位模式', slot.root)),
        field('Super 分区大小（字节）', sizeInput, { trailing: sizeHint }),
        autoSwitch.root,
        h('div', { class: 'ck-switch-grid' }, superSparse.root, superReadonly.root, superDelete.root),
      ),
    ),
    h('footer', { class: 'ck-card-foot' }, superTotal, superBtn),
  );

  /* ========================================================== Convert */
  const convertList = createChecklist('源镜像文件', '暂无镜像文件');
  let dst: ConvertDstFormat = 'sparse';
  const src = selectControl<ConvertSrcFormat>({
    ariaLabel: '源格式',
    value: 'auto',
    options: [
      { value: 'auto', label: '自动识别' },
      { value: 'raw', label: 'Raw 原始' },
      { value: 'sparse', label: 'Sparse 稀疏' },
      { value: 'dat', label: 'DAT' },
      { value: 'br', label: 'Brotli' },
      { value: 'zstd', label: 'Zstandard' },
    ],
  });
  const brotliQ = rangeControl({ label: 'Brotli 质量', min: 0, max: 11, value: 4, format: (v) => `质量 ${v}` });
  const zstdL = rangeControl({ label: 'Zstd 等级', min: 1, max: 22, value: 5, format: (v) => `等级 ${v}` });
  const datV = selectControl<string>({
    ariaLabel: 'DAT 版本',
    value: '4',
    options: [1, 2, 3, 4].map((v) => ({ value: String(v), label: `版本 ${v}` })),
  });
  const brField = field('Brotli 质量', brotliQ.root);
  const zstdField = field('Zstd 压缩等级', zstdL.root);
  const datField = field('DAT 版本', datV.el);
  const syncDst = (): void => {
    brField.hidden = dst !== 'br';
    zstdField.hidden = dst !== 'zstd';
    datField.hidden = dst !== 'dat' && dst !== 'br';
  };
  const dstSeg = segmented<ConvertDstFormat>({
    label: '目标格式',
    full: true,
    value: dst,
    options: [
      { value: 'raw', label: 'Raw' },
      { value: 'sparse', label: 'Sparse' },
      { value: 'dat', label: 'DAT' },
      { value: 'br', label: 'Brotli' },
      { value: 'zstd', label: 'Zstd' },
    ],
    onChange: (v) => {
      dst = v;
      syncDst();
    },
  });
  syncDst();
  const convertDelete = switchRow({ label: '转换后删除源文件', checked: false, compact: true, tone: 'danger' });
  const convertBtn = button({ icon: 'convert', label: '开始转换', variant: 'primary', onClick: () => void withBusy(convertBtn, submitConvert) });
  convertList.onChange(() => {
    convertBtn.disabled = convertList.selected.size === 0;
  });

  async function submitConvert(): Promise<void> {
    const project = app.requireProject();
    if (!project) return;
    const files = store
      .get()
      .partitions.filter((p) => partitionPrimaryAction(p) === 'unpack' && p.kind === 'image' && convertList.selected.has(partitionEntryKey(p)))
      .map(partitionEntryKey);
    if (files.length === 0) return;
    if (convertDelete.get()) {
      const ok = await confirmDialog({ title: '转换后删除源文件', message: '转换成功后将删除以下源文件。', details: files, confirmText: '确认并转换' });
      if (!ok) return;
    }
    await app.submitJob(`转换 ${files.length} 个镜像为 ${dst}`, () =>
      app.api.convert(project, {
        files,
        srcFormat: src.get(),
        dstFormat: dst,
        brotliQuality: brotliQ.get(),
        zstdLevel: zstdL.get(),
        datVersion: Number(datV.get()),
        deleteSource: convertDelete.get(),
      }),
    );
  }

  const convertCard = h(
    'section',
    { class: 'cv-card cv-card-pad ck-pack-card', attrs: { 'aria-label': '镜像格式批量转换' } },
    cardHead({ icon: 'convert', title: '镜像格式批量转换', sub: 'Raw、Sparse、DAT、Brotli 与 Zstd 互转' }),
    convertList.root,
    h('div', { class: 'cv-form-grid' }, field('源格式', src.el), datField),
    field('目标格式', dstSeg.root),
    h('div', { class: 'cv-form-grid' }, brField, zstdField),
    convertDelete.root,
    h('footer', { class: 'ck-card-foot' }, h('span', { class: 'ck-spacer' }), convertBtn),
  );

  /* ============================================================== Zip */
  const zipList = createChecklist('待封装镜像（可自由勾选）', '暂无可封装的分区镜像');
  let zipUserTouched = false;
  zipList.onUserInteract(() => {
    zipUserTouched = true;
  });
  const outPath = pathControl({
    ariaLabel: '输出路径',
    placeholder: '留空则输出到项目 dist/ 目录',
    pick: () =>
      app.pickOne({
        kind: 'save',
        title: '保存卡刷包',
        defaultName: `${store.get().activeProject ?? 'rom'}_rom.zip`,
        filters: [{ name: 'ZIP 卡刷包', extensions: ['zip'] }],
      }),
  });
  const deviceCode = textInput({ mono: true, placeholder: '例如 songyuan', ariaLabel: '设备代号' });
  const zstdThreshold = textInput({ type: 'number', mono: true, min: 0, value: '512', ariaLabel: 'Zstd 压缩阈值（MiB）' });
  const thresholdField = field('Zstd 压缩阈值（MiB）', zstdThreshold, { hint: '超过该大小的镜像使用 Zstd 压缩以缩小体积' });
  const hybrid = switchRow({
    label: '混合包模式',
    description: '同时兼容 Recovery 卡刷与 Fastboot 线刷',
    checked: false,
    onChange: (v) => {
      thresholdField.hidden = !v;
      syncZipStats();
    },
  });
  thresholdField.hidden = true;
  const zipStats = h('div', { class: 'cv-kv-grid ck-zip-stats' });
  function selectedZipEntries(): PartitionEntry[] {
    const { partitions, activeProject } = store.get();
    return partitions.filter((p) => isZipCandidate(p, activeProject) && zipList.selected.has(partitionEntryKey(p)));
  }
  function syncZipStats(): void {
    const { partitions, settings, activeProject } = store.get();
    const structure = settings?.projectStructure ?? (partitions.some((p) => p.inOutput) ? 'split' : 'single');
    const chosen = zipList.selected.size > 0 ? selectedZipEntries() : selectZipPreviewEntries(partitions, structure, activeProject);
    const total = chosen.reduce((s, p) => s + p.sizeBytes, 0);
    const code = deviceCode.value.trim();
    const label = zipUserTouched
      ? '已勾选镜像'
      : structure === 'layered'
        ? '自动封装镜像'
        : structure === 'split'
          ? '输出目录分区'
          : '工作区待封装文件';
    setChildren(
      zipStats,
      kvCell(label, `${chosen.length} 个`),
      kvCell('镜像合计', formatBytes(total)),
      kvCell('包类型', hybrid.get() ? '混合包（卡刷与线刷）' : 'Recovery 卡刷包'),
      kvCell('机型校验', code || '跳过校验', { mono: !!code, muted: !code }),
    );
    zipBtn.disabled = chosen.length === 0;
  }
  deviceCode.addEventListener('input', syncZipStats);
  const zipBtn = button({ icon: 'archive', label: '封装卡刷包', variant: 'primary', onClick: () => void withBusy(zipBtn, submitZip) });
  zipList.onChange(syncZipStats);

  async function submitZip(): Promise<void> {
    const project = app.requireProject();
    if (!project) return;
    const threshold = Number(zstdThreshold.value);
    if (hybrid.get() && (!Number.isFinite(threshold) || threshold < 0)) {
      app.toast('Zstd 阈值必须是非负数', 'warning');
      return;
    }
    const images = selectedZipEntries().map(partitionEntryKey);
    if (zipUserTouched && images.length === 0) {
      app.toast('请至少勾选一个要封装的镜像', 'warning');
      return;
    }
    const code = deviceCode.value.trim();
    await app.submitJob('封装 ROM 卡刷包', () =>
      app.api.packZip(project, {
        outputPath: outPath.get() || undefined,
        hybridMode: hybrid.get(),
        deviceCode: code || undefined,
        zstdThresholdMb: hybrid.get() ? Math.round(threshold) : undefined,
        images: images.length > 0 ? images : undefined,
      }),
    );
  }

  const zipCard = h(
    'section',
    { class: 'cv-card cv-card-pad ck-pack-card', attrs: { 'aria-label': 'ROM 卡刷包与混合包封装' } },
    cardHead({ icon: 'archive', title: 'ROM 卡刷包 / 混合包封装', sub: '默认自动避开 payload.bin 与已解包目录，若含 super.img 自动跳过动态逻辑分区' }),
    zipList.root,
    field('输出路径', outPath.root),
    field('设备代号', deviceCode, { hint: '写入 updater-script 的机型校验，留空则跳过校验' }),
    hybrid.root,
    thresholdField,
    h('div', { class: 'ck-zip-preview' }, h('span', { class: 'cv-field-label', text: '封装预览' }), zipStats),
    h('footer', { class: 'ck-card-foot' }, h('span', { class: 'ck-card-foot-text', text: '产物将写入项目 dist/ 目录或指定路径' }), zipBtn),
  );

  const noProject = h('div', { class: 'cv-card cv-card-pad ck-pack-empty' });
  const grid = h('div', { class: 'ck-packaging-grid' }, superCard, convertCard, zipCard);
  const root = h('div', { class: 'ck-packaging' }, noProject, grid);

  function render(): void {
    const { activeProject, partitions, summary, backend } = store.get();
    const has = !!activeProject;
    noProject.hidden = has;
    grid.classList.toggle('is-disabled', !has);
    grid.toggleAttribute('inert', !has);
    if (!has) {
      setChildren(
        noProject,
        emptyState({
          icon: 'packaging',
          title: backend === 'offline' ? '后端未连接' : '请先选择项目',
          description: '打包中心基于当前项目的分区镜像工作。',
          action: backend === 'online' ? button({ label: '前往项目与分区', icon: 'projects', variant: 'primary', onClick: () => ctx.switchTab('projects') }) : null,
        }),
      );
    }
    const dynamicNames = new Set<string>(DYNAMIC_PARTITION_NAMES);
    const superItems = partitions.filter(isSuperCandidate);
    const outputSuperNames = new Set(superItems.filter((p) => p.inOutput).map((p) => p.name));
    superList.render(
      superItems,
      partitionEntryKey,
      (p) => dynamicNames.has(stripSlotSuffix(p.name)) && (p.inOutput || !outputSuperNames.has(p.name)),
      makeChecklistLabel(superItems, 'super'),
    );
    const convertItems = partitions.filter((p) => partitionPrimaryAction(p) === 'unpack' && p.kind === 'image');
    convertList.render(convertItems, partitionEntryKey, undefined, makeChecklistLabel(convertItems, 'convert'));
    convertBtn.disabled = convertList.selected.size === 0;
    const structure = store.get().settings?.projectStructure ?? (partitions.some((p) => p.inOutput) ? 'split' : 'single');
    const zipCandidates = partitions.filter((p) => isZipCandidate(p, activeProject));
    const defaultZipKeys = new Set(selectZipPreviewEntries(partitions, structure, activeProject).map(partitionEntryKey));
    zipList.render(
      zipCandidates,
      partitionEntryKey,
      (p) => defaultZipKeys.has(partitionEntryKey(p)),
      makeChecklistLabel(zipCandidates, 'zip'),
      !zipUserTouched,
    );
    if (!deviceCode.value && summary?.device.device) setInputValue(deviceCode, summary.device.device);
    syncSuperSize();
    syncZipStats();
  }

  store.select((s) => s.activeProject, () => {
    superList.clear();
    convertList.clear();
    zipList.clear();
    zipUserTouched = false;
    setInputValue(deviceCode, '');
    render();
  });
  store.select((s) => s.partitions, render);
  store.select((s) => s.summary, render);
  store.select((s) => s.settings, () => {
    zipUserTouched = false;
    render();
  });
  store.select((s) => s.backend, render);
  render();

  return { root };
}
