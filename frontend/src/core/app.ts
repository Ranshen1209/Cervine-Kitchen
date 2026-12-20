import { Api } from './api';
import { EventStream, type SocketFactory, type StreamState } from './events';
import { baseName, formatDuration } from './format';
import { IMPORT_FILTERS } from './sniff';
import { LogBuffer, normalizeJobStatus, Store, upsertJob, type JobView } from './state';
import type {
  HealthInfo,
  JobHandle,
  JobInfo,
  LogLevel,
  PartitionEntry,
  PickRequest,
  ProjectSummary,
  ServerEvent,
  Settings,
  ToolchainEntry,
  UpdateState,
  WorkspaceSummary,
} from './types';

export type TabId = 'overview' | 'projects' | 'packaging' | 'apks' | 'tools' | 'settings';

export const TAB_IDS: readonly TabId[] = ['overview', 'projects', 'packaging', 'apks', 'tools', 'settings'];

export type Tone = 'info' | 'success' | 'warning' | 'danger';

export type BackendState = 'unknown' | 'online' | 'offline';

export interface AppState {
  backend: BackendState;
  socket: StreamState;
  health: HealthInfo | null;
  update: UpdateState | null;
  settings: Settings | null;
  toolchains: ToolchainEntry[] | null;
  projects: ProjectSummary[];
  activeProject: string | null;
  summary: WorkspaceSummary | null;
  partitions: PartitionEntry[];
  workspaceLoading: boolean;
  workspaceRevision: number;
  jobs: JobView[];
  tab: TabId;
  drawerOpen: boolean;
}

export type Notifier = (message: string, tone?: Tone) => void;

