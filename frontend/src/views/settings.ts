import { formatBytes } from '../core/format';
import type { ProjectStructure, Settings, ToolchainEntry } from '../core/types';
import { badge, button, cardHead, emptyState, field, kvCell, pathControl, rangeControl, segmented, switchRow, withBusy } from '../ui/controls';
import { h, setChildren, uniqueId } from '../ui/dom';
import { icon, type IconName } from '../ui/icons';
import type { View, ViewContext } from './context';

const EXT_OPEN_KEY = 'cervine.kitchen.toolchain.externalOpen';

const ENGINE_INFO: Record<string, { desc: string; icon: IconName }> = {
  sparse: { desc: 'Android Sparse 编解码与分段合并', icon: 'layers' },
  'super/lpmake': { desc: 'Super 动态分区解包与合成', icon: 'database' },
  payload: { desc: 'OTA payload.bin 多线程分区提取', icon: 'archive' },
  'sdat/blockimgdiff': { desc: 'new.dat 与 Brotli 块差分互转', icon: 'convert' },
  ext4: { desc: 'EXT2/3/4 提取、扩缩容与打包', icon: 'unpack' },
  erofs: { desc: 'EROFS 提取与 LZ4HC/Zstd 打包', icon: 'pack' },
  'f2fs-extract': { desc: 'F2FS 文件系统读取与提取', icon: 'layers' },
  'boot/cpio/dtbo': { desc: 'Boot、CPIO 与 DTBO 编解码', icon: 'cpu' },
  'logo/splash': { desc: '小米 Logo、GuoKe 与 Splash', icon: 'info' },
  'apk-scanner': { desc: 'APK 清单、资源表与图标扫描', icon: 'apks' },
  'oem-containers': { desc: '主流厂商固件与 MPK 容器解包', icon: 'archive' },
  compression: { desc: 'Brotli、Zstd、LZ4、XZ 编解码', icon: 'zap' },
  'rom-utils': { desc: 'fstab、vbmeta、SELinux 与字节换算', icon: 'tools' },
  'ext4-extract': { desc: 'EXT4 文件系统镜像解包', icon: 'unpack' },
  'erofs-extract/pack': { desc: 'EROFS 镜像解包与打包', icon: 'pack' },
  'brotli/zstd/xz/gzip': { desc: '常用压缩格式编解码', icon: 'zap' },
};

/** Optional external tools: capability hint, and whether a built-in engine already covers the job. */
const EXTERNAL_INFO: Record<string, { hint: string; covered: boolean }> = {
  'mkfs.erofs': { hint: '外部 EROFS 高级参数打包器', covered: true },
  'extract.erofs': { hint: '外部 EROFS 镜像解包', covered: true },
  mke2fs: { hint: '外部 EXT4 文件系统创建', covered: true },
  e2fsdroid: { hint: '外部 EXT4 Android 元数据写入', covered: true },
  make_ext4fs: { hint: '外部 EXT4 镜像生成（旧版）', covered: true },
  'mkfs.f2fs': { hint: 'F2FS 文件系统新建打包', covered: false },
  'sload.f2fs': { hint: 'F2FS Android 文件写入', covered: false },
  dtc: { hint: '设备树 DTS 编译与反编译', covered: false },
  afptool: { hint: 'Rockchip 固件解包', covered: true },
  imgkit: { hint: '厂商镜像工具集', covered: true },
};

function sameSettings(a: Partial<Settings>, b: Partial<Settings>): boolean {
  return (
    a.workRoot === b.workRoot &&
    a.projectStructure === b.projectStructure &&
    a.autoUnpack === b.autoUnpack &&
    a.keepImportedArchive === b.keepImportedArchive &&
    a.selinuxPatch === b.selinuxPatch &&
    a.threads === b.threads &&
    a.externalToolsDir === b.externalToolsDir
  );
}

