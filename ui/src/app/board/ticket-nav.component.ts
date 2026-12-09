import { ChangeDetectionStrategy, Component, input, output } from '@angular/core';

export type TicketLayout = 'modal' | 'page';
export interface TicketPosition { index: number; total: number }

export function isTextField(t: HTMLElement): boolean {
  return t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable;
}

/** ⌘J / Ctrl+J outside a text field: show or hide the planning chat. */
export function isPlanKey(e: KeyboardEvent): boolean {
  const t = e.target as HTMLElement | null;
  return (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && (e.code === 'KeyJ' || e.key.toLowerCase() === 'j') && !(t && isTextField(t));
}

/** What a key pressed in the quick look asks for: step to a neighbour, or open the ticket in a tab. Keys typed in a field stay there. */
export function quickKey(e: KeyboardEvent, layout: TicketLayout): -1 | 1 | 'pop' | null {
  const t = e.target as HTMLElement | null;
  if (layout !== 'modal' || (t && isTextField(t))) return null;
  if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) return 'pop';
  if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return null;
  if (e.key === 'ArrowLeft') return -1;
  if (e.key === 'ArrowRight') return 1;
  return null;
}

/**
 * The quick look's header controls: place in the board, previous / next,
 * open in tab, close. In a ticket tab ("page") only close is shown.
 */
@Component({
  selector: 'hmx-ticket-nav',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (layout() === 'modal') {
      @if (position(); as p) { <span class="pos mono">{{ p.index + 1 }} of {{ p.total }}</span> }
      <button type="button" class="nb" aria-label="Previous ticket" title="Previous (←)" [disabled]="position()?.index === 0" (click)="step.emit(-1)">
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M6.5 2 3.5 5l3 3" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>
      </button>
      <button type="button" class="nb" aria-label="Next ticket" title="Next (→)" [disabled]="isLast()" (click)="step.emit(1)">
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M3.5 2l3 3-3 3" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>
      </button>
      <button type="button" class="nb" aria-label="Open in tab" title="Open in tab (⌘↵)" (click)="popOut.emit()">
        <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true"><path d="M5 2H2.5v7.5H10V7M7 1.5h3.5V5M10.5 1.5 5.5 6.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>
      </button>
    }
    <button type="button" class="nb close" [attr.aria-label]="closeLabel()" title="Close (Esc)" (click)="closed.emit()">
      <svg width="11" height="11" viewBox="0 0 10 10" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
    </button>
  `,
  styles: `
    :host { margin-left: auto; display: flex; align-items: center; gap: 2px; }
    .pos { margin-right: 8px; color: var(--text-3); font-size: calc(13px * var(--text-scale, 1)); }
    .nb { display: grid; place-items: center; width: 34px; height: 34px; padding: 0; border: 0; border-radius: 10px; background: transparent; color: var(--text-3); font: inherit; cursor: default; }
    .nb:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .nb:disabled { opacity: 0.35; }
    .nb:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  `,
})
export class TicketNavComponent {
  readonly layout = input<TicketLayout>('modal');
  readonly position = input<TicketPosition | null>(null);
  readonly closeLabel = input('Close ticket');
  readonly step = output<-1 | 1>();
  readonly popOut = output<void>();
  readonly closed = output<void>();
  protected isLast(): boolean {
    const p = this.position();
    return !!p && p.index >= p.total - 1;
  }
}
