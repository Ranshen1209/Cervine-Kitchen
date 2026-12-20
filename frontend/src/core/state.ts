/* Framework-free state primitives and pure workbench helpers (unit tested). */

import { alignUp, MiB } from './format';
import type {
  ApkCategory,
  ApkEntry,
  ErofsCompression,
  Ext4Packer,
  FsType,
  LogLevel,
  PackOptions,
  PackOutputFormat,
  PartitionEntry,
  ProjectStructure,
  SlotMode,
} from './types';

/* ---------------------------------------------------------------- Store */

export type Listener<T> = (state: T, prev: T) => void;

export class Store<T extends object> {
  private state: T;
  private readonly listeners = new Set<Listener<T>>();

  constructor(initial: T) {
    this.state = initial;
  }

  get(): T {
    return this.state;
  }

  set(patch: Partial<T> | ((state: T) => Partial<T>)): void {
    const next = typeof patch === 'function' ? patch(this.state) : patch;
    const keys = Object.keys(next) as (keyof T)[];
    if (!keys.some((k) => !Object.is(this.state[k], next[k]))) return;
    const prev = this.state;
    this.state = { ...prev, ...next };
    for (const listener of [...this.listeners]) listener(this.state, prev);
  }

  subscribe(listener: Listener<T>): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  /** Fires only when the selected slice changes by reference (Object.is). */
  select<S>(selector: (state: T) => S, listener: (value: S, prev: S) => void, immediate = false): () => void {
    let current = selector(this.state);
    if (immediate) listener(current, current);
    return this.subscribe((state) => {
      const value = selector(state);
      if (Object.is(value, current)) return;
      const prev = current;
      current = value;
      listener(value, prev);
    });
  }
}

/* ------------------------------------------------------------ Log buffer */

export interface LogEntry {
  id: number;
  level: LogLevel;
  message: string;
  timestamp: string;
  jobId: string | null;
}

export type LogFilter = 'all' | 'info' | 'warn' | 'error';

export type LogChange =
  | { type: 'append'; entry: LogEntry; evicted: number }
  | { type: 'clear' };

export function matchesLogFilter(entry: LogEntry, filter: LogFilter): boolean {
  if (filter === 'all') return true;
  if (filter === 'info') return entry.level === 'info' || entry.level === 'debug';
  return entry.level === filter;
}

/** Fixed-capacity ring of log lines with incremental change notifications. */
export class LogBuffer {
  readonly capacity: number;
  private items: LogEntry[] = [];
  private seq = 0;
  private readonly listeners = new Set<(change: LogChange) => void>();

  constructor(capacity = 2000) {
    this.capacity = Math.max(1, Math.floor(capacity));
  }

  push(level: LogLevel, message: string, opts: { timestamp?: string; jobId?: string | null } = {}): LogEntry {
    this.seq += 1;
    const entry: LogEntry = {
      id: this.seq,
      level,
      message,
      timestamp: opts.timestamp ?? new Date().toISOString(),
      jobId: opts.jobId ?? null,
    };
    this.items.push(entry);
    let evicted = 0;
    if (this.items.length > this.capacity) {
      evicted = this.items.length - this.capacity;
      this.items.splice(0, evicted);
    }
    this.emit({ type: 'append', entry, evicted });
    return entry;
  }

  clear(): void {
    this.items = [];
    this.emit({ type: 'clear' });
  }

  entries(): readonly LogEntry[] {
    return this.items;
  }

  filtered(filter: LogFilter): LogEntry[] {
    return this.items.filter((e) => matchesLogFilter(e, filter));
  }

  get size(): number {
    return this.items.length;
  }

