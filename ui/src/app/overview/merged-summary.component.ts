import { ChangeDetectionStrategy, Component, computed, input, output } from '@angular/core';
import { formatDuration } from '../elapsed';
import { ago } from '../notifications.service';
import type { TicketAt } from './open-tickets.service';

/** A merged ticket whose tab is gone. */
@Component({
  selector: 'hmx-merged-summary',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span class="id mono">{{ ticket().t.label }}</span>
    <h2>{{ ticket().t.title }}</h2>
    <p class="when">{{ when() }}</p>
    <button type="button" class="hmx-gbtn" (click)="openTicket.emit()">Open ticket</button>
  `,
  styles: `
    :host { flex: 1; min-width: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px; padding: 24px; text-align: center; }
    .id { font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    h2 { margin: 0; max-width: 46ch; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; overflow-wrap: anywhere; }
    p { margin: 0 0 8px; font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text-2); }
    button { color: var(--text); }
  `,
})
export class MergedSummaryComponent {
  readonly ticket = input.required<TicketAt>();
  readonly now = input.required<number>();
  readonly openTicket = output<void>();

  protected readonly when = computed(() => {
    const { t } = this.ticket();
    const age = ago(t.sinceMs, this.now());
    const at = age === 'now' ? 'just now' : `${age} ago`;
    const what = t.nothingToDo ? `Nothing to do, closed ${at}` : `Merged ${at}`;
    return t.activeMs ? `${what} · Took ${formatDuration(t.activeMs)}` : what;
  });
}
