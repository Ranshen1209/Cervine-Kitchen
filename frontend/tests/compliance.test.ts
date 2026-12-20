import { readdirSync, readFileSync, statSync } from 'node:fs';
import { extname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

import { Api } from '../src/core/api';
import { computeByteCalc, parseNumericInput } from '../src/core/byteCalc';
import { nextBackoffDelay, parseServerEvent } from '../src/core/events';
import { alignUp, baseName, formatBytes, formatDuration, formatPercent, MiB, toHex } from '../src/core/format';
import { sniffBytes } from '../src/core/sniff';
import {
  DEFAULT_PACK_OPTIONS,
  filterApks,
  filterPartitions,
  LogBuffer,
  matchesLogFilter,
  normalizePackOptions,
  parseDebloatList,
  partitionPrimaryAction,
  pickActiveJob,
  pruneSelection,
  selectionState,
  serializeDebloatList,
  Store,
  suggestSuperSize,
  summarizeFormats,
  toggleAllVisible,
  upsertJob,
  validateProjectName,
} from '../src/core/state';
import {
  applyThemeAttributes,
  contrastRatio,
  DEFAULT_THEME,
  hexToOklch,
  loadThemePrefs,
  normalizeThemePrefs,
  PALETTES,
  resolveScheme,
  saveThemePrefs,
  SCHEME_TEXT,
  THEME_STORAGE_KEY,
} from '../src/core/theme';
import type { ApkEntry, PartitionEntry } from '../src/core/types';

const ROOT = fileURLToPath(new URL('..', import.meta.url));
const SCANNED_EXT = new Set(['.ts', '.css', '.html', '.svg', '.json']);

function walk(dir: string): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const full = join(dir, name);
    if (statSync(full).isDirectory()) out.push(...walk(full));
    else if (SCANNED_EXT.has(extname(name))) out.push(full);
  }
  return out;
}

const UI_FILES = [...walk(join(ROOT, 'src')), ...walk(join(ROOT, 'public')), join(ROOT, 'index.html')];
const read = (p: string): string => readFileSync(p, 'utf8');
const rel = (p: string): string => relative(ROOT, p).replace(/\\/g, '/');

/* Written with escapes so this guard file stays clean itself. */
const FORBIDDEN_SYMBOLS =
  /[\u300C\u300D\u300E\u300F\u3010\u3011\u2192\u2190\u2022\u00B7\u2713\u2717\u2715\u00D7\u2014\u2726\u26A1\u26A0\u2026\u2600-\u27BF\uFE0F\p{Extended_Pictographic}]/u;
