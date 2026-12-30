import { ChangeDetectionStrategy, Component, computed, inject, input } from '@angular/core';
import { AgentIconComponent } from '../agent-icon.component';
import { OpenTicketsService } from '../overview/open-tickets.service';
import { LOCAL } from '../transport-routing';
import { WorkspaceStore } from '../workspace-store';
import { BoardService } from './board.service';
import { isPlanning, plannerOf } from './planning';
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
      <hmx-agent-icon [agent]="p" [connecting]="false" />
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
    .dot[data-dot='limited'] { width: 7px; height: 7px; background: var(--icon-cut, var(--pane-bg)); border: 1.5px solid var(--text-3); }
    .dot[data-dot='checks'] { background: var(--st-running); animation: pulse 1.8s ease-in-out infinite; }
    @keyframes pulse { 50% { opacity: 0.3; } }
    @media (prefers-reduced-motion: reduce) { .dot[data-dot='checks'] { animation: none; } }
  `,
})
export class TicketTabIconComponent {
  private readonly store = inject(WorkspaceStore);
  private readonly boards = inject(BoardService);
  private readonly open = inject(OpenTicketsService);

  /** The workspace's id. */
  readonly workspace = input.required<string | null>();
  readonly ticket = input.required<number>();

  private readonly ws = computed(() => this.store.workspaces().find((w) => w.id === this.workspace()) ?? null);
  private readonly onBoard = computed(() => {
    if (this.boards.loadedFor() !== this.workspace()) return null;
    return this.boards.board()?.tickets.find((t) => t.id === this.ticket()) ?? null;
  });
  /** Where the board isn't loaded (Overview): tickets past Backlog only. */
  private readonly atWork = computed(() => {
    const ws = this.ws();
    return ws && (this.open.tickets().find((x) => x.connection === (ws.connectionId ?? LOCAL) && x.t.workspaceId === ws.id && x.t.id === this.ticket())?.t ?? null);
  });

  protected readonly planning = computed(() => {
    const p = plannerOf(this.ws()?.agents ?? [], this.ticket());
    const t = this.onBoard();
    if (t) return isPlanning(t, p) ? p : null;
    return this.atWork() ? null : p;
  });
  protected readonly dot = computed(() => {
    const t = this.onBoard() ?? this.atWork();
    return t ? ticketDot(t) : 'idle';
  });
}
