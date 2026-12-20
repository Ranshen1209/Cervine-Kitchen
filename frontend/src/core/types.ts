/*
 * Cervine Kitchen HTTP & WebSocket contract types.
 * Source of truth: docs/API_CONTRACT.md (all JSON fields are camelCase).
 */

/* 1. System & window */

export interface HealthInfo {
  ok: boolean;
  version: string;
  platform: string;
  arch: string;
  frameless: boolean;
  workRoot: string;
}

export type WindowAction = 'minimize' | 'maximize' | 'close' | 'drag';

export type PickKind = 'file' | 'files' | 'folder' | 'save';

export interface PickFilter {
  name: string;
  extensions: string[];
}

export interface PickRequest {
  kind: PickKind;
  title?: string;
  filters?: PickFilter[];
  defaultName?: string;
}

export interface PickResponse {
  ok: boolean;
  paths: string[];
}

export interface OkResponse {
  ok: boolean;
}

export type UpdateStatus =
  | 'idle'
  | 'checking'
  | 'up_to_date'
  | 'available'
  | 'downloading'
  | 'verifying'
  | 'ready'
  | 'applying'
  | 'error'
  | 'unsupported';

export interface UpdateState {
  status: UpdateStatus;
  currentVersion: string;
  toolId: string;
  latestVersion: string | null;
  versionCode: number | null;
  fileName: string | null;
  downloadUrl: string | null;
  sha256: string | null;
  sizeBytes: number | null;
  releaseNotes: string | null;
  publishedAtUtc: string | null;
  minSupportedVersion: string | null;
  mandatory: boolean;
  downloadedBytes: number;
  totalBytes: number;
  progressPercent: number | null;
  downloadedPath: string | null;
  lastCheckedAt: string | null;
  error: string | null;
  canSelfRestart: boolean;
}

export interface ApplyUpdateResponse {
  ok: boolean;
  action: string;
  message: string;
  path?: string | null;
}

/* 2. Settings & toolchain */

export type ProjectStructure = 'layered' | 'single' | 'split';

export interface Settings {
  workRoot: string;
  projectStructure: ProjectStructure;
  autoUnpack: boolean;
  keepImportedArchive: boolean;
  selinuxPatch: boolean;
  threads: number;
  externalToolsDir: string;
  activeProject: string | null;
}

export interface ToolchainEntry {
  name: string;
  available: boolean;
  builtin: boolean;
  path?: string | null;
  version?: string | null;
}

export interface ToolchainsResponse {
  tools: ToolchainEntry[];
}

/* 3. Projects & workspace */

export interface ProjectSummary {
  name: string;
  path: string;
  sourcePath?: string;
  imagesPath?: string;
  unpackedPath?: string;
  outputPath: string;
  distPath?: string;
  partitionCount: number;
  unpackedCount: number;
  totalBytes: number;
  modifiedAt: string;
}

export interface ProjectsResponse {
  activeProject: string | null;
  projects: ProjectSummary[];
}

export interface ProjectResponse {
  project: ProjectSummary;
}

export interface SelectProjectResponse {
  activeProject: string;
}

export interface DeviceProfile {
  brand: string | null;
  manufacturer: string | null;
  model: string | null;
  marketName: string | null;
  device: string | null;
  androidVersion: string | null;
  sdkVersion: string | null;
  osVersion: string | null;
  incremental: string | null;
  securityPatch: string | null;
  buildDate: string | null;
  abi: string | null;
  fingerprint: string | null;
}

export type PartitionKind = 'image' | 'directory' | 'archive' | 'super' | 'payload';

export type PartitionFormat =
  | 'erofs'
  | 'ext4'
  | 'sparse'
  | 'f2fs'
  | 'boot'
  | 'vendor_boot'
  | 'dtbo'
  | 'super'
  | 'payload'
  | 'dat'
  | 'br'
  | 'zstd'
  | 'logo'
  | 'vbmeta'
  | 'gpt'
  | 'unknown';