const FORBIDDEN_DOM = /\b(innerHTML|outerHTML|insertAdjacentHTML)\b|document\.write\s*\(/;

/* ======================================================================= */
describe('compliance: zero emoji and zero decorative unicode symbols', () => {
  it('scans a meaningful file set', () => {
    expect(UI_FILES.length).toBeGreaterThan(20);
    expect(UI_FILES.some((f) => rel(f) === 'index.html')).toBe(true);
  });

  it.each(UI_FILES.map((f) => [rel(f), f]))('%s is free of forbidden symbols', (_name, file) => {
    const content = read(file);
    const lines = content.split('\n');
    lines.forEach((line, i) => {
      const hit = FORBIDDEN_SYMBOLS.exec(line);
      expect(hit, `${rel(file)}:${i + 1} contains forbidden symbol U+${hit?.[0].codePointAt(0)?.toString(16).toUpperCase()}`).toBeNull();
    });
  });
});

describe('compliance: injection-safe DOM construction', () => {
  it.each(UI_FILES.map((f) => [rel(f), f]))('%s never uses markup-string sinks', (_name, file) => {
    expect(FORBIDDEN_DOM.test(read(file)), `${rel(file)} uses a forbidden DOM sink`).toBe(false);
  });

  it('dialogs rely on native semantics (no redundant role="dialog" / aria-modal)', () => {
    for (const f of UI_FILES) {
      const c = read(f);
      expect(/role:\s*'dialog'|role="dialog"|aria-modal/.test(c), rel(f)).toBe(false);
    }
  });

  it('modals are opened with showModal() and popovers use the native popover attribute', () => {
    const dialog = read(join(ROOT, 'src/ui/dialog.ts'));
    expect(dialog).toContain('showModal()');
    expect(dialog).toContain("dialog.returnValue = ''");
    expect(dialog).not.toMatch(/\.show\(\)/);
    const titlebar = read(join(ROOT, 'src/views/titlebar.ts'));
    expect(titlebar).toContain("popover: 'auto'");
    expect(titlebar).toContain('popovertarget');
  });
});

describe('compliance: zero runtime dependencies', () => {
  const pkg = JSON.parse(read(join(ROOT, 'package.json'))) as {
    dependencies?: Record<string, string>;
    devDependencies?: Record<string, string>;
  };

  it('dependencies is an empty object', () => {
    expect(pkg.dependencies).toEqual({});
  });

  it('devDependencies only contain the approved build toolchain', () => {
    const allowed = new Set(['typescript', 'vite', 'vitest', '@types/node', 'jsdom', 'happy-dom']);
    for (const name of Object.keys(pkg.devDependencies ?? {})) expect(allowed.has(name), name).toBe(true);
  });

  it('sources import no bare third-party modules', () => {
    for (const f of walk(join(ROOT, 'src')).filter((p) => p.endsWith('.ts'))) {
      const imports = [...read(f).matchAll(/from\s+'([^']+)'/g)].map((m) => m[1] ?? '');
      for (const spec of imports) expect(spec.startsWith('.'), `${rel(f)} imports ${spec}`).toBe(true);
    }
  });
});

describe('compliance: modern web platform CSS contracts', () => {
  const css = ['tokens.css', 'base.css', 'components.css', 'views.css'].map((n) => read(join(ROOT, 'src/styles', n))).join('\n');

  it('modal dialog scroll containment is declared', () => {
    expect(css).toMatch(/\.cv-dialog:modal\s*\{[^}]*overscroll-behavior:\s*contain/);
    expect(css).toMatch(/\.cv-dialog::backdrop\s*\{[^}]*overflow:\s*hidden[^}]*overscroll-behavior:\s*contain/);
  });

  it('popover anchor positioning is progressive with a fallback', () => {
    expect(css).toContain('@supports (position-area: block-end)');
    expect(css).toContain('@supports not (position-area: block-end)');
  });

  it('tables use a container-query scroll region with sticky header', () => {
    expect(css).toMatch(/\.table-wrapper\s*\{[^}]*container-type:\s*inline-size/);
    expect(css).toMatch(/\.cv-table thead\s*\{[^}]*position:\s*sticky/);
    expect(css).toContain('tabular-nums');
  });

  it('ambient drift pauses for hidden pages, static backdrop and reduced motion', () => {
    expect(css).toContain(':root[data-page-hidden] .bg-orb');
    expect(css).toContain(':root[data-backdrop="static"] .bg-orb');
    expect(css).toMatch(/prefers-reduced-motion:\s*reduce\)\s*\{\s*\.bg-orb/);
  });

  it('defines the three surface tiers with the specified radii', () => {
    expect(css).toMatch(/--cv-radius-lg:\s*20px/);
    expect(css).toMatch(/--cv-radius-quiet:\s*16px/);
    expect(css).toMatch(/\.cv-card\s*\{[^}]*border-radius:\s*var\(--cv-radius-lg\)/);
    expect(css).toMatch(/\.cv-card-quiet\s*\{[^}]*border-radius:\s*var\(--cv-radius-quiet\)/);
    expect(css).toMatch(/\.cv-terminal\s*\{[^}]*background:\s*var\(--cv-term-bg\)/);
  });

  it('declares all three glass materials', () => {
    for (const m of ['mica', 'crystal']) expect(css).toContain(`:root[data-material="${m}"]`);
    expect(css).toContain(':root[data-material="acrylic"]');
    expect(css).toContain('--cv-noise-url');
  });
});

