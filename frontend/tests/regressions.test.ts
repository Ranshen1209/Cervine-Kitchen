// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { Api, type FetchLike } from '../src/core/api';
import { AppController } from '../src/core/app';
import { parseServerEvent, type SocketFactory } from '../src/core/events';
import { MiB } from '../src/core/format';
import { partitionEntryKey, selectZipPreviewEntries, upsertJob } from '../src/core/state';
import type { ApkEntry, PartitionEntry, Settings } from '../src/core/types';
import { createApksView } from '../src/views/apks';
import type { ViewContext } from '../src/views/context';
import { createPackagingView } from '../src/views/packaging';
import { createProjectsView } from '../src/views/projects';
import { createToolsView } from '../src/views/tools';

interface RecordedCall {
  url: string;
  method: string;
  body: unknown;
}

function jsonResponse(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), { status, headers: { 'Content-Type': 'application/json' } });
}

function makePart(over: Partial<PartitionEntry>): PartitionEntry {
  return {
    name: 'system',
    fileName: 'system.img',
    path: '/work/demo/system.img',
    kind: 'image',
    format: 'erofs',
    sizeBytes: 10 * MiB,
    hasFsConfig: false,
    hasFileContexts: false,
    fsTypeHint: null,
    inOutput: false,
    ...over,
  };
}

function makeApk(over: Partial<ApkEntry>): ApkEntry {
  return {
    id: 'apk-1',
    packageName: 'com.example.app',
    label: 'Example',
    versionName: '1.0',
    versionCode: 1,
    minSdk: 30,
    targetSdk: 35,
    partition: 'system',
    category: 'app',
    relPath: 'system/app/Example/Example.apk',
    sizeBytes: 2 * MiB,
    iconDataUrl: null,
    ...over,
  };
}

function makeSettings(over: Partial<Settings> = {}): Settings {
  return {
    workRoot: '/work',
    projectStructure: 'single',
    autoUnpack: false,
    keepImportedArchive: false,
    selinuxPatch: true,
    threads: 4,
    externalToolsDir: '',
    activeProject: 'demo',
    ...over,
  };
}

