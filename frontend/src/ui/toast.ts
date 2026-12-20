import type { Tone } from '../core/app';
import { h } from './dom';
import { icon, type IconName } from './icons';

const TONE_ICON: Record<Tone, IconName> = {
  info: 'info',
  success: 'checkCircle',
  warning: 'alert',
  danger: 'xCircle',
};

/** Stackable, non-blocking toast notifications (polite live region). */
export class Toaster {
  readonly root: HTMLDivElement;
  private readonly max = 4;

  constructor() {
    this.root = h('div', { class: 'cv-toasts', attrs: { role: 'status', 'aria-live': 'polite' } });
  }

  show(message: string, tone: Tone = 'info', timeout = tone === 'danger' ? 6500 : 3800): void {
    const close = h(
      'button',
      { class: 'cv-toast-close', attrs: { type: 'button', 'aria-label': '关闭通知', title: '关闭' } },
      icon('x', { size: 13 }),
    );
    const toast = h(
      'div',
      { class: ['cv-toast', `is-${tone}`] },
      h('span', { class: 'cv-toast-icon' }, icon(TONE_ICON[tone], { size: 16 })),
      h('span', { class: 'cv-toast-text', text: message }),
      close,
    );
    const dismiss = (): void => {
      if (!toast.isConnected || toast.classList.contains('is-leaving')) return;
      toast.classList.add('is-leaving');
      setTimeout(() => toast.remove(), 180);
    };
    close.addEventListener('click', dismiss);
    this.root.append(toast);
    while (this.root.children.length > this.max) this.root.firstElementChild?.remove();
    let timer = setTimeout(dismiss, timeout);
    toast.addEventListener('pointerenter', () => clearTimeout(timer));
    toast.addEventListener('pointerleave', () => {
      timer = setTimeout(dismiss, 1800);
    });
  }
}