/* ======================================================================= */
describe('theme engine', () => {
  const tokens = read(join(ROOT, 'src/styles/tokens.css'));

  function block(palette: string, scheme: string): string {
    const re = new RegExp(`:root\\[data-palette="${palette}"\\]\\[data-scheme="${scheme}"\\]\\s*\\{([^}]*)\\}`);
    const m = re.exec(tokens);
    expect(m, `missing CSS block for ${palette}/${scheme}`).not.toBeNull();
    return m?.[1] ?? '';
  }
  function token(css: string, name: string): string {
    const m = new RegExp(`--${name}:\\s*(#[0-9a-fA-F]{6})`).exec(css);
    return (m?.[1] ?? '').toLowerCase();
  }

  it('ships exactly the eight Cervine palettes with Cervine #417A69 as default', () => {
    expect(PALETTES.map((p) => p.id)).toEqual(['Cervine', 'River', 'Azure', 'Indigo', 'Glacier', 'Lilac', 'Amber', 'Obsidian']);
    expect(DEFAULT_THEME.palette).toBe('Cervine');
    expect(DEFAULT_THEME.material).toBe('acrylic');
    expect(PALETTES[0]?.light.accent).toBe('#417a69');
  });

  it.each(PALETTES.flatMap((p) => (['light', 'dark'] as const).map((s) => [p.id, s] as const)))(
    '%s / %s registry mirrors tokens.css',
    (id, scheme) => {
      const p = PALETTES.find((x) => x.id === id)!;
      const css = block(id, scheme);
      expect(token(css, 'cv-bg')).toBe(p[scheme].bg);
      expect(token(css, 'cv-accent')).toBe(p[scheme].accent);
      expect(token(css, 'cv-accent-hover')).toBe(p[scheme].accentHover);
      expect(token(css, 'cv-accent-text')).toBe(p[scheme].accentText);
      expect(token(css, 'cv-float-solid')).toBe(p[scheme].floatSolid);
    },
  );

  it.each(PALETTES.flatMap((p) => (['light', 'dark'] as const).map((s) => [p.id, s] as const)))(
    '%s / %s meets WCAG 4.5:1 for text, accent text and button labels',
    (id, scheme) => {
      const p = PALETTES.find((x) => x.id === id)![scheme];
      const t = SCHEME_TEXT[scheme];
      for (const surface of [p.bg, p.floatSolid]) {
        expect(contrastRatio(t.text, surface)).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(t.secondary, surface)).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(t.muted, surface)).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(p.accentText, surface)).toBeGreaterThanOrEqual(4.5);
      }
      expect(contrastRatio(t.accentFg, p.accent)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(t.accentFg, p.accentHover)).toBeGreaterThanOrEqual(4.5);
    },
  );

  it('keeps every accent low-saturation (OKLCH chroma <= 0.12)', () => {
    for (const p of PALETTES) {
      for (const scheme of ['light', 'dark'] as const) {
        expect(hexToOklch(p[scheme].accent).c, `${p.id}/${scheme}`).toBeLessThanOrEqual(0.12);
      }
    }
  });

  it('computes reference contrast and OKLCH values', () => {
    expect(contrastRatio('#000000', '#ffffff')).toBeCloseTo(21, 5);
    expect(contrastRatio('#417a69', '#ffffff')).toBeGreaterThan(4.9);
    const white = hexToOklch('#ffffff');
    expect(white.l).toBeCloseTo(1, 3);
    expect(white.c).toBeLessThan(0.0005);
  });

  it('normalizes untrusted preferences', () => {
    expect(normalizeThemePrefs(null)).toEqual(DEFAULT_THEME);
    expect(normalizeThemePrefs({ palette: 'Nope', scheme: 'dark', material: 'crystal', backdrop: 'static' })).toEqual({
      palette: 'Cervine',
      scheme: 'dark',
      material: 'crystal',
      backdrop: 'static',
    });
  });

  it('resolves system scheme and writes data attributes', () => {
    expect(resolveScheme('system', true)).toBe('dark');
    expect(resolveScheme('system', false)).toBe('light');
    expect(resolveScheme('light', true)).toBe('light');
    const root = { dataset: {} as Record<string, string> } as unknown as HTMLElement;
    const scheme = applyThemeAttributes(root, { palette: 'Lilac', scheme: 'system', material: 'mica', backdrop: 'drift' }, true);
    expect(scheme).toBe('dark');
    expect(root.dataset).toMatchObject({ palette: 'Lilac', scheme: 'dark', material: 'mica', backdrop: 'drift', schemePref: 'system' });
  });

  it('persists preferences under a versioned key that the pre-paint script reads', () => {
    const mem = new Map<string, string>();
    const storage = {
      getItem: (k: string) => mem.get(k) ?? null,
      setItem: (k: string, v: string) => void mem.set(k, v),
    } as unknown as Storage;
    saveThemePrefs(storage, { palette: 'Amber', scheme: 'light', material: 'acrylic', backdrop: 'static' });
    expect(loadThemePrefs(storage).palette).toBe('Amber');
    const html = read(join(ROOT, 'index.html'));
    expect(html).toContain(THEME_STORAGE_KEY);
    for (const p of PALETTES) expect(html).toContain(`'${p.id}'`);
  });
});

