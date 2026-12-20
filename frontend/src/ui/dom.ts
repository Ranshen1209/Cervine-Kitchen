/*
 * Typed, injection-safe DOM builders. All text goes through textContent /
 * createTextNode; markup strings are never parsed.
 */

export type Child = Node | string | number | null | undefined | false | readonly Child[];

type EventHandlers = { [E in keyof HTMLElementEventMap]?: (ev: HTMLElementEventMap[E]) => void };

export type AttrValue = string | number | boolean | null | undefined;

export interface ElOptions<T extends HTMLElement> {
  class?: string | readonly (string | false | null | undefined)[];
  text?: string;
  attrs?: Record<string, AttrValue>;
  data?: Record<string, string | number | undefined>;
  style?: Record<string, string>;
  on?: EventHandlers;
  props?: Partial<T>;
}

export function classNames(value: ElOptions<HTMLElement>['class']): string {
  if (!value) return '';
  return typeof value === 'string' ? value : value.filter(Boolean).join(' ');
}

export function setAttrs(el: Element, attrs: Record<string, AttrValue>): void {
  for (const [name, value] of Object.entries(attrs)) {
    if (value === false || value === null || value === undefined) el.removeAttribute(name);
    else el.setAttribute(name, value === true ? '' : String(value));
  }
}

export function appendChildren(parent: Node, children: readonly Child[]): void {
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    if (Array.isArray(child)) appendChildren(parent, child as readonly Child[]);
    else if (child instanceof Node) parent.appendChild(child);
    else parent.appendChild(document.createTextNode(String(child)));
  }
}

export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  opts?: ElOptions<HTMLElementTagNameMap[K]> | null,
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (opts) {
    const cls = classNames(opts.class);
    if (cls) el.className = cls;
    if (opts.attrs) setAttrs(el, opts.attrs);
    if (opts.data) {
      for (const [k, v] of Object.entries(opts.data)) if (v !== undefined) el.dataset[k] = String(v);
    }
    if (opts.style) for (const [k, v] of Object.entries(opts.style)) el.style.setProperty(k, v);
    if (opts.props) Object.assign(el, opts.props);
    if (opts.on) {
      for (const [type, handler] of Object.entries(opts.on)) {
        if (handler) el.addEventListener(type, handler as EventListener);
      }
    }
    if (opts.text !== undefined) el.textContent = opts.text;
  }
  appendChildren(el, children);
  return el;
}

export function setChildren(el: Element, ...children: Child[]): void {
  el.replaceChildren();
  appendChildren(el, children);
}

export function setText(el: Element, text: string): void {
  if (el.textContent !== text) el.textContent = text;
}

let uid = 0;
export function uniqueId(prefix = 'ck'): string {
  uid += 1;
  return `${prefix}-${uid}`;
}

export function isInteractiveTarget(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest('button, a, input, select, textarea, label, [role="tab"], [data-no-drag]') !== null;
}

export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

export function downloadText(fileName: string, content: string, mime: string): void {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const anchor = h('a', { attrs: { href: url, download: fileName }, style: { display: 'none' } });
  document.body.append(anchor);
  anchor.click();
  anchor.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
