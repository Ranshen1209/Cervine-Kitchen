/* Reusable form controls built on native elements. */

import { h, uniqueId, type Child } from './dom';
import { icon, type IconName } from './icons';

/* ------------------------------------------------------------- Button */

export type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger';

export interface ButtonOptions {
  label?: string;
  icon?: IconName;
  variant?: ButtonVariant;
  size?: 'sm' | 'md';
  title?: string;
  type?: 'button' | 'submit';
  disabled?: boolean;
  block?: boolean;
  onClick?: (ev: MouseEvent) => void;
  attrs?: Record<string, string | boolean | undefined>;
  className?: string;
}

export function button(o: ButtonOptions): HTMLButtonElement {
  const iconOnly = !o.label && !!o.icon;
  const el = h(
    'button',
    {
      class: [
        'cv-btn',
        `cv-btn-${o.variant ?? 'secondary'}`,
        o.size === 'sm' && 'cv-btn-sm',
        iconOnly && 'cv-btn-icon',
        o.block && 'cv-btn-block',
        o.className,
      ],
      attrs: {
        type: o.type ?? 'button',
        title: o.title ?? (iconOnly ? o.label : undefined),
        'aria-label': iconOnly ? o.title : undefined,
        ...o.attrs,
      },
      props: { disabled: !!o.disabled },
    },
    o.icon ? icon(o.icon, { size: o.size === 'sm' ? 15 : 16 }) : null,
    o.label ? h('span', { class: 'cv-btn-label', text: o.label }) : null,
  );
  if (o.onClick) el.addEventListener('click', o.onClick);
  return el;
}

/** Runs an async action while the button shows a busy state. */
export async function withBusy<T>(btn: HTMLButtonElement, task: () => Promise<T>): Promise<T | undefined> {
  if (btn.disabled) return undefined;
  btn.disabled = true;
  btn.setAttribute('aria-busy', 'true');
  try {
    return await task();
  } finally {
    btn.disabled = false;
    btn.removeAttribute('aria-busy');
  }
}

/* ------------------------------------------------------------ Badge */

export type BadgeTone = 'neutral' | 'accent' | 'success' | 'warning' | 'danger' | 'info';

export function badge(text: string, tone: BadgeTone = 'neutral', opts: { mono?: boolean; title?: string } = {}): HTMLSpanElement {
  return h('span', {
    class: ['cv-badge', tone !== 'neutral' && `cv-badge-${tone}`, opts.mono && 'cv-mono'],
    text,
    attrs: { title: opts.title },
  });
}

/* ----------------------------------------------------------- Switch */

export interface SwitchControl {
  root: HTMLLabelElement;
  input: HTMLInputElement;
  get(): boolean;
  set(value: boolean): void;
}

export interface SwitchOptions {
  label: string;
  description?: string;
  checked: boolean;
  onChange?: (value: boolean) => void;
  tone?: 'danger';
  compact?: boolean;
  disabled?: boolean;
}

export function switchRow(o: SwitchOptions): SwitchControl {
  const input = h('input', {
    class: 'cv-switch',
    attrs: { type: 'checkbox', role: 'switch' },
    props: { checked: o.checked, disabled: !!o.disabled },
  });
  input.addEventListener('change', () => o.onChange?.(input.checked));
  const root = h(
    'label',
    { class: ['cv-switch-row', o.tone === 'danger' && 'is-danger', o.compact && 'is-compact'] },
    h(
      'span',
      { class: 'cv-switch-text' },
      h('span', { class: 'cv-switch-title', text: o.label }),
      o.description ? h('span', { class: 'cv-switch-sub', text: o.description }) : null,
    ),
    input,
  );
  return {
    root,
    input,
    get: () => input.checked,
    set: (v) => {
      input.checked = v;
    },
  };
}

/* -------------------------------------------------------- Segmented */

export interface SegOption<T extends string> {
  value: T;
  label: string;
  icon?: IconName;
  title?: string;
}

export interface SegmentedControl<T extends string> {
  root: HTMLDivElement;
  get(): T;
  set(value: T): void;
  setDisabled(disabled: boolean): void;
}