/* ======================================================================= */
describe('byte formatter and numeric helpers', () => {
  it('formats binary and decimal sizes', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(1023)).toBe('1023 B');
    expect(formatBytes(1024)).toBe('1.00 KiB');
    expect(formatBytes(1536)).toBe('1.50 KiB');
    expect(formatBytes(1073741824)).toBe('1.00 GiB');
    expect(formatBytes(9126805504)).toBe('8.50 GiB');
    expect(formatBytes(1000, { binary: false })).toBe('1.00 KB');
    expect(formatBytes(1024 * 1024 - 1)).toBe('1.00 MiB');
    expect(formatBytes(null)).toBe('--');
    expect(formatBytes(Number.NaN)).toBe('--');
  });

  it('formats durations and percentages', () => {
    expect(formatDuration(850)).toBe('850 毫秒');
    expect(formatDuration(12_340)).toBe('12.3 秒');
    expect(formatDuration(65_000)).toBe('1 分 05 秒');
    expect(formatDuration(3_720_000)).toBe('1 时 02 分');
    expect(formatPercent(42.6)).toBe('43%');
    expect(formatPercent(140)).toBe('100%');
    expect(formatPercent(null)).toBe('--');
  });

  it('aligns, hex-encodes and extracts base names', () => {
    expect(alignUp(1, 4096)).toBe(4096);
    expect(alignUp(4096, 4096)).toBe(4096);
    expect(alignUp(0, 4096)).toBe(0);
    expect(toHex(4096)).toBe('0x1000');
    expect(baseName('C:\\roms\\songyuan\\payload.bin')).toBe('payload.bin');
    expect(baseName('/data/rom.zip/')).toBe('rom.zip');
  });

  it('parses numeric input including hex and grouping', () => {
    expect(parseNumericInput('0x1000')).toBe(4096);
    expect(parseNumericInput('1,024')).toBe(1024);
    expect(parseNumericInput('1.5')).toBe(1.5);
    expect(parseNumericInput('-1')).toBeNull();
    expect(parseNumericInput('abc')).toBeNull();
  });

  it('mirrors the byte-calc contract locally', () => {
    const r = computeByteCalc('1', 'MiB')!;
    expect(r.bytes).toBe(MiB);
    expect(r.aligned4k).toBe(MiB);
    expect(r.aligned1m).toBe(MiB);
    expect(r.hex).toBe('0x100000');
    expect(r.formatted.find((f) => f.unit === 'KiB')?.value).toBe('1024');
    expect(r.formatted.find((f) => f.unit === '512B 扇区')?.value).toBe('2048');
    const odd = computeByteCalc('5000', 'B')!;
    expect(odd.aligned4k).toBe(8192);
    expect(odd.aligned1m).toBe(MiB);
    expect(computeByteCalc('', 'B')).toBeNull();
  });
});

