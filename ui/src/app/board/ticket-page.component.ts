import { ChangeDetectionStrategy, Component, DestroyRef, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { TicketDto } from '../api.service';
import { BoardService } from './board.service';
import { BacklogPageComponent } from './backlog-page.component';
import { ReviewDrawerComponent } from './review-drawer.component';
import { TicketDrawerComponent, errText } from './ticket-drawer.component';
import { NEW_TICKET, TicketTabsService } from './ticket-tabs.service';

/**
 * A ticket in its own tab: the same view as the board's quick look, full
 * height, without prev / next. It loads the workspace's board itself so the
 * ticket stays live while the board is closed.
 */
@Component({
  selector: 'hmx-ticket-page',
  imports: [TicketDrawerComponent, ReviewDrawerComponent, BacklogPageComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <!-- One branch for blank, just made and unapproved, so the page never loses the caret. -->
    @if (writing()) {
      <hmx-backlog-page [workspaceId]="workspaceId()" [ticketId]="ticketId()" [ticket]="ticket()" (closed)="closed.emit()" />
    } @else if (ticket(); as t) {
      @if (t.state === 'review') {
        <hmx-review-drawer layout="page" [workspaceId]="workspaceId()" [ticket]="t" [parent]="parentOf(t)" (openTicket)="openTicketTab.emit($event)" (closed)="closed.emit()" (openTab)="openTab.emit($event)" />
      } @else {
        <hmx-ticket-drawer layout="page" [workspaceId]="workspaceId()" [ticket]="t" [subtasks]="subtasksOf(t)" [parent]="parentOf(t)" [noCheckCommand]="svc.noCheckCommand()" (openTicket)="openTicketTab.emit($event)" (closed)="closed.emit()" (openTab)="openTab.emit($event)" />
      }
    } @else if (loaded()) {
      <p class="gone">T-{{ ticketId() }} is no longer on the board.</p>
    }
  `,
  styles: `
    :host { position: absolute; inset: 0; z-index: 20; display: flex; flex-direction: column; background: var(--pane-bg); }
    .gone { margin: 64px auto; color: var(--text-3); font-size: calc(13px * var(--text-scale, 1)); }
  `,
})
export class TicketPageComponent {
  protected readonly svc = inject(BoardService);
  readonly workspaceId = input.required<string>();
  readonly ticketId = input.required<number>();
  /** Show this agent's tab. */
  readonly openTab = output<string>();
  /** Open another ticket (a parent or sub-task) in its own tab. */
  readonly openTicketTab = output<number>();
  readonly closed = output<void>();

  protected readonly loaded = computed(() => this.svc.loadedFor() === this.workspaceId());
  private readonly tickets = computed(() => (this.loaded() ? this.svc.board()?.tickets ?? [] : []));
  protected readonly ticket = computed(() => this.tickets().find((t) => t.id === this.ticketId()) ?? null);

  private readonly tabs = inject(TicketTabsService);
  /** The ticket the board has shown here: missing after that, it is gone. */
  private readonly seen = signal<number | null>(null);
  /** Still being written: no ticket yet, one the board list hasn't caught up with, or one nobody started. */
  protected readonly writing = computed(() => {
    const ws = this.workspaceId();
    const id = this.ticketId();
    const t = this.ticket();
    if (t) return t.state === 'backlog' && !t.planApprovedMs;
    return id === NEW_TICKET || (this.seen() !== id && this.tabs.beganBlank(ws, id));
  });

  private readonly page = viewChild(BacklogPageComponent);
  /** The agent whose chat is on this page, if any. */
  readonly chatAgentId = computed(() => this.page()?.chatAgentId() ?? null);

  /** Put the caret in the title, on a ticket still being written. */
  focusTitle(): void {
    this.page()?.focusTitle();
  }

  constructor() {
    effect(() => {
      const t = this.ticket();
      if (t) this.seen.set(t.id);
    });
    effect(() => {
      const ws = this.workspaceId();
      untracked(() => void this.svc.open(ws).catch((e: unknown) => console.warn(errText(e))));
    });
    inject(DestroyRef).onDestroy(() => {
      // The board view opens its own subscription when it mounts again.
      if (!this.svc.visible()) this.svc.close();
    });
  }

  protected subtasksOf(t: TicketDto): TicketDto[] {
    if (t.kind !== 'epic') return [];
    const all = this.tickets();
    return (t.subtaskIds ?? []).map((id) => all.find((x) => x.id === id)).filter((x): x is TicketDto => !!x);
  }

  protected parentOf(t: TicketDto): TicketDto | null {
    return t.parentId == null ? null : (this.tickets().find((x) => x.id === t.parentId) ?? null);
  }
}
