// @vitest-environment jsdom
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

import { formatBytes } from '../src/core/format';
import { badge, segmented, switchRow, tableShell } from '../src/ui/controls';
import { h, setChildren } from '../src/ui/dom';
import { BRAND_COLOR, brandLogo, icon, ICON_NAMES } from '../src/ui/icons';

describe('DOM builders', () => {
  it('treats strings as text, never as markup', () => {
    const el = h('div', { class: ['a', false, 'b'], attrs: { 'data-x': 1, hidden: false } }, '<img src=x onerror=alert(1)>', 42);
    expect(el.className).toBe('a b');
    expect(el.childElementCount).toBe(0);
    expect(el.textContent).toBe('<img src=x onerror=alert(1)>42');
    expect(el.getAttribute('data-x')).toBe('1');
    expect(el.hasAttribute('hidden')).toBe(false);
    setChildren(el, h('span', { text: 'ok' }));
    expect(el.textContent).toBe('ok');
  });

  it('renders every icon as an aria-hidden inline SVG', () => {
    for (const name of ICON_NAMES) {
      const svg = icon(name);
      expect(svg.namespaceURI).toBe('http://www.w3.org/2000/svg');
      expect(svg.getAttribute('aria-hidden')).toBe('true');
      expect(svg.querySelectorAll('path').length).toBeGreaterThan(0);
    }
    expect(icon('info', { label: '信息' }).getAttribute('role')).toBe('img');
  });

  it('renders the Warm Graphite Cervine deer logo matching favicon.svg', () => {
    const favicon = readFileSync(join(process.cwd(), 'public', 'favicon.svg'), 'utf8');
    expect(BRAND_COLOR).toBe('#555250');

    const logo = brandLogo(24);
    const secondLogo = brandLogo(32);

    const linear = logo.querySelector('linearGradient');
    expect(linear?.getAttribute('gradientUnits')).toBe('userSpaceOnUse');
    expect(linear?.getAttribute('x1')).toBe('35.5');
    expect(linear?.getAttribute('y1')).toBe('3.3');
    expect(linear?.getAttribute('x2')).toBe('72.5');
    expect(linear?.getAttribute('y2')).toBe('104.7');
    const linearStops = [...(linear?.querySelectorAll('stop') ?? [])].map((s) => s.getAttribute('stop-color'));
    expect(linearStops).toEqual(['#64615E', '#474443']);
    expect(favicon).toContain('stop-color="#64615E"');
    expect(favicon).toContain('stop-color="#474443"');

    const radial = logo.querySelector('radialGradient');
    expect(radial?.getAttribute('cx')).toBe('54');
    expect(radial?.getAttribute('cy')).toBe('24');
    expect(radial?.getAttribute('r')).toBe('62');
    const radialStops = [...(radial?.querySelectorAll('stop') ?? [])].map((s) => [s.getAttribute('stop-color'), s.getAttribute('stop-opacity')]);
    expect(radialStops).toEqual([
      ['#FFFFFF', '0.06'],
      ['#FFFFFF', '0'],
    ]);

    const bgId = linear?.getAttribute('id');
    const sheenId = radial?.getAttribute('id');
    expect(bgId).toBeTruthy();
    expect(sheenId).toBeTruthy();
    expect(bgId).not.toBe(secondLogo.querySelector('linearGradient')?.getAttribute('id'));
    expect(sheenId).not.toBe(secondLogo.querySelector('radialGradient')?.getAttribute('id'));

    const rects = [...logo.querySelectorAll('rect')];
    expect(rects.length).toBe(2);
    expect(rects[0]?.getAttribute('fill')).toBe(`url(#${bgId})`);
    expect(rects[1]?.getAttribute('fill')).toBe(`url(#${sheenId})`);
    for (const r of rects) expect(r.getAttribute('rx')).toBe('24');

    const groups = [...logo.querySelectorAll('g')];
    expect(groups.length).toBe(2);
    expect(groups[0]?.getAttribute('transform')).toBe('translate(-1.68 0.30) scale(1.16)');
    expect(groups[0]?.getAttribute('opacity')).toBe('0.08');
    expect(groups[1]?.getAttribute('transform')).toBe('translate(-1.68 -1.10) scale(1.16)');

    const allPaths = [...logo.querySelectorAll('path')];
    expect(allPaths.length).toBe(8);
    const uniquePaths = new Set(allPaths.map((p) => p.getAttribute('d')));
    expect(uniquePaths.size).toBe(4);
    for (const d of uniquePaths) expect(favicon).toContain(`d="${d}"`);
  });

  it('builds accessible controls', () => {
    const sw = switchRow({ label: '自动解包', checked: true });
    expect(sw.input.getAttribute('role')).toBe('switch');
    expect(sw.get()).toBe(true);
    const seg = segmented({ label: '模式', value: 'a', options: [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }] });
    expect(seg.root.getAttribute('role')).toBe('radiogroup');
    seg.set('b');
    expect(seg.root.querySelector('[aria-checked="true"]')?.textContent).toBe('B');
    const t = tableShell({ caption: '分区', columns: [{ label: '名称' }] });
    expect(t.wrapper.getAttribute('role')).toBe('region');
    expect(t.wrapper.getAttribute('tabindex')).toBe('0');
    expect(t.table.querySelector('caption')?.textContent).toBe('分区');
    expect(badge(formatBytes(2048), 'accent').className).toContain('cv-badge-accent');
  });
});
