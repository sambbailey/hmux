import { ChangeDetectionStrategy, Component, input, output } from '@angular/core';

export function isTextField(t: HTMLElement): boolean {
  return t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable;
}

/** A ticket tab's close button. */
@Component({
  selector: 'hmx-ticket-nav',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <button type="button" class="nb close" [attr.aria-label]="closeLabel()" title="Close (Esc)" (click)="closed.emit()">
      <svg width="11" height="11" viewBox="0 0 10 10" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
    </button>
  `,
  styles: `
    :host { margin-left: auto; display: flex; align-items: center; gap: 2px; }
    .nb { display: grid; place-items: center; width: 30px; height: 30px; padding: 0; border: 0; border-radius: 8px; background: transparent; color: var(--text-3); font: inherit; cursor: default; }
    .nb:hover { background: var(--hover); color: var(--text); }
    .nb:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  `,
})
export class TicketNavComponent {
  readonly closeLabel = input('Close ticket');
  readonly closed = output<void>();
}
