import { ChangeDetectionStrategy, Component, ElementRef, computed, input, output, signal, viewChild } from '@angular/core';
import { FindState } from './find';

/** ⌘F: takes the place of a pane's status line, at the same height, so nothing below moves.
 *  Enter and ↑ go to older matches, ⇧Enter and ↓ to newer ones. */
@Component({
  selector: 'hmx-find-bar',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <svg class="ic" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 11l3 3M7 12A5 5 0 1 0 7 2a5 5 0 0 0 0 10"/></svg>
    <input
      #field
      type="text"
      data-app-shortcuts
      aria-label="Find in this pane"
      placeholder="Find…"
      spellcheck="false"
      autocorrect="off"
      autocapitalize="off"
      autocomplete="off"
      writingsuggestions="false"
      (input)="onInput(field.value)"
      (keydown)="onKey($event)"
    />
    <span class="count mono" role="status">{{ count() }}</span>
    <button type="button" class="older" title="Older match (Enter)" aria-label="Older match" [disabled]="!state().total" (click)="step.emit(-1)">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 10l4-4 4 4"/></svg>
    </button>
    <button type="button" class="newer" title="Newer match (⇧Enter)" aria-label="Newer match" [disabled]="!state().total" (click)="step.emit(1)">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 6l4 4 4-4"/></svg>
    </button>
    <button type="button" class="close" title="Close (Esc)" aria-label="Close find" (click)="closed.emit()">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8"/></svg>
    </button>
  `,
  host: { role: 'search', '(keydown.escape)': 'onEscape($event)' },
  styles: `
    :host {
      flex: none; display: flex; align-items: center; gap: 6px; box-sizing: border-box; height: 34px; padding: 0 18px 0 24px;
      border-bottom: 1px solid var(--hairline); user-select: none; -webkit-user-select: none; white-space: nowrap;
    }
    .ic { flex: none; color: var(--text-3); }
    input {
      flex: 1; min-width: 0; padding: 0; border: 0; outline: none; background: transparent; color: var(--text);
      font: inherit; font-size: calc(12.5px * var(--text-scale, 1));
    }
    input::placeholder { color: var(--text-3); }
    .count { flex: none; margin-right: 2px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); font-variant-numeric: tabular-nums; }
    button {
      flex: none; display: grid; place-items: center; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 6px;
      background: transparent; color: var(--text-3); cursor: default; transition: background-color 120ms var(--ease), color 120ms var(--ease);
    }
    button:hover:not(:disabled) { background: var(--hover-strong); color: var(--text); }
    button:disabled { opacity: 0.4; }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    @media (prefers-reduced-motion: reduce) { button { transition: none; } }
  `,
})
export class FindBarComponent {
  readonly state = input.required<FindState>();
  readonly query = output<string>();
  /** -1: older, 1: newer. */
  readonly step = output<1 | -1>();
  readonly closed = output<void>();

  private readonly field = viewChild.required<ElementRef<HTMLInputElement>>('field');
  private readonly typed = signal('');
  protected readonly count = computed(() => {
    const { index, total, screenOnly } = this.state();
    if (!this.typed()) return '';
    return total ? `${index + 1} of ${total}${screenOnly ? ' on screen' : ''}` : 'No matches';
  });

  /** Take the keyboard, with the text selected so typing replaces it. */
  focus(): void {
    const el = this.field().nativeElement;
    el.focus();
    el.select();
  }

  protected onInput(q: string): void {
    this.typed.set(q);
    this.query.emit(q);
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.key !== 'Enter' || e.isComposing) return;
    e.preventDefault();
    this.step.emit(e.shiftKey ? 1 : -1);
  }

  protected onEscape(e: Event): void {
    if ((e as KeyboardEvent).isComposing) return;
    e.preventDefault();
    e.stopPropagation();
    this.closed.emit();
  }
}
