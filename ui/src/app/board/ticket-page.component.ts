import { ChangeDetectionStrategy, Component, DestroyRef, computed, effect, inject, input, output, untracked } from '@angular/core';
import { TicketDto } from '../api.service';
import { BoardService } from './board.service';
import { BacklogPageComponent } from './backlog-page.component';
import { ReviewDrawerComponent } from './review-drawer.component';
import { TicketDrawerComponent, errText } from './ticket-drawer.component';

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
    @if (ticket(); as t) {
      @if (t.state === 'backlog' && !t.planApprovedMs) {
        <hmx-backlog-page [workspaceId]="workspaceId()" [ticket]="t" (closed)="closed.emit()" />
      } @else if (t.state === 'review') {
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

  constructor() {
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