function flushMicrotasks(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

function makeFakeApp(handler: (url: string, init?: RequestInit) => Promise<Response> | Response, socketFactory?: SocketFactory) {
  const calls: RecordedCall[] = [];
  const fetchImpl: FetchLike = async (url, init) => {
    const rawBody = typeof init?.body === 'string' ? JSON.parse(init.body) : undefined;
    calls.push({ url, method: init?.method ?? 'GET', body: rawBody });
    return await handler(url, init);
  };
  const app = new AppController(new Api('', fetchImpl), () => undefined, socketFactory);
  const ctx: ViewContext = { app, theme: {} as ViewContext['theme'], switchTab: () => undefined };
  return { app, ctx, calls };
}

let origShowModal: (() => void) | undefined;
let origHidePopover: (() => void) | undefined;

beforeEach(() => {
  localStorage.clear();
  document.body.replaceChildren();
  origShowModal = HTMLDialogElement.prototype.showModal;
  HTMLDialogElement.prototype.showModal = function showModalStub(this: HTMLDialogElement) {
    this.setAttribute('open', '');
  };
  origHidePopover = HTMLElement.prototype.hidePopover;
  HTMLElement.prototype.hidePopover = function hidePopoverStub() {
    /* noop in jsdom */
  };
});

afterEach(() => {
  if (origShowModal) HTMLDialogElement.prototype.showModal = origShowModal;
  if (origHidePopover) HTMLElement.prototype.hidePopover = origHidePopover;
  document.body.replaceChildren();
});

describe('projects view: exact single-row inspect and delete', () => {
  it('passes fileName with exact=true and inOutput for single-row inspect and delete, without colliding rows', async () => {
    const { app, ctx, calls } = makeFakeApp((url) => {
      if (url.includes('/details')) {
        return jsonResponse({ name: 'system', format: 'erofs', sizeBytes: 10 * MiB, sections: [] });
      }
      if (url.endsWith('/summary')) {
        return jsonResponse({
          project: 'demo',
          workPath: '/w/demo',
          outputPath: '/w/demo/output',
          totalBytes: 0,
          fileCount: 0,
          dirCount: 0,
          device: {},
          partitions: [],
        });
      }
      if (url.endsWith('/partitions')) return jsonResponse({ partitions: [] });
      return jsonResponse({ ok: true });
    });

    const workImg = makePart({ name: 'system', fileName: 'system.img', path: '/w/demo/system.img', inOutput: false });
    const workDir = makePart({ name: 'system', fileName: 'system', path: '/w/demo/system', kind: 'directory', inOutput: false });
    const outImg = makePart({ name: 'system', fileName: 'system.img', path: '/w/demo/output/system.img', inOutput: true });

    app.store.set({ backend: 'online', activeProject: 'demo', partitions: [workImg, workDir, outImg] });
    const view = createProjectsView(ctx);
    document.body.append(view.root);

    const rows = [...view.root.querySelectorAll<HTMLTableRowElement>('tbody tr')];
    expect(rows.length).toBe(3);

    // Selecting work/system.img selects ONLY that row, not work/system or out/system.img
    const workImgCheck = rows[0]!.querySelector<HTMLInputElement>('input.cv-check')!;
    workImgCheck.checked = true;
    workImgCheck.dispatchEvent(new Event('change'));
    expect(rows[0]!.classList.contains('is-selected')).toBe(true);
    expect(rows[1]!.classList.contains('is-selected')).toBe(false);
    expect(rows[2]!.classList.contains('is-selected')).toBe(false);

    // Clicking inspect on output/system.img passes fileName + exact=true + inOutput=true
    const outInspectBtn = rows[2]!.querySelector<HTMLButtonElement>('button[title="查看 system.img 详情"]')!;
    outInspectBtn.click();
    await flushMicrotasks();
    const inspectDialog = document.body.querySelector<HTMLDialogElement>('dialog.cv-dialog');
    expect(inspectDialog).not.toBeNull();
    inspectDialog!.returnValue = 'cancel';
    inspectDialog!.dispatchEvent(new Event('close'));
    await flushMicrotasks();

    const inspectCall = calls.find((c) => c.method === 'GET' && c.url.includes('/details'));
    expect(inspectCall?.url).toBe('/api/projects/demo/partitions/system.img/details?exact=true&inOutput=true');

    // Clicking delete on work/system.img passes fileName + exact=true + inOutput=false
    const workDelBtn = rows[0]!.querySelector<HTMLButtonElement>('button[title="删除 system.img"]')!;
    workDelBtn.click();
    await flushMicrotasks();
    const confirmDlg = document.body.querySelector<HTMLDialogElement>('dialog.cv-dialog');
    expect(confirmDlg).not.toBeNull();
    confirmDlg!.returnValue = 'confirm';
    confirmDlg!.dispatchEvent(new Event('close'));
    await flushMicrotasks();

    const delCall = calls.find((c) => c.method === 'DELETE');
    expect(delCall?.url).toBe('/api/projects/demo/partitions/system.img?exact=true&inOutput=false');
  });
});

describe('packaging view: split-mode unique keys and single-mode ZIP preview', () => {
  it('uses unique location keys for superList and convertList without size or selection collisions', async () => {
    const { app, ctx, calls } = makeFakeApp(() => jsonResponse({ jobId: 'job-pack-1' }));

    const workSystem = makePart({ name: 'system', fileName: 'system.img', sizeBytes: 10 * MiB, inOutput: false });
    const outSystem = makePart({ name: 'system', fileName: 'system.img', sizeBytes: 20 * MiB, inOutput: true });
    const workVendor = makePart({ name: 'vendor', fileName: 'vendor.img', sizeBytes: 5 * MiB, inOutput: false });

    expect(partitionEntryKey(workSystem)).toBe('work/system.img');
    expect(partitionEntryKey(outSystem)).toBe('out/system.img');

    app.store.set({
      backend: 'online',
      activeProject: 'demo',
      settings: makeSettings({ projectStructure: 'split' }),
      partitions: [workSystem, outSystem, workVendor],
    });
    const view = createPackagingView(ctx);
    document.body.append(view.root);

    const superSection = view.root.querySelector('[aria-label="Super 动态分区打包"]')!;
    const superItems = [...superSection.querySelectorAll<HTMLLabelElement>('.ck-check-item')];
    expect(superItems.map((el) => el.dataset.key)).toEqual(['work/system.img', 'out/system.img', 'work/vendor.img']);

    // Preset picks out/system.img (20 MiB) + work/vendor.img (5 MiB) = 25 MiB, NOT duplicate work/system.img
    const superChecks = superItems.map((el) => el.querySelector<HTMLInputElement>('input.cv-check')!);
    expect(superChecks.map((cb) => cb.checked)).toEqual([false, true, true]);
    expect(superSection.querySelector('.ck-card-foot-text')?.textContent).toContain('已选 2 个分区');
    expect(superSection.querySelector('.ck-card-foot-text')?.textContent).toContain('25.00 MiB');

    // Switch selection to work/system.img only (10 MiB) and submit super
    superChecks[1]!.checked = false;
    superChecks[1]!.dispatchEvent(new Event('change'));
    superChecks[2]!.checked = false;
    superChecks[2]!.dispatchEvent(new Event('change'));
    superChecks[0]!.checked = true;
    superChecks[0]!.dispatchEvent(new Event('change'));
    expect(superSection.querySelector('.ck-card-foot-text')?.textContent).toContain('已选 1 个分区');
    expect(superSection.querySelector('.ck-card-foot-text')?.textContent).toContain('10.00 MiB');

    const superBtn = superSection.querySelector<HTMLButtonElement>('footer button')!;
    superBtn.click();
    await flushMicrotasks();

    const superCall = calls.find((c) => c.url === '/api/projects/demo/pack-super');
    expect((superCall?.body as { partitions: string[] }).partitions).toEqual(['work/system.img']);

    // Convert list independently selects out/system.img and passes explicit out/system.img
    const convertSection = view.root.querySelector('[aria-label="镜像格式批量转换"]')!;
    const convertOutCb = convertSection.querySelector<HTMLInputElement>('.ck-check-item[data-key="out/system.img"] input.cv-check')!;
    convertOutCb.checked = true;
    convertOutCb.dispatchEvent(new Event('change'));
    convertSection.querySelector<HTMLButtonElement>('footer button')!.click();
    await flushMicrotasks();

    const convertCall = calls.find((c) => c.url === '/api/projects/demo/convert');
    expect((convertCall?.body as { files: string[] }).files).toEqual(['out/system.img']);
  });

  it('computes ROM ZIP preview from workspace packable files in single mode and output files in split mode', () => {
    const singleParts: PartitionEntry[] = [
      makePart({ name: 'system', fileName: 'system.img', kind: 'image', sizeBytes: 2 * MiB, inOutput: false }),
      makePart({ name: 'boot', fileName: 'boot.img', kind: 'image', format: 'boot', sizeBytes: 1 * MiB, inOutput: false }),
      makePart({ name: 'system', fileName: 'system', kind: 'directory', format: 'erofs', sizeBytes: 5 * MiB, inOutput: false }),
      makePart({ name: 'payload', fileName: 'payload.bin', kind: 'payload', format: 'payload', sizeBytes: 10 * MiB, inOutput: false }),
      makePart({ name: 'demo_rom', fileName: 'demo_rom.zip', kind: 'archive', format: 'unknown', sizeBytes: 3 * MiB, inOutput: false }),
    ];

    const previewSingle = selectZipPreviewEntries(singleParts, 'single', 'demo');
    expect(previewSingle.map((p) => p.fileName)).toEqual(['system.img', 'boot.img']);

    const { app, ctx } = makeFakeApp(() => jsonResponse({ ok: true }));
    app.store.set({
      backend: 'online',
      activeProject: 'demo',
      settings: makeSettings({ projectStructure: 'single' }),
      partitions: singleParts,
    });
    const view = createPackagingView(ctx);
    const zipText = view.root.querySelector('.ck-zip-stats')?.textContent ?? '';
    expect(zipText).toContain('2 个');
    expect(zipText).toContain('3.00 MiB');

    // Switch to split mode: only inOutput=true packable entries count
    const splitParts: PartitionEntry[] = [
      ...singleParts,
      makePart({ name: 'super', fileName: 'super.img', kind: 'super', format: 'super', sizeBytes: 4 * MiB, inOutput: true }),
    ];
    app.store.set({
      settings: makeSettings({ projectStructure: 'split' }),
      partitions: splitParts,
    });
    const splitZipText = view.root.querySelector('.ck-zip-stats')?.textContent ?? '';
    expect(splitZipText).toContain('1 个');
    expect(splitZipText).toContain('4.00 MiB');

    // Layered mode: prefers output/ over images/, auto-skips logical system/vendor when super.img exists
    const layeredParts: PartitionEntry[] = [
      makePart({ name: 'payload', fileName: 'payload.bin', kind: 'payload', format: 'payload', stage: 'source', sizeBytes: 50 * MiB }),
      makePart({ name: 'boot', fileName: 'boot.img', kind: 'image', format: 'boot', stage: 'images', sizeBytes: 2 * MiB }),
      makePart({ name: 'boot', fileName: 'boot.img', kind: 'image', format: 'boot', stage: 'output', inOutput: true, sizeBytes: 3 * MiB }),
      makePart({ name: 'system', fileName: 'system.img', kind: 'image', format: 'erofs', stage: 'images', sizeBytes: 10 * MiB }),
      makePart({ name: 'super', fileName: 'super.img', kind: 'super', format: 'super', stage: 'output', inOutput: true, sizeBytes: 20 * MiB }),
    ];
    const previewLayered = selectZipPreviewEntries(layeredParts, 'layered', 'demo');
    expect(previewLayered.map(partitionEntryKey)).toEqual(['out/boot.img', 'out/super.img']);
  });
});

describe('apks view: stale response race protection on project switch', () => {
  it('clears list immediately on project switch and ignores late Project A responses and rejections', async () => {
    const resolvers = new Map<string, { resolve: (res: Response) => void; reject: (err: unknown) => void }>();

    const { app, ctx } = makeFakeApp((url) => {
      return new Promise<Response>((resolve, reject) => {
        resolvers.set(url, { resolve, reject });
      });
    });

    app.store.set({ backend: 'online', activeProject: 'projA', tab: 'apks' });
    const view = createApksView(ctx);
    document.body.append(view.root);

    // Request for projA is in flight
    expect(resolvers.has('/api/projects/projA/apks')).toBe(true);

    // Switch to projB before projA responds
    app.store.set({ activeProject: 'projB' });
    expect(resolvers.has('/api/projects/projB/apks')).toBe(true);

    // projB resolves first
    resolvers.get('/api/projects/projB/apks')!.resolve(
      jsonResponse({
        apks: [makeApk({ id: 'b1', packageName: 'com.projb.good', label: 'GoodB', relPath: 'system/app/GoodB/GoodB.apk' })],
        backupCount: 2,
      }),
    );
    await flushMicrotasks();

    expect(view.root.textContent).toContain('com.projb.good');
    expect(view.root.textContent).not.toContain('com.proja.stale');

    // Late projA response arrives -> MUST be ignored!
    resolvers.get('/api/projects/projA/apks')!.resolve(
      jsonResponse({
        apks: [makeApk({ id: 'a1', packageName: 'com.proja.stale', label: 'StaleA', relPath: 'system/app/StaleA/StaleA.apk' })],
        backupCount: 99,
      }),
    );
    await flushMicrotasks();

    expect(view.root.textContent).toContain('com.projb.good');
    expect(view.root.textContent).not.toContain('com.proja.stale');
    expect(view.root.querySelector('.cv-pill-count')?.textContent).not.toBe('99');

    // Select an APK on projB, then switch to projC -> selection & rows clear immediately
    const rowCb = view.root.querySelector<HTMLInputElement>('tbody input.cv-check')!;
    rowCb.checked = true;
    rowCb.dispatchEvent(new Event('change'));
    expect(view.root.querySelector<HTMLButtonElement>('button.cv-btn-danger')?.disabled).toBe(false);

    app.store.set({ activeProject: 'projC' });
    expect(view.root.textContent).not.toContain('com.projb.good');
    expect(view.root.querySelector<HTMLButtonElement>('button.cv-btn-danger')?.disabled).toBe(true);

    // Switch again to projD while projC is pending; reject projC after projD resolves
    app.store.set({ activeProject: 'projD' });
    resolvers.get('/api/projects/projD/apks')!.resolve(
      jsonResponse({
        apks: [makeApk({ id: 'd1', packageName: 'com.projd.ok', label: 'OkD', relPath: 'system/app/OkD/OkD.apk' })],
        backupCount: 0,
      }),
    );
    await flushMicrotasks();
    resolvers.get('/api/projects/projC/apks')!.reject(new Error('late network error'));
    await flushMicrotasks();

    expect(view.root.textContent).toContain('com.projd.ok');
    expect(view.root.textContent).not.toContain('扫描应用失败');
  });
});

describe('jobs & events: terminal state non-regression and WebSocket resync', () => {
  it('parses resync event and never regresses terminal job states back to running or queued', async () => {
    expect(parseServerEvent('{"type":"resync","skipped":17}')).toEqual({ type: 'resync', skipped: 17 });

    // Unit check on upsertJob for completed, succeeded, failed, canceled
    for (const terminal of ['completed', 'failed', 'canceled'] as const) {
      let jobs = upsertJob([], { id: 'j1', title: 'Pack', status: terminal, percent: terminal === 'completed' ? 100 : 40, message: 'done' });
      jobs = upsertJob(jobs, { id: 'j1', title: 'Pack', status: 'running', percent: 15, message: 'stale running' });
      expect(jobs[0]?.status).toBe(terminal);
      expect(jobs[0]?.message).toBe('done');
    }

    // Succeeded normalizes to completed and resists queued/running regression
    let fromSucceeded = upsertJob([], { id: 'j2', status: 'succeeded' as never, percent: 100 });
    expect(fromSucceeded[0]?.status).toBe('completed');
    fromSucceeded = upsertJob(fromSucceeded, { id: 'j2', status: 'queued' as never, percent: 0 });
    expect(fromSucceeded[0]?.status).toBe('completed');
    expect(fromSucceeded[0]?.percent).toBe(100);

    // End-to-end race: slow /api/jobs snapshot arrives after WS job_finished
    let resolveJobs!: (res: Response) => void;
    const { app, calls } = makeFakeApp((url) => {
      if (url === '/api/jobs') {
        return new Promise<Response>((resolve) => {
          resolveJobs = resolve;
        });
      }
      if (url === '/api/projects') return jsonResponse({ activeProject: 'demo', projects: [] });
      if (url === '/api/projects/demo/summary') {
        return jsonResponse({ project: 'demo', workPath: '/w/demo', outputPath: '/w/demo', totalBytes: 0, fileCount: 0, dirCount: 0, device: {}, partitions: [] });
      }
      if (url === '/api/projects/demo/partitions') return jsonResponse({ partitions: [] });
      return jsonResponse({ ok: true });
    });

    app.store.set({ backend: 'online', activeProject: 'demo' });
    app.handleEvent({ type: 'job_started', jobId: 'j-race', title: 'Unpack', startedAt: '2026-12-20T00:00:00Z' });

    const syncPromise = app.syncJobs();
    // Job finishes via WebSocket while /api/jobs snapshot is still in flight
    app.handleEvent({ type: 'job_finished', jobId: 'j-race', status: 'completed', durationMs: 420 });
    expect(app.store.get().jobs.find((j) => j.id === 'j-race')?.status).toBe('completed');

    // Now the stale snapshot arrives claiming j-race is still running
    resolveJobs(
      jsonResponse({
        jobs: [{ jobId: 'j-race', title: 'Unpack', status: 'running', percent: 25, message: 'working' }],
      }),
    );
    await syncPromise;

    const jobAfter = app.store.get().jobs.find((j) => j.id === 'j-race');
    expect(jobAfter?.status).toBe('completed');
    expect(jobAfter?.percent).toBe(100);

    // Resync event triggers jobs, projects, and workspace refresh
    calls.length = 0;
    const resyncApp = makeFakeApp((url) => {
      if (url === '/api/jobs') return jsonResponse({ jobs: [] });
      if (url === '/api/projects') return jsonResponse({ activeProject: 'demo', projects: [] });
      if (url === '/api/projects/demo/summary') {
        return jsonResponse({ project: 'demo', workPath: '/w/demo', outputPath: '/w/demo', totalBytes: 0, fileCount: 0, dirCount: 0, device: {}, partitions: [] });
      }
      if (url === '/api/projects/demo/partitions') return jsonResponse({ partitions: [] });
      return jsonResponse({ ok: true });
    });
    resyncApp.app.store.set({ backend: 'online', activeProject: 'demo' });
    resyncApp.app.handleEvent({ type: 'resync', skipped: 12 });
    await flushMicrotasks();

    const urls = resyncApp.calls.map((c) => c.url);
    expect(urls).toContain('/api/jobs');
    expect(urls).toContain('/api/projects');
    expect(urls).toContain('/api/projects/demo/summary');
    expect(urls).toContain('/api/projects/demo/partitions');
  });

  it('refreshes jobs and workspace when WebSocket reconnects', async () => {
    class FakeSocket extends EventTarget {
      close(): void {
        this.dispatchEvent(new Event('close'));
      }
    }
    const sockets: FakeSocket[] = [];
    const { app, calls } = makeFakeApp(
      (url) => {
        if (url === '/api/health') return jsonResponse({ ok: true, version: '0.2.0', platform: 'windows', arch: 'x86_64', frameless: false, workRoot: '/w' });
        if (url === '/api/settings') return jsonResponse(makeSettings());
        if (url === '/api/toolchains') return jsonResponse({ tools: [] });
        if (url === '/api/jobs') return jsonResponse({ jobs: [] });
        if (url === '/api/projects') return jsonResponse({ activeProject: 'demo', projects: [] });
        if (url === '/api/projects/demo/summary') {
          return jsonResponse({ project: 'demo', workPath: '/w/demo', outputPath: '/w/demo', totalBytes: 0, fileCount: 0, dirCount: 0, device: {}, partitions: [] });
        }
        if (url === '/api/projects/demo/partitions') return jsonResponse({ partitions: [] });
        return jsonResponse({ ok: true });
      },
      () => {
        const s = new FakeSocket();
        sockets.push(s);
        return s as unknown as WebSocket;
      },
    );

    await app.start();
    expect(sockets.length).toBe(1);
    sockets[0]!.dispatchEvent(new Event('open'));
    await flushMicrotasks();

    // Clear recorded startup calls, drop WS, and simulate reconnect
    calls.length = 0;
    sockets[0]!.dispatchEvent(new Event('close'));
    window.dispatchEvent(new Event('online'));
    expect(sockets.length).toBe(2);
    sockets[1]!.dispatchEvent(new Event('open'));
    await flushMicrotasks();

    const urls = calls.map((c) => c.url);
    expect(urls).toContain('/api/jobs');
    expect(urls).toContain('/api/projects');
    expect(urls).toContain('/api/projects/demo/summary');
    expect(urls).toContain('/api/projects/demo/partitions');
  });
});

describe('tools view: trim-raw alignBytes=0 and nullable MPK compressedBytes', () => {
  it('sends explicit alignBytes: 0 when no-alignment is selected in Raw Trim', async () => {
    const { app, ctx, calls } = makeFakeApp(() => jsonResponse({ jobId: 'trim-1' }));
    app.store.set({ backend: 'online' });
    const view = createToolsView(ctx);
    document.body.append(view.root);

    const trimPanel = view.root.querySelector<HTMLElement>('#tool-trim-raw')!;
    const inInput = trimPanel.querySelector<HTMLInputElement>('input[aria-label="待裁剪镜像路径"]')!;
    const outInput = trimPanel.querySelector<HTMLInputElement>('input[aria-label="裁剪输出路径"]')!;
    const alignSelect = trimPanel.querySelector<HTMLSelectElement>('select[aria-label="对齐粒度"]')!;

    inInput.value = '/tmp/raw.img';
    outInput.value = '/tmp/out.img';
    alignSelect.value = '0';
    alignSelect.dispatchEvent(new Event('change'));

    const runBtn = trimPanel.querySelector<HTMLButtonElement>('footer button')!;
    runBtn.click();
    await flushMicrotasks();

    const trimCall = calls.find((c) => c.url === '/api/tools/trim-raw');
    expect(trimCall).toBeDefined();
    expect(trimCall?.body).toEqual({
      inputPath: '/tmp/raw.img',
      outputPath: '/tmp/out.img',
      alignBytes: 0,
    });
  });

  it('renders real compression ratio when compressedBytes is present and -- when null', async () => {
    const { app, ctx } = makeFakeApp((url) => {
      if (url === '/api/tools/mpk-inspect') {
        return jsonResponse({
          entries: [
            { name: 'compressed.bin', sizeBytes: 4096, compressedBytes: 1024 },
            { name: 'unknown.bin', sizeBytes: 2048, compressedBytes: null },
          ],
        });
      }
      return jsonResponse({ ok: true });
    });
    app.store.set({ backend: 'online' });
    const view = createToolsView(ctx);
    document.body.append(view.root);

    const mpkPanel = view.root.querySelector<HTMLElement>('#tool-mpk-inspect')!;
    const pathInput = mpkPanel.querySelector<HTMLInputElement>('input[aria-label="MPK 插件路径"]')!;
    pathInput.value = '/tmp/demo.mpk';
    const checkBtn = mpkPanel.querySelector<HTMLButtonElement>('button.cv-btn-primary')!;
    checkBtn.click();
    await flushMicrotasks();

    const rows = [...mpkPanel.querySelectorAll<HTMLTableRowElement>('tbody tr')];
    expect(rows.length).toBe(2);
    const cells0 = [...rows[0]!.querySelectorAll('th, td')].map((el) => el.textContent);
    const cells1 = [...rows[1]!.querySelectorAll('th, td')].map((el) => el.textContent);
    expect(cells0).toEqual(['compressed.bin', '4.00 KiB', '1.00 KiB', '25%']);
    expect(cells1).toEqual(['unknown.bin', '2.00 KiB', '--', '--']);
  });
});
