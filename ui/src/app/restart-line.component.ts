import { ChangeDetectionStrategy, Component, input, output } from '@angular/core';

/** One line above the message box while a restart waits for the tab's work. */
@Component({
  selector: 'hmx-restart-line',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="hmx-dockline">
      <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="6" cy="6" r="4.6"/><path d="M6 3.6V6l1.6 1"/></svg>
      <span class="t" role="status">{{ label() }}</span>
      <button type="button" class="hmx-tb strong" (click)="now.emit()">Restart now</button>
      <button type="button" class="hmx-tb" (click)="cancelled.emit()">Cancel</button>
    </div>
  `,
  styles: `
    :host { display: block; padding-bottom: 4px; }
    svg { flex: none; color: var(--text-3); }
    /* Narrow panes: the reason wraps, it is never cut off. */
    .t { white-space: normal; }
  `,
})
export class RestartLineComponent {
  readonly label = input.required<string>();
  readonly now = output<void>();
  readonly cancelled = output<void>();
}