  subscribe(listener: (change: LogChange) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private emit(change: LogChange): void {
    for (const l of [...this.listeners]) l(change);
  }
}

export function formatLogLine(entry: LogEntry, clock: (iso: string) => string): string {
  return `[${clock(entry.timestamp)}] [${entry.level.toUpperCase()}] ${entry.message}`;
}

/* -------------------------------------------------------------- Jobs */

export type JobViewStatus = 'running' | 'completed' | 'failed' | 'canceled';

export interface JobView {
  id: string;
  title: string;
  status: JobViewStatus;
  percent: number | null;
  message: string;
  step?: number;
  totalSteps?: number;
  startedAt: string;
  durationMs?: number;
  error?: string;
}

export function isTerminalJobStatus(status: JobViewStatus | string | undefined): boolean {
  return status === 'completed' || status === 'succeeded' || status === 'failed' || status === 'canceled';
}

export function normalizeJobStatus(status: JobViewStatus | string | undefined): JobViewStatus {
  if (status === 'completed' || status === 'succeeded') return 'completed';
  if (status === 'failed' || status === 'canceled') return status;
  return 'running';
}

/** Most recently started job that is still running. */
export function pickActiveJob(jobs: readonly JobView[]): JobView | null {
  for (let i = jobs.length - 1; i >= 0; i -= 1) {
    const job = jobs[i];
    if (job && job.status === 'running') return job;
  }
  return null;
}

export function upsertJob(jobs: readonly JobView[], patch: Partial<JobView> & { id: string }, keepFinished = 30): JobView[] {
  const idx = jobs.findIndex((j) => j.id === patch.id);
  let next: JobView[];
  if (idx >= 0) {
    const existing = jobs[idx]!;
    next = jobs.slice();
    if (isTerminalJobStatus(existing.status)) {
      const incomingTerminal = patch.status !== undefined && isTerminalJobStatus(patch.status);
      const merged: JobView = { ...existing };
      if (existing.title === existing.id && patch.title && patch.title !== existing.id) {
        merged.title = patch.title;
      }
      if (incomingTerminal) {
        if (merged.durationMs === undefined && patch.durationMs !== undefined) merged.durationMs = patch.durationMs;
        if (merged.error === undefined && patch.error !== undefined) merged.error = patch.error;
      }
      next[idx] = merged;
    } else {
      const sanitized: Partial<JobView> & { id: string } = { ...patch };
      if (patch.status !== undefined) sanitized.status = normalizeJobStatus(patch.status);
      next[idx] = { ...existing, ...sanitized };
    }
  } else {
    const status = patch.status !== undefined ? normalizeJobStatus(patch.status) : 'running';
    next = [
      ...jobs,
      {
        title: patch.title ?? patch.id,
        percent: null,
        message: '',
        startedAt: new Date().toISOString(),
        ...patch,
        status,
      },
    ];
  }
  const finished = next.filter((j) => isTerminalJobStatus(j.status));
  if (finished.length > keepFinished) {
    const drop = new Set(finished.slice(0, finished.length - keepFinished).map((j) => j.id));
    next = next.filter((j) => !drop.has(j.id));
  }
  return next;
}

/* -------------------------------------------------------- Selection */

export type SelectionState = 'none' | 'some' | 'all';

export function selectionState(visible: readonly string[], selected: ReadonlySet<string>): SelectionState {
  if (visible.length === 0) return 'none';
  let count = 0;
  for (const id of visible) if (selected.has(id)) count += 1;
  if (count === 0) return 'none';
  return count === visible.length ? 'all' : 'some';
}

export function toggleAllVisible(visible: readonly string[], selected: ReadonlySet<string>): Set<string> {
  const next = new Set(selected);
  if (selectionState(visible, selected) === 'all') {
    for (const id of visible) next.delete(id);
  } else {
    for (const id of visible) next.add(id);
  }
  return next;
}

export function pruneSelection(selected: ReadonlySet<string>, valid: Iterable<string>): Set<string> {
  const validSet = new Set(valid);
  return new Set([...selected].filter((id) => validSet.has(id)));
}

/* ------------------------------------------------------ Partitions */

function matchesQuery(haystack: readonly (string | null | undefined)[], query: string): boolean {
  const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (terms.length === 0) return true;
  const text = haystack.filter(Boolean).join(' ').toLowerCase();
  return terms.every((t) => text.includes(t));
}

/** Stage-aware unique key matching ck-engine parse_stage_spec ("source/...", "images/...", "unpacked/...", "out/...", "work/..."). */
export function partitionEntryKey(p: Pick<PartitionEntry, 'inOutput' | 'fileName' | 'name' | 'stage'>): string {
  const leaf = p.fileName || p.name;
  switch (p.stage) {
    case 'source':
      return `source/${leaf}`;
    case 'images':
      return `images/${leaf}`;
    case 'unpacked':
      return `unpacked/${leaf}`;
    case 'output':
      return `out/${leaf}`;
    case 'work':
      return `work/${leaf}`;
    default:
      return `${p.inOutput ? 'out' : 'work'}/${leaf}`;
  }
}

export const PARTITION_STAGE_LABELS: Record<string, string> = {
  source: '源目录 source/',
  images: '镜像 images/',
  unpacked: '已解包 unpacked/',
  output: '输出 output/',
  work: '工作区',
};

const ZIP_ARCHIVE_EXTS = ['.zip', '.tgz', '.tar', '.tar.gz', '.tar.xz', '.tar.zst', '.tar.bz2', '.7z', '.ozip'];

/** Returns true if an entry is a packable partition image candidate for ROM ZIP packaging. */
export function isZipCandidate(p: PartitionEntry, projectName?: string | null): boolean {
  if (p.kind === 'directory' || p.kind === 'payload' || p.format === 'payload') return false;
  const lower = (p.fileName || p.name).toLowerCase();
  if (lower === 'payload.bin') return false;
  if (ZIP_ARCHIVE_EXTS.some((ext) => lower.endsWith(ext))) return false;
  if (projectName && lower === `${projectName.toLowerCase()}_rom.zip`) return false;
  return true;
}

/** Candidate files auto-selected in ROM ZIP packaging for layered, split, or single workspace structure. */
export function selectZipPreviewEntries(
  partitions: readonly PartitionEntry[],
  structure: ProjectStructure | null | undefined,
  projectName?: string | null,
): PartitionEntry[] {
  const hasLayered = partitions.some((p) => p.stage === 'source' || p.stage === 'images' || p.stage === 'unpacked');
  const mode: ProjectStructure = structure ?? (hasLayered ? 'layered' : partitions.some((p) => p.inOutput) ? 'split' : 'single');
  const dynamicSet = new Set<string>(DYNAMIC_PARTITION_NAMES);

  let selected: PartitionEntry[];
  if (mode === 'layered') {
    const seen = new Set<string>();
    const out: PartitionEntry[] = [];
    const pickStage = (pred: (p: PartitionEntry) => boolean): void => {
      for (const p of partitions) {
        if (!pred(p) || !isZipCandidate(p, projectName)) continue;
        const partKey = p.name.toLowerCase();
        if (!seen.has(partKey)) {
          seen.add(partKey);
          out.push(p);
        }
      }
    };
    pickStage((p) => p.stage === 'output' || p.inOutput);
    pickStage((p) => p.stage === 'images');
    pickStage((p) => (!p.stage || p.stage === 'work') && !p.inOutput);
    if (out.length === 0) {
      pickStage((p) => p.stage === 'source');
    }
    selected = out;
  } else {
    selected = partitions.filter((p) => {
      if (mode === 'split' ? !p.inOutput : p.inOutput) return false;
      return isZipCandidate(p, projectName);
    });
  }

  const hasSuper = selected.some((p) => (p.fileName || p.name).toLowerCase() === 'super.img');
  if (hasSuper) {
    selected = selected.filter((p) => !dynamicSet.has(stripSlotSuffix(p.name.toLowerCase())));
  }
  return selected;
}

export function filterPartitions(parts: readonly PartitionEntry[], query: string): PartitionEntry[] {
  return parts.filter((p) => matchesQuery([p.name, p.fileName, p.format, p.kind, p.fsTypeHint], query));
}

export type PartitionAction = 'unpack' | 'pack' | 'none';

export function partitionPrimaryAction(p: Pick<PartitionEntry, 'kind'>): PartitionAction {
  switch (p.kind) {
    case 'directory':
      return 'pack';
    case 'image':
    case 'super':
    case 'payload':
    case 'archive':
      return 'unpack';
    default:
      return 'none';
  }
}

export const PARTITION_KIND_LABELS: Record<PartitionEntry['kind'], string> = {
  image: '镜像',
  directory: '已解包目录',
  archive: '压缩包',
  super: '动态分区',
  payload: 'OTA 负载',
};

const FILESYSTEM_FORMATS = new Set(['erofs', 'ext4', 'f2fs', 'sparse']);

/** Images that can be placed inside a super (dynamic partition) image. */
export function isSuperCandidate(p: PartitionEntry): boolean {
  return p.kind === 'image' && FILESYSTEM_FORMATS.has(p.format);
}

export const DYNAMIC_PARTITION_NAMES = [
  'system',
  'system_ext',
  'product',
  'vendor',
  'odm',
  'mi_ext',
  'vendor_dlkm',
  'odm_dlkm',
  'system_dlkm',
] as const;

export function stripSlotSuffix(name: string): string {
  return name.replace(/_(a|b)$/, '');
}

export interface FormatBreakdown {
  format: string;
  bytes: number;
  count: number;
}

export function summarizeFormats(parts: readonly PartitionEntry[], maxGroups = 5): FormatBreakdown[] {
  const map = new Map<string, FormatBreakdown>();
  for (const p of parts) {
    const key = p.kind === 'directory' ? 'directory' : p.format;
    const row = map.get(key) ?? { format: key, bytes: 0, count: 0 };
    row.bytes += Math.max(0, p.sizeBytes || 0);
    row.count += 1;
    map.set(key, row);
  }
  const rows = [...map.values()].sort((a, b) => b.bytes - a.bytes || b.count - a.count);
  if (rows.length <= maxGroups) return rows;
  const head = rows.slice(0, maxGroups - 1);
  const rest = rows.slice(maxGroups - 1);
  head.push({
    format: 'other',
    bytes: rest.reduce((s, r) => s + r.bytes, 0),
    count: rest.reduce((s, r) => s + r.count, 0),
  });
  return head;
}

/** Suggested super size: each partition aligned to 1 MiB, doubled for A/B, plus metadata reserve. */
export function suggestSuperSize(sizes: readonly number[], slotMode: SlotMode): number {
  const sum = sizes.reduce((acc, s) => acc + alignUp(Math.max(0, s), MiB), 0);
  if (sum === 0) return 0;
  const slots = slotMode === 'ab' ? 2 : 1;
  const metadataReserve = 4 * MiB;
  return alignUp(sum * slots + metadataReserve, MiB);
}

/* ---------------------------------------------------------- Projects */

const INVALID_NAME_CHARS = /[\\/:*?"<>|\u0000-\u001f]/;

/** Returns an error message, or null when the project name is acceptable. */
export function validateProjectName(raw: string, existing: readonly string[] = []): string | null {
  const name = raw.trim();
  if (!name) return '项目名称不能为空';
  if (name.length > 64) return '项目名称不能超过 64 个字符';
  if (INVALID_NAME_CHARS.test(name)) return '项目名称不能包含 \\ / : * ? " < > | 等字符';
  if (name === '.' || name === '..' || name.endsWith('.')) return '项目名称不能以句点结尾';
  if (existing.some((n) => n.toLowerCase() === name.toLowerCase())) return '已存在同名项目';
  return null;
}

/* -------------------------------------------------------------- APKs */

export const APK_PARTITIONS = ['system', 'product', 'system_ext', 'vendor', 'odm', 'mi_ext'] as const;

export type ApkCategoryFilter = 'all' | 'priv-app' | 'app' | 'overlay';

export interface ApkFilter {
  partition: string;
  category: ApkCategoryFilter;
  query: string;
}

export function filterApks(apks: readonly ApkEntry[], filter: ApkFilter): ApkEntry[] {
  return apks.filter((a) => {
    if (filter.partition !== 'all' && a.partition !== filter.partition) return false;
    if (filter.category !== 'all' && a.category !== filter.category) return false;
    return matchesQuery([a.label, a.packageName, a.relPath, a.versionName], filter.query);
  });
}

export function countBy<T>(items: readonly T[], key: (item: T) => string): Record<string, number> {
  const out: Record<string, number> = {};
  for (const item of items) {
    const k = key(item);
    out[k] = (out[k] ?? 0) + 1;
  }
  return out;
}

export const APK_CATEGORY_LABELS: Record<ApkCategory, string> = {
  'priv-app': '特权应用',
  app: '系统应用',
  'data-app': '预装应用',
  overlay: '资源覆盖',
  other: '其他',
};

const PACKAGE_RE = /^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z0-9_]+)+$/;

