import { formatBytes } from '../core/format';
import { IMPORT_EXTENSIONS, SNIFF_BYTES, sniffBytes, type SniffResult } from '../core/sniff';
import { badge } from '../ui/controls';
import { formDialog } from '../ui/dialog';
import { h } from '../ui/dom';
import { icon } from '../ui/icons';
import type { ViewContext } from './context';

interface DroppedFile {
  file: File;
  path: string | null;
  sniff: SniffResult;
}

const MAX_FILES = 8;

/** Some desktop webviews expose the absolute path on dropped File objects. */
function nativePath(file: File): string | null {
  const candidate = (file as File & { path?: unknown }).path;
  return typeof candidate === 'string' && candidate.length > 0 ? candidate : null;
}

async function inspectDropped(file: File): Promise<DroppedFile> {
  let bytes = new Uint8Array(0);
  try {
    bytes = new Uint8Array(await file.slice(0, SNIFF_BYTES).arrayBuffer());
  } catch {
    /* unreadable (directory or permission); fall back to extension only */
  }
  return { file, path: nativePath(file), sniff: sniffBytes(bytes, file.name) };
}

function hasFiles(ev: DragEvent): boolean {
  return !!ev.dataTransfer && Array.from(ev.dataTransfer.types).includes('Files');
}

/** Full-window drag-and-drop overlay with client-side format sniffing. */
export function installDropOverlay(ctx: ViewContext): HTMLElement {
  const { app } = ctx;
  let depth = 0;

  const overlay = h(
    'div',
    { class: 'ck-drop-overlay', attrs: { 'aria-hidden': 'true' } },
    h(
      'div',
      { class: 'ck-drop-frame' },
      h('span', { class: 'ck-drop-icon' }, icon('upload', { size: 30 })),
      h('p', { class: 'ck-drop-title', text: '释放文件以导入或探测格式' }),
      h('p', { class: 'ck-drop-sub', text: `支持 ${IMPORT_EXTENSIONS.slice(0, 7).map((e) => `.${e}`).join('、')} 等 ROM 与分区镜像` }),
    ),
  );

  const show = (on: boolean): void => {
    overlay.classList.toggle('is-active', on);
  };

  window.addEventListener('dragenter', (ev) => {
    if (!hasFiles(ev)) return;
    ev.preventDefault();
    depth += 1;
    show(true);
  });
  window.addEventListener('dragover', (ev) => {
    if (!hasFiles(ev)) return;
    ev.preventDefault();
    if (ev.dataTransfer) ev.dataTransfer.dropEffect = 'copy';
  });
  window.addEventListener('dragleave', (ev) => {
    if (!hasFiles(ev)) return;
    depth = Math.max(0, depth - 1);
    if (depth === 0) show(false);
  });
  window.addEventListener('drop', (ev) => {
    if (!hasFiles(ev)) return;
    ev.preventDefault();
    depth = 0;
    show(false);
    const files = Array.from(ev.dataTransfer?.files ?? []);
    if (files.length > 0) void handleFiles(files);
  });

  async function handleFiles(files: File[]): Promise<void> {
    const picked = files.slice(0, MAX_FILES);
    const results = await Promise.all(picked.map(inspectDropped));
    const project = app.store.get().activeProject;
    const backendOnline = app.store.get().backend === 'online';
    const withPath = results.filter((r) => r.path && r.sniff.importable);

    const rows = results.map((r) =>
      h(
        'li',
        { class: 'ck-drop-item' },
        h('span', { class: 'ck-drop-item-icon' }, icon(r.sniff.importable ? 'file' : 'alert', { size: 16 })),
        h(
          'div',
          { class: 'ck-drop-item-main' },
          h('span', { class: 'ck-drop-item-name', text: r.file.name, attrs: { title: r.path ?? r.file.name } }),
          h('span', { class: 'ck-drop-item-sub tabular-nums', text: `${formatBytes(r.file.size)}，${r.sniff.label}` }),
        ),
        badge(r.sniff.format, r.sniff.format === 'unknown' ? 'warning' : r.sniff.importable ? 'accent' : 'neutral', { mono: true }),
      ),
    );

    const notes: HTMLElement[] = [];
    if (files.length > MAX_FILES) {
      notes.push(h('p', { class: 'cv-alert is-info', text: `仅显示前 ${MAX_FILES} 个文件，共拖入 ${files.length} 个。` }));
    }
    if (!backendOnline) {
      notes.push(h('p', { class: 'cv-alert is-warning', text: '后端未连接，当前仅能在本地探测文件格式。' }));
    } else if (!project) {
      notes.push(h('p', { class: 'cv-alert is-warning', text: '尚未选择项目，请先在“项目与分区”中创建或选择项目后再导入。' }));
    } else if (withPath.length === 0) {
      notes.push(
        h('p', {
          class: 'cv-alert is-info',
          text: '当前窗口环境未提供拖放文件的完整路径，请通过系统选择器选取同一文件完成导入。',
        }),
      );
    }

    const canImportDirect = backendOnline && !!project && withPath.length > 0;
    const canPick = backendOnline && !!project && withPath.length === 0;
    const submitText = canImportDirect ? `导入到“${project}”` : canPick ? '通过系统选择器导入' : undefined;

    const ok = await formDialog<boolean>({
      title: '文件导入与格式探测',
      description: project ? `目标项目：${project}` : '已在本地读取文件头完成格式识别',
      icon: 'inspect',
      size: 'lg',
      lightDismiss: true,
      body: [h('ul', { class: 'ck-drop-list' }, rows), ...notes],
      submitText,
      collect: () => true,
    });
    if (!ok) return;
    if (canImportDirect) {
      for (const r of withPath) if (r.path) await app.importSource(r.path);
    } else if (canPick) {
      await app.pickAndImport();
    }
  }

  return overlay;
}
