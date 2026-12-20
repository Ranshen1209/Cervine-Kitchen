/* Inline SVG icon set (stroke icons on a 24px grid) + the Cervine deer logo. */

const SVG_NS = 'http://www.w3.org/2000/svg';

const ICONS = {
  overview: ['M3 4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z', 'M13 4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-6a1 1 0 0 1-1-1z', 'M13 13a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-6a1 1 0 0 1-1-1z', 'M3 17a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v3a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z'],
  projects: ['M12 2 2 7l10 5 10-5-10-5z', 'M2 17l10 5 10-5', 'M2 12l10 5 10-5'],
  packaging: ['M16.5 9.4 7.5 4.21', 'M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z', 'M3.27 6.96 12 12.01l8.73-5.05', 'M12 22.08V12'],
  apks: ['M5 4h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z', 'M15 4h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z', 'M5 14h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z', 'M17 14v6', 'M14 17h6'],
  tools: ['M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z'],
  settings: ['M21 4h-7', 'M10 4H3', 'M21 12h-9', 'M8 12H3', 'M21 20h-5', 'M12 20H3', 'M14 2v4', 'M8 10v4', 'M16 18v4'],
  refresh: ['M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8', 'M3 3v5h5', 'M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16', 'M16 16h5v5'],
  palette: ['M12 22a10 10 0 1 1 10-10c0 2.5-2 3.5-4 3.5h-1.5a1.5 1.5 0 0 0-1 2.6c.6.6.5 1.9-.5 2.9-.8.7-1.9 1-3 1z', 'M7.5 10.5h.01', 'M10.5 7h.01', 'M15.5 7.5h.01'],
  plus: ['M12 5v14', 'M5 12h14'],
  trash: ['M3 6h18', 'M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6', 'M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2', 'M10 11v6', 'M14 11v6'],
  edit: ['M12 20h9', 'M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4z'],
  import: ['M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4', 'M7 10l5 5 5-5', 'M12 15V3'],
  export: ['M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4', 'M17 8l-5-5-5 5', 'M12 3v12'],
  folderOpen: ['M6 14l1.45-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.55 6a2 2 0 0 1-1.94 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.93a2 2 0 0 1 1.66.9l.82 1.2a2 2 0 0 0 1.66.9H18a2 2 0 0 1 2 2v2'],
  folder: ['M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.93a2 2 0 0 1-1.66-.9l-.82-1.2A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13c0 1.1.9 2 2 2z'],
  unpack: ['M2 4h20v4H2z', 'M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8', 'M12 18v-7', 'M9 14l3-3 3 3'],
  pack: ['M2 4h20v4H2z', 'M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8', 'M12 11v7', 'M9 15l3 3 3-3'],
  restore: ['M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8', 'M3 3v5h5', 'M12 7v5l3 2'],
  search: ['M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16z', 'M21 21l-4.35-4.35'],
  info: ['M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20z', 'M12 16v-4', 'M12 8h.01'],
  inspect: ['M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z', 'M14 2v6h6', 'M11.5 17a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5z', 'M13.3 16.3 15 18'],
  check: ['M20 6 9 17l-5-5'],
  x: ['M18 6 6 18', 'M6 6l12 12'],
  chevronDown: ['M6 9l6 6 6-6'],
  chevronUp: ['M18 15l-6-6-6 6'],
  chevronRight: ['M9 18l6-6-6-6'],
  copy: ['M20 8H10a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V10a2 2 0 0 0-2-2z', 'M4 16a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2'],
  eraser: ['M7 21l-4.3-4.3a1 1 0 0 1 0-1.4l10-10a1 1 0 0 1 1.4 0l5.6 5.6a1 1 0 0 1 0 1.4L11 21', 'M22 21H7', 'M5 11l9 9'],
  stop: ['M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20z', 'M9 9h6v6H9z'],
  terminal: ['M4 17l6-6-6-6', 'M12 19h8'],
  cpu: ['M6 6h12v12H6z', 'M9 9h6v6H9z', 'M9 2v4', 'M15 2v4', 'M9 18v4', 'M15 18v4', 'M18 9h4', 'M18 15h4', 'M2 9h4', 'M2 15h4'],
  drive: ['M22 12H2', 'M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z', 'M6 16h.01', 'M10 16h.01'],
  phone: ['M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z', 'M11 18h2'],
  shield: ['M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z', 'M9 12l2 2 4-4'],
  file: ['M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z', 'M14 2v6h6'],
  calculator: ['M6 2h12a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z', 'M8 6h8v3H8z', 'M8 13h.01', 'M12 13h.01', 'M16 13h.01', 'M8 17h.01', 'M12 17h.01', 'M16 17h.01'],
  merge: ['M18 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6z', 'M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6z', 'M6 21V9a9 9 0 0 0 9 9'],
  scissors: ['M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6z', 'M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6z', 'M20 4 8.12 15.88', 'M14.47 14.48 20 20', 'M8.12 8.12 12 12'],
  listChecks: ['M3 17l2 2 4-4', 'M3 7l2 2 4-4', 'M13 6h8', 'M13 12h8', 'M13 18h8'],
  code: ['M16 18l6-6-6-6', 'M8 6l-6 6 6 6'],
  puzzle: ['M15 4a2 2 0 1 0-4 0v1H7a1 1 0 0 0-1 1v4h1a2 2 0 1 1 0 4H6v4a1 1 0 0 0 1 1h4v-1a2 2 0 1 1 4 0v1h4a1 1 0 0 0 1-1v-4h-1a2 2 0 1 1 0-4h1V6a1 1 0 0 0-1-1h-4z'],
  alert: ['M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z', 'M12 9v4', 'M12 17h.01'],
  checkCircle: ['M22 11.08V12a10 10 0 1 1-5.93-9.14', 'M22 4 12 14.01l-3-3'],
  xCircle: ['M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20z', 'M15 9l-6 6', 'M9 9l6 6'],
  activity: ['M22 12h-4l-3 9L9 3l-3 9H2'],
  database: ['M12 8c4.97 0 9-1.34 9-3s-4.03-3-9-3-9 1.34-9 3 4.03 3 9 3z', 'M21 12c0 1.66-4 3-9 3s-9-1.34-9-3', 'M3 5v14c0 1.66 4 3 9 3s9-1.34 9-3V5'],
  convert: ['M17 1l4 4-4 4', 'M3 11V9a4 4 0 0 1 4-4h14', 'M7 23l-4-4 4-4', 'M21 13v2a4 4 0 0 1-4 4H3'],
  archive: ['M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z', 'M14 2v6h6', 'M10 6h1', 'M10 9h1', 'M10 12h1', 'M9 15h3v3H9z'],
  app: ['M7 3h10a4 4 0 0 1 4 4v10a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4V7a4 4 0 0 1 4-4z', 'M8.5 9.5h.01', 'M15.5 9.5h.01', 'M8 15c1.2 1.3 2.5 2 4 2s2.8-.7 4-2'],
  external: ['M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6', 'M15 3h6v6', 'M10 14 21 3'],
  more: ['M5 12h.01', 'M12 12h.01', 'M19 12h.01'],
  clock: ['M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20z', 'M12 6v6l4 2'],
  wand: ['M15 4V2', 'M15 16v-2', 'M8 9h2', 'M20 9h2', 'M17.8 11.8 19 13', 'M15 9h.01', 'M17.8 6.2 19 5', 'M3 21l9-9', 'M12.2 6.2 11 5'],
  layers: ['M12 3 3 8l9 5 9-5-9-5z', 'M3 13l9 5 9-5'],
  filter: ['M22 3H2l8 9.46V19l4 2v-8.54z'],
  upload: ['M4 14.9A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.24', 'M12 12v9', 'M16 16l-4-4-4 4'],
  zap: ['M13 2 3 14h9l-1 8 10-12h-9l1-8z'],
  winMinimize: ['M3 8.5h10'],
  winMaximize: ['M4.8 3h6.4A1.8 1.8 0 0 1 13 4.8v6.4a1.8 1.8 0 0 1-1.8 1.8H4.8A1.8 1.8 0 0 1 3 11.2V4.8A1.8 1.8 0 0 1 4.8 3z'],
  winClose: ['M3.8 3.8l8.4 8.4', 'M12.2 3.8l-8.4 8.4'],
} as const;

