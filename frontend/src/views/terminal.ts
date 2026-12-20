import { formatClock, formatPercent } from '../core/format';
import { formatLogLine, matchesLogFilter, pickActiveJob, type LogEntry, type LogFilter } from '../core/state';
import { badge, button, progressBar, segmented } from '../ui/controls';
import { confirmDialog } from '../ui/dialog';
import { copyText, h, setText } from '../ui/dom';
import { icon } from '../ui/icons';
import type { ViewContext } from './context';

const HEIGHT_KEY = 'cervine.kitchen.drawer.height';
const MIN_HEIGHT = 140;
const MAX_ROWS = 1200;

const LEVEL_LABEL: Record<LogEntry['level'], string> = {
  info: 'INFO',
  warn: 'WARN',
  error: 'ERROR',
  debug: 'DEBUG',
};

/** Persistent docked live log drawer (TERMINAL surface tier). */
export function createTerminalDrawer(ctx: ViewContext): HTMLElement {
  const { app } = ctx;
  const store = app.store;
  let filter: LogFilter = 'all';

  const bodyId = 'ck-drawer-body';
  const toggleOpen = (): void => store.set((s) => ({ drawerOpen: !s.drawerOpen }));
  const count = badge('0 条', 'neutral');
  count.classList.add('tabular-nums', 'ck-drawer-count');
  const statusDot = h('span', { class: 'ck-status-dot ck-drawer-dot', attrs: { 'aria-hidden': 'true' } });
  const toggle = h(
    'button',
    {
      class: 'ck-drawer-toggle',
      attrs: { type: 'button', 'aria-controls': bodyId, 'aria-expanded': 'false' },
      on: { click: toggleOpen },
    },
    statusDot,
    icon('terminal', { size: 15 }),
    h('span', { class: 'ck-drawer-title', text: '运行日志' }),
    h('span', { class: 'ck-drawer-tag cv-mono', text: 'TERMINAL' }),
    count,
  );

  /* Collapsed summary: latest single log line */
  const latestTime = h('span', { class: 'ck-drawer-latest-time tabular-nums' });
  const latestMsg = h('span', { class: 'ck-drawer-latest-msg' });
  const latest = h('div', { class: 'ck-drawer-latest cv-mono', attrs: { 'aria-live': 'off' } }, latestTime, latestMsg);

  const expandIcon = h('span', { class: 'ck-drawer-chevron' }, icon('chevronUp', { size: 15 }));
  const expandLabel = h('span', { class: 'cv-btn-label', text: '展开' });
  const expandBtn = h(
    'button',
    {
      class: 'cv-btn cv-btn-ghost cv-btn-sm ck-drawer-expand',
      attrs: { type: 'button', 'aria-controls': bodyId, 'aria-expanded': 'false' },
      on: { click: toggleOpen },
    },
    expandIcon,
    expandLabel,
  );

  /* Active job strip */
  const jobDot = h('span', { class: 'cv-spinner', attrs: { 'aria-hidden': 'true' } });
  const jobTitle = h('span', { class: 'ck-drawer-job-title' });
  const jobMsg = h('span', { class: 'ck-drawer-job-msg' });
  const jobPct = h('span', { class: 'ck-drawer-job-pct tabular-nums cv-mono' });
  const progress = progressBar();
  const jobStrip = h(
    'div',
    { class: 'ck-drawer-job', attrs: { hidden: true, 'aria-live': 'polite' } },
    jobDot,
    h('div', { class: 'ck-drawer-job-main' }, h('div', { class: 'ck-drawer-job-line' }, jobTitle, jobMsg), progress.root),
    jobPct,
  );

  /* Tools */
  const levelSeg = segmented<LogFilter>({
    label: '日志级别',
    size: 'sm',
    value: 'all',
    options: [
      { value: 'all', label: '全部' },
      { value: 'info', label: '信息' },
      { value: 'warn', label: '警告' },
      { value: 'error', label: '错误' },
    ],
    onChange: (v) => {
      filter = v;
      rebuild();
    },
  });
  const copyBtn = button({
    icon: 'copy',
    size: 'sm',
    variant: 'ghost',
    title: '复制日志',
    onClick: () => {
      const text = app.logs.filtered(filter).map((e) => formatLogLine(e, formatClock)).join('\n');
      void copyText(text).then((ok) => app.toast(ok ? '日志已复制到剪贴板' : '复制失败，请检查剪贴板权限', ok ? 'success' : 'warning'));
    },
  });
  const clearBtn = button({
    icon: 'eraser',
    size: 'sm',
    variant: 'ghost',
    title: '清空日志',
    onClick: () => {
      void confirmDialog({
        title: '清空运行日志',
        message: '将清空当前窗口中的全部日志记录，正在运行的任务不受影响。',
        confirmText: '清空',
      }).then((ok) => {
        if (ok) app.logs.clear();
      });
    },
  });
  const cancelBtn = button({
    icon: 'stop',
    label: '取消任务',
    size: 'sm',
    variant: 'danger',
    disabled: true,
    className: 'ck-drawer-cancel',
    onClick: () => {
      const job = pickActiveJob(store.get().jobs);
      if (!job) return;
      void confirmDialog({
        title: '取消正在运行的任务',
        message: `确定要取消“${job.title}”吗？已写入的中间文件可能需要手动清理。`,
        confirmText: '取消任务',
        cancelText: '继续运行',
      }).then((ok) => {
        if (ok) void app.cancelJob(job.id);
      });
    },
  });
  const extraTools = h('div', { class: 'ck-drawer-tools-extra' }, levelSeg.root, copyBtn, clearBtn);
  const tools = h('div', { class: 'ck-drawer-tools' }, extraTools, cancelBtn, expandBtn);

  const head = h('div', { class: 'ck-drawer-head' }, toggle, latest, jobStrip, tools);

  /* Log body */
  const empty = h('div', { class: 'ck-log-empty', text: '暂无日志，任务输出将实时显示在这里' });
  const body = h('div', {
    class: 'ck-drawer-body',
    attrs: { id: bodyId, role: 'log', 'aria-label': '运行日志', 'aria-live': 'off', tabindex: 0 },
  });

  const resize = h('div', {
    class: 'ck-drawer-resize',
    attrs: { role: 'separator', 'aria-orientation': 'horizontal', 'aria-label': '调整日志面板高度', tabindex: 0 },
  });

  const terminal = h('div', { class: 'cv-terminal ck-drawer-surface' }, resize, head, body);
  const root = h('section', { class: 'ck-drawer', attrs: { 'aria-label': '运行日志面板' } }, terminal);

  /* Height persistence + pointer resize */
  const storedHeight = Number(localStorage.getItem(HEIGHT_KEY));
  const setHeight = (px: number): void => {
    const max = Math.max(MIN_HEIGHT, Math.round(window.innerHeight * 0.7));
    const value = Math.min(max, Math.max(MIN_HEIGHT, Math.round(px)));
    root.style.setProperty('--ck-drawer-h', `${value}px`);
  };
  setHeight(Number.isFinite(storedHeight) && storedHeight > 0 ? storedHeight : Math.min(200, Math.round(window.innerHeight * 0.22)));
  resize.addEventListener('pointerdown', (ev) => {
    if (!store.get().drawerOpen) return;
    ev.preventDefault();
    resize.setPointerCapture(ev.pointerId);
    root.classList.add('is-resizing');
    const startY = ev.clientY;
    const startH = body.getBoundingClientRect().height;
    const onMove = (e: PointerEvent): void => setHeight(startH + (startY - e.clientY));
    const onUp = (): void => {
      root.classList.remove('is-resizing');
      resize.removeEventListener('pointermove', onMove);
      resize.removeEventListener('pointerup', onUp);
      resize.removeEventListener('pointercancel', onUp);
      localStorage.setItem(HEIGHT_KEY, String(Math.round(body.getBoundingClientRect().height)));
    };
    resize.addEventListener('pointermove', onMove);
    resize.addEventListener('pointerup', onUp);
    resize.addEventListener('pointercancel', onUp);
  });
  resize.addEventListener('keydown', (ev) => {
    if (ev.key !== 'ArrowUp' && ev.key !== 'ArrowDown') return;
    ev.preventDefault();
    const current = body.getBoundingClientRect().height;
    setHeight(current + (ev.key === 'ArrowUp' ? 24 : -24));
  });

  /* Rendering */
  function row(entry: LogEntry): HTMLElement {
    return h(
      'div',
      { class: ['ck-log-row', `lv-${entry.level}`], data: { id: entry.id } },
      h('span', { class: 'ck-log-time tabular-nums', text: formatClock(entry.timestamp) }),
      h('span', { class: 'ck-log-level', text: LEVEL_LABEL[entry.level] }),
      h('span', { class: 'ck-log-msg', text: entry.message }),
    );
  }

  const nearBottom = (): boolean => body.scrollHeight - body.scrollTop - body.clientHeight < 28;
  const scrollToEnd = (): void => {
    body.scrollTop = body.scrollHeight;
  };

  function syncCount(): void {
    setText(count, `${app.logs.size} 条`);
    syncSummary();
  }

  /* Status dot + latest line shown in the compact collapsed bar */
  function syncSummary(): void {
    const entries = app.logs.entries();
    const last = entries[entries.length - 1];
    const job = pickActiveJob(store.get().jobs);
    const tone = job ? 'info' : store.get().backend === 'offline' || last?.level === 'error' ? 'danger' : last?.level === 'warn' ? 'warning' : 'success';
    statusDot.dataset.tone = tone;
    latest.dataset.level = last?.level ?? 'info';
    setText(latestTime, last ? formatClock(last.timestamp) : '');
    setText(latestMsg, last ? last.message : '暂无日志');
    latest.title = last ? last.message : '';
  }

  function rebuild(): void {
    const items = app.logs.filtered(filter).slice(-MAX_ROWS);
    body.replaceChildren(...(items.length ? items.map(row) : [empty]));
    syncCount();
    scrollToEnd();
  }

  app.logs.subscribe((change) => {
    if (change.type === 'clear') {
      rebuild();
      return;
    }
    syncCount();
    if (change.evicted > 0) {
      const firstValid = app.logs.entries()[0]?.id ?? 0;
      while (body.firstElementChild instanceof HTMLElement && Number(body.firstElementChild.dataset.id) < firstValid) {
        body.firstElementChild.remove();
      }
    }
    if (!matchesLogFilter(change.entry, filter)) return;
    const stick = nearBottom();
    if (empty.isConnected) empty.remove();
    body.append(row(change.entry));
    while (body.childElementCount > MAX_ROWS) body.firstElementChild?.remove();
    if (stick) scrollToEnd();
  });

  store.select(
    (s) => s.drawerOpen,
    (open) => {
      root.classList.toggle('is-open', open);
      toggle.setAttribute('aria-expanded', String(open));
      expandBtn.setAttribute('aria-expanded', String(open));
      body.inert = !open;
      resize.hidden = !open;
      toggle.title = open ? '收起日志面板' : '展开日志面板';
      expandBtn.title = toggle.title;
      setText(expandLabel, open ? '收起' : '展开');
      if (open) requestAnimationFrame(scrollToEnd);
    },
    true,
  );

  if (typeof ResizeObserver !== 'undefined') {
    new ResizeObserver(() => {
      document.documentElement.style.setProperty('--ck-drawer-offset', `${Math.round(root.getBoundingClientRect().height)}px`);
    }).observe(root);
  }

  store.select(
    (s) => s.jobs,
    (jobs) => {
      const job = pickActiveJob(jobs);
      cancelBtn.disabled = !job;
      jobStrip.hidden = !job;
      latest.hidden = !!job;
      root.classList.toggle('has-job', !!job);
      syncSummary();
      if (!job) return;
      setText(jobTitle, job.title);
      const step = job.step !== undefined && job.totalSteps ? `[${job.step}/${job.totalSteps}] ` : '';
      setText(jobMsg, `${step}${job.message}`);
      setText(jobPct, formatPercent(job.percent));
      progress.set(job.percent);
    },
    true,
  );

  store.select((s) => s.backend, syncSummary);

  rebuild();
  return root;
}