export interface PartitionEntry {
  name: string;
  fileName: string;
  path: string;
  kind: PartitionKind;
  format: PartitionFormat;
  sizeBytes: number;
  hasFsConfig: boolean;
  hasFileContexts: boolean;
  fsTypeHint: string | null;
  inOutput: boolean;
  stage?: string;
}

export interface WorkspaceSummary {
  project: string;
  workPath: string;
  sourcePath?: string;
  imagesPath?: string;
  unpackedPath?: string;
  outputPath: string;
  distPath?: string;
  totalBytes: number;
  fileCount: number;
  dirCount: number;
  device: DeviceProfile;
  partitions: PartitionEntry[];
}

export interface PartitionsResponse {
  partitions: PartitionEntry[];
}

export interface KeyValueRow {
  key: string;
  value: string;
}

export interface PartitionEntryQuery {
  inOutput?: boolean;
  exact?: boolean;
  stage?: string;
}

export interface PartitionDetails {
  name: string;
  format: string;
  sizeBytes: number;
  sections: { title: string; rows: KeyValueRow[] }[];
}

/* 4. ROM / partition operations (async jobs) */

export interface JobHandle {
  jobId: string;
}

export interface ImportRequest {
  sourcePath: string;
  autoUnpack?: boolean;
  keepSourceArchive?: boolean;
}

export type UnpackSourceKind = 'auto' | 'payload' | 'super' | 'update_app';

export interface UnpackRequest {
  partitions: string[];
  sourceKind?: UnpackSourceKind;
  deleteSource?: boolean;
}

export type PackOutputFormat = 'raw' | 'sparse' | 'dat' | 'br';
export type FsType = 'ext4' | 'erofs' | 'f2fs';
export type ErofsCompression = 'lz4hc' | 'lz4' | 'lzma' | 'zstd' | 'deflate' | 'none';
export type Ext4Packer = 'mke2fs' | 'make_ext4fs' | 'builtin_resize';

export interface PackOptions {
  outputFormat: PackOutputFormat;
  fsConvert: boolean;
  originFs: FsType;
  targetFs: FsType;
  erofsCompression: ErofsCompression;
  erofsLevel: number;
  erofsLegacyCompress: boolean;
  ext4Packer: Ext4Packer;
  ext4KeepOriginSize: boolean;
  f2fsReadOnly: boolean;
  f2fsCompress: boolean;
  brotliQuality: number;
  datVersion: number;
  utcTimestamp: number | null;
  patchFsConfig: boolean;
  patchFileContexts: boolean;
  removeSourceDir: boolean;
}

export interface PackRequest extends PackOptions {
  partitions: string[];
}

export type ConvertSrcFormat = 'auto' | 'raw' | 'sparse' | 'dat' | 'br' | 'zstd';
export type ConvertDstFormat = 'raw' | 'sparse' | 'dat' | 'br' | 'zstd';

export interface ConvertRequest {
  files: string[];
  srcFormat: ConvertSrcFormat;
  dstFormat: ConvertDstFormat;
  brotliQuality: number;
  zstdLevel: number;
  datVersion: number;
  deleteSource: boolean;
}

export type SlotMode = 'a_only' | 'virtual_ab' | 'ab';

export interface PackSuperRequest {
  partitions: string[];
  groupName: string;
  blockDeviceName: string;
  superSizeBytes: number;
  slotMode: SlotMode;
  sparse: boolean;
  readonly: boolean;
  deleteSource: boolean;
}

export interface PackZipRequest {
  outputPath?: string;
  hybridMode: boolean;
  deviceCode?: string;
  zstdThresholdMb?: number;
  images?: string[];
}

export interface PatchMetadataRequest {
  partitions: string[];
  patchFsConfig: boolean;
  patchFileContexts: boolean;
}

/* 5. APK manager */