export type IconName = keyof typeof ICONS;

const SMALL_GRID: ReadonlySet<IconName> = new Set<IconName>(['winMinimize', 'winMaximize', 'winClose']);

export interface IconOptions {
  size?: number;
  class?: string;
  label?: string;
  strokeWidth?: number;
}

export function icon(name: IconName, opts: IconOptions = {}): SVGSVGElement {
  const size = opts.size ?? 16;
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('viewBox', SMALL_GRID.has(name) ? '0 0 16 16' : '0 0 24 24');
  svg.setAttribute('width', String(size));
  svg.setAttribute('height', String(size));
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', String(opts.strokeWidth ?? (SMALL_GRID.has(name) ? 1.5 : 1.8)));
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('class', opts.class ? `cv-icon ${opts.class}` : 'cv-icon');
  svg.setAttribute('data-icon', name);
  if (opts.label) {
    svg.setAttribute('role', 'img');
    svg.setAttribute('aria-label', opts.label);
  } else {
    svg.setAttribute('aria-hidden', 'true');
  }
  svg.setAttribute('focusable', 'false');
  for (const d of ICONS[name]) {
    const path = document.createElementNS(SVG_NS, 'path');
    path.setAttribute('d', d);
    svg.appendChild(path);
  }
  return svg;
}