/* ======================================================================= */
const part = (over: Partial<PartitionEntry>): PartitionEntry => ({
  name: 'system',
  fileName: 'system.img',
  path: '/w/system.img',
  kind: 'image',
  format: 'erofs',
  sizeBytes: 1024,
  hasFsConfig: false,
  hasFileContexts: false,
  fsTypeHint: null,
  inOutput: false,
  ...over,
});

describe('state helpers', () => {
  it('store notifies only on real changes and selector slices', () => {
    const store = new Store({ a: 1, b: 'x' });
    const seen: number[] = [];
    let all = 0;
    store.subscribe(() => (all += 1));
    store.select((s) => s.a, (v) => seen.push(v));
    store.set({ a: 1 });
    store.set({ b: 'y' });
    store.set((s) => ({ a: s.a + 1 }));
    expect(seen).toEqual([2]);
    expect(all).toBe(2);
  });

  it('log buffer evicts beyond capacity and filters by level', () => {
    const buf = new LogBuffer(3);
    const changes: number[] = [];
    buf.subscribe((c) => c.type === 'append' && changes.push(c.evicted));
    buf.push('info', 'a');
    buf.push('debug', 'b');
    buf.push('warn', 'c');
    buf.push('error', 'd');
    expect(buf.entries().map((e) => e.message)).toEqual(['b', 'c', 'd']);
    expect(changes).toEqual([0, 0, 0, 1]);
    expect(buf.filtered('info').map((e) => e.message)).toEqual(['b']);
    expect(buf.filtered('error').map((e) => e.message)).toEqual(['d']);
    expect(matchesLogFilter(buf.entries()[0]!, 'all')).toBe(true);
    buf.clear();
    expect(buf.size).toBe(0);
  });

  it('selection helpers compute tri-state and toggle visible rows', () => {
    const sel = new Set(['a']);
    expect(selectionState(['a', 'b'], sel)).toBe('some');
    expect(selectionState([], sel)).toBe('none');
    const all = toggleAllVisible(['a', 'b'], sel);
    expect(selectionState(['a', 'b'], all)).toBe('all');
    expect(selectionState(['a', 'b'], toggleAllVisible(['a', 'b'], all))).toBe('none');
    expect([...pruneSelection(new Set(['a', 'z']), ['a'])]).toEqual(['a']);
  });

  it('filters partitions by multi-term query and maps primary actions', () => {
    const parts = [part({}), part({ name: 'vendor', fileName: 'vendor', kind: 'directory', format: 'ext4' })];
    expect(filterPartitions(parts, 'VEND ext4').map((p) => p.name)).toEqual(['vendor']);
    expect(filterPartitions(parts, '').length).toBe(2);
    expect(partitionPrimaryAction(parts[0]!)).toBe('unpack');
    expect(partitionPrimaryAction(parts[1]!)).toBe('pack');
  });

  it('summarizes format breakdown with an "other" bucket', () => {
    const parts = ['erofs', 'ext4', 'f2fs', 'boot', 'dtbo', 'vbmeta'].map((f, i) =>
      part({ name: `p${i}`, format: f as PartitionEntry['format'], sizeBytes: 100 - i }),
    );
    const rows = summarizeFormats(parts, 4);
    expect(rows.length).toBe(4);
    expect(rows[3]?.format).toBe('other');
    expect(rows[3]?.count).toBe(3);
  });

  it('suggests 1 MiB aligned super sizes with A/B doubling', () => {
    expect(suggestSuperSize([], 'a_only')).toBe(0);
    expect(suggestSuperSize([1], 'a_only')).toBe(5 * MiB);
    expect(suggestSuperSize([MiB, MiB + 1], 'virtual_ab')).toBe(7 * MiB);
    expect(suggestSuperSize([MiB], 'ab')).toBe(6 * MiB);
  });

  it('validates project names', () => {
    expect(validateProjectName('  ')).not.toBeNull();
    expect(validateProjectName('rom/1')).not.toBeNull();
    expect(validateProjectName('Songyuan', ['songyuan'])).not.toBeNull();
    expect(validateProjectName('songyuan-os4_20261219')).toBeNull();
  });

  it('parses and serializes debloat lists in JSON and TXT forms', () => {
    expect(parseDebloatList('["com.a.b", "bad", "com.a.b"]')).toEqual(['com.a.b']);
    expect(parseDebloatList('{"packages":[{"packageName":"com.x.y"},"com.z.w"]}')).toEqual(['com.x.y', 'com.z.w']);
    expect(parseDebloatList('# header\ncom.miui.a  # note\n\ncom.miui.b,extra\n// c\n')).toEqual(['com.miui.a', 'com.miui.b']);
    const pkgs = ['com.miui.a', 'com.miui.b'];
    const at = '2026-12-19T00:00:00.000Z';
    expect(parseDebloatList(serializeDebloatList(pkgs, 'json', { project: 'p', generatedAt: at }))).toEqual(pkgs);
    expect(parseDebloatList(serializeDebloatList(pkgs, 'txt', { project: 'p', generatedAt: at }))).toEqual(pkgs);
    expect(JSON.parse(serializeDebloatList(pkgs, 'json', { generatedAt: at })).format).toBe('cervine-kitchen.debloat/1');
  });

  it('filters apks by partition, category and query', () => {
    const apk = (o: Partial<ApkEntry>): ApkEntry => ({
      id: '1', packageName: 'com.a.b', label: 'A', versionName: '1', versionCode: 1, minSdk: 30, targetSdk: 35,
      partition: 'product', category: 'app', relPath: 'product/app/A', sizeBytes: 1, iconDataUrl: null, ...o,
    });
    const list = [apk({}), apk({ id: '2', packageName: 'com.miui.x', label: 'X', partition: 'system', category: 'priv-app', relPath: 'system/priv-app/X' })];
    expect(filterApks(list, { partition: 'system', category: 'all', query: '' }).length).toBe(1);
    expect(filterApks(list, { partition: 'all', category: 'priv-app', query: 'miui' }).length).toBe(1);
    expect(filterApks(list, { partition: 'all', category: 'overlay', query: '' }).length).toBe(0);
  });

  it('normalizes pack options against contract enums and ranges', () => {
    expect(normalizePackOptions(undefined)).toEqual(DEFAULT_PACK_OPTIONS);
    const n = normalizePackOptions({ outputFormat: 'zip', erofsCompression: 'zstd', erofsLevel: 99, brotliQuality: -4, datVersion: 9, utcTimestamp: 12.7 });
    expect(n.outputFormat).toBe('raw');
    expect(n.erofsLevel).toBe(22);
    expect(n.brotliQuality).toBe(0);
    expect(n.datVersion).toBe(4);
    expect(n.utcTimestamp).toBe(12);
    expect(normalizePackOptions({ erofsCompression: 'none', erofsLevel: 5 }).erofsLevel).toBe(0);
  });

  it('tracks jobs and picks the latest running one', () => {
    let jobs = upsertJob([], { id: 'a', title: 'A' });
    jobs = upsertJob(jobs, { id: 'b', title: 'B' });
    expect(pickActiveJob(jobs)?.id).toBe('b');
    jobs = upsertJob(jobs, { id: 'b', status: 'completed' });
    expect(pickActiveJob(jobs)?.id).toBe('a');
    jobs = upsertJob(jobs, { id: 'a', status: 'failed' });
    expect(pickActiveJob(jobs)).toBeNull();
    let many = jobs;
    for (let i = 0; i < 40; i += 1) many = upsertJob(many, { id: `j${i}`, status: 'completed' }, 5);
    expect(many.length).toBe(5);
  });
});

