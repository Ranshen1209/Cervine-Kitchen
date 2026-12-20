import {
  BACKDROPS,
  MATERIALS,
  PALETTES,
  SCHEMES,
  type Backdrop,
  type Material,
  type SchemePref,
  type ThemeController,
} from '../core/theme';
import { segmented } from '../ui/controls';
import { h } from '../ui/dom';

/** Appearance switcher rendered as a native [popover="auto"] in the top layer. */
export function createAppearancePopover(theme: ThemeController): HTMLDivElement {
  const prefs = theme.get();

  const scheme = segmented<SchemePref>({
    label: '深浅模式',
    full: true,
    options: SCHEMES.map((s) => ({ value: s.id, label: s.label })),
    value: prefs.scheme,
    onChange: (v) => theme.update({ scheme: v }),
  });

  const swatches = PALETTES.map((p) =>
    h(
      'button',
      {
        class: 'cv-swatch',
        attrs: { type: 'button', role: 'radio', title: `${p.name}（${p.id}）`, 'aria-label': p.name },
        on: { click: () => theme.update({ palette: p.id }) },
      },
      h('span', { class: 'cv-swatch-dot', style: { '--sw-light': p.light.accent, '--sw-dark': p.dark.accent } }),
      h('span', { class: 'cv-swatch-name', text: p.name }),
    ),
  );
  const swatchGrid = h('div', { class: 'cv-swatch-grid', attrs: { role: 'radiogroup', 'aria-label': '主题色板' } }, swatches);

  const material = segmented<Material>({
    label: '表面材质',
    full: true,
    options: MATERIALS.map((m) => ({ value: m.id, label: m.label })),
    value: prefs.material,
    onChange: (v) => theme.update({ material: v }),
  });

  const backdrop = segmented<Backdrop>({
    label: '背景动效',
    full: true,
    options: BACKDROPS.map((b) => ({ value: b.id, label: b.label })),
    value: prefs.backdrop,
    onChange: (v) => theme.update({ backdrop: v }),
  });

  const group = (label: string, control: HTMLElement): HTMLElement =>
    h('div', { class: 'cv-pop-group' }, h('div', { class: 'cv-pop-label', text: label }), control);

  const root = h(
    'div',
    { class: 'cv-popover ck-appearance-pop', attrs: { id: 'ck-appearance-pop', popover: 'auto', 'aria-label': '外观设置' } },
    group('深浅模式', scheme.root),
    group('主题色板', swatchGrid),
    group('表面材质', material.root),
    group('背景动效', backdrop.root),
  );

  const sync = (): void => {
    const current = theme.get();
    scheme.set(current.scheme);
    material.set(current.material);
    backdrop.set(current.backdrop);
    swatches.forEach((btn, i) => {
      const active = PALETTES[i]?.id === current.palette;
      btn.setAttribute('aria-checked', String(active));
      btn.tabIndex = active ? 0 : -1;
    });
  };
  swatchGrid.addEventListener('keydown', (ev) => {
    const idx = PALETTES.findIndex((p) => p.id === theme.get().palette);
    const cols = 4;
    let next = idx;
    if (ev.key === 'ArrowRight') next = (idx + 1) % PALETTES.length;
    else if (ev.key === 'ArrowLeft') next = (idx - 1 + PALETTES.length) % PALETTES.length;
    else if (ev.key === 'ArrowDown') next = (idx + cols) % PALETTES.length;
    else if (ev.key === 'ArrowUp') next = (idx - cols + PALETTES.length) % PALETTES.length;
    else return;
    ev.preventDefault();
    const p = PALETTES[next];
    if (p) {
      theme.update({ palette: p.id });
      swatches[next]?.focus();
    }
  });
  theme.subscribe(sync);
  sync();
  return root;
}
