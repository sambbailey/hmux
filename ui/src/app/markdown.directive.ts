import { DOCUMENT, DestroyRef, Directive, ElementRef, SecurityContext, effect, inject, input } from '@angular/core';
import { DomSanitizer } from '@angular/platform-browser';
import { PaneClipboard } from './clipboard';

/** How long the tick stands in for the copy icon. */
export const COPIED_MS = 1500;

const svg = (width: number, body: string): string =>
  `<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
const COPY_ICON = svg(1.6, '<rect x="5.5" y="5.5" width="8" height="8" rx="1.8"/><path d="M10.5 2.5h-6a2 2 0 0 0-2 2v6"/>');
const TICK_ICON = svg(1.8, '<path d="M3 8.5l3.2 3.2L13 4.8"/>');

interface CopyButton {
  el: HTMLButtonElement;
  text: string;
  timer?: ReturnType<typeof setTimeout>;
}

/**
 * Shows rendered markdown (`renderMarkdown`) and gives each code block a copy
 * button. Angular's sanitizer drops buttons, so they are added after it ran.
 */
@Directive({ selector: '[hmxMarkdown]' })
export class MarkdownDirective {
  readonly hmxMarkdown = input.required<string>();

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly doc = inject(DOCUMENT);
  private readonly sanitizer = inject(DomSanitizer);
  private readonly clipboard = inject(PaneClipboard);
  /** By block order: kept while the text streams in, so a tick or focus survives a redraw. */
  private readonly buttons: CopyButton[] = [];

  constructor() {
    effect(() => this.draw(this.hmxMarkdown()));
    inject(DestroyRef).onDestroy(() => this.buttons.forEach((b) => clearTimeout(b.timer)));
  }

  private draw(html: string): void {
    const focused = this.buttons.find((b) => b.el === this.doc.activeElement);
    this.host.innerHTML = this.sanitizer.sanitize(SecurityContext.HTML, html) ?? '';
    this.host.querySelectorAll('pre').forEach((pre, i) => {
      const button = (this.buttons[i] ??= this.create());
      button.text = (pre.textContent ?? '').replace(/\n$/, '');
      const box = this.doc.createElement('div');
      box.className = 'md-code';
      pre.replaceWith(box);
      box.append(pre, button.el);
    });
    if (focused?.el.isConnected) focused.el.focus({ preventScroll: true });
  }

  private create(): CopyButton {
    const el = this.doc.createElement('button');
    el.type = 'button';
    el.className = 'md-copy';
    const button: CopyButton = { el, text: '' };
    this.show(button, false);
    el.addEventListener('click', () => void this.copy(button));
    return button;
  }

  private async copy(button: CopyButton): Promise<void> {
    try {
      await this.clipboard.writeText(button.text);
    } catch {
      return; // no tick: nothing was copied
    }
    clearTimeout(button.timer);
    this.show(button, true);
    button.timer = setTimeout(() => this.show(button, false), COPIED_MS);
  }

  private show({ el }: CopyButton, copied: boolean): void {
    el.innerHTML = copied ? TICK_ICON : COPY_ICON;
    el.title = copied ? 'Copied' : 'Copy';
    el.setAttribute('aria-label', el.title);
    el.classList.toggle('copied', copied);
  }
}