/* ======================================================================= */
describe('event stream contract', () => {
  it('backs off exponentially with bounded jitter', () => {
    expect(nextBackoffDelay(0, () => 0)).toBe(500);
    expect(nextBackoffDelay(1, () => 0)).toBe(1000);
    expect(nextBackoffDelay(3, () => 1)).toBe(5000);
    expect(nextBackoffDelay(50, () => 1)).toBe(30_000);
  });

  it('validates every server event type', () => {
    expect(parseServerEvent('{"type":"job_started","jobId":"j1","title":"Unpack","startedAt":"t"}')).toMatchObject({ type: 'job_started', title: 'Unpack' });
    expect(parseServerEvent('{"type":"job_progress","jobId":"j1","percent":null,"message":"m","step":1,"totalSteps":3}')).toMatchObject({ percent: null, step: 1 });
    expect(parseServerEvent('{"type":"job_log","jobId":null,"level":"warn","message":"w","timestamp":"t"}')).toMatchObject({ level: 'warn', jobId: null });
    expect(parseServerEvent('{"type":"job_finished","jobId":"j1","status":"failed","durationMs":5,"error":"e"}')).toMatchObject({ status: 'failed', error: 'e' });
    expect(parseServerEvent('{"type":"workspace_changed","project":null}')).toEqual({ type: 'workspace_changed', project: null });
    expect(parseServerEvent('{"type":"job_progress"}')).toBeNull();
    expect(parseServerEvent('not json')).toBeNull();
    expect(parseServerEvent('{"type":"unknown"}')).toBeNull();
  });
});

