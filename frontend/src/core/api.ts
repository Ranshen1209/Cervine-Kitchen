import type {
  ApksResponse,
  ApplyUpdateResponse,
  ByteCalcRequest,
  ByteCalcResponse,
  ConvertRequest,
  FstabEditRequest,
  FstabEditResponse,
  HealthInfo,
  ImportRequest,
  InspectFileResponse,
  JobHandle,
  JobsResponse,
  MergeSparseRequest,
  MpkInspectResponse,
  OkResponse,
  PackRequest,
  PackSuperRequest,
  PackZipRequest,
  PartitionDetails,
  PartitionEntryQuery,
  PartitionsResponse,
  PatchMetadataRequest,
  PickRequest,
  PickResponse,
  ProjectResponse,
  ProjectsResponse,
  RemoveApksRequest,
  RemoveApksResponse,
  RestoreApksRequest,
  RestoreApksResponse,
  SelectProjectResponse,
  SelinuxAuditResponse,
  Settings,
  Te2CilResponse,
  ToolchainsResponse,
  TrimRawRequest,
  UnpackRequest,
  UpdateState,
  WindowAction,
  WorkspaceSummary,
} from './types';

export class ApiError extends Error {
  readonly status: number;
  readonly path: string;

  constructor(message: string, status: number, path: string) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.path = path;
  }
}

export type FetchLike = (input: string, init?: RequestInit) => Promise<Response>;

const enc = encodeURIComponent;

function partitionQuery(opts?: PartitionEntryQuery): string {
  if (!opts) return '';
  const params = new URLSearchParams();
  if (opts.exact !== undefined) params.set('exact', String(opts.exact));
  if (opts.inOutput !== undefined) params.set('inOutput', String(opts.inOutput));
  if (opts.stage) params.set('stage', opts.stage);
  const qs = params.toString();
  return qs ? `?${qs}` : '';
}

function extractErrorMessage(data: unknown): string | null {
  if (!data || typeof data !== 'object') return null;
  const record = data as Record<string, unknown>;
  const err = record.error;
  if (typeof err === 'string' && err.trim()) return err.trim();
  if (err && typeof err === 'object') {
    const nested = (err as Record<string, unknown>).message;
    if (typeof nested === 'string' && nested.trim()) return nested.trim();
  }
  const message = record.message;
  if (typeof message === 'string' && message.trim()) return message.trim();
  return null;
}

/** Typed client covering every endpoint in docs/API_CONTRACT.md. */
export class Api {
  private readonly base: string;
  private readonly fetchImpl: FetchLike;

  constructor(base = '', fetchImpl?: FetchLike) {
    this.base = base.replace(/\/+$/, '');
    this.fetchImpl = fetchImpl ?? ((input, init) => fetch(input, init));
  }

  private async request<R>(method: string, path: string, body?: unknown): Promise<R> {
    const headers: Record<string, string> = { Accept: 'application/json' };
    const init: RequestInit = { method, headers };
    if (body !== undefined) {
      headers['Content-Type'] = 'application/json';
      init.body = JSON.stringify(body);
    }
    let res: Response;
    try {
      res = await this.fetchImpl(this.base + path, init);
    } catch {
      throw new ApiError('无法连接 Cervine Kitchen 后端服务', 0, path);
    }
    const text = await res.text();
    let data: unknown = null;
    if (text) {
      try {
        data = JSON.parse(text);
      } catch {
        data = null;
      }
    }
    if (!res.ok) {
      throw new ApiError(extractErrorMessage(data) ?? `请求失败（HTTP ${res.status}）`, res.status, path);
    }
    return data as R;
  }

  /* 1. System & window */
  health(): Promise<HealthInfo> {
    return this.request('GET', '/api/health');
  }
  windowAction(action: WindowAction): Promise<OkResponse> {
    return this.request('POST', '/api/window/action', { action });
  }
  pick(req: PickRequest): Promise<PickResponse> {
    return this.request('POST', '/api/dialog/pick', req);
  }
  openPath(path: string): Promise<OkResponse> {
    return this.request('POST', '/api/shell/open-path', { path });
  }

  /* 1b. In-app updater */
  updateStatus(): Promise<UpdateState> {
    return this.request('GET', '/api/update/status');
  }
  updateCheck(): Promise<UpdateState> {
    return this.request('POST', '/api/update/check', {});
  }
  updateDownload(): Promise<UpdateState> {
    return this.request('POST', '/api/update/download', {});
  }
  updateCancel(): Promise<UpdateState> {
    return this.request('POST', '/api/update/cancel', {});
  }
  updateApply(): Promise<ApplyUpdateResponse> {
    return this.request('POST', '/api/update/apply', {});
  }

  /* 2. Settings & toolchain */
  getSettings(): Promise<Settings> {
    return this.request('GET', '/api/settings');
  }
  putSettings(patch: Partial<Settings>): Promise<Settings> {
    return this.request('PUT', '/api/settings', patch);
  }
  toolchains(): Promise<ToolchainsResponse> {
    return this.request('GET', '/api/toolchains');
  }

