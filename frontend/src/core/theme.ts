/*
 * Cervine theme engine: palette x scheme x material x backdrop.
 * The registry below mirrors src/styles/tokens.css; tests assert they match
 * and that every palette satisfies WCAG >= 4.5:1 and OKLCH chroma <= 0.12.
 */

import { readJson, writeJson } from './state';

export type PaletteId = 'Cervine' | 'River' | 'Azure' | 'Indigo' | 'Glacier' | 'Lilac' | 'Amber' | 'Obsidian';
export type SchemePref = 'system' | 'light' | 'dark';
export type ResolvedScheme = 'light' | 'dark';
export type Material = 'acrylic' | 'mica' | 'crystal';
export type Backdrop = 'drift' | 'static';

export interface SchemeSeed {
  bg: string;
  floatSolid: string;
  accent: string;
  accentHover: string;
  accentText: string;
}

export interface PaletteDef {
  id: PaletteId;
  name: string;
  light: SchemeSeed;
  dark: SchemeSeed;
}

export const SCHEME_TEXT: Record<ResolvedScheme, { text: string; secondary: string; muted: string; accentFg: string }> = {
  light: { text: '#11181c', secondary: '#3b484d', muted: '#546268', accentFg: '#ffffff' },
  dark: { text: '#f1f5f4', secondary: '#c6d1cf', muted: '#9aa9a6', accentFg: '#0f1715' },
};

export const PALETTES: readonly PaletteDef[] = [
  {
    id: 'Cervine',
    name: '鹿林青绿',
    light: { bg: '#e7efec', floatSolid: '#f4f9f7', accent: '#417a69', accentHover: '#356657', accentText: '#356657' },
    dark: { bg: '#121917', floatSolid: '#1a2624', accent: '#6db89f', accentHover: '#82c7b0', accentText: '#6db89f' },
  },
  {
    id: 'River',
    name: '睡莲池青',
    light: { bg: '#eff4f3', floatSolid: '#f7fbfa', accent: '#46746e', accentHover: '#38605b', accentText: '#38605b' },
    dark: { bg: '#131b1a', floatSolid: '#1b2627', accent: '#88b9b0', accentHover: '#9ec8c0', accentText: '#88b9b0' },
  },
  {
    id: 'Azure',
    name: '塞纳晨雾',
    light: { bg: '#eff3f7', floatSolid: '#f7fafc', accent: '#486d93', accentHover: '#3b5c7e', accentText: '#3b5c7e' },
    dark: { bg: '#141920', floatSolid: '#1d2530', accent: '#93b2d4', accentHover: '#a8c3e0', accentText: '#93b2d4' },
  },
  {
    id: 'Indigo',
    name: '鸢尾灰蓝',
    light: { bg: '#f1f2f7', floatSolid: '#f8f9fc', accent: '#566194', accentHover: '#46507e', accentText: '#46507e' },
    dark: { bg: '#151720', floatSolid: '#1f2332', accent: '#a0a9d4', accentHover: '#b3bbe0', accentText: '#a0a9d4' },
  },
  {
    id: 'Glacier',
    name: '冰川蓝',
    light: { bg: '#edf3f5', floatSolid: '#f6fafb', accent: '#3d7088', accentHover: '#315d72', accentText: '#315d72' },
    dark: { bg: '#11181c', floatSolid: '#19252b', accent: '#8cc0d4', accentHover: '#a3cfe0', accentText: '#8cc0d4' },
  },
  {
    id: 'Lilac',
    name: '暮丁香',
    light: { bg: '#f3f1f7', floatSolid: '#faf8fc', accent: '#6e5b9e', accentHover: '#5d4b8a', accentText: '#5d4b8a' },
    dark: { bg: '#17151f', floatSolid: '#232032', accent: '#b1a3dc', accentHover: '#c2b6e6', accentText: '#b1a3dc' },
  },
  {
    id: 'Amber',
    name: '蜜琥珀',
    light: { bg: '#f7f2ef', floatSolid: '#fcf9f7', accent: '#995e40', accentHover: '#834e33', accentText: '#834e33' },
    dark: { bg: '#1d1714', floatSolid: '#282220', accent: '#dda688', accentHover: '#e8b89e', accentText: '#dda688' },
  },
  {
    id: 'Obsidian',
    name: '曜石黑',
    light: { bg: '#eef0f2', floatSolid: '#f7f8fa', accent: '#4b5563', accentHover: '#3c4450', accentText: '#3c4450' },
    dark: { bg: '#0d0f12', floatSolid: '#171a1f', accent: '#b4bcc8', accentHover: '#c8cfd9', accentText: '#b4bcc8' },
  },
];

export const MATERIALS: readonly { id: Material; label: string }[] = [
  { id: 'acrylic', label: '毛玻璃' },
  { id: 'mica', label: '云母' },
  { id: 'crystal', label: '晶透' },
];

export const SCHEMES: readonly { id: SchemePref; label: string }[] = [
  { id: 'system', label: '跟随系统' },
  { id: 'light', label: '浅色' },
  { id: 'dark', label: '深色' },
];

export const BACKDROPS: readonly { id: Backdrop; label: string }[] = [
  { id: 'drift', label: '动态光晕' },
  { id: 'static', label: '静态背景' },
];

export interface ThemePrefs {
  palette: PaletteId;
  scheme: SchemePref;
  material: Material;
  backdrop: Backdrop;
}