export function createSettingsView(ctx: ViewContext): View {
  const { app } = ctx;
  const store = app.store;
  const maxThreads = Math.max(16, Math.min(64, (navigator.hardwareConcurrency || 8) * 2));

  let draft: Partial<Settings> = {};

  const workRoot = pathControl({
    ariaLabel: '工作根目录',
    placeholder: '项目与输出产物的根目录',
    pick: () => app.pickOne({ kind: 'folder', title: '选择工作根目录' }),
    onChange: (v) => patch({ workRoot: v }),
    open: (p) => void app.openPath(p),
  });
  const structure = segmented<ProjectStructure>({
    label: '项目结构',
    full: true,
    value: 'layered',
    options: [
      { value: 'layered', label: '分层目录（推荐）' },
      { value: 'split', label: '分离目录' },
      { value: 'single', label: '单目录（旧版）' },
    ],
    onChange: (v) => patch({ projectStructure: v }),
  });
  const autoUnpack = switchRow({
    label: '导入后自动解包',
    description: '导入固件或 payload 后自动解包分区',
    checked: false,
    onChange: (v) => patch({ autoUnpack: v }),
  });
  const keepArchive = switchRow({
    label: '导入时保留原固件包',
    description: '将原始 ZIP / TGZ 副本保留到 source/ 目录（默认流式解压不复制，节省空间）',
    checked: false,
    onChange: (v) => patch({ keepImportedArchive: v }),
  });
  const selinux = switchRow({
    label: '自动修补 SELinux 上下文',
    description: '打包时为新增文件补全 file_contexts',
    checked: true,
    onChange: (v) => patch({ selinuxPatch: v }),
  });
  const threads = rangeControl({
    label: '并发线程数',
    min: 0,
    max: maxThreads,
    value: 0,
    format: (v) => (v === 0 ? '自动' : `${v} 线程`),
    onChange: (v) => patch({ threads: v }),
  });
  const toolsDir = pathControl({
    ariaLabel: '外部工具目录',
    placeholder: '可选，存放 mkfs.erofs、mke2fs 等外部工具',
    pick: () => app.pickOne({ kind: 'folder', title: '选择外部工具目录' }),
    onChange: (v) => patch({ externalToolsDir: v }),
    open: (p) => void app.openPath(p),
  });

  const dirtyBadge = badge('未保存', 'warning');
  dirtyBadge.hidden = true;
  const resetBtn = button({ label: '还原', size: 'sm', onClick: () => load(store.get().settings) });
  const saveBtn = button({ icon: 'check', label: '保存设置', variant: 'primary', size: 'sm', onClick: () => void withBusy(saveBtn, save) });

  const settingsCard = h(
    'section',
    { class: 'cv-card cv-card-pad ck-settings-card', attrs: { 'aria-label': '工作区设置' } },
    cardHead({ icon: 'settings', title: '工作区设置', sub: '修改后点击保存生效', trailing: [dirtyBadge, resetBtn, saveBtn] }),
    field('工作根目录', workRoot.root),
    field('项目结构', structure.root, { hint: '分层模式自动隔离 source / images / unpacked / output / dist 五级目录，避免打包混入源包' }),
    h('div', { class: 'ck-switch-grid' }, autoUnpack.root, keepArchive.root, selinux.root),
    field('并发线程数', threads.root, { hint: '0 表示按处理器核心数自动调度' }),
    field('外部工具目录', toolsDir.root, { hint: '内置纯 Rust 引擎无法覆盖的格式将调用此目录中的工具' }),
  );

  /* Toolchain: built-in engines first, optional external enhancements collapsible below */
  const toolBody = h('div', { class: 'ck-toolchain-body' });
  const toolSummary = h('div', { class: 'ck-tool-summary' });
  const reloadTools = button({ icon: 'refresh', size: 'sm', title: '重新检测工具链', onClick: () => void withBusy(reloadTools, () => app.refreshToolchains()) });
  const toolCard = h(
    'section',
    { class: 'cv-card cv-card-pad ck-toolchain-card', attrs: { 'aria-label': '工具链' } },
    cardHead({ icon: 'cpu', title: '工具链', sub: '内置纯 Rust 引擎与可选外部增强工具', trailing: [toolSummary, reloadTools] }),
    toolBody,
  );
  let extOpen = localStorage.getItem(EXT_OPEN_KEY) !== '0';

  /* App update */
  const updateCard = h('section', { class: 'cv-card cv-card-pad ck-update-card', attrs: { 'aria-label': '应用更新' } });

  /* About */
  const about = h('section', { class: 'cv-card-quiet cv-card-pad ck-about-card', attrs: { 'aria-label': '关于' } });

  const root = h('div', { class: 'ck-settings-grid' }, h('div', { class: 'ck-settings-col' }, settingsCard, updateCard, about), toolCard);

  function patch(p: Partial<Settings>): void {
    draft = { ...draft, ...p };
    syncDirty();
  }

  function syncDirty(): void {
    const base = store.get().settings;
    const dirty = !!base && !sameSettings(draft, base);
    dirtyBadge.hidden = !dirty;
    saveBtn.disabled = !dirty;
    resetBtn.disabled = !dirty;
  }

  function load(s: Settings | null): void {
    const disabled = !s;
    for (const el of settingsCard.querySelectorAll<HTMLInputElement | HTMLButtonElement>('input, button')) {
      if (el !== saveBtn && el !== resetBtn) el.disabled = disabled;
    }
    structure.setDisabled(disabled);
    if (!s) {
      draft = {};
      syncDirty();
      return;
    }
    draft = { ...s };
    workRoot.set(s.workRoot);
    structure.set(s.projectStructure);
    autoUnpack.set(s.autoUnpack);
    keepArchive.set(!!s.keepImportedArchive);
    selinux.set(s.selinuxPatch);
    threads.set(Math.min(maxThreads, Math.max(0, s.threads)));
    toolsDir.set(s.externalToolsDir);
    syncDirty();
  }

  async function save(): Promise<void> {
    const base = store.get().settings;
    if (!base) return;
    const body: Partial<Settings> = {
      workRoot: draft.workRoot?.trim() ?? base.workRoot,
      projectStructure: draft.projectStructure ?? base.projectStructure,
      autoUnpack: draft.autoUnpack ?? base.autoUnpack,
      keepImportedArchive: draft.keepImportedArchive ?? base.keepImportedArchive,
      selinuxPatch: draft.selinuxPatch ?? base.selinuxPatch,
      threads: draft.threads ?? base.threads,
      externalToolsDir: draft.externalToolsDir?.trim() ?? base.externalToolsDir,
    };
    if (!body.workRoot) {
      app.toast('工作根目录不能为空', 'warning');
      return;
    }
    try {
      const updated = await app.api.putSettings(body);
      store.set({ settings: updated });
      app.toast('设置已保存', 'success');
      app.log('info', '工作区设置已更新');
      if (updated.workRoot !== base.workRoot) {
        await app.refreshProjects();
        await app.refreshWorkspace();
      }
      if (updated.externalToolsDir !== base.externalToolsDir) await app.refreshToolchains();
    } catch (err) {
      app.reportError('保存设置失败', err);
    }
  }

  function renderTools(tools: ToolchainEntry[] | null): void {
    if (tools === null || tools.length === 0) {
      const title = tools === null ? (store.get().backend === 'offline' ? '后端未连接' : '正在检测工具链') : '未返回工具链信息';
      setChildren(toolBody, emptyState({ icon: 'cpu', title }));
      setChildren(toolSummary);
      return;
    }
    const byName = (a: ToolchainEntry, b: ToolchainEntry): number => a.name.localeCompare(b.name);
    const builtin = tools.filter((t) => t.builtin);
    const external = tools.filter((t) => !t.builtin).sort((a, b) => Number(b.available) - Number(a.available) || byName(a, b));
    const builtinOk = builtin.filter((t) => t.available).length;
    const allOk = builtinOk === builtin.length;
    const extFound = external.filter((t) => t.available).length;

    setChildren(
      toolSummary,
      badge(allOk ? '内置引擎全就绪' : `内置引擎 ${builtinOk} / ${builtin.length} 就绪`, allOk ? 'success' : 'warning'),
      extFound > 0 ? badge(`+ ${extFound} 项外部增强`, 'accent') : null,
    );

    /* Group 1: built-in pure Rust engines as a dense 2-column grid */
    const engineTitleId = uniqueId('tc-builtin');
    const engines = h(
      'section',
      { class: 'ck-tc-group', attrs: { 'aria-labelledby': engineTitleId } },
      h(
        'div',
        { class: 'ck-tc-group-head' },
        h('h3', { class: 'ck-tc-group-title', text: '内置纯 Rust 引擎', attrs: { id: engineTitleId } }),
        badge(allOk ? `全部就绪，${builtin.length} 项内置` : `${builtin.length - builtinOk} 项不可用`, allOk ? 'success' : 'danger'),
      ),
      h(
        'ul',
        { class: 'ck-engine-grid' },
        builtin.map((t) => {
          const info = ENGINE_INFO[t.name];
          return h(
            'li',
            { class: ['ck-engine', !t.available && 'is-bad'] },
            h('span', { class: 'ck-engine-icon' }, icon(info?.icon ?? 'cpu', { size: 15 })),
            h(
              'span',
              { class: 'ck-engine-main' },
              h('span', { class: 'ck-engine-name cv-mono', text: t.name, attrs: { title: t.name } }),
              h('span', { class: 'ck-engine-desc', text: info?.desc ?? '内置处理引擎', attrs: { title: info?.desc } }),
            ),
            badge(t.available ? '内置可用' : '不可用', t.available ? 'success' : 'danger'),
          );
        }),
      ),
    );

    /* Group 2: optional external enhancements, neutral wording, collapsible */
    const extList = h(
      'ul',
      { class: 'ck-ext-list' },
      external.map((t) => {
        const info = EXTERNAL_INFO[t.name];
        const status = t.available
          ? badge('已就绪', 'success')
          : info?.covered
            ? badge('由内置引擎替代', 'accent')
            : badge('按需配置', 'neutral');
        const meta = [t.version && t.version !== 'builtin' ? t.version : null, t.path ?? null].filter(Boolean).join('，');
        return h(
          'li',
          { class: ['ck-ext-row', t.available && 'is-ready'] },
          h(
            'span',
            { class: 'ck-ext-main' },
            h('span', { class: 'ck-ext-name cv-mono', text: t.name }),
            h('span', { class: 'ck-ext-hint', text: info?.hint ?? '外部增强工具' }),
          ),
          meta ? h('span', { class: 'ck-ext-path cv-mono', text: meta, attrs: { title: meta } }) : null,
          status,
        );
      }),
    );
    const extSummaryText = extFound > 0 ? `已就绪 ${extFound} / ${external.length}` : `${external.length} 项可选`;
    const details = h(
      'details',
      { class: 'ck-tc-group ck-ext-group', props: { open: extOpen } },
      h(
        'summary',
        { class: 'ck-tc-group-head ck-ext-summary' },
        h('span', { class: 'ck-ext-chevron' }, icon('chevronRight', { size: 14 })),
        h('span', { class: 'ck-tc-group-title', text: '可选外部增强工具' }),
        badge(extSummaryText, 'neutral'),
        h('span', { class: 'ck-ext-note', text: '内置引擎未覆盖的格式按需调用' }),
      ),
      extList,
    );
    details.addEventListener('toggle', () => {
      extOpen = details.open;
      localStorage.setItem(EXT_OPEN_KEY, extOpen ? '1' : '0');
    });

    setChildren(toolBody, engines, external.length ? details : null);
  }

  function renderUpdate(): void {
    const { update, health, backend } = store.get();
    const curVer = update?.currentVersion ?? health?.version ?? '--';
    const status = update?.status ?? 'idle';
    const online = backend === 'online';

    const statusBadge = (() => {
      switch (status) {
        case 'checking':
          return badge('检查中', 'info');
        case 'up_to_date':
          return badge('已是最新', 'success');
        case 'available':
          return badge(`新版本 v${update?.latestVersion ?? ''}`, 'accent');
        case 'downloading':
          return badge('下载中', 'info');
        case 'verifying':
          return badge('校验 SHA-256', 'info');
        case 'ready':
          return badge('校验通过，待安装', 'success');
        case 'error':
          return badge('检查或下载失败', 'danger');
        case 'unsupported':
          return badge('当前平台暂不支持', 'neutral');
        default:
          return badge(`v${curVer}`, 'neutral', { mono: true });
      }
    })();

    const checkBtn = button({
      icon: 'refresh',
      label: status === 'checking' ? '检查中' : '检查更新',
      size: 'sm',
      disabled: !online || status === 'checking' || status === 'downloading' || status === 'verifying',
      onClick: () => void withBusy(checkBtn, async () => { await app.checkUpdates(false); }),
    });

    const bodyNodes: (HTMLElement | null)[] = [
      h(
        'div',
        { class: 'cv-kv-grid' },
        kvCell('当前版本', `v${curVer}`, { mono: true }),
        kvCell('最新版本', update?.latestVersion ? `v${update.latestVersion}` : '尚未检测', { mono: !!update?.latestVersion, muted: !update?.latestVersion }),
        update?.sizeBytes ? kvCell('安装包大小', formatBytes(update.sizeBytes), { mono: true }) : null,
        update?.sha256 ? kvCell('SHA-256', `${update.sha256.slice(0, 16)}...`, { mono: true }) : null,
      ),
    ];

    if (update?.releaseNotes) {
      bodyNodes.push(
        h(
          'div',
          { class: 'cv-field-hint' },
          h('strong', { text: '更新说明：' }),
          update.releaseNotes,
        ),
      );
    }

    if (status === 'downloading' || status === 'verifying') {
      const pct = Math.max(0, Math.min(100, Math.round(update?.progressPercent ?? 0)));
      const meter = h('div', { class: 'ck-breakdown-bar' }, h('span', { class: 'ck-breakdown-seg seg-0', style: { width: `${pct}%`, flex: 'none' } }));
      const detail = status === 'verifying'
        ? '下载完成，正在核验 SHA-256 完整性'
        : `${formatBytes(update?.downloadedBytes ?? 0)} / ${formatBytes(update?.totalBytes ?? 0)} (${pct}%)`;
      bodyNodes.push(meter, h('div', { class: 'cv-field-hint tabular-nums', text: detail }));
    }

    if (status === 'error' && update?.error) {
      bodyNodes.push(h('div', { class: 'cv-field-hint', text: update.error }));
    }

    const actions: (HTMLElement | null)[] = [];
    if (status === 'available' || status === 'error') {
      actions.push(
        button({
          icon: 'import',
          label: '下载并校验更新',
          variant: 'primary',
          size: 'sm',
          disabled: !online || !update?.downloadUrl,
          onClick: () => void app.downloadUpdate(),
        }),
      );
    } else if (status === 'downloading') {
      actions.push(
        button({
          icon: 'x',
          label: '取消下载',
          variant: 'danger',
          size: 'sm',
          onClick: () => void app.cancelUpdateDownload(),
        }),
      );
    } else if (status === 'ready') {
      actions.push(
        button({
          icon: 'check',
          label: update?.canSelfRestart ? '立即安装并重启' : '打开已校验安装包',
          variant: 'primary',
          size: 'sm',
          onClick: () => void app.applyUpdate(),
        }),
      );
    }

    setChildren(
      updateCard,
      cardHead({
        icon: 'refresh',
        title: '应用更新',
        sub: '自动从 cervine.cc 获取发行清单并强制校验 SHA-256',
        level: 'h3',
        trailing: [statusBadge, checkBtn],
      }),
      ...bodyNodes,
      actions.length > 0 ? h('div', { class: 'ck-card-foot' }, h('span', { class: 'ck-spacer' }), ...actions) : null,
    );
  }

  function renderAbout(): void {
    const { health, backend, socket } = store.get();
    setChildren(
      about,
      cardHead({ icon: 'info', title: '关于 Cervine Kitchen', sub: 'Rust 驱动的 Android / HyperOS ROM 工程工作台', level: 'h3' }),
      h(
        'div',
        { class: 'cv-kv-grid' },
        kvCell('后端状态', backend === 'online' ? '已连接' : backend === 'offline' ? '未连接' : '检测中', { muted: backend !== 'online' }),
        kvCell('实时通道', socket === 'open' ? '已连接' : socket === 'connecting' ? '连接中' : '重连中', { muted: socket !== 'open' }),
        kvCell('版本', health ? `v${health.version}` : '--', { mono: true }),
        kvCell('平台', health ? `${health.platform} ${health.arch}` : '--', { mono: true }),
        kvCell('窗口模式', health ? (health.frameless ? '无边框桌面窗口' : '浏览器') : '--'),
      ),
    );
  }

  store.select((s) => s.settings, load, true);
  store.select((s) => s.toolchains, renderTools, true);
  store.select((s) => s.health, () => {
    renderAbout();
    renderUpdate();
  });
  store.select((s) => s.update, renderUpdate);
  store.select((s) => s.backend, () => {
    renderAbout();
    renderUpdate();
    renderTools(store.get().toolchains);
  });
  store.select((s) => s.socket, renderAbout);
  renderUpdate();
  renderAbout();

  return { root };
}
