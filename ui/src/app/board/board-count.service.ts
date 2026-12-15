import { Injectable, inject, signal } from '@angular/core';
import { HmuxApi, type TicketDto, type TicketState } from '../api.service';

const ACTIVE: ReadonlySet<TicketState> = new Set(['backlog', 'in_progress', 'blocked', 'review']);

/** Tickets still to do or under way: the board's cards, without parked drafts and subtasks. */
export function activeTicketCount(tickets: readonly TicketDto[]): number {
  return tickets.filter((t) => ACTIVE.has(t.state) && !t.proposed && !t.parentId).length;
}

/**
 * The current project's active ticket count for the title-bar board icon. Unlike
 * `BoardService`, which loads only while the board is open, this stays live:
 * it refetches whenever that project's board changes.
 */
@Injectable({ providedIn: 'root' })
export class BoardCountService {
  private readonly api = inject(HmuxApi);
  readonly count = signal(0);
  private ws: string | null = null;
  private seq = 0;
  private listening = false;

  /** Follow `ws` (null: no board, count 0). */
  watch(ws: string | null): void {
    this.ws = ws;
    if (!this.listening && ws) {
      this.listening = true;
      void this.api.onBoardChanged((e) => {
        if (e.workspaceId === this.ws) void this.refetch();
      });
    }
    void this.refetch();
  }

  private async refetch(): Promise<void> {
    const ws = this.ws;
    const seq = ++this.seq;
    if (!ws) {
      this.count.set(0);
      return;
    }
    try {
      const b = await this.api.boardState(ws);
      if (seq === this.seq) this.count.set(activeTicketCount(b.tickets));
    } catch {
      // Keep the last count: a failed fetch is not "no tickets".
    }
  }
}
