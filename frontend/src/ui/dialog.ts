/*
 * Native <dialog> helpers. Always opened with showModal(); the browser
 * provides focus containment, inert page, Esc handling and focus return,
 * so no extra ARIA role or modal attribute is layered on top.
 */

import { h, uniqueId, type Child } from './dom';
import { icon, type IconName } from './icons';

export interface ConfirmOptions {
  title: string;
  message: string;
  confirmText?: string;
  cancelText?: string;
  tone?: 'danger' | 'primary';
  details?: readonly string[];
  extra?: HTMLElement | null;
}

function closeAndCleanup(dialog: HTMLDialogElement, done: (value: string) => void): void {
  dialog.addEventListener(
    'close',
    () => {
      const value = dialog.returnValue;
      dialog.returnValue = '';
      dialog.remove();
      done(value);
    },
    { once: true },
  );
}

function dialogIcon(name: IconName, tone: 'danger' | 'primary'): HTMLElement {
  return h('span', { class: ['cv-dialog-icon', `is-${tone}`] }, icon(name, { size: 18 }));
}

/** Confirmation dialog. Destructive dialogs autofocus the safe Cancel action. */
export function confirmDialog(o: ConfirmOptions): Promise<boolean> {
  const tone = o.tone ?? 'danger';
  const titleId = uniqueId('dlg-title');
  const descId = uniqueId('dlg-desc');
  const cancel = h('button', {
    class: 'cv-btn cv-btn-secondary',
    text: o.cancelText ?? '取消',
    attrs: { type: 'submit', value: 'cancel', formnovalidate: true, autofocus: tone === 'danger' },
  });
  const confirm = h('button', {
    class: ['cv-btn', tone === 'danger' ? 'cv-btn-danger-solid' : 'cv-btn-primary'],
    text: o.confirmText ?? '确认',
    attrs: { type: 'submit', value: 'confirm', autofocus: tone !== 'danger' },
  });
  const details =
    o.details && o.details.length > 0
      ? h(
          'ul',
          { class: 'cv-dialog-list' },
          o.details.slice(0, 12).map((d) => h('li', { class: 'cv-mono', text: d })),
          o.details.length > 12 ? h('li', { class: 'cv-dialog-more', text: `以及另外 ${o.details.length - 12} 项` }) : null,
        )
      : null;
  const dialog = h(
    'dialog',
    { class: ['cv-dialog', `is-${tone}`], attrs: { 'aria-labelledby': titleId, 'aria-describedby': descId } },
    h(
      'form',
      { class: 'cv-dialog-form', attrs: { method: 'dialog' } },
      h(
        'header',
        { class: 'cv-dialog-head' },
        dialogIcon(tone === 'danger' ? 'alert' : 'info', tone),
        h('h1', { class: 'cv-dialog-title', text: o.title, attrs: { id: titleId } }),
      ),
      h('div', { class: 'cv-dialog-body' }, h('p', { class: 'cv-dialog-message', text: o.message, attrs: { id: descId } }), details, o.extra ?? null),
      h('footer', { class: 'cv-dialog-foot' }, cancel, confirm),
    ),
  );
  return new Promise((resolve) => {
    closeAndCleanup(dialog, (value) => resolve(value === 'confirm'));
    document.body.append(dialog);
    dialog.showModal();
  });
}

export interface FormDialogOptions<T> {
  title: string;
  description?: string;
  icon?: IconName;
  body: Child;
  submitText?: string;
  cancelText?: string;
  tone?: 'primary' | 'danger';
  size?: 'md' | 'lg' | 'xl';
  /** Return null to keep the dialog open (e.g. validation failed). */
  collect?: () => T | null;
  lightDismiss?: boolean;
}

/** Generic modal form. Resolves with collect() on submit, null on cancel / Esc. */
export function formDialog<T>(o: FormDialogOptions<T>): Promise<T | null> {
  const titleId = uniqueId('dlg-title');
  const descId = o.description ? uniqueId('dlg-desc') : undefined;
  let result: T | null = null;
  const actions: HTMLElement[] = [
    h('button', {
      class: 'cv-btn cv-btn-secondary',
      text: o.cancelText ?? (o.submitText ? '取消' : '关闭'),
      attrs: { type: 'submit', value: 'cancel', formnovalidate: true, autofocus: !o.submitText },
    }),
  ];
  if (o.submitText) {
    actions.push(
      h('button', {
        class: ['cv-btn', o.tone === 'danger' ? 'cv-btn-danger-solid' : 'cv-btn-primary'],
        text: o.submitText,
        attrs: { type: 'submit', value: 'submit' },
      }),
    );
  }
  const form = h(
    'form',
    { class: 'cv-dialog-form', attrs: { method: 'dialog', novalidate: true } },
    h(
      'header',
      { class: 'cv-dialog-head' },
      o.icon ? dialogIcon(o.icon, o.tone ?? 'primary') : null,
      h(
        'div',
        { class: 'cv-dialog-titles' },
        h('h1', { class: 'cv-dialog-title', text: o.title, attrs: { id: titleId } }),
        o.description ? h('p', { class: 'cv-dialog-desc', text: o.description, attrs: { id: descId } }) : null,
      ),
      h(
        'button',
        { class: 'cv-btn cv-btn-ghost cv-btn-icon cv-btn-sm cv-dialog-x', attrs: { type: 'submit', value: 'cancel', formnovalidate: true, 'aria-label': '关闭', title: '关闭' } },
        icon('x', { size: 15 }),
      ),
    ),
    h('div', { class: 'cv-dialog-body' }, o.body),
    h('footer', { class: 'cv-dialog-foot' }, actions),
  );
  form.addEventListener('submit', (ev) => {
    const submitter = (ev as SubmitEvent).submitter as HTMLButtonElement | null;
    if (submitter?.value !== 'submit') return;
    const value = o.collect ? o.collect() : (true as unknown as T);
    if (value === null) {
      ev.preventDefault();
      return;
    }
    result = value;
  });
  const dialog = h(
    'dialog',
    {
      class: ['cv-dialog', `is-${o.size ?? 'md'}`],
      attrs: { 'aria-labelledby': titleId, 'aria-describedby': descId, closedby: o.lightDismiss ? 'any' : undefined },
    },
    form,
  );
  return new Promise((resolve) => {
    closeAndCleanup(dialog, (value) => resolve(value === 'submit' ? result : null));
    document.body.append(dialog);
    dialog.showModal();
  });
}

/** Inline validation message slot reserved inside a form dialog. */
export function formError(): { el: HTMLParagraphElement; show(text: string): void; clear(): void } {
  const el = h('p', { class: 'cv-form-error', attrs: { role: 'alert' } });
  return {
    el,
    show(text) {
      el.textContent = text;
      el.classList.add('is-visible');
    },
    clear() {
      el.textContent = '';
      el.classList.remove('is-visible');
    },
  };
}
