import { ChangeDetectionStrategy, Component, input } from '@angular/core';
import type { ReviewMark } from './acp-subagents';
import { AgentIconComponent } from './agent-icon.component';
import type { AgentDto, Heat, SimTabDto } from './api.service';
import { TicketTabIconComponent } from './board/ticket-tab-icon.component';
import { SimIconComponent } from './sim/sim-icon.component';

/**
 * Any tab's icon with its status: an agent or terminal, a simulator or a ticket.
 * Every list of tabs and the title bar draw it with this. A ticket's is looked up
 * from its number, so no place can show a stale or missing status.
 */
@Component({
  selector: 'hmx-tab-icon',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent, SimIconComponent, TicketTabIconComponent],
  template: `
    @if (agent(); as a) {
      <hmx-agent-icon [agent]="a" [connecting]="connecting()" [heat]="heat()" />
    } @else if (sim()) {
      <hmx-sim-icon [tablet]="tablet()" />
    } @else if (ticket() !== null) {
      <hmx-ticket-tab-icon [workspace]="workspace()" [ticket]="ticket()!" />
    }
    @if (review(); as r) { <i class="hmx-mark review" [attr.data-mark]="r" aria-hidden="true"></i> }
  `,
  styles: `
    :host { position: relative; flex: none; display: flex; align-items: center; }
    /* Left of the agent's own dot. */
    .review { position: absolute; left: 3px; bottom: -3px; box-shadow: 0 0 0 2px var(--icon-cut, var(--pane-bg)); }
    .review[data-mark='needs_you'] { background: var(--st-needs-you); }
  `,
})
export class TabIconComponent {
  readonly agent = input<AgentDto | null>(null);
  readonly sim = input<SimTabDto | null>(null);
  readonly tablet = input(false);
  /** A ticket's number, in `workspace`. */
  readonly ticket = input<number | null>(null);
  readonly workspace = input<string | null>(null);
  readonly connecting = input(false);
  readonly heat = input<Heat | null>(null);
  /** Its reviewer's state, where the reviewer has no row of its own. */
  readonly review = input<ReviewMark | null>(null);
}