export function segmented<T extends string>(o: {
  options: readonly SegOption<T>[];
  value: T;
  label: string;
  onChange?: (value: T) => void;
  full?: boolean;
  size?: 'sm';
}): SegmentedControl<T> {
  let value = o.value;
  const root = h('div', {
    class: ['cv-segmented', o.full && 'cv-segmented-full', o.size === 'sm' && 'cv-segmented-sm'],
    attrs: { role: 'radiogroup', 'aria-label': o.label },
  });
  const buttons = o.options.map((opt) =>
    h(
      'button',
      {
        class: 'cv-segmented-item',
        attrs: { type: 'button', role: 'radio', title: opt.title },
        data: { value: opt.value },
        on: { click: () => choose(opt.value) },
      },
      opt.icon ? icon(opt.icon, { size: 14 }) : null,
      h('span', { text: opt.label }),
    ),
  );
  root.append(...buttons);

  function sync(): void {
    buttons.forEach((btn, i) => {
      const active = o.options[i]?.value === value;
      btn.classList.toggle('is-active', active);
      btn.setAttribute('aria-checked', String(active));
      btn.tabIndex = active ? 0 : -1;
    });
  }

  function choose(next: T, focus = false): void {
    const changed = next !== value;
    value = next;
    sync();
    if (focus) buttons[o.options.findIndex((opt) => opt.value === next)]?.focus();
    if (changed) o.onChange?.(next);
  }

  root.addEventListener('keydown', (ev) => {
    const idx = o.options.findIndex((opt) => opt.value === value);
    let nextIdx = idx;
    if (ev.key === 'ArrowRight' || ev.key === 'ArrowDown') nextIdx = (idx + 1) % o.options.length;
    else if (ev.key === 'ArrowLeft' || ev.key === 'ArrowUp') nextIdx = (idx - 1 + o.options.length) % o.options.length;
    else if (ev.key === 'Home') nextIdx = 0;
    else if (ev.key === 'End') nextIdx = o.options.length - 1;
    else return;
    ev.preventDefault();
    const opt = o.options[nextIdx];
    if (opt) choose(opt.value, true);
  });

  sync();
  return {
    root,
    get: () => value,
    set: (v) => {
      value = v;
      sync();
    },
    setDisabled: (disabled) => {
      for (const b of buttons) b.disabled = disabled;
      root.classList.toggle('is-disabled', disabled);
    },
  };
}

/* ----------------------------------------------------------- Select */

export interface SelectControl<T extends string> {
  el: HTMLSelectElement;
  get(): T;
  set(value: T): void;
}

export function selectControl<T extends string>(o: {
  options: readonly { value: T; label: string }[];
  value: T;
  onChange?: (value: T) => void;
  ariaLabel?: string;
  className?: string;
}): SelectControl<T> {
  const el = h(
    'select',
    { class: ['cv-select', o.className], attrs: { 'aria-label': o.ariaLabel } },
    o.options.map((opt) => h('option', { text: opt.label, props: { value: opt.value } })),
  );
  el.value = o.value;
  el.addEventListener('change', () => o.onChange?.(el.value as T));
  return {
    el,
    get: () => el.value as T,
    set: (v) => {
      el.value = v;
    },
  };
}

/* ------------------------------------------------------------ Inputs */

export function textInput(o: {
  value?: string;
  placeholder?: string;
  mono?: boolean;
  type?: 'text' | 'search' | 'number';
  ariaLabel?: string;
  min?: number;
  max?: number;
  step?: number;
  onInput?: (value: string) => void;
  className?: string;
}): HTMLInputElement {
  const el = h('input', {
    class: ['cv-input', o.mono && 'cv-mono', o.className],
    attrs: {
      type: o.type ?? 'text',
      placeholder: o.placeholder,
      'aria-label': o.ariaLabel,
      min: o.min,
      max: o.max,
      step: o.step,
      spellcheck: 'false',
      autocomplete: 'off',
    },
    props: { value: o.value ?? '' },
  });
  syncValueTitle(el);
  el.addEventListener('input', () => syncValueTitle(el));
  el.addEventListener('change', () => syncValueTitle(el));
  if (o.onInput) el.addEventListener('input', () => o.onInput?.(el.value));
  return el;
}

/** Mirrors the full value into `title` so ellipsized long paths stay discoverable on hover. */
export function syncValueTitle(el: HTMLInputElement): void {
  if (el.type === 'number' || el.type === 'range') return;
  if (el.value) el.title = el.value;
  else el.removeAttribute('title');
}

/** Programmatic value assignment that keeps the hover title in sync. */
export function setInputValue(el: HTMLInputElement, value: string): void {
  el.value = value;
  syncValueTitle(el);
}