export const THEME_STORAGE_KEY = 'cervine.kitchen.theme.v1';

export const DEFAULT_THEME: Readonly<ThemePrefs> = Object.freeze({
  palette: 'Cervine',
  scheme: 'system',
  material: 'acrylic',
  backdrop: 'drift',
});

export function getPalette(id: PaletteId): PaletteDef {
  return PALETTES.find((p) => p.id === id) ?? PALETTES[0]!;
}

export function normalizeThemePrefs(raw: unknown): ThemePrefs {
  const r = raw && typeof raw === 'object' ? (raw as Record<string, unknown>) : {};
  const palette = PALETTES.some((p) => p.id === r.palette) ? (r.palette as PaletteId) : DEFAULT_THEME.palette;
  const scheme = SCHEMES.some((s) => s.id === r.scheme) ? (r.scheme as SchemePref) : DEFAULT_THEME.scheme;
  const material = MATERIALS.some((m) => m.id === r.material) ? (r.material as Material) : DEFAULT_THEME.material;
  const backdrop = BACKDROPS.some((b) => b.id === r.backdrop) ? (r.backdrop as Backdrop) : DEFAULT_THEME.backdrop;
  return { palette, scheme, material, backdrop };
}

export function resolveScheme(pref: SchemePref, systemDark: boolean): ResolvedScheme {
  if (pref === 'system') return systemDark ? 'dark' : 'light';
  return pref;
}

export function loadThemePrefs(storage: Storage | null | undefined): ThemePrefs {
  return normalizeThemePrefs(readJson(storage, THEME_STORAGE_KEY));
}

export function saveThemePrefs(storage: Storage | null | undefined, prefs: ThemePrefs): void {
  writeJson(storage, THEME_STORAGE_KEY, prefs);
}

/** Writes the four theme data attributes consumed by tokens.css. */
export function applyThemeAttributes(root: HTMLElement, prefs: ThemePrefs, systemDark: boolean): ResolvedScheme {
  const scheme = resolveScheme(prefs.scheme, systemDark);
  root.dataset.palette = prefs.palette;
  root.dataset.scheme = scheme;
  root.dataset.schemePref = prefs.scheme;
  root.dataset.material = prefs.material;
  root.dataset.backdrop = prefs.backdrop;
  return scheme;
}

/* ------------------------------------------------------ Color science */

export function parseHex(hex: string): [number, number, number] {
  const clean = hex.trim().replace(/^#/, '');
  const full = clean.length === 3 ? clean.split('').map((c) => c + c).join('') : clean;
  if (!/^[0-9a-f]{6}$/i.test(full)) throw new Error(`Invalid hex color: ${hex}`);
  return [0, 2, 4].map((i) => Number.parseInt(full.slice(i, i + 2), 16)) as [number, number, number];
}

function srgbToLinear(channel: number): number {
  const c = channel / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

export function relativeLuminance(hex: string): number {
  const [r, g, b] = parseHex(hex).map(srgbToLinear) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrastRatio(a: string, b: string): number {
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  const [hi, lo] = la >= lb ? [la, lb] : [lb, la];
  return (hi + 0.05) / (lo + 0.05);
}

export interface Oklch {
  l: number;
  c: number;
  h: number;
}

export function hexToOklch(hex: string): Oklch {
  const [r, g, b] = parseHex(hex).map(srgbToLinear) as [number, number, number];
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  const C = Math.sqrt(A * A + B * B);
  let H = (Math.atan2(B, A) * 180) / Math.PI;
  if (H < 0) H += 360;
  return { l: L, c: C, h: H };
}

/* ------------------------------------------------------ Controller */

type ThemeListener = (prefs: ThemePrefs, scheme: ResolvedScheme) => void;

export class ThemeController {
  private prefs: ThemePrefs;
  private scheme: ResolvedScheme = 'light';
  private readonly listeners = new Set<ThemeListener>();
  private readonly mql: MediaQueryList | null;

  constructor(
    private readonly doc: Document,
    private readonly storage: Storage | null,
  ) {
    this.prefs = loadThemePrefs(storage);
    const view = doc.defaultView;
    this.mql = view && typeof view.matchMedia === 'function' ? view.matchMedia('(prefers-color-scheme: dark)') : null;
  }

  init(): void {
    this.apply();
    this.mql?.addEventListener('change', () => {
      if (this.prefs.scheme === 'system') this.apply();
    });
    this.doc.addEventListener('visibilitychange', () => this.syncVisibility());
    this.syncVisibility();
  }

  get(): ThemePrefs {
    return this.prefs;
  }

  resolved(): ResolvedScheme {
    return this.scheme;
  }

  update(patch: Partial<ThemePrefs>): void {
    this.prefs = normalizeThemePrefs({ ...this.prefs, ...patch });
    saveThemePrefs(this.storage, this.prefs);
    this.apply();
  }

  subscribe(listener: ThemeListener): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private apply(): void {
    const root = this.doc.documentElement;
    this.scheme = applyThemeAttributes(root, this.prefs, this.mql?.matches ?? false);
    const meta = this.doc.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
    if (meta) meta.content = getPalette(this.prefs.palette)[this.scheme].bg;
    for (const l of [...this.listeners]) l(this.prefs, this.scheme);
  }

  /* Pauses the ambient drift whenever the page is hidden (zero GPU in background). */
  private syncVisibility(): void {
    this.doc.documentElement.toggleAttribute('data-page-hidden', this.doc.hidden);
  }
}