export function hasIcon(name: string): name is IconName {
  return Object.prototype.hasOwnProperty.call(ICONS, name);
}

export const ICON_NAMES = Object.keys(ICONS) as IconName[];

/* Exact Cervine deer mark (mirrors public/favicon.svg). */
const DEER_STROKES = [
  'M48 38C36 34 29 25 29 17M35 31C33 26 34 20 37 14M31.3 24.3C27 24 24 23 22 22',
  'M49 38C57 35 62 29 63 23M59 31C63 30 67 27 69 23M62 26C58 25 56 22 56 18',
];
const DEER_FILLS = [
  'M29 78C26 68 28 55 35 46C38.2 41.2 42.04 38.32 46.52 37.872C47.64 37.76 48.8 37.48 50 37.2C53 36.5 56 36.5 59 39L70 35.5C72 34.9 74 35.8 73.6 38.1C73 41 70.6 42.9 66.8 44.5L61.1 47C56.5 49.6 53.5 53.7 54.1 58.7C55.1 65.3 60.4 68.4 65.7 70.1Q67.7 70.9 66 72.2C57.7 78.1 42 83 29 78Z',
  'M47 40C41.3 33.8 34 32.1 29.2 34C33.2 39.4 39.8 42.4 47 40Z',
];

export const BRAND_COLOR = '#555250';

const BRAND_BG_START = '#64615E';
const BRAND_BG_END = '#474443';
let brandLogoSeq = 0;

function svgEl<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string>): SVGElementTagNameMap[K] {
  const el = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
  return el;
}

function deerGroup(transform: string, color: string, opacity?: string): SVGGElement {
  const attrs: Record<string, string> = { transform };
  if (opacity) attrs.opacity = opacity;
  const group = svgEl('g', attrs);
  for (const d of DEER_STROKES) {
    group.appendChild(
      svgEl('path', {
        d,
        fill: 'none',
        stroke: color,
        'stroke-width': '2.8',
        'stroke-linecap': 'round',
        'stroke-linejoin': 'round',
      }),
    );
  }
  for (const d of DEER_FILLS) {
    group.appendChild(svgEl('path', { d, fill: color }));
  }
  return group;
}

export function brandLogo(size = 24, label = 'Cervine'): SVGSVGElement {
  brandLogoSeq += 1;
  const bgId = `cv-brand-bg-${brandLogoSeq}`;
  const sheenId = `cv-brand-sheen-${brandLogoSeq}`;

  const svg = svgEl('svg', {
    viewBox: '0 0 108 108',
    width: String(size),
    height: String(size),
    class: 'cv-brand-logo',
    role: 'img',
    'aria-label': label,
  });

  const defs = svgEl('defs', {});
  const bgGrad = svgEl('linearGradient', {
    id: bgId,
    gradientUnits: 'userSpaceOnUse',
    x1: '35.5',
    y1: '3.3',
    x2: '72.5',
    y2: '104.7',
  });
  bgGrad.appendChild(svgEl('stop', { offset: '0%', 'stop-color': BRAND_BG_START }));
  bgGrad.appendChild(svgEl('stop', { offset: '100%', 'stop-color': BRAND_BG_END }));
  defs.appendChild(bgGrad);

  const sheenGrad = svgEl('radialGradient', {
    id: sheenId,
    gradientUnits: 'userSpaceOnUse',
    cx: '54',
    cy: '24',
    r: '62',
  });
  sheenGrad.appendChild(svgEl('stop', { offset: '0%', 'stop-color': '#FFFFFF', 'stop-opacity': '0.06' }));
  sheenGrad.appendChild(svgEl('stop', { offset: '100%', 'stop-color': '#FFFFFF', 'stop-opacity': '0' }));
  defs.appendChild(sheenGrad);
  svg.appendChild(defs);

  svg.appendChild(svgEl('rect', { x: '0', y: '0', width: '108', height: '108', rx: '24', fill: `url(#${bgId})` }));
  svg.appendChild(svgEl('rect', { x: '0', y: '0', width: '108', height: '108', rx: '24', fill: `url(#${sheenId})` }));
  svg.appendChild(deerGroup('translate(-1.68 0.30) scale(1.16)', '#000000', '0.08'));
  svg.appendChild(deerGroup('translate(-1.68 -1.10) scale(1.16)', '#FFFFFF'));
  return svg;
}
