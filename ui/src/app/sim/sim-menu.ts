import { Directive, ElementRef, afterRenderEffect, inject, signal, viewChild } from '@angular/core';

/** A button with an `.hmx-pop` of rows under it: arrows move, Esc and a click elsewhere close it. */
@Directive({ host: { '(document:pointerdown)': 'onOutside($event)' } })
export abstract class SimMenu {
  readonly open = signal(false);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly btn = viewChild<ElementRef<HTMLButtonElement>>('btn');
  private readonly pop = viewChild<ElementRef<HTMLElement>>('pop');

  constructor() {
    afterRenderEffect(() => {
      const el = this.pop()?.nativeElement;
      if (!el) return;
      // Inside the pane, whose edge would cut it off.
      const pane = this.host.closest('hmx-sim-pane, hmx-agent-cell')?.getBoundingClientRect();
      const r = el.getBoundingClientRect();
      if (pane && r.right > pane.right - 8) el.style.translate = `${pane.right - 8 - r.right}px 0`;
      if (pane && r.left < pane.left + 8) el.style.translate = `${pane.left + 8 - r.left}px 0`;
      this.rows()[0]?.focus({ preventScroll: true });
    });
  }

  toggle(): void {
    this.open.update((o) => !o);
  }

  protected close(refocus = false): void {
    this.open.set(false);
    if (refocus) this.btn()?.nativeElement.focus({ preventScroll: true });
  }

  protected onOutside(e: Event): void {
    if (this.open() && !this.host.contains(e.target as Node)) this.close();
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.key === 'Tab') return this.close();
    if (e.key === 'Escape') this.close(true);
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      const rows = this.rows();
      const at = rows.findIndex((r) => r.contains(document.activeElement));
      rows[Math.max(0, Math.min(rows.length - 1, at + (e.key === 'ArrowDown' ? 1 : -1)))]?.focus({ preventScroll: true });
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }

  private rows(): HTMLElement[] {
    return Array.from(this.pop()?.nativeElement.querySelectorAll<HTMLElement>('[role=menuitem]:not(:disabled)') ?? []);
  }
}