describe('api client contract', () => {
  function fakeFetch(calls: { url: string; init?: RequestInit }[], body: unknown = { jobId: 'j1' }, status = 200) {
    return async (url: string, init?: RequestInit): Promise<Response> => {
      calls.push({ url, init });
      return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
    };
  }

  it('encodes project names and sends camelCase JSON bodies', async () => {
    const calls: { url: string; init?: RequestInit }[] = [];
    const api = new Api('', fakeFetch(calls));
    await api.pack('My ROM', { ...DEFAULT_PACK_OPTIONS, partitions: ['system'] });
    await api.packSuper('p', { partitions: ['system'], groupName: 'main', blockDeviceName: 'super', superSizeBytes: 1, slotMode: 'ab', sparse: true, readonly: true, deleteSource: false });
    await api.cancelJob('job/1');
    await api.deleteProject('a b');
    expect(calls[0]?.url).toBe('/api/projects/My%20ROM/pack');
    expect(calls[0]?.init?.method).toBe('POST');
    expect(JSON.parse(String(calls[0]?.init?.body))).toMatchObject({ partitions: ['system'], outputFormat: 'raw', erofsCompression: 'lz4hc', patchFileContexts: true });
    expect(calls[1]?.url).toBe('/api/projects/p/pack-super');
    expect(calls[2]?.url).toBe('/api/jobs/job%2F1/cancel');
    expect(calls[3]?.init?.method).toBe('DELETE');
  });

  it('surfaces server error messages', async () => {
    const api = new Api('', fakeFetch([], { error: '项目不存在' }, 404));
    await expect(api.summary('x')).rejects.toMatchObject({ status: 404, message: '项目不存在' });
  });
});

describe('dropped file sniffing', () => {
  const buf = (size: number, at: number, bytes: number[]): Uint8Array => {
    const b = new Uint8Array(size);
    b.set(bytes, at);
    return b;
  };

  it('detects common Android formats by magic bytes', () => {
    expect(sniffBytes(buf(16, 0, [0x50, 0x4b, 0x03, 0x04]), 'rom.zip').format).toBe('zip');
    expect(sniffBytes(buf(16, 0, [0x43, 0x72, 0x41, 0x55]), 'payload.bin').format).toBe('payload');
    expect(sniffBytes(buf(16, 0, [0x3a, 0xff, 0x26, 0xed]), 'system.img').format).toBe('sparse');
    expect(sniffBytes(buf(2048, 1080, [0x53, 0xef]), 'vendor.img').format).toBe('ext4');
    expect(sniffBytes(buf(2048, 1024, [0xe2, 0xe1, 0xf5, 0xe0]), 'system.img').format).toBe('erofs');
    expect(sniffBytes(buf(8192, 4096, [0x67, 0x44, 0x6c, 0x61]), 'super.img').format).toBe('super');
    expect(sniffBytes(new Uint8Array(4), 'system.new.dat.br').format).toBe('br');
    const unknown = sniffBytes(new Uint8Array(4), 'notes.txt');
    expect(unknown.format).toBe('unknown');
    expect(unknown.importable).toBe(false);
  });
});