export type ApkCategory = 'priv-app' | 'app' | 'data-app' | 'overlay' | 'other';

export interface ApkEntry {
  id: string;
  packageName: string;
  label: string;
  versionName: string;
  versionCode: number;
  minSdk: number;
  targetSdk: number;
  partition: string;
  category: ApkCategory;
  relPath: string;
  sizeBytes: number;
  iconDataUrl: string | null;
}

export interface ApksResponse {
  apks: ApkEntry[];
  backupCount: number;
}

export interface RemoveApksRequest {
  relPaths: string[];
  backup: boolean;
}

export interface RemoveApksResponse {
  removed: number;
  backupCount: number;
}

export interface RestoreApksRequest {
  relPaths?: string[];
}

export interface RestoreApksResponse {
  restored: number;
  backupCount: number;
}

/* 6. Standalone utilities */

export interface InspectFileResponse {
  path: string;
  fileName: string;
  sizeBytes: number;
  format: string;
  sha256?: string;
  details: KeyValueRow[];
}

export type ByteUnit = 'B' | 'KB' | 'MB' | 'GB' | 'KiB' | 'MiB' | 'GiB' | 'sectors512' | 'blocks4k';

export interface ByteCalcRequest {
  value: string;
  unit: ByteUnit;
}

export interface ByteCalcResponse {
  bytes: number;
  aligned4k: number;
  aligned1m: number;
  hex: string;
  formatted: { unit: string; value: string }[];
}

export interface MergeSparseRequest {
  inputPaths: string[];
  outputPath: string;
  deleteSource?: boolean;
}

export interface TrimRawRequest {
  inputPath: string;
  outputPath?: string;
  alignBytes?: number;
}

export type FstabMode = 'inspect' | 'strip_avb' | 'strip_encryption';

export interface FstabEditRequest {
  path: string;
  mode: FstabMode;
  dryRun: boolean;
}

export interface FstabEditResponse {
  changedLines: number;
  preview: string;
}

export interface SelinuxAuditResponse {
  teRules: string;
  cilRules: string;
  ruleCount: number;
}

export interface Te2CilResponse {
  cilText: string;
}

export interface MpkEntry {
  name: string;
  sizeBytes: number;
  compressedBytes: number | null;
}

export interface MpkInspectResponse {
  entries: MpkEntry[];
}

/* 7. Jobs & real-time events */

export type JobStatus = 'queued' | 'running' | 'completed' | 'succeeded' | 'failed' | 'canceled';

export interface JobInfo {
  id?: string;
  jobId?: string;
  title?: string;
  status?: JobStatus | string;
  percent?: number | null;
  message?: string;
  startedAt?: string;
  finishedAt?: string;
  durationMs?: number;
  error?: string;
}

export interface JobsResponse {
  jobs: JobInfo[];
}

export type LogLevel = 'info' | 'warn' | 'error' | 'debug';

export interface JobStartedEvent {
  type: 'job_started';
  jobId: string;
  title: string;
  startedAt: string;
}

export interface JobProgressEvent {
  type: 'job_progress';
  jobId: string;
  percent: number | null;
  message: string;
  step?: number;
  totalSteps?: number;
}

export interface JobLogEvent {
  type: 'job_log';
  jobId: string | null;
  level: LogLevel;
  message: string;
  timestamp: string;
}

export interface JobFinishedEvent {
  type: 'job_finished';
  jobId: string;
  status: 'completed' | 'failed' | 'canceled';
  durationMs: number;
  error?: string;
}

export interface WorkspaceChangedEvent {
  type: 'workspace_changed';
  project: string | null;
}

export interface ResyncEvent {
  type: 'resync';
  skipped: number;
}

export type ServerEvent =
  | JobStartedEvent
  | JobProgressEvent
  | JobLogEvent
  | JobFinishedEvent
  | WorkspaceChangedEvent
  | ResyncEvent;