  /* 3. Projects & workspace */
  projects(): Promise<ProjectsResponse> {
    return this.request('GET', '/api/projects');
  }
  createProject(name: string): Promise<ProjectResponse> {
    return this.request('POST', '/api/projects', { name });
  }
  selectProject(name: string): Promise<SelectProjectResponse> {
    return this.request('POST', '/api/projects/select', { name });
  }
  renameProject(name: string, newName: string): Promise<ProjectResponse> {
    return this.request('POST', `/api/projects/${enc(name)}/rename`, { newName });
  }
  deleteProject(name: string): Promise<OkResponse> {
    return this.request('DELETE', `/api/projects/${enc(name)}`);
  }
  summary(name: string): Promise<WorkspaceSummary> {
    return this.request('GET', `/api/projects/${enc(name)}/summary`);
  }
  partitions(name: string): Promise<PartitionsResponse> {
    return this.request('GET', `/api/projects/${enc(name)}/partitions`);
  }
  partitionDetails(name: string, fileName: string, opts?: PartitionEntryQuery): Promise<PartitionDetails> {
    return this.request('GET', `/api/projects/${enc(name)}/partitions/${enc(fileName)}/details${partitionQuery(opts)}`);
  }
  deletePartition(name: string, fileName: string, opts?: PartitionEntryQuery): Promise<OkResponse> {
    return this.request('DELETE', `/api/projects/${enc(name)}/partitions/${enc(fileName)}${partitionQuery(opts)}`);
  }

  /* 4. ROM / partition operations */
  importRom(name: string, req: ImportRequest): Promise<JobHandle> {
    return this.request('POST', `/api/projects/${enc(name)}/import`, req);
  }
  unpack(name: string, req: UnpackRequest): Promise<JobHandle> {
    return this.request('POST', `/api/projects/${enc(name)}/unpack`, req);
  }
  pack(name: string, req: PackRequest): Promise<JobHandle> {
    return this.request('POST', `/api/projects/${enc(name)}/pack`, req);
  }
  convert(name: string, req: ConvertRequest): Promise<JobHandle> {
    return this.request('POST', `/api/projects/${enc(name)}/convert`, req);
  }
  packSuper(name: string, req: PackSuperRequest): Promise<JobHandle> {
    return this.request('POST', `/api/projects/${enc(name)}/pack-super`, req);
  }
  packZip(name: string, req: PackZipRequest): Promise<JobHandle> {
    return this.request('POST', `/api/projects/${enc(name)}/pack-zip`, req);
  }
  patchMetadata(name: string, req: PatchMetadataRequest): Promise<JobHandle> {
    return this.request('POST', `/api/projects/${enc(name)}/patch-metadata`, req);
  }

  /* 5. APK manager */
  apks(name: string): Promise<ApksResponse> {
    return this.request('GET', `/api/projects/${enc(name)}/apks`);
  }
  removeApks(name: string, req: RemoveApksRequest): Promise<RemoveApksResponse> {
    return this.request('POST', `/api/projects/${enc(name)}/apks/remove`, req);
  }
  restoreApks(name: string, req: RestoreApksRequest = {}): Promise<RestoreApksResponse> {
    return this.request('POST', `/api/projects/${enc(name)}/apks/restore`, req);
  }

  /* 6. Standalone utilities */
  inspectFile(path: string): Promise<InspectFileResponse> {
    return this.request('POST', '/api/tools/inspect-file', { path });
  }
  byteCalc(req: ByteCalcRequest): Promise<ByteCalcResponse> {
    return this.request('POST', '/api/tools/byte-calc', req);
  }
  mergeSparse(req: MergeSparseRequest): Promise<JobHandle> {
    return this.request('POST', '/api/tools/merge-sparse', req);
  }
  trimRaw(req: TrimRawRequest): Promise<JobHandle> {
    return this.request('POST', '/api/tools/trim-raw', req);
  }
  fstabEdit(req: FstabEditRequest): Promise<FstabEditResponse> {
    return this.request('POST', '/api/tools/fstab-edit', req);
  }
  selinuxAudit(avcLog: string): Promise<SelinuxAuditResponse> {
    return this.request('POST', '/api/tools/selinux-audit', { avcLog });
  }
  te2cil(teText: string): Promise<Te2CilResponse> {
    return this.request('POST', '/api/tools/te2cil', { teText });
  }
  mpkInspect(path: string): Promise<MpkInspectResponse> {
    return this.request('POST', '/api/tools/mpk-inspect', { path });
  }

  /* 7. Jobs */
  jobs(): Promise<JobsResponse> {
    return this.request('GET', '/api/jobs');
  }
  cancelJob(id: string): Promise<OkResponse> {
    return this.request('POST', `/api/jobs/${enc(id)}/cancel`);
  }
}
