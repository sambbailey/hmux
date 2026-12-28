import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';
import { AgentDto } from './api.service';
import { commandState, tabStatusLabel } from './status';
import { formatDuration } from './elapsed';

/** Under a finished command's output: how it ended, how long it took, and Run again. */
@Component({
  selector: 'hmx-command-end',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span class="dot" [attr.data-state]="state()" aria-hidden="true"></span>
    <span role="status">{{ label() }}</span>
    @if (detail(); as d) {
      <span class="detail mono">{{ d }}</span>
    }
    <button type="button" class="again" (click)="again.emit()">
      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 12a8 8 0 1 1-2.6-5.9"/><path d="M20 4v5h-5"/></svg>
      Run again
    </button>
  `,
  styles: `
    :host {
      flex: none; display: flex; align-items: center; gap: 8px; box-sizing: border-box; min-height: 38px; padding: 0 16px 0 24px;
      border-top: 1px solid var(--hairline); color: var(--text-2); font-size: calc(12px * var(--text-scale, 1));
      user-select: none; -webkit-user-select: none;
    }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-stopped); }
    .dot[data-state='done'] { background: var(--st-done); }
    .detail { color: var(--text-3); }
    .again {
      margin-left: auto; display: flex; align-items: center; gap: 6px; height: 26px; padding: 0 8px; border: none; border-radius: 6px;
      background: none; color: var(--text-2); font: inherit;
    }
    .again:hover { background: var(--hover); color: var(--text); }
    .again:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
  `,
})
export class CommandEndComponent {
  readonly agent = input.required<AgentDto>();
  readonly again = output<void>();
  protected readonly state = computed(() => commandState(this.agent()));
  protected readonly label = computed(() => tabStatusLabel(this.agent()));
  /** "42s", or "exit 1 · 3s" after a failure. */
  protected readonly detail = computed(() => {
    const end = this.agent().runEnd;
    if (!end) return null;
    const took = formatDuration(end.tookMs);
    return this.state() === 'failed' ? `exit ${end.code} · ${took}` : took;
  });
}
