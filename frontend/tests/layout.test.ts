// @vitest-environment jsdom
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { beforeEach, describe, expect, it } from 'vitest';

import { Api } from '../src/core/api';
import { AppController } from '../src/core/app';
import type { ToolchainEntry } from '../src/core/types';
import { pathControl, setInputValue, textInput } from '../src/ui/controls';
import type { ViewContext } from '../src/views/context';
import { createSettingsView } from '../src/views/settings';
import { normalizePlatform } from '../src/views/titlebar';
import { createToolsView } from '../src/views/tools';

const ROOT = join(__dirname, '..');
const css = ['base.css', 'components.css', 'views.css'].map((n) => readFileSync(join(ROOT, 'src/styles', n), 'utf8')).join('\n');

function rule(selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const m = new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`).exec(css);
  expect(m, `missing CSS rule for ${selector}`).not.toBeNull();
  return m?.[1] ?? '';
}

function makeCtx(): { ctx: ViewContext; app: AppController } {
  const offline = async (): Promise<Response> => new Response('{}', { status: 503 });
  const app = new AppController(new Api('', offline), () => undefined);
  const ctx = { app, theme: {} as ViewContext['theme'], switchTab: () => undefined } as ViewContext;
  return { ctx, app };
}

beforeEach(() => {
  localStorage.clear();
});

describe('log drawer', () => {
  it('starts collapsed and expands automatically when a job starts', () => {
    const { app } = makeCtx();
    expect(app.store.get().drawerOpen).toBe(false);
    app.handleEvent({ type: 'job_started', jobId: 'j1', title: '解包', startedAt: new Date().toISOString() });
    expect(app.store.get().drawerOpen).toBe(true);
  });

  it('collapses to a compact bar and pads the scroll body so content never meets the drawer edge', () => {
    expect(rule('.ck-drawer:not(.is-open) .ck-drawer-body')).toMatch(/height:\s*0/);
    expect(rule('.ck-drawer-head')).toMatch(/min-height:\s*40px/);
    expect(rule('.ck-drawer-surface')).toMatch(/border-top:\s*1px solid var\(--cv-border-strong\)/);
    expect(css).toContain('0 -8px 24px rgba(16, 30, 26, 0.08)');
    expect(css).toContain('0 -8px 28px rgba(0, 0, 0, 0.35)');
    expect(rule('.ck-main')).toMatch(/padding:\s*16px var\(--cv-gutter\) 32px/);
    expect(rule('.ck-main::after')).toMatch(/position:\s*sticky/);
    expect(css).toContain('@container scroll-state(scrollable: block-end)');
  });
});

describe('equal-height grids', () => {
  it.each(['.ck-overview-grid', '.ck-settings-grid', '.ck-packaging-grid', '.ck-tools'])('%s stretches its cards', (sel) => {
    expect(rule(sel)).toMatch(/align-items:\s*stretch/);
  });

  it('centers card empty states in the remaining height', () => {
    expect(css).toMatch(/\.cv-card > \.cv-empty,\s*\.cv-card-quiet > \.cv-empty\s*\{[^}]*flex:\s*1 1 auto[^}]*min-height:\s*220px/);
  });

  it('allows wheel scroll chaining from in-page card scroll areas to the outer viewport', () => {
    for (const sel of ['.table-wrapper', '.ck-tool-panel-body', '.ck-toolchain-body']) {
      expect(rule(sel)).toMatch(/overscroll-behavior:\s*auto/);
      expect(rule(sel)).not.toMatch(/overscroll-behavior:\s*contain/);
    }
  });
});

describe('single-line inputs', () => {
  it('ellipsize long values instead of slicing glyphs and mirror them into title', () => {
    expect(css).toMatch(/\.cv-input,\s*\.cv-select\s*\{[^}]*text-overflow:\s*ellipsis/);
    expect(rule('.cv-path-field .cv-input')).toMatch(/padding-inline:\s*14px/);
    const long = 'C:\\Users\\developer\\Projects\\Cervine-Kitchen\\target\\debug\\work';
    const pc = pathControl({ ariaLabel: '工作根目录', pick: async () => null });
    pc.set(long);
    expect(pc.input.title).toBe(long);
    const input = textInput({ ariaLabel: 'x' });
    input.value = 'typed-value';
    input.dispatchEvent(new Event('input'));
    expect(input.title).toBe('typed-value');
    setInputValue(input, '');
    expect(input.hasAttribute('title')).toBe(false);
  });
});

describe('macOS title bar', () => {
  it('normalizes backend platform names', () => {
    expect(normalizePlatform('macos')).toBe('macos');
    expect(normalizePlatform('Darwin')).toBe('macos');
    expect(normalizePlatform('windows')).toBe('windows');
    expect(normalizePlatform('linux')).toBe('linux');
    expect(normalizePlatform('')).toBeNull();
  });

  it('reserves the traffic-light area and hides Windows caption buttons', () => {
    expect(rule(':root[data-platform="macos"] .ck-titlebar')).toMatch(/padding-left:\s*76px/);
    expect(rule(':root[data-platform="macos"] .ck-win-controls')).toMatch(/display:\s*none/);
  });
});

describe('toolchain panel', () => {
  const tools: ToolchainEntry[] = [
    ...['sparse', 'super/lpmake', 'payload', 'sdat/blockimgdiff', 'ext4-extract', 'erofs-extract/pack', 'boot/cpio/dtbo', 'brotli/zstd/xz/gzip', 'apk-scanner'].map(
      (name) => ({ name, available: true, builtin: true, path: null, version: 'builtin' }),
    ),
    ...['mkfs.erofs', 'extract.erofs', 'mke2fs', 'e2fsdroid', 'make_ext4fs', 'mkfs.f2fs', 'sload.f2fs', 'dtc', 'afptool', 'imgkit'].map((name) => ({
      name,
      available: name === 'dtc',
      builtin: false,
      path: name === 'dtc' ? 'C:\\Tools\\dtc.exe' : null,
      version: null,
    })),
  ];

  it('groups built-in engines first and never shows an alarming not-installed wall', () => {
    const { ctx, app } = makeCtx();
    const view = createSettingsView(ctx);
    app.store.set({ toolchains: tools });
    const card = view.root.querySelector('.ck-toolchain-card')!;
    const text = card.textContent ?? '';
    expect(text).toContain('内置引擎全就绪');
    expect(text).toContain('+ 1 项外部增强');
    expect(text).toContain('全部就绪，9 项内置');
    expect(text).not.toContain('未安装');
    expect(text).not.toMatch(/\d+ \/ 19 可用/);
    expect(card.querySelectorAll('.ck-engine').length).toBe(9);
    expect(card.querySelectorAll('.ck-engine .cv-badge-success').length).toBe(9);
    const details = card.querySelector('details.ck-ext-group');
    expect(details).not.toBeNull();
    expect(details!.querySelectorAll('.ck-ext-row').length).toBe(10);
    expect(details!.querySelector('.ck-ext-row')?.textContent).toContain('dtc');
    expect(card.querySelector('.ck-toolchain-body')).not.toBeNull();
  });
});

describe('tools workbench', () => {
  it('renders a vertical tool rail with one active canvas panel at a time', () => {
    const { ctx } = makeCtx();
    const view = createToolsView(ctx);
    const tabs = [...view.root.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
    expect(tabs.map((t) => t.querySelector('.ck-tool-tab-title')?.textContent)).toEqual([
      '文件格式与元数据探测',
      '字节与分区对齐换算器',
      '分段 Sparse 镜像合并',
      'Raw 镜像尾部零块裁剪',
      'fstab 配置检查与清理',
      'SELinux 规则转换',
      'MPK 插件归档检查',
    ]);
    expect(view.root.querySelector('[role="tablist"]')?.getAttribute('aria-orientation')).toBe('vertical');
    const visible = (): string[] => [...view.root.querySelectorAll<HTMLElement>('[role="tabpanel"]')].filter((p) => !p.hidden).map((p) => p.id);
    expect(visible()).toEqual(['tool-inspect']);
    tabs[5]!.click();
    expect(visible()).toEqual(['tool-selinux']);
    expect(tabs[5]!.getAttribute('aria-selected')).toBe('true');
    expect(localStorage.getItem('cervine.kitchen.tools.active')).toBe('selinux');
    tabs[1]!.click();
    expect(view.root.querySelectorAll('#tool-byte-calc .ck-calc-cell').length).toBe(12);
    expect(rule('.ck-tools')).toMatch(/grid-template-columns:\s*268px minmax\(0, 1fr\)/);
  });
});