export function isPackageName(value: string): boolean {
  return PACKAGE_RE.test(value);
}

/** Parses a debloat list in JSON (array / {packages}) or plain-text form. */
export function parseDebloatList(text: string): string[] {
  const trimmed = text.replace(/^\uFEFF/, '').trim();
  if (!trimmed) return [];
  let candidates: string[] = [];
  let parsedJson = false;
  if (trimmed.startsWith('[') || trimmed.startsWith('{')) {
    try {
      const data: unknown = JSON.parse(trimmed);
      parsedJson = true;
      let list: unknown[] = [];
      if (Array.isArray(data)) list = data;
      else if (data && typeof data === 'object') {
        const record = data as Record<string, unknown>;
        const inner = record.packages ?? record.apps ?? record.list;
        if (Array.isArray(inner)) list = inner;
      }
      for (const item of list) {
        if (typeof item === 'string') candidates.push(item.trim());
        else if (item && typeof item === 'object') {
          const rec = item as Record<string, unknown>;
          const value = rec.packageName ?? rec.package ?? rec.name;
          if (typeof value === 'string') candidates.push(value.trim());
        }
      }
    } catch {
      parsedJson = false;
    }
  }
  if (!parsedJson) {
    candidates = trimmed
      .split(/\r?\n/)
      .map((line) => line.replace(/(#|\/\/).*$/, '').trim())
      .filter(Boolean)
      .map((line) => line.split(/[\s,;]+/)[0] ?? '');
  }
  const seen = new Set<string>();
  const out: string[] = [];
  for (const c of candidates) {
    if (!isPackageName(c) || seen.has(c)) continue;
    seen.add(c);
    out.push(c);
  }
  return out;
}

export function serializeDebloatList(
  packages: readonly string[],
  format: 'json' | 'txt',
  meta: { project?: string | null; generatedAt?: string } = {},
): string {
  const generatedAt = meta.generatedAt ?? new Date().toISOString();
  if (format === 'json') {
    return `${JSON.stringify(
      { format: 'cervine-kitchen.debloat/1', project: meta.project ?? null, generatedAt, packages: [...packages] },
      null,
      2,
    )}\n`;
  }
  const header = ['# Cervine Kitchen debloat list', `# generated ${generatedAt}`];
  if (meta.project) header.push(`# project ${meta.project}`);
  return `${[...header, ...packages].join('\n')}\n`;
}

/* ------------------------------------------------------- Pack options */

export const DEFAULT_PACK_OPTIONS: Readonly<PackOptions> = Object.freeze({
  outputFormat: 'raw',
  fsConvert: false,
  originFs: 'ext4',
  targetFs: 'erofs',
  erofsCompression: 'lz4hc',
  erofsLevel: 9,
  erofsLegacyCompress: false,
  ext4Packer: 'mke2fs',
  ext4KeepOriginSize: false,
  f2fsReadOnly: false,
  f2fsCompress: false,
  brotliQuality: 4,
  datVersion: 4,
  utcTimestamp: null,
  patchFsConfig: true,
  patchFileContexts: true,
  removeSourceDir: false,
});

export const PACK_OUTPUT_FORMATS: readonly PackOutputFormat[] = ['raw', 'sparse', 'dat', 'br'];
export const FS_TYPES: readonly FsType[] = ['ext4', 'erofs', 'f2fs'];
export const EROFS_COMPRESSIONS: readonly ErofsCompression[] = ['lz4hc', 'lz4', 'lzma', 'zstd', 'deflate', 'none'];
export const EXT4_PACKERS: readonly Ext4Packer[] = ['mke2fs', 'make_ext4fs', 'builtin_resize'];

export interface LevelRange {
  min: number;
  max: number;
  fallback: number;
  enabled: boolean;
}

export function erofsLevelRange(algo: ErofsCompression): LevelRange {
  switch (algo) {
    case 'lz4hc':
      return { min: 0, max: 12, fallback: 9, enabled: true };
    case 'lzma':
      return { min: 0, max: 9, fallback: 6, enabled: true };
    case 'zstd':
      return { min: 1, max: 22, fallback: 3, enabled: true };
    case 'deflate':
      return { min: 0, max: 9, fallback: 6, enabled: true };
    default:
      return { min: 0, max: 0, fallback: 0, enabled: false };
  }
}

function pickEnum<T extends string>(value: unknown, allowed: readonly T[], fallback: T): T {
  return typeof value === 'string' && (allowed as readonly string[]).includes(value) ? (value as T) : fallback;
}

function pickBool(value: unknown, fallback: boolean): boolean {
  return typeof value === 'boolean' ? value : fallback;
}

export function clampInt(value: unknown, min: number, max: number, fallback: number): number {
  const n = typeof value === 'number' ? value : typeof value === 'string' ? Number(value) : Number.NaN;
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, Math.round(n)));
}

/** Validates persisted / user pack options against the contract enums and ranges. */
export function normalizePackOptions(raw: unknown): PackOptions {
  const r = raw && typeof raw === 'object' ? (raw as Record<string, unknown>) : {};
  const d = DEFAULT_PACK_OPTIONS;
  const erofsCompression = pickEnum(r.erofsCompression, EROFS_COMPRESSIONS, d.erofsCompression);
  const range = erofsLevelRange(erofsCompression);
  const ts = r.utcTimestamp;
  return {
    outputFormat: pickEnum(r.outputFormat, PACK_OUTPUT_FORMATS, d.outputFormat),
    fsConvert: pickBool(r.fsConvert, d.fsConvert),
    originFs: pickEnum(r.originFs, FS_TYPES, d.originFs),
    targetFs: pickEnum(r.targetFs, FS_TYPES, d.targetFs),
    erofsCompression,
    erofsLevel: range.enabled ? clampInt(r.erofsLevel, range.min, range.max, range.fallback) : 0,
    erofsLegacyCompress: pickBool(r.erofsLegacyCompress, d.erofsLegacyCompress),
    ext4Packer: pickEnum(r.ext4Packer, EXT4_PACKERS, d.ext4Packer),
    ext4KeepOriginSize: pickBool(r.ext4KeepOriginSize, d.ext4KeepOriginSize),
    f2fsReadOnly: pickBool(r.f2fsReadOnly, d.f2fsReadOnly),
    f2fsCompress: pickBool(r.f2fsCompress, d.f2fsCompress),
    brotliQuality: clampInt(r.brotliQuality, 0, 11, d.brotliQuality),
    datVersion: clampInt(r.datVersion, 1, 4, d.datVersion),
    utcTimestamp: typeof ts === 'number' && Number.isFinite(ts) && ts >= 0 ? Math.floor(ts) : null,
    patchFsConfig: pickBool(r.patchFsConfig, d.patchFsConfig),
    patchFileContexts: pickBool(r.patchFileContexts, d.patchFileContexts),
    removeSourceDir: pickBool(r.removeSourceDir, d.removeSourceDir),
  };
}

/* ------------------------------------------------------ Local storage */

export function readJson(storage: Storage | null | undefined, key: string): unknown {
  if (!storage) return null;
  try {
    const raw = storage.getItem(key);
    return raw ? (JSON.parse(raw) as unknown) : null;
  } catch {
    return null;
  }
}

export function writeJson(storage: Storage | null | undefined, key: string, value: unknown): void {
  if (!storage) return;
  try {
    storage.setItem(key, JSON.stringify(value));
  } catch {
    /* storage may be full or disabled; preferences are best-effort */
  }
}

export function safeStorage(): Storage | null {
  try {
    return typeof localStorage === 'undefined' ? null : localStorage;
  } catch {
    return null;
  }
}
