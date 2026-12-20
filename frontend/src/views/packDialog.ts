import {
  DEFAULT_PACK_OPTIONS,
  erofsLevelRange,
  normalizePackOptions,
  readJson,
  safeStorage,
  writeJson,
} from '../core/state';
import type { ErofsCompression, Ext4Packer, FsType, PackOptions, PackOutputFormat } from '../core/types';
import { badge, button, field, rangeControl, segmented, selectControl, switchRow, textInput } from '../ui/controls';
import { confirmDialog, formDialog, formError } from '../ui/dialog';
import { h } from '../ui/dom';
import type { ViewContext } from './context';

const PACK_PREFS_KEY = 'cervine.kitchen.pack.v1';

const FS_OPTIONS: readonly { value: FsType; label: string }[] = [
  { value: 'ext4', label: 'EXT4' },
  { value: 'erofs', label: 'EROFS' },
  { value: 'f2fs', label: 'F2FS' },
];

export function loadPackPrefs(): PackOptions {
  const stored = normalizePackOptions(readJson(safeStorage(), PACK_PREFS_KEY));
  return { ...stored, utcTimestamp: null, removeSourceDir: false };
}

/** Rich Pack Settings dialog; submits POST /api/projects/{name}/pack. */
export async function openPackDialog(ctx: ViewContext, partitions: readonly string[]): Promise<void> {
  const { app } = ctx;
  const project = app.requireProject();
  if (!project) return;
  if (partitions.length === 0) {
    app.toast('请先选择需要打包的已解包分区', 'warning');
    return;
  }
  const settings = app.store.get().settings;
  const prefs = loadPackPrefs();
  if (settings) prefs.patchFileContexts = prefs.patchFileContexts && settings.selinuxPatch;
  const opts: PackOptions = { ...prefs };

  /* Output format */
  const brotli = rangeControl({
    label: 'Brotli 压缩质量',
    min: 0,
    max: 11,
    value: opts.brotliQuality,
    format: (v) => `质量 ${v}`,
    onChange: (v) => (opts.brotliQuality = v),
  });
  const datVersion = selectControl<string>({
    ariaLabel: 'DAT 版本',
    value: String(opts.datVersion),
    options: [1, 2, 3, 4].map((v) => ({ value: String(v), label: `版本 ${v}${v === 4 ? '（Android 7+）' : ''}` })),
    onChange: (v) => (opts.datVersion = Number(v)),
  });
  const brotliField = field('Brotli 压缩质量', brotli.root);
  const datField = field('DAT 版本', datVersion.el);
  const syncFormat = (): void => {
    brotliField.hidden = opts.outputFormat !== 'br';
    datField.hidden = opts.outputFormat !== 'dat' && opts.outputFormat !== 'br';
  };
  const outputFormat = segmented<PackOutputFormat>({
    label: '输出格式',
    full: true,
    value: opts.outputFormat,
    options: [
      { value: 'raw', label: 'Raw 原始' },
      { value: 'sparse', label: 'Sparse 稀疏' },
      { value: 'dat', label: 'DAT' },
      { value: 'br', label: 'Brotli' },
    ],
    onChange: (v) => {
      opts.outputFormat = v;
      syncFormat();
    },
  });

  /* Filesystem conversion */
  const originFs = selectControl<FsType>({ ariaLabel: '源文件系统', options: FS_OPTIONS, value: opts.originFs, onChange: (v) => (opts.originFs = v) });
  const targetFs = selectControl<FsType>({ ariaLabel: '目标文件系统', options: FS_OPTIONS, value: opts.targetFs, onChange: (v) => (opts.targetFs = v) });
  const syncConvert = (): void => {
    originFs.el.disabled = !opts.fsConvert;
    targetFs.el.disabled = !opts.fsConvert;
  };
  const fsConvert = switchRow({
    label: '文件系统转换',
    description: '打包时将分区从源文件系统转换为目标文件系统',
    checked: opts.fsConvert,
    onChange: (v) => {
      opts.fsConvert = v;
      syncConvert();
    },
  });

  /* EROFS */
  const erofsLevel = rangeControl({
    label: 'EROFS 压缩等级',
    min: 0,
    max: 12,
    value: opts.erofsLevel,
    format: (v) => `等级 ${v}`,
    onChange: (v) => (opts.erofsLevel = v),
  });
  const syncErofs = (): void => {
    const range = erofsLevelRange(opts.erofsCompression);
    erofsLevel.setDisabled(!range.enabled);
    if (range.enabled) {
      erofsLevel.setRange(range.min, range.max);
      opts.erofsLevel = erofsLevel.get();
    }
  };
  const erofsAlgo = selectControl<ErofsCompression>({
    ariaLabel: 'EROFS 压缩算法',
    value: opts.erofsCompression,
    options: [
      { value: 'lz4hc', label: 'LZ4HC（推荐）' },
      { value: 'lz4', label: 'LZ4' },
      { value: 'lzma', label: 'LZMA' },
      { value: 'zstd', label: 'Zstandard' },
      { value: 'deflate', label: 'Deflate' },
      { value: 'none', label: '不压缩' },
    ],
    onChange: (v) => {
      const prev = erofsLevelRange(opts.erofsCompression);
      opts.erofsCompression = v;
      const next = erofsLevelRange(v);
      if (next.enabled && (!prev.enabled || opts.erofsLevel > next.max || opts.erofsLevel < next.min)) {
        erofsLevel.setRange(next.min, next.max);
        erofsLevel.set(next.fallback);
      }
      syncErofs();
    },
  });
  const erofsLegacy = switchRow({
    label: '旧版压缩布局',
    description: '兼容旧内核的 legacy compress 选项',
    checked: opts.erofsLegacyCompress,
    compact: true,
    onChange: (v) => (opts.erofsLegacyCompress = v),
  });

  /* EXT4 */
  const ext4Packer = selectControl<Ext4Packer>({
    ariaLabel: 'EXT4 打包器',
    value: opts.ext4Packer,
    options: [
      { value: 'mke2fs', label: 'mke2fs + e2fsdroid' },
      { value: 'make_ext4fs', label: 'make_ext4fs' },
      { value: 'builtin_resize', label: '内置引擎（自动扩容）' },
    ],
    onChange: (v) => (opts.ext4Packer = v),
  });
  const ext4Keep = switchRow({
    label: '保持原始大小',
    description: '使用解包时记录的分区大小',
    checked: opts.ext4KeepOriginSize,
    compact: true,
    onChange: (v) => (opts.ext4KeepOriginSize = v),
  });

  /* F2FS */
  const f2fsRo = switchRow({ label: '只读镜像', checked: opts.f2fsReadOnly, compact: true, onChange: (v) => (opts.f2fsReadOnly = v) });
  const f2fsCompress = switchRow({ label: '启用压缩', checked: opts.f2fsCompress, compact: true, onChange: (v) => (opts.f2fsCompress = v) });

  /* Metadata & cleanup */
  const patchFs = switchRow({
    label: '自动修补 fs_config',
    description: '为新增文件补全属主、权限与能力',
    checked: opts.patchFsConfig,
    onChange: (v) => (opts.patchFsConfig = v),
  });
  const patchCtx = switchRow({
    label: '自动修补 file_contexts',
    description: '为新增文件补全 SELinux 上下文',
    checked: opts.patchFileContexts,
    onChange: (v) => (opts.patchFileContexts = v),
  });
  const removeSource = switchRow({
    label: '打包后删除源目录',
    description: '仅在打包成功后删除已解包目录',
    checked: false,
    tone: 'danger',
    onChange: (v) => (opts.removeSourceDir = v),
  });
  const utcInput = textInput({ type: 'number', placeholder: '留空则使用当前时间', mono: true, min: 0, ariaLabel: 'UTC 时间戳' });
  const fillNow = button({
    label: '填入当前时间',
    size: 'sm',
    onClick: () => {
      utcInput.value = String(Math.floor(Date.now() / 1000));
      utcInput.removeAttribute('aria-invalid');
    },
  });
  const utcField = field('UTC 时间戳（秒）', h('div', { class: 'cv-path-field' }, utcInput, fillNow), {
    hint: '用于镜像内文件时间戳，便于可复现构建',
  });

  const error = formError();
  const section = (title: string, ...children: (HTMLElement | null)[]): HTMLElement =>
    h('section', { class: 'cv-dialog-section' }, h('h2', { class: 'cv-dialog-section-title', text: title }), ...children);
  const fsCard = (title: string, ...children: HTMLElement[]): HTMLElement =>
    h('div', { class: 'ck-fs-card cv-inset' }, h('h3', { class: 'ck-fs-card-title', text: title }), ...children);

  const body = [
    section('目标分区', h('div', { class: 'cv-chip-list' }, partitions.map((p) => badge(p, 'accent', { mono: true })))),
    section('输出格式', outputFormat.root, h('div', { class: 'cv-form-grid' }, brotliField, datField)),
    section(
      '文件系统',
      fsConvert.root,
      h('div', { class: 'cv-form-grid' }, field('源文件系统', originFs.el), field('目标文件系统', targetFs.el)),
      h(
        'div',
        { class: 'ck-fs-grid' },
        fsCard('EROFS', field('压缩算法', erofsAlgo.el), field('压缩等级', erofsLevel.root), erofsLegacy.root),
        fsCard('EXT4', field('打包器', ext4Packer.el), ext4Keep.root),
        fsCard('F2FS', f2fsRo.root, f2fsCompress.root),
      ),
    ),
    section('元数据与清理', h('div', { class: 'ck-switch-grid' }, patchFs.root, patchCtx.root, removeSource.root), utcField),
    error.el,
  ];

  syncFormat();
  syncConvert();
  syncErofs();

  const result = await formDialog<PackOptions>({
    title: '打包设置',
    description: `项目“${project}”，共 ${partitions.length} 个分区`,
    icon: 'pack',
    size: 'xl',
    body,
    submitText: '开始打包',
    collect: () => {
      error.clear();
      const raw = utcInput.value.trim();
      let utc: number | null = null;
      if (raw) {
        const n = Number(raw);
        if (!Number.isInteger(n) || n < 0) {
          utcInput.setAttribute('aria-invalid', 'true');
          error.show('UTC 时间戳必须是非负整数（秒）');
          utcInput.focus();
          return null;
        }
        utc = n;
      }
      utcInput.removeAttribute('aria-invalid');
      if (opts.fsConvert && opts.originFs === opts.targetFs) {
        error.show('文件系统转换时，源与目标文件系统不能相同');
        return null;
      }
      return normalizePackOptions({ ...opts, utcTimestamp: utc });
    },
  });
  if (!result) return;

  writeJson(safeStorage(), PACK_PREFS_KEY, { ...result, utcTimestamp: null, removeSourceDir: false });

  if (result.removeSourceDir) {
    const confirmed = await confirmDialog({
      title: '打包后删除源目录',
      message: '打包成功后将永久删除以下已解包目录，之后无法再对这些分区做修改。',
      details: [...partitions],
      confirmText: '确认并打包',
    });
    if (!confirmed) return;
  }

  await app.submitJob(`打包 ${partitions.length} 个分区`, () =>
    app.api.pack(project, { ...DEFAULT_PACK_OPTIONS, ...result, partitions: [...partitions] }),
  );
}