export function textArea(o: { value?: string; placeholder?: string; rows?: number; ariaLabel?: string }): HTMLTextAreaElement {
  return h('textarea', {
    class: 'cv-textarea cv-mono',
    attrs: { rows: o.rows ?? 6, placeholder: o.placeholder, 'aria-label': o.ariaLabel, spellcheck: 'false' },
    props: { value: o.value ?? '' },
  });
}

/* ------------------------------------------------------------ Field */

const LABELABLE = new Set(['INPUT', 'SELECT', 'TEXTAREA']);

export function field(label: string, control: HTMLElement, opts: { hint?: string; wide?: boolean; trailing?: Child } = {}): HTMLDivElement {
  const hint = opts.hint ? h('span', { class: 'cv-field-hint', text: opts.hint }) : null;
  const head = (labelEl: HTMLElement): HTMLElement =>
    opts.trailing ? h('div', { class: 'cv-field-head' }, labelEl, opts.trailing) : labelEl;
  if (LABELABLE.has(control.tagName)) {
    if (!control.id) control.id = uniqueId('field');
    const labelEl = h('label', { class: 'cv-field-label', text: label, attrs: { for: control.id } });
    return h('div', { class: ['cv-field', opts.wide && 'is-wide'] }, head(labelEl), control, hint);
  }
  const labelId = uniqueId('field-label');
  const labelEl = h('span', { class: 'cv-field-label', text: label, attrs: { id: labelId } });
  if (!control.hasAttribute('aria-label') && !control.hasAttribute('aria-labelledby')) {
    control.setAttribute('aria-labelledby', labelId);
  }
  return h('div', { class: ['cv-field', opts.wide && 'is-wide'] }, head(labelEl), control, hint);
}

/* ------------------------------------------------------------ Range */

export interface RangeControl {
  root: HTMLDivElement;
  input: HTMLInputElement;
  get(): number;
  set(value: number): void;
  setRange(min: number, max: number): void;
  setDisabled(disabled: boolean): void;
}

export function rangeControl(o: {
  label: string;
  min: number;
  max: number;
  step?: number;
  value: number;
  format?: (value: number) => string;
  onChange?: (value: number) => void;
}): RangeControl {
  const input = h('input', {
    class: 'cv-range',
    attrs: { type: 'range', min: o.min, max: o.max, step: o.step ?? 1, 'aria-label': o.label },
  });
  input.value = String(o.value);
  const output = h('output', { class: 'cv-range-value tabular-nums' });
  const fmt = o.format ?? ((v: number) => String(v));
  function sync(): void {
    const min = Number(input.min);
    const max = Number(input.max);
    const v = Number(input.value);
    const pct = max > min ? ((v - min) / (max - min)) * 100 : 0;
    input.style.setProperty('--fill', `${pct}%`);
    output.textContent = fmt(v);
  }
  input.addEventListener('input', () => {
    sync();
    o.onChange?.(Number(input.value));
  });
  sync();
  const root = h('div', { class: 'cv-range-field' }, input, output);
  return {
    root,
    input,
    get: () => Number(input.value),
    set: (v) => {
      input.value = String(v);
      sync();
    },
    setRange: (min, max) => {
      input.min = String(min);
      input.max = String(max);
      const v = Math.min(max, Math.max(min, Number(input.value)));
      input.value = String(v);
      sync();
    },
    setDisabled: (disabled) => {
      input.disabled = disabled;
      root.classList.toggle('is-disabled', disabled);
    },
  };
}

/* -------------------------------------------------------- Path field */

export interface PathControl {
  root: HTMLDivElement;
  input: HTMLInputElement;
  get(): string;
  set(value: string): void;
}

export function pathControl(o: {
  value?: string;
  placeholder?: string;
  ariaLabel: string;
  pick: () => Promise<string | null>;
  onChange?: (value: string) => void;
  open?: (path: string) => void;
}): PathControl {
  const input = textInput({ value: o.value, placeholder: o.placeholder, mono: true, ariaLabel: o.ariaLabel });
  input.addEventListener('input', () => o.onChange?.(input.value));
  const browse = button({
    icon: 'folderOpen',
    label: '浏览',
    size: 'sm',
    onClick: () => {
      void withBusy(browse, async () => {
        const path = await o.pick();
        if (path) {
          setInputValue(input, path);
          o.onChange?.(path);
        }
      });
    },
  });
  const openBtn = o.open
    ? button({ icon: 'external', title: '在文件管理器中打开', size: 'sm', onClick: () => o.open?.(input.value.trim()) })
    : null;
  const root = h('div', { class: 'cv-path-field' }, input, browse, openBtn);
  return {
    root,
    input,
    get: () => input.value.trim(),
    set: (v) => setInputValue(input, v),
  };
}

