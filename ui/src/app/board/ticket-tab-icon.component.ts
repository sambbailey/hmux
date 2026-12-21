import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { AgentDto, TicketDto } from '../api.service';
import { AgentIconComponent } from '../agent-icon.component';
import { isPlanning } from './planning';
import { ticketDot } from './ticket-card.component';

/**
 * A ticket tab's icon (mock §5 R1): the planning chat's icon while Claude is
 * planning it, otherwise a quiet card outline with a dot for the ticket's state.
 */
@Component({
  selector: 'hmx-ticket-tab-icon',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent],
  template: `
    @if (planning(); as p) {
      <hmx-agent-icon [agent]="p" />
    } @else {
      <span class="glyph">
        <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor" stroke-width="1.6"/>
          <path d="M5 7h6M5 10h3.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>
        </svg>
        <span class="dot" [attr.data-dot]="dot()"></span>
      </span>
    }
  `,
  styles: `
    :host { display: contents; }
    .glyph { position: relative; flex: none; display: grid; place-items: center; width: 14px; height: 14px; color: var(--text-2); }
    .glyph svg { display: block; }
    .dot {
      position: absolute; right: -3px; bottom: -3px; width: 6px; height: 6px; box-sizing: border-box;
      border-radius: 50%; background: var(--st-idle); box-shadow: 0 0 0 2px var(--icon-cut, var(--pane-bg));
    }
    .dot[data-dot='running'] { background: var(--st-running); }
    .dot[data-dot='done'] { background: var(--st-done); }
    .dot[data-dot='needs_you'] { background: var(--st-needs-you); }
  `,
})
export class TicketTabIconComponent {
  /** Null until the workspace's board has loaded. */
  readonly ticket = input<TicketDto | null>(null);
  readonly planner = input<AgentDto | null>(null);

  protected readonly planning = computed(() => {
    const t = this.ticket();
    const p = this.planner();
    return t && isPlanning(t, p) ? p : null;
  });
  protected readonly dot = computed(() => {
    const t = this.ticket();
    return t ? ticketDot(t) : 'idle';
  });
}