function initialState(): AppState {
  return {
    backend: 'unknown',
    socket: 'closed',
    health: null,
    update: null,
    settings: null,
    toolchains: null,
    projects: [],
    activeProject: null,
    summary: null,
    partitions: [],
    workspaceLoading: false,
    workspaceRevision: 0,
    jobs: [],
    tab: 'overview',
    drawerOpen: false,
  };
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** Central controller: owns the store, the log ring and the event stream. */
export class AppController {
  readonly store = new Store<AppState>(initialState());
  readonly logs = new LogBuffer(2000);
  private stream: EventStream | null = null;
  private refreshing: Promise<void> | null = null;
  private updatePollTimer: ReturnType<typeof setInterval> | null = null;

  constructor(
    readonly api: Api,
    private readonly notify: Notifier,
    private readonly socketFactory?: SocketFactory,
  ) {}

  async start(): Promise<void> {
    this.log('info', 'Cervine Kitchen 工作台已启动');
    this.connectEvents();
    await this.refreshAll();
    if (this.store.get().backend === 'online') {
      void this.checkUpdates(true);
    }
  }

  /* ---------------------------------------------------------- Updater */

  async checkUpdates(silent = false): Promise<UpdateState | null> {
    try {
      const state = await this.api.updateCheck();
      this.store.set({ update: state });
      this.syncUpdatePolling(state);
      if (state.status === 'available' || state.status === 'ready') {
        const ver = state.latestVersion ? `v${state.latestVersion}` : '新版本';
        this.log('info', `发现 Cervine Kitchen 更新：${ver}`);
        this.notify(`发现新版本 ${ver}，可在“设置”中下载安装`, 'info');
      } else if (!silent && state.status === 'up_to_date') {
        this.notify(`当前已是最新版本 v${state.currentVersion}`, 'success');
      }
      return state;
    } catch (err) {
      if (!silent) this.reportError('检查更新失败', err);
      return null;
    }
  }

  async downloadUpdate(): Promise<void> {
    try {
      const state = await this.api.updateDownload();
      this.store.set({ update: state });
      this.syncUpdatePolling(state);
      this.log('info', `开始下载更新 ${state.fileName ?? ''}`);
    } catch (err) {
      this.reportError('启动更新下载失败', err);
    }
  }

  async cancelUpdateDownload(): Promise<void> {
    try {
      const state = await this.api.updateCancel();
      this.store.set({ update: state });
      this.syncUpdatePolling(state);
      this.notify('已取消更新下载', 'warning');
    } catch (err) {
      this.reportError('取消更新失败', err);
    }
  }

  async applyUpdate(): Promise<void> {
    try {
      const res = await this.api.updateApply();
      this.log('info', res.message);
      this.notify(res.message, 'success');
    } catch (err) {
      this.reportError('应用更新失败', err);
    }
  }

  private syncUpdatePolling(state: UpdateState): void {
    const active = state.status === 'downloading' || state.status === 'verifying';
    if (active && !this.updatePollTimer) {
      this.updatePollTimer = setInterval(() => {
        void this.api
          .updateStatus()
          .then((next) => {
            this.store.set({ update: next });
            if (next.status !== 'downloading' && next.status !== 'verifying') {
              this.stopUpdatePolling();
              if (next.status === 'ready') {
                this.notify('更新包已通过 SHA-256 校验，可立即安装', 'success');
              } else if (next.status === 'error' && next.error) {
                this.notify(`更新下载失败：${next.error}`, 'danger');
              }
            }
          })
          .catch(() => this.stopUpdatePolling());
      }, 400);
    } else if (!active) {
      this.stopUpdatePolling();
    }
  }

  private stopUpdatePolling(): void {
    if (this.updatePollTimer) {
      clearInterval(this.updatePollTimer);
      this.updatePollTimer = null;
    }
  }

  toast(message: string, tone: Tone = 'info'): void {
    this.notify(message, tone);
  }

  log(level: LogLevel, message: string, jobId: string | null = null, timestamp?: string): void {
    this.logs.push(level, message, { jobId, timestamp });
  }

  reportError(prefix: string, err: unknown): void {
    const text = `${prefix}：${errorText(err)}`;
    this.log('error', text);
    this.notify(text, 'danger');
  }

  /* ---------------------------------------------------------- Loading */

  refreshAll(): Promise<void> {
    if (this.refreshing) return this.refreshing;
    this.refreshing = this.doRefreshAll().finally(() => {
      this.refreshing = null;
    });
    return this.refreshing;
  }

  private async doRefreshAll(): Promise<void> {
    try {
      const health = await this.api.health();
      if (this.store.get().backend !== 'online') this.log('info', `已连接后端 v${health.version}（${health.platform} ${health.arch}）`);
      this.store.set({ health, backend: 'online' });
    } catch (err) {
      if (this.store.get().backend !== 'offline') this.log('warn', `后端不可用：${errorText(err)}`);
      this.store.set({ backend: 'offline' });
      return;
    }
    await Promise.all([this.refreshSettings(), this.refreshProjects(), this.syncJobs(), this.refreshToolchains()]);
    await this.refreshWorkspace();
  }

  async refreshSettings(): Promise<void> {
    try {
      this.store.set({ settings: await this.api.getSettings() });
    } catch (err) {
      this.reportError('读取设置失败', err);
    }
  }

  async refreshToolchains(): Promise<void> {
    try {
      const res = await this.api.toolchains();
      this.store.set({ toolchains: res.tools ?? [] });
    } catch (err) {
      this.store.set({ toolchains: [] });
      this.log('warn', `读取工具链失败：${errorText(err)}`);
    }
  }

  async refreshProjects(): Promise<void> {
    try {
      const res = await this.api.projects();
      this.store.set({ projects: res.projects ?? [], activeProject: res.activeProject ?? null });
    } catch (err) {
      this.reportError('读取项目列表失败', err);
    }
  }

  async refreshWorkspace(): Promise<void> {
    const name = this.store.get().activeProject;
    if (!name) {
      this.store.set((s) => ({ summary: null, partitions: [], workspaceLoading: false, workspaceRevision: s.workspaceRevision + 1 }));
      return;
    }
    this.store.set({ workspaceLoading: true });
    try {
      const [summary, parts] = await Promise.all([this.api.summary(name), this.api.partitions(name)]);
      if (this.store.get().activeProject !== name) return;
      this.store.set((s) => ({
        summary,
        partitions: parts.partitions ?? [],
        workspaceLoading: false,
        workspaceRevision: s.workspaceRevision + 1,
      }));
    } catch (err) {
      this.store.set({ workspaceLoading: false });
      this.reportError('读取工作区失败', err);
    }
  }

  async syncJobs(): Promise<void> {
    try {
      const res = await this.api.jobs();
      const items = [...(res.jobs ?? [])].reverse();
      this.store.set((s) => {
        let jobs = s.jobs;
        for (const info of items) {
          const view = jobFromInfo(info);
          if (view) jobs = upsertJob(jobs, view);
        }
        return { jobs };
      });
    } catch {
      /* job listing is optional; the event stream remains authoritative */
    }
  }

  async resyncState(): Promise<void> {
    await Promise.all([this.syncJobs(), this.refreshProjects()]);
    await this.refreshWorkspace();
  }

  /* --------------------------------------------------------- Projects */

  async selectProject(name: string): Promise<void> {
    if (name === this.store.get().activeProject) return;
    try {
      const res = await this.api.selectProject(name);
      this.store.set({ activeProject: res.activeProject, summary: null, partitions: [] });
      this.log('info', `已切换到项目“${res.activeProject}”`);
      await this.refreshWorkspace();
    } catch (err) {
      this.reportError('切换项目失败', err);
    }
  }

  requireProject(): string | null {
    const name = this.store.get().activeProject;
    if (!name) this.notify('请先在“项目与分区”中创建或选择一个项目', 'warning');
    return name;
  }

  /* ------------------------------------------------------------- Jobs */

  async submitJob(title: string, run: () => Promise<JobHandle>): Promise<string | null> {
    try {
      const { jobId } = await run();
      const known = this.store.get().jobs.some((j) => j.id === jobId);
      this.store.set((s) => ({
        jobs: upsertJob(s.jobs, known ? { id: jobId } : { id: jobId, title, status: 'running', message: '已提交' }),
        drawerOpen: true,
      }));
      this.log('info', `已提交任务：${title}`, jobId);
      this.notify(`已提交任务：${title}`, 'info');
      return jobId;
    } catch (err) {
      this.reportError(`${title}失败`, err);
      return null;
    }
  }

  async cancelJob(id: string): Promise<void> {
    try {
      await this.api.cancelJob(id);
      this.log('warn', '已请求取消任务', id);
    } catch (err) {
      this.reportError('取消任务失败', err);
    }
  }

  handleEvent(event: ServerEvent): void {
    switch (event.type) {
      case 'job_started':
        this.store.set((s) => ({
          jobs: upsertJob(s.jobs, {
            id: event.jobId,
            title: event.title,
            status: 'running',
            startedAt: event.startedAt,
            percent: null,
            message: '已开始',
          }),
          drawerOpen: true,
        }));
        this.log('info', `开始任务：${event.title}`, event.jobId, event.startedAt);
        break;
      case 'job_progress':
        this.store.set((s) => ({
          jobs: upsertJob(s.jobs, {
            id: event.jobId,
            percent: event.percent,
            message: event.message,
            step: event.step,
            totalSteps: event.totalSteps,
          }),
        }));
        break;
      case 'job_log':
        this.log(event.level, event.message, event.jobId, event.timestamp);
        break;
      case 'job_finished': {
        const job = this.store.get().jobs.find((j) => j.id === event.jobId);
        const title = job?.title ?? event.jobId;
        this.store.set((s) => ({
          jobs: upsertJob(s.jobs, {
            id: event.jobId,
            status: event.status,
            durationMs: event.durationMs,
            error: event.error,
            percent: event.status === 'completed' ? 100 : (job?.percent ?? null),
          }),
        }));
        const took = formatDuration(event.durationMs);
        if (event.status === 'completed') {
          this.log('info', `任务完成：${title}（耗时 ${took}）`, event.jobId);
          this.notify(`任务完成：${title}`, 'success');
        } else if (event.status === 'canceled') {
          this.log('warn', `任务已取消：${title}`, event.jobId);
          this.notify(`任务已取消：${title}`, 'warning');
        } else {
          this.log('error', `任务失败：${title}${event.error ? `，${event.error}` : ''}`, event.jobId);
          this.notify(`任务失败：${title}`, 'danger');
        }
        void this.refreshProjects().then(() => this.refreshWorkspace());
        break;
      }
      case 'workspace_changed':
        void this.refreshProjects().then(() => this.refreshWorkspace());
        break;
      case 'resync':
        this.log('warn', `实时事件流丢失 ${event.skipped} 条事件，正在重新同步任务与工作区`);
        void this.resyncState();
        break;
    }
  }

  private connectEvents(): void {
    if (typeof location === 'undefined' && !this.socketFactory) return;
    const url =
      typeof location !== 'undefined'
        ? `${location.protocol === 'https:' ? 'wss:' : 'ws:'}//${location.host}/ws/events`
        : 'ws://localhost/ws/events';
    this.stream = new EventStream(
      url,
      {
        onEvent: (ev) => this.handleEvent(ev),
        onState: (state) => {
          const prev = this.store.get().socket;
          this.store.set({ socket: state });
          if (state === 'open' && prev !== 'open') {
            this.log('info', '实时事件通道已连接');
            if (this.store.get().backend !== 'online') void this.refreshAll();
            else void this.resyncState();
          } else if (state === 'closed' && prev === 'open') {
            this.log('warn', '实时事件通道已断开，正在自动重连');
          }
        },
      },
      this.socketFactory,
    );
    this.stream.start();
  }

  /* -------------------------------------------------- Native helpers */

  async pick(req: PickRequest): Promise<string[]> {
    try {
      const res = await this.api.pick(req);
      return Array.isArray(res.paths) ? res.paths : [];
    } catch (err) {
      this.reportError('打开系统选择器失败', err);
      return [];
    }
  }

  async pickOne(req: PickRequest): Promise<string | null> {
    const paths = await this.pick(req);
    return paths[0] ?? null;
  }

  async openPath(path: string | null | undefined): Promise<void> {
    if (!path) {
      this.notify('路径不可用', 'warning');
      return;
    }
    try {
      await this.api.openPath(path);
    } catch (err) {
      this.reportError('打开路径失败', err);
    }
  }

  async windowAction(action: 'minimize' | 'maximize' | 'close' | 'drag'): Promise<void> {
    try {
      await this.api.windowAction(action);
    } catch (err) {
      if (action !== 'drag') this.reportError('窗口操作失败', err);
    }
  }

  async importSource(sourcePath: string): Promise<void> {
    const name = this.requireProject();
    if (!name) return;
    const autoUnpack = this.store.get().settings?.autoUnpack ?? false;
    await this.submitJob(`导入 ${baseName(sourcePath)}`, () => this.api.importRom(name, { sourcePath, autoUnpack }));
  }

  async pickAndImport(): Promise<void> {
    if (!this.requireProject()) return;
    const path = await this.pickOne({ kind: 'file', title: '选择 ROM、固件包或分区镜像', filters: IMPORT_FILTERS });
    if (path) await this.importSource(path);
  }
}

function jobFromInfo(info: JobInfo): (Partial<JobView> & { id: string }) | null {
  const id = info.id ?? info.jobId;
  if (!id) return null;
  const status = normalizeJobStatus(info.status);
  return {
    id,
    title: info.title ?? id,
    status,
    percent: typeof info.percent === 'number' ? info.percent : null,
    message: info.message ?? '',
    startedAt: info.startedAt ?? new Date().toISOString(),
    durationMs: typeof info.durationMs === 'number' ? info.durationMs : undefined,
    error: typeof info.error === 'string' ? info.error : undefined,
  };
}