/* ---------------------------------------------------------- Checkbox */

export function checkbox(o: { checked?: boolean; label: string; onChange?: (value: boolean) => void; indeterminate?: boolean }): HTMLInputElement {
  const el = h('input', {
    class: 'cv-check',
    attrs: { type: 'checkbox', 'aria-label': o.label },
    props: { checked: !!o.checked, indeterminate: !!o.indeterminate },
  });
  if (o.onChange) el.addEventListener('change', () => o.onChange?.(el.checked));
  return el;
}

/* ------------------------------------------------------- Empty state */

export function emptyState(o: { icon: IconName; title: string; description?: string; action?: HTMLElement | null }): HTMLDivElement {
  return h(
    'div',
    { class: 'cv-empty' },
    h('span', { class: 'cv-empty-icon' }, icon(o.icon, { size: 22 })),
    h('p', { class: 'cv-empty-title', text: o.title }),
    o.description ? h('p', { class: 'cv-empty-sub', text: o.description }) : null,
    o.action ?? null,
  );
}

/* ----------------------------------------------------------- Card head */

export function cardHead(o: { icon?: IconName; title: string; sub?: string; trailing?: Child; level?: 'h2' | 'h3' }): HTMLElement {
  const heading = h(o.level ?? 'h2', { class: 'cv-card-title', text: o.title });
  return h(
    'header',
    { class: 'cv-card-head' },
    h(
      'div',
      { class: 'cv-card-heading' },
      o.icon ? h('span', { class: 'cv-card-icon' }, icon(o.icon, { size: 17 })) : null,
      h('div', { class: 'cv-card-titles' }, heading, o.sub ? h('p', { class: 'cv-card-sub', text: o.sub }) : null),
    ),
    o.trailing ? h('div', { class: 'cv-card-actions' }, o.trailing) : null,
  );
}

/* --------------------------------------------------------- KV grid */

export function kvCell(key: string, value: string, opts: { wide?: boolean; mono?: boolean; muted?: boolean } = {}): HTMLDivElement {
  return h(
    'div',
    { class: ['cv-kv', opts.wide && 'is-wide'] },
    h('span', { class: 'cv-kv-k', text: key }),
    h('span', { class: ['cv-kv-v', opts.mono && 'cv-mono', opts.muted && 'is-muted'], text: value, attrs: { title: value } }),
  );
}

/* ------------------------------------------------------- Table shell */

export interface TableShell {
  wrapper: HTMLDivElement;
  table: HTMLTableElement;
  thead: HTMLTableSectionElement;
  tbody: HTMLTableSectionElement;
}

export function tableShell(o: {
  caption: string;
  columns: readonly { label: string | HTMLElement; className?: string }[];
  className?: string;
  maxHeight?: string;
}): TableShell {
  const captionId = uniqueId('table-cap');
  const thead = h(
    'thead',
    null,
    h(
      'tr',
      null,
      o.columns.map((c) =>
        h('th', { class: c.className, attrs: { scope: 'col' } }, typeof c.label === 'string' ? c.label : c.label),
      ),
    ),
  );
  const tbody = h('tbody');
  const table = h(
    'table',
    { class: ['cv-table', o.className] },
    h('caption', { class: 'sr-only', text: o.caption, attrs: { id: captionId } }),
    thead,
    tbody,
  );
  const wrapper = h(
    'div',
    {
      class: 'table-wrapper',
      attrs: { tabindex: 0, role: 'region', 'aria-labelledby': captionId },
      style: o.maxHeight ? { '--table-max-h': o.maxHeight } : undefined,
    },
    table,
  );
  return { wrapper, table, thead, tbody };
}

export function progressBar(): { root: HTMLDivElement; set(percent: number | null): void } {
  const fill = h('div', { class: 'cv-progress-fill' });
  const root = h('div', { class: 'cv-progress', attrs: { role: 'progressbar', 'aria-valuemin': 0, 'aria-valuemax': 100 } }, fill);
  return {
    root,
    set(percent) {
      if (percent === null) {
        root.classList.add('is-indeterminate');
        root.removeAttribute('aria-valuenow');
        fill.style.removeProperty('--value');
      } else {
        root.classList.remove('is-indeterminate');
        root.setAttribute('aria-valuenow', String(Math.round(percent)));
        fill.style.setProperty('--value', String(percent / 100));
      }
    },
  };
}
